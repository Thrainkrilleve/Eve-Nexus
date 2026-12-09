// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! ESI token refresh.
//!
//! [`access_token`] trades a character's stored refresh token for a short-lived access token,
//! stores CCP's (possibly rotated) refresh token re-encrypted with the active vault key, and
//! records what CCP said: a rejected refresh token marks the token `revoked`, a different
//! CharacterOwnerHash marks it `owner_changed`. Both are written to the audit log.
//!
//! Access tokens are cached in memory per character until shortly before their JWT `exp`, so
//! jobs that need ESI don't spend (and rotate) the refresh token on every call. A cache miss
//! takes the token row lock and looks again before refreshing, so concurrent callers for one
//! character refresh once (single flight). The cache is never written to disk.
//!
//! [`sweep`] refreshes once a day per usable token (bypassing the cache), so revoked tokens
//! show up on the Characters page instead of failing later when something needs them.

use crate::{AppState, sso, vault::esi_token_aad};
use std::{
    collections::HashMap,
    fmt,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

/// Check each usable token this often.
const REFRESH_AFTER_SECS: f64 = 24.0 * 3600.0;
/// Tokens refreshed per sweep (one CCP call each), to keep a sweep short.
const SWEEP_LIMIT: i64 = 100;

/// Cached access tokens are dropped this long before their `exp`, so a caller never gets one
/// that expires mid-request.
const EXPIRY_MARGIN: Duration = Duration::from_secs(60);

/// A fresh ESI access token (valid for about 20 minutes when issued).
#[derive(Clone)]
pub struct AccessToken {
    pub token: Zeroizing<String>,
}

/// In-process access-token cache, keyed by character ID.
#[derive(Default)]
pub struct TokenCache {
    entries: Mutex<HashMap<i64, (Zeroizing<String>, SystemTime)>>,
}

impl TokenCache {
    /// The cached token, if it is still good for at least [`EXPIRY_MARGIN`].
    fn get(&self, character_id: i64) -> Option<AccessToken> {
        self.get_at(character_id, SystemTime::now())
    }

    fn get_at(&self, character_id: i64, now: SystemTime) -> Option<AccessToken> {
        let mut entries = self.entries.lock().ok()?;
        match entries.get(&character_id) {
            Some((token, usable_until)) if now < *usable_until => Some(AccessToken {
                token: token.clone(),
            }),
            Some(_) => {
                entries.remove(&character_id);
                None
            }
            None => None,
        }
    }

    fn put(&self, character_id: i64, token: &Zeroizing<String>, exp_unix: i64) {
        let usable_until = UNIX_EPOCH + Duration::from_secs(exp_unix.max(0) as u64);
        let Some(usable_until) = usable_until.checked_sub(EXPIRY_MARGIN) else {
            return;
        };
        if let Ok(mut entries) = self.entries.lock() {
            // Drop expired entries now and then so departed characters don't linger.
            if entries.len() > 1024 {
                let now = SystemTime::now();
                entries.retain(|_, (_, until)| *until > now);
            }
            entries.insert(character_id, (token.clone(), usable_until));
        }
    }

    /// Forget a character's token (revoked, transferred, unlinked or consent withdrawn).
    pub fn forget(&self, character_id: i64) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&character_id);
        }
    }
}

#[derive(sqlx::FromRow)]
struct TokenRow {
    key_version: i16,
    encrypted_refresh_token: Vec<u8>,
    nonce: Vec<u8>,
    status: String,
    owner_hash: String,
}

#[derive(Debug, PartialEq)]
pub enum RefreshError {
    /// The character has no stored token.
    NoToken,
    /// CCP no longer accepts the refresh token (or it is already marked unusable). The pilot
    /// must sign in with the character again.
    Revoked(String),
    /// The character was transferred to another EVE account.
    OwnerChanged,
    /// Network trouble, CCP outage, or a configuration problem. Try again later.
    Transient(String),
}

impl fmt::Display for RefreshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoToken => write!(f, "no stored token"),
            Self::Revoked(why) => write!(f, "token revoked: {why}"),
            Self::OwnerChanged => write!(f, "character transferred to another EVE account"),
            Self::Transient(why) => write!(f, "{why}"),
        }
    }
}

/// How to treat a failed refresh, from CCP's HTTP status and JSON error body.
/// Only `invalid_grant` means the refresh token itself is dead. Anything else (e.g.
/// `invalid_client` after a secret change, or a 5xx) must not wipe out pilots' tokens.
fn classify_failure(status: u16, body: &str) -> RefreshError {
    let error = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_owned));
    match (status, error.as_deref()) {
        (400 | 401, Some("invalid_grant")) => RefreshError::Revoked(format!("CCP: {body}")),
        _ => RefreshError::Transient(format!("EVE SSO returned {status}: {body}")),
    }
}

type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

async fn mark_unusable(
    tx: &mut Tx<'_>,
    character_id: i64,
    status: &str,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE esi_tokens SET status = $2::token_status, last_error = $3, updated_at = NOW()
         WHERE character_id = $1",
    )
    .bind(character_id)
    .bind(status)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO audit_logs (action, target_type, target_id, metadata)
         VALUES ($1, 'character', $2, $3)",
    )
    .bind(format!("token.{status}"))
    .bind(character_id.to_string())
    .bind(serde_json::json!({ "reason": reason }))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// An access token for the character: from the cache while it is good, otherwise refreshed.
pub async fn access_token(
    state: &AppState,
    character_id: i64,
) -> Result<AccessToken, RefreshError> {
    if let Some(cached) = state.token_cache.get(character_id) {
        return Ok(cached);
    }
    refresh(state, character_id, true).await
}

/// Refreshes the character's token at CCP and returns the new access token.
///
/// The token row stays locked (`FOR UPDATE`) for the whole exchange, so two callers can't both
/// spend the same refresh token while CCP rotates it. With `use_cache`, the cache is checked
/// again once the lock is held: a caller that waited on the lock gets the token the first
/// caller just fetched instead of refreshing a second time.
async fn refresh(
    state: &AppState,
    character_id: i64,
    use_cache: bool,
) -> Result<AccessToken, RefreshError> {
    refresh_with_scopes(state, character_id, use_cache)
        .await
        .map(|(token, _)| token)
}

/// Refreshes the stored token at CCP now and returns the scopes its new access token carries:
/// what the stored grant really allows today. Used at sign-in to decide whether a wider stored
/// token is still worth keeping.
pub(crate) async fn refresh_live_scopes(
    state: &AppState,
    character_id: i64,
) -> Result<Vec<String>, RefreshError> {
    refresh_with_scopes(state, character_id, false)
        .await
        .map(|(_, scopes)| scopes)
}

async fn refresh_with_scopes(
    state: &AppState,
    character_id: i64,
    use_cache: bool,
) -> Result<(AccessToken, Vec<String>), RefreshError> {
    refresh_at_ccp(state, character_id, use_cache, None)
        .await
        .map(|(token, scopes, _)| (token, scopes))
}

/// An access token for an app's ESI loan (`docs/design/esi-token-loan.md`): refreshed at CCP
/// asking for only `scopes`, so the app can't use anything else. It never enters Sovrel's own
/// cache. Returns the token, the scopes CCP put in it, and its expiry (unix seconds).
pub(crate) async fn narrowed_access_token(
    state: &AppState,
    character_id: i64,
    scopes: &[String],
) -> Result<(AccessToken, Vec<String>, i64), RefreshError> {
    if scopes.is_empty() {
        return Err(RefreshError::NoToken);
    }
    refresh_at_ccp(state, character_id, false, Some(&scopes.join(" "))).await
}

async fn refresh_at_ccp(
    state: &AppState,
    character_id: i64,
    use_cache: bool,
    narrow: Option<&str>,
) -> Result<(AccessToken, Vec<String>, i64), RefreshError> {
    let db = |e: sqlx::Error| RefreshError::Transient(format!("database: {e}"));
    let mut tx = state.db.begin().await.map_err(db)?;

    let row: Option<TokenRow> = sqlx::query_as(
        "SELECT t.key_version, t.encrypted_refresh_token, t.nonce, t.status::text AS status, c.owner_hash
         FROM esi_tokens t JOIN characters c USING (character_id)
         WHERE t.character_id = $1
         FOR UPDATE OF t",
    )
    .bind(character_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    let Some(TokenRow {
        key_version,
        encrypted_refresh_token: ciphertext,
        nonce,
        status,
        owner_hash,
    }) = row
    else {
        state.token_cache.forget(character_id);
        return Err(RefreshError::NoToken);
    };
    match status.as_str() {
        "revoked" => {
            state.token_cache.forget(character_id);
            return Err(RefreshError::Revoked("already marked revoked".into()));
        }
        "owner_changed" => {
            state.token_cache.forget(character_id);
            return Err(RefreshError::OwnerChanged);
        }
        _ => {}
    }
    if use_cache && let Some(cached) = state.token_cache.get(character_id) {
        return Ok((cached, Vec::new(), 0));
    }
    // Whatever happens next, an older cached token is no longer the one to hand out. A
    // narrowed loan leaves Sovrel's own token alone.
    if narrow.is_none() {
        state.token_cache.forget(character_id);
    }

    let refresh_token = match state.vault.decrypt(
        key_version,
        &ciphertext,
        &nonce,
        &esi_token_aad(character_id),
    ) {
        Ok(t) => t,
        Err(e) => {
            // The vault key that sealed it is gone (or the row was tampered with): only a new
            // sign-in can produce a usable token.
            let reason = format!("Stored token can't be decrypted ({e}); sign in again");
            mark_unusable(&mut tx, character_id, "revoked", &reason)
                .await
                .map_err(db)?;
            tx.commit().await.map_err(db)?;
            return Err(RefreshError::Revoked(reason));
        }
    };

    let res = sso::token_refresh_request_scoped(
        &state.http,
        &state.config.eve_client_id,
        state.config.eve_client_secret.as_deref(),
        &refresh_token,
        narrow,
    )
    .send()
    .await
    .map_err(|e| RefreshError::Transient(format!("Could not reach EVE SSO: {e}")))?;

    if !res.status().is_success() {
        let failure =
            classify_failure(res.status().as_u16(), &res.text().await.unwrap_or_default());
        match &failure {
            RefreshError::Revoked(reason) => {
                mark_unusable(&mut tx, character_id, "revoked", reason)
                    .await
                    .map_err(db)?;
                tx.commit().await.map_err(db)?;
                return Err(failure);
            }
            RefreshError::Transient(reason) => {
                sqlx::query("UPDATE esi_tokens SET last_error = $2 WHERE character_id = $1")
                    .bind(character_id)
                    .bind(reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
            }
            _ => {}
        }
        tx.commit().await.map_err(db)?;
        return Err(failure);
    }

    let tokens: sso::EveTokenResponse = res
        .json()
        .await
        .map_err(|e| RefreshError::Transient(format!("Invalid token response: {e}")))?;
    let claims = sso::verify_eve_jwt(state, &tokens.access_token)
        .await
        .map_err(|(_, msg)| RefreshError::Transient(msg))?;
    if claims.character_id() != Some(character_id) {
        return Err(RefreshError::Transient(format!(
            "EVE SSO returned a token for {} instead of character {character_id}",
            claims.sub
        )));
    }
    if claims.owner != owner_hash {
        mark_unusable(
            &mut tx,
            character_id,
            "owner_changed",
            "CharacterOwnerHash changed: the character was transferred",
        )
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        return Err(RefreshError::OwnerChanged);
    }

    // A narrowed refresh keeps the stored token unless CCP rotated it: the old one is then
    // dead, so the new one must be kept even if it should turn out narrower.
    if narrow.is_some() && tokens.refresh_token.as_str() == refresh_token.as_str() {
        tx.commit().await.map_err(db)?;
        let scopes = claims.scp.map(sso::OneOrMany::into_vec).unwrap_or_default();
        let token = Zeroizing::new(tokens.access_token);
        return Ok((AccessToken { token }, scopes, claims.exp));
    }
    if narrow.is_some() {
        tracing::warn!(
            character_id,
            "EVE SSO rotated the refresh token on a narrowed refresh"
        );
    }
    // CCP may rotate the refresh token; always store the one it just returned. Re-sealing also
    // moves the token onto the active vault key.
    let sealed = state
        .vault
        .encrypt(&tokens.refresh_token, &esi_token_aad(character_id))
        .map_err(|e| RefreshError::Transient(e.to_string()))?;
    sqlx::query(
        "UPDATE esi_tokens
         SET key_version = $2, encrypted_refresh_token = $3, nonce = $4,
             last_refreshed_at = NOW(), last_error = NULL, updated_at = NOW()
         WHERE character_id = $1",
    )
    .bind(character_id)
    .bind(sealed.key_version)
    .bind(sealed.ciphertext)
    .bind(sealed.nonce)
    .execute(&mut *tx)
    .await
    .map_err(db)?;
    tx.commit().await.map_err(db)?;

    let scopes = claims.scp.map(sso::OneOrMany::into_vec).unwrap_or_default();
    let token = Zeroizing::new(tokens.access_token);
    if narrow.is_none() {
        state.token_cache.put(character_id, &token, claims.exp);
    }
    Ok((AccessToken { token }, scopes, claims.exp))
}

#[derive(Debug, Default)]
pub struct SweepReport {
    pub refreshed: usize,
    pub revoked: usize,
    pub owner_changed: usize,
    pub failed: usize,
}

/// Refreshes the usable tokens that haven't been refreshed for a day, oldest first.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let due: Vec<i64> = sqlx::query_scalar(
        "SELECT t.character_id FROM esi_tokens t
         WHERE t.status IN ('valid', 'missing_scopes')
           AND (t.last_refreshed_at IS NULL OR t.last_refreshed_at < NOW() - make_interval(secs => $1))
           AND NOT EXISTS (
               SELECT 1 FROM characters c JOIN accounts a ON a.id = c.account_id
               WHERE c.character_id = t.character_id AND a.blacklisted_at IS NOT NULL)
         ORDER BY t.last_refreshed_at ASC NULLS FIRST
         LIMIT $2",
    )
    .bind(REFRESH_AFTER_SECS)
    .bind(SWEEP_LIMIT)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    let mut report = SweepReport::default();
    for character_id in due {
        // Straight to CCP: the point is to find out whether the refresh token still works.
        match refresh(state, character_id, false).await {
            Ok(_) => report.refreshed += 1,
            Err(RefreshError::Revoked(why)) => {
                report.revoked += 1;
                tracing::info!(character_id, reason = %why, "ESI token revoked");
            }
            Err(RefreshError::OwnerChanged) => {
                report.owner_changed += 1;
                tracing::warn!(
                    character_id,
                    "Character transferred; token marked owner_changed"
                );
            }
            Err(RefreshError::NoToken) => {}
            Err(RefreshError::Transient(why)) => {
                report.failed += 1;
                tracing::warn!(character_id, error = %why, "Token refresh failed; will retry");
            }
        }
    }
    // Every token failing for a transient reason (CCP down, bad client secret) fails the job,
    // so it shows up in background_jobs.last_error.
    if report.failed > 0 && report.refreshed + report.revoked + report.owner_changed == 0 {
        return Err(format!("all {} token refreshes failed", report.failed));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_serves_until_the_margin_before_exp() {
        let cache = TokenCache::default();
        let exp = 2_000_000_000_i64;
        let at = |s: i64| UNIX_EPOCH + Duration::from_secs(s as u64);
        cache.put(7, &Zeroizing::new("tok".into()), exp);
        assert_eq!(
            cache.get_at(7, at(exp - 120)).unwrap().token.as_str(),
            "tok"
        );
        assert!(cache.get_at(7, at(exp - 30)).is_none(), "inside the margin");
        assert!(
            cache.get_at(7, at(exp - 120)).is_none(),
            "expired entries are removed"
        );
        assert!(cache.get_at(8, at(0)).is_none());
        cache.put(7, &Zeroizing::new("tok".into()), exp);
        cache.forget(7);
        assert!(cache.get_at(7, at(exp - 120)).is_none());
    }

    #[test]
    fn only_invalid_grant_revokes() {
        let revoked = classify_failure(
            400,
            r#"{"error":"invalid_grant","error_description":"Invalid refresh token."}"#,
        );
        assert!(matches!(revoked, RefreshError::Revoked(_)));

        for (status, body) in [
            (401, r#"{"error":"invalid_client"}"#),
            (400, r#"{"error":"invalid_request"}"#),
            (500, "upstream error"),
            (503, ""),
        ] {
            assert!(
                matches!(classify_failure(status, body), RefreshError::Transient(_)),
                "{status} {body}"
            );
        }
    }
}
