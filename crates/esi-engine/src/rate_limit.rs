// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use reqwest::header::HeaderMap;
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::RwLock;

#[derive(Debug, Clone)]
pub struct BucketState {
    pub remaining: u32,
    pub retry_after: Option<Instant>,
}

#[derive(Debug, Clone)]
pub struct ErrorLimitState {
    pub remaining: u32,
    pub reset_at: Instant,
}

#[derive(Clone)]
pub struct RateLimitTracker {
    buckets: Arc<RwLock<HashMap<String, BucketState>>>,
    error_limit: Arc<RwLock<ErrorLimitState>>,
}

impl Default for RateLimitTracker {
    fn default() -> Self {
        Self {
            buckets: Arc::new(RwLock::new(HashMap::new())),
            error_limit: Arc::new(RwLock::new(ErrorLimitState {
                remaining: 100,
                reset_at: Instant::now(),
            })),
        }
    }
}

/// Below this many errors left in the window, callers back off until the reset.
const ERROR_BUDGET_FLOOR: u32 = 10;
/// Pause before using a rate-limit bucket that reported no tokens left.
const EMPTY_BUCKET_PAUSE: Duration = Duration::from_secs(1);

impl RateLimitTracker {
    /// True while the global error budget is nearly spent (or ESI asked everyone to pause).
    /// Interactive callers use this to skip ESI instead of blocking a user request on
    /// [`Self::wait_if_needed`].
    pub async fn error_budget_low(&self) -> bool {
        self.error_budget_below(ERROR_BUDGET_FLOOR).await.is_some()
    }

    /// While no more than `floor` errors are left in the window, how long until it resets.
    /// Add-ons stop at a higher floor than Sovrel, so they can't spend the errors Sovrel
    /// needs.
    pub async fn error_budget_below(&self, floor: u32) -> Option<Duration> {
        let guard = self.error_limit.read().await;
        let now = Instant::now();
        (guard.remaining <= floor && guard.reset_at > now).then(|| guard.reset_at - now)
    }

    /// Stops all requests through this tracker for `dur` (e.g. a CCP monolith 520 backoff).
    pub async fn pause_all(&self, dur: Duration) {
        let until = Instant::now() + dur;
        let mut guard = self.error_limit.write().await;
        guard.remaining = 0;
        guard.reset_at = guard.reset_at.max(until);
    }

    /// Pauses if the global error budget is critically low or if the target bucket is cooling down.
    pub async fn wait_if_needed(&self, group: Option<&str>) {
        // 1. Protect the global 100-error/min limit (HTTP 420 kills ALL routes)
        let err_sleep = {
            let guard = self.error_limit.read().await;
            if guard.remaining <= ERROR_BUDGET_FLOOR && guard.reset_at > Instant::now() {
                Some(guard.reset_at - Instant::now())
            } else {
                None
            }
        };
        if let Some(dur) = err_sleep {
            tracing::warn!(
                secs = dur.as_secs(),
                "Global ESI error limit low; backing off"
            );
            tokio::time::sleep(dur).await;
        }

        // 2. Respect per-group floating-window Retry-After. A bucket that reported 0 tokens left
        //    without a Retry-After gets a short pause instead of a guaranteed 429.
        if let Some(group_name) = group {
            let bucket_sleep = {
                let guard = self.buckets.read().await;
                guard.get(group_name).and_then(|b| match b.retry_after {
                    Some(until) if until > Instant::now() => Some(until - Instant::now()),
                    None if b.remaining == 0 => Some(EMPTY_BUCKET_PAUSE),
                    _ => None,
                })
            };
            if let Some(dur) = bucket_sleep {
                tracing::warn!(
                    group = group_name,
                    secs = dur.as_secs(),
                    "ESI bucket throttled"
                );
                tokio::time::sleep(dur).await;
            }
        }
    }

    /// Updates internal trackers from every ESI response header set.
    pub async fn record_headers(&self, status: u16, headers: &HeaderMap) {
        // Floating-window bucket headers
        if let Some(group) = header_str(headers, "x-ratelimit-group") {
            let remaining = header_u32(headers, "x-ratelimit-remaining").unwrap_or(10);
            let retry_after = if status == 429 {
                let secs = header_u64(headers, "retry-after").unwrap_or(15);
                Some(Instant::now() + Duration::from_secs(secs))
            } else {
                None
            };

            let mut guard = self.buckets.write().await;
            guard.insert(
                group.to_string(),
                BucketState {
                    remaining,
                    retry_after,
                },
            );
        }

        self.record_error_limit(status, headers).await;
    }

    /// Updates the global error budget only. For responses to requests Sovrel didn't make
    /// itself (an add-on's `fetch`): their rate-limit buckets belong to another client, but
    /// the error budget is per IP, so it is shared.
    pub async fn record_error_limit(&self, status: u16, headers: &HeaderMap) {
        // Legacy global error limit headers (mutually exclusive with X-Ratelimit-*).
        // HTTP 420 means the budget is already exhausted: stop everything until the reset,
        // even if the response omitted the remain header.
        let err_remain = header_u32(headers, "x-esi-error-limit-remain");
        if err_remain.is_some() || status == 420 {
            let reset_secs = header_u64(headers, "x-esi-error-limit-reset").unwrap_or(60);
            let mut guard = self.error_limit.write().await;
            guard.remaining = if status == 420 {
                0
            } else {
                err_remain.unwrap_or(0)
            };
            guard.reset_at = Instant::now() + Duration::from_secs(reset_secs);
            if status == 420 {
                tracing::error!(
                    reset_secs,
                    "ESI error limit hit (HTTP 420); pausing all requests"
                );
            }
        }
    }

    /// Parses CCP monolith HTTP 520 JSON {"error": "...", "remainingTime": "50000000L"}
    /// where remainingTime is in 100-nanosecond ticks.
    pub fn parse_monolith_520_backoff(body: &str) -> Duration {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(body)
            && let Some(raw) = json.get("remainingTime").and_then(|v| v.as_str())
            && let Ok(ticks) = raw.trim_end_matches('L').parse::<u64>()
        {
            let secs = (ticks / 10_000_000).max(1);
            return Duration::from_secs(secs);
        }
        Duration::from_secs(10)
    }
}

fn header_str<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    headers.get(key).and_then(|v| v.to_str().ok())
}

fn header_u32(headers: &HeaderMap, key: &str) -> Option<u32> {
    header_str(headers, key)?.parse().ok()
}

fn header_u64(headers: &HeaderMap, key: &str) -> Option<u64> {
    header_str(headers, key)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(
                HeaderName::from_static(k),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        h
    }

    #[tokio::test]
    async fn error_budget_tracks_remaining_and_420() {
        let t = RateLimitTracker::default();
        assert!(!t.error_budget_low().await);

        t.record_headers(
            404,
            &headers(&[
                ("x-esi-error-limit-remain", "50"),
                ("x-esi-error-limit-reset", "30"),
            ]),
        )
        .await;
        assert!(!t.error_budget_low().await);

        t.record_headers(
            404,
            &headers(&[
                ("x-esi-error-limit-remain", "9"),
                ("x-esi-error-limit-reset", "30"),
            ]),
        )
        .await;
        assert!(t.error_budget_low().await);

        let t = RateLimitTracker::default();
        t.record_headers(420, &HeaderMap::new()).await;
        assert!(
            t.error_budget_low().await,
            "420 without headers still pauses"
        );
    }

    #[tokio::test]
    async fn add_on_answers_share_the_error_budget_but_not_the_buckets() {
        let t = RateLimitTracker::default();
        assert!(t.error_budget_below(50).await.is_none());
        t.record_error_limit(
            404,
            &headers(&[
                ("x-esi-error-limit-remain", "40"),
                ("x-esi-error-limit-reset", "30"),
                ("x-ratelimit-group", "char-location"),
                ("x-ratelimit-remaining", "0"),
            ]),
        )
        .await;
        // Add-ons stop at 50; Sovrel's own calls go on.
        let wait = t
            .error_budget_below(50)
            .await
            .expect("below the add-on floor");
        assert!(wait <= Duration::from_secs(30));
        assert!(!t.error_budget_low().await);
        assert!(
            t.buckets.read().await.is_empty(),
            "another client's bucket isn't ours"
        );
    }

    #[tokio::test]
    async fn pause_all_never_shortens_an_existing_pause() {
        let t = RateLimitTracker::default();
        t.pause_all(Duration::from_secs(60)).await;
        assert!(t.error_budget_low().await);
        t.pause_all(Duration::from_millis(1)).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(t.error_budget_low().await);
    }

    #[test]
    fn parses_520_backoff() {
        let d = RateLimitTracker::parse_monolith_520_backoff(
            r#"{"error":"x","remainingTime":"50000000L"}"#,
        );
        assert_eq!(d, Duration::from_secs(5));
        assert_eq!(
            RateLimitTracker::parse_monolith_520_backoff("garbage"),
            Duration::from_secs(10)
        );
    }
}
