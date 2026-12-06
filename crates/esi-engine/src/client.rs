// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use crate::rate_limit::RateLimitTracker;
use chrono::{DateTime, Utc};
use reqwest::{Client, StatusCode, header};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::PgPool;
use std::time::Duration;
use thiserror::Error;

pub const ESI_BASE_URL: &str = "https://esi.evetech.net";
pub const DEFAULT_COMPATIBILITY_DATE: &str = "2026-05-19";

/// How many times an X-Pages fetch restarts when it straddles a cache rollover.
const MAX_XPAGES_ATTEMPTS: u32 = 3;

#[derive(Debug, Error)]
pub enum EsiError {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("ESI returned status {0}: {1}")]
    ApiStatus(u16, String),
    #[error("Token unauthorized or revoked (401/403)")]
    TokenInvalid,
    #[error(
        "X-Pages result kept changing during fetch of {0}; giving up after {MAX_XPAGES_ATTEMPTS} attempts"
    )]
    PagesUnstable(String),
}

/// An ETag that has been received but not yet saved.
///
/// ETags are deliberately *not* written when a response arrives. If they were, a caller that
/// failed to persist the data would get `304 Not Modified` on the next poll and the data would
/// be lost for good. Callers persist the data first, then call [`EsiClient::commit_etag`].
#[derive(Debug, Clone)]
pub struct EtagCommit {
    pub cache_key: String,
    pub etag: String,
    pub expires_at: DateTime<Utc>,
}

pub enum EsiResponse<T> {
    Modified {
        data: T,
        /// Present when ESI sent an ETag; commit it after persisting `data`.
        etag: Option<EtagCommit>,
        expires_at: Option<DateTime<Utc>>,
        total_pages: u32,
    },
    NotModified,
}

/// All pages of an X-Pages route, fetched as one consistent snapshot.
pub struct PagedResult<T> {
    pub items: Vec<T>,
    /// Page 1's ETag. Commit it after persisting `items`; it gates the whole collection.
    pub etag: Option<EtagCommit>,
}

#[derive(Clone)]
pub struct EsiClient {
    http: Client,
    db: PgPool,
    limiter: RateLimitTracker,
    compatibility_date: String,
}

impl EsiClient {
    pub fn new(
        db: PgPool,
        user_agent: &str,
        compatibility_date: Option<String>,
    ) -> Result<Self, EsiError> {
        let mut default_headers = header::HeaderMap::new();
        default_headers.insert(
            header::USER_AGENT,
            header::HeaderValue::from_str(user_agent)
                .unwrap_or_else(|_| header::HeaderValue::from_static("EVE-Nexus/0.1.0")),
        );

        let http = Client::builder()
            .default_headers(default_headers)
            .timeout(Duration::from_secs(30))
            .build()?;

        Ok(Self {
            http,
            db,
            limiter: RateLimitTracker::default(),
            compatibility_date: compatibility_date
                .unwrap_or_else(|| DEFAULT_COMPATIBILITY_DATE.to_string()),
        })
    }

    /// Uses `limiter` (shared with the process's other ESI callers) instead of a private one,
    /// so every caller sees the same error budget and rate-limit state.
    pub fn with_limiter(mut self, limiter: RateLimitTracker) -> Self {
        self.limiter = limiter;
        self
    }

    /// Conditional GET: sends `If-None-Match` from `esi_etag_cache`, returns `NotModified` on 304.
    /// The new ETag (if any) is returned uncommitted; see [`EtagCommit`].
    pub async fn get_cached<T: DeserializeOwned>(
        &self,
        path: &str,
        cache_key: &str,
        access_token: Option<&str>,
        rate_group: Option<&str>,
    ) -> Result<EsiResponse<T>, EsiError> {
        self.request(path, Some(cache_key), access_token, rate_group)
            .await
    }

    /// Persists an ETag once the caller has safely stored the data it describes.
    pub async fn commit_etag(&self, commit: &EtagCommit) -> Result<(), EsiError> {
        sqlx::query(
            "INSERT INTO esi_etag_cache (cache_key, etag, expires_at, updated_at)
             VALUES ($1, $2, $3, NOW())
             ON CONFLICT (cache_key) DO UPDATE SET
                 etag = EXCLUDED.etag,
                 expires_at = EXCLUDED.expires_at,
                 updated_at = NOW()",
        )
        .bind(&commit.cache_key)
        .bind(&commit.etag)
        .bind(commit.expires_at)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// POST with a JSON body, for ESI's read-only POST routes (such as asset names). Never
    /// cached; shares the rate-limit and error-budget tracking with GETs.
    pub async fn post_json<B: Serialize + ?Sized, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
        access_token: Option<&str>,
    ) -> Result<T, EsiError> {
        self.limiter.wait_if_needed(None).await;
        let mut req = self
            .http
            .post(format!("{ESI_BASE_URL}{path}"))
            .header("X-Compatibility-Date", &self.compatibility_date)
            .json(body);
        if let Some(token) = access_token {
            req = req.bearer_auth(token);
        }
        let res = req.send().await?;
        let status = res.status();
        self.limiter
            .record_headers(status.as_u16(), res.headers())
            .await;
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(EsiError::TokenInvalid);
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(EsiError::ApiStatus(status.as_u16(), body));
        }
        Ok(res.json().await?)
    }

    /// `cache_key = None` sends an unconditional request (no `If-None-Match`).
    async fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        cache_key: Option<&str>,
        access_token: Option<&str>,
        rate_group: Option<&str>,
    ) -> Result<EsiResponse<T>, EsiError> {
        self.limiter.wait_if_needed(rate_group).await;

        let cached_etag: Option<String> = match cache_key {
            Some(key) => {
                sqlx::query_scalar("SELECT etag FROM esi_etag_cache WHERE cache_key = $1")
                    .bind(key)
                    .fetch_optional(&self.db)
                    .await?
            }
            None => None,
        };

        let url = format!("{ESI_BASE_URL}{path}");
        let mut req = self
            .http
            .get(&url)
            .header("X-Compatibility-Date", &self.compatibility_date);

        if let Some(token) = access_token {
            req = req.bearer_auth(token);
        }
        if let Some(etag) = cached_etag {
            req = req.header(header::IF_NONE_MATCH, etag);
        }

        let res = req.send().await?;
        let status = res.status();
        let headers = res.headers().clone();

        self.limiter.record_headers(status.as_u16(), &headers).await;

        if status == StatusCode::NOT_MODIFIED {
            return Ok(EsiResponse::NotModified);
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(EsiError::TokenInvalid);
        }
        if status.as_u16() == 520 {
            let body = res.text().await.unwrap_or_default();
            let wait = RateLimitTracker::parse_monolith_520_backoff(&body);
            tracing::warn!(secs = wait.as_secs(), path, "Monolith 520 backoff");
            // Pause every caller sharing this tracker, without holding up this one.
            self.limiter.pause_all(wait).await;
            return Err(EsiError::ApiStatus(520, body));
        }
        if !status.is_success() {
            let body = res.text().await.unwrap_or_default();
            return Err(EsiError::ApiStatus(status.as_u16(), body));
        }

        let expires_at = headers
            .get(header::EXPIRES)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| httpdate::parse_http_date(s).ok())
            .map(DateTime::<Utc>::from);

        let etag = match (
            cache_key,
            headers.get(header::ETAG).and_then(|v| v.to_str().ok()),
        ) {
            (Some(key), Some(tag)) => Some(EtagCommit {
                cache_key: key.to_string(),
                etag: tag.to_string(),
                expires_at: expires_at.unwrap_or_else(|| Utc::now() + chrono::Duration::minutes(5)),
            }),
            _ => None,
        };

        let total_pages = headers
            .get("x-pages")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(1);

        let data: T = res.json().await?;

        Ok(EsiResponse::Modified {
            data,
            etag,
            expires_at,
            total_pages,
        })
    }

    /// Fetches all pages of an X-Pages route as one consistent snapshot.
    ///
    /// - Only page 1 is conditional. If it returns 304, the whole collection is unchanged
    ///   (`Ok(None)`). Pages 2..N are always fetched in full, because a per-page 304 would
    ///   leave a hole in the result.
    /// - If page 1 expires within 10 seconds, waits for the rollover and restarts.
    /// - If any page's `Expires` differs from page 1's, the cache rolled over mid-fetch
    ///   (items may be shifted or duplicated), so it restarts.
    ///
    /// Nothing is written to `esi_etag_cache` here; commit `PagedResult::etag` after persisting.
    pub async fn get_all_x_pages<T: DeserializeOwned>(
        &self,
        base_path: &str,
        cache_prefix: &str,
        access_token: Option<&str>,
        rate_group: Option<&str>,
    ) -> Result<Option<PagedResult<T>>, EsiError> {
        let sep = if base_path.contains('?') { '&' } else { '?' };
        let page1_key = format!("{cache_prefix}:p1");

        'attempt: for attempt in 1..=MAX_XPAGES_ATTEMPTS {
            let page1_path = format!("{base_path}{sep}page=1");
            let (mut items, etag, page1_expires, total_pages) = match self
                .request::<Vec<T>>(&page1_path, Some(&page1_key), access_token, rate_group)
                .await?
            {
                EsiResponse::NotModified => return Ok(None),
                EsiResponse::Modified {
                    data,
                    etag,
                    expires_at,
                    total_pages,
                } => (data, etag, expires_at, total_pages),
            };

            if total_pages <= 1 {
                return Ok(Some(PagedResult { items, etag }));
            }

            if let Some(exp) = page1_expires {
                let remaining = (exp - Utc::now()).num_seconds();
                if (0..10).contains(&remaining) {
                    tracing::info!(
                        path = base_path,
                        attempt,
                        "Near X-Pages cache boundary; waiting for rollover"
                    );
                    tokio::time::sleep(Duration::from_secs(remaining as u64 + 1)).await;
                    continue 'attempt;
                }
            }

            for page in 2..=total_pages {
                let page_path = format!("{base_path}{sep}page={page}");
                match self
                    .request::<Vec<T>>(&page_path, None, access_token, rate_group)
                    .await?
                {
                    EsiResponse::Modified {
                        mut data,
                        expires_at,
                        ..
                    } => {
                        if page1_expires.is_some() && expires_at != page1_expires {
                            tracing::info!(
                                path = base_path,
                                page,
                                attempt,
                                "X-Pages cache rolled over mid-fetch; restarting"
                            );
                            continue 'attempt;
                        }
                        items.append(&mut data);
                    }
                    // Unconditional requests should never 304; treat it as a broken snapshot.
                    EsiResponse::NotModified => continue 'attempt,
                }
            }

            return Ok(Some(PagedResult { items, etag }));
        }

        Err(EsiError::PagesUnstable(base_path.to_string()))
    }
}
