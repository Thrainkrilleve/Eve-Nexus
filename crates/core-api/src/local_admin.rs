// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Admin MFA, part 2: the local install account (docs/design/admin-mfa.md), for when EVE
//! sign-in is down or no EVE superadmin can sign in.
//!
//! - It is an `accounts` row with `kind = 'local'` (migration 0033), always a superadmin, so
//!   every admin page, step-up and the audit log work as for an EVE superadmin. The database
//!   refuses characters, tokens, Discord, States and groups on it.
//! - Created on the server with `core-api admin init`: a username, a password of at least 15
//!   characters (Argon2id), an authenticator app that must answer once, and ten recovery codes.
//!   Passkeys are added later in the browser, under Security.
//! - Sign-in is username, password and an authenticator code or a recovery code, on its own
//!   page and its own cookie (`__Host-sovrel_admin`, `SameSite=Strict`): at most 8 hours, and
//!   15 minutes idle. A password alone never opens a session.
//! - Five failures for one username, or twenty from one address, in 15 minutes lock sign-in
//!   for that username or address. The answer is always the same "sign-in failed".
//! - It has no grace period for step-up. A recovery-code session can add a factor but not step
//!   up until it has.
//! - `enabled = false` (`core-api admin disable`) turns it off: no sign-in, no sessions.

use crate::{
    AppState,
    admin::{AdminError, bad, db_error},
    client_ip::ClientIp,
    mfa,
    session::{self, CurrentAccount},
};
use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{net::IpAddr, sync::OnceLock};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Cookie on https installs. `__Host-` makes the browser refuse it unless it is Secure, for
/// path `/` and without a domain.
const COOKIE_SECURE: &str = "__Host-sovrel_admin";
/// Cookie on a plain-http development install (`__Host-` needs https).
const COOKIE_PLAIN: &str = "sovrel_admin";
const SESSION_HOURS: i64 = 8;
const IDLE_MINUTES: i64 = 15;
pub const MIN_PASSWORD: usize = 15;
const USER_FAILURES: i64 = 5;
const IP_FAILURES: i64 = 20;
const FAILURE_WINDOW_MINUTES: i32 = 15;
const RECOVERY_CODES: usize = 10;
const FAILED: &str = "Sign-in failed. Check the username, password and code.";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/local-admin/login", post(login))
        .route("/local-admin/logout", post(logout))
        .route("/local-admin/recovery-codes", post(new_recovery_codes))
}

pub fn cookie_name(is_https: bool) -> &'static str {
    if is_https {
        COOKIE_SECURE
    } else {
        COOKIE_PLAIN
    }
}

// ---------------------------------------------------------------------------
// Password and codes
// ---------------------------------------------------------------------------

/// Argon2id with the OWASP parameters named here, so a crate default can't weaken them.
fn argon2() -> Argon2<'static> {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(19 * 1024, 2, 1, None).expect("argon2 parameters"),
    )
}

pub fn hash_password(password: &str) -> Result<String, String> {
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    argon2()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| format!("password not hashed: {e}"))
}

fn verify_password(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc)
        .map(|h| argon2().verify_password(password.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

/// Checked against an unknown username, so the time taken doesn't say whether it exists. The
/// password is random per process: nothing can ever match it.
fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        let mut bytes = [0u8; 32];
        rand::rng().fill_bytes(&mut bytes);
        hash_password(&hex::encode(bytes)).expect("dummy hash")
    })
}

pub fn valid_username(name: &str) -> bool {
    let b = name.as_bytes();
    (3..=32).contains(&b.len())
        && name != "admin"
        && b[0].is_ascii_lowercase() | b[0].is_ascii_digit()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(c))
}

pub fn password_problem(username: &str, password: &str) -> Option<String> {
    if password.chars().count() < MIN_PASSWORD {
        return Some(format!(
            "The password needs at least {MIN_PASSWORD} characters."
        ));
    }
    if password.eq_ignore_ascii_case(username) {
        return Some("The password can't be the username.".into());
    }
    None
}

/// A recovery code: 128 random bits, shown as five groups of base32.
fn new_recovery_code() -> String {
    let mut raw = [0u8; 16];
    rand::rng().fill_bytes(&mut raw);
    let b = mfa::base32(&raw);
    format!(
        "{}-{}-{}-{}-{}",
        &b[0..5],
        &b[5..10],
        &b[10..15],
        &b[15..20],
        &b[20..]
    )
}

fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn recovery_hash(code: &str) -> Vec<u8> {
    Sha256::digest(normalize_code(code).as_bytes()).to_vec()
}

fn is_totp_code(code: &str) -> bool {
    let c = code.trim();
    c.len() == 6 && c.bytes().all(|b| b.is_ascii_digit())
}

/// Replaces every recovery code of the account; returns the new ones (shown once).
pub async fn replace_recovery_codes(
    conn: &mut sqlx::PgConnection,
    account: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query("DELETE FROM local_admin_recovery_codes WHERE account_id = $1")
        .bind(account)
        .execute(&mut *conn)
        .await?;
    let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| new_recovery_code()).collect();
    for code in &codes {
        sqlx::query(
            "INSERT INTO local_admin_recovery_codes (account_id, code_hash) VALUES ($1, $2)",
        )
        .bind(account)
        .bind(recovery_hash(code))
        .execute(&mut *conn)
        .await?;
    }
    Ok(codes)
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// The local session behind a cookie value, if it is live and the account is enabled.
pub async fn resolve(db: &PgPool, raw: &str) -> Result<Option<CurrentAccount>, StatusCode> {
    let token_hash = session::hash_token(raw);
    #[derive(sqlx::FromRow)]
    struct Row {
        account_id: Uuid,
        authenticated_at: chrono::DateTime<Utc>,
        id: Uuid,
        mfa_at: Option<chrono::DateTime<Utc>>,
        mfa_method: Option<String>,
        recovery: bool,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT s.account_id, s.authenticated_at, s.id, s.mfa_at, s.mfa_method, s.recovery
         FROM sessions s
         JOIN local_admins l ON l.account_id = s.account_id
         WHERE s.token_hash = $1 AND s.kind = 'local' AND l.enabled
           AND s.expires_at > NOW()
           AND s.last_seen_at > NOW() - make_interval(mins => $2)",
    )
    .bind(&token_hash)
    .bind(IDLE_MINUTES as i32)
    .fetch_optional(db)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let Some(row) = row else {
        return Ok(None);
    };
    // The idle limit is short, so touch on every request after the first ten seconds.
    let _ = sqlx::query(
        "UPDATE sessions SET last_seen_at = NOW()
         WHERE id = $1 AND last_seen_at < NOW() - INTERVAL '10 seconds'",
    )
    .bind(row.id)
    .execute(db)
    .await;
    Ok(Some(CurrentAccount {
        account_id: row.account_id,
        state_id: None,
        is_superadmin: true,
        permissions: Default::default(),
        authenticated_at: row.authenticated_at,
        session_id: row.id,
        mfa_at: row.mfa_at,
        mfa_method: row.mfa_method,
        local: true,
        recovery: row.recovery,
        guest: false,
    }))
}

async fn create_session(
    conn: &mut sqlx::PgConnection,
    account: Uuid,
    recovery: bool,
) -> Result<String, sqlx::Error> {
    let mut raw = [0u8; 32];
    rand::rng().fill_bytes(&mut raw);
    let token = URL_SAFE_NO_PAD.encode(raw);
    // Signing in with the authenticator app proves it, like a step-up; a recovery code
    // proves nothing.
    sqlx::query(
        "INSERT INTO sessions (account_id, kind, token_hash, expires_at, authenticated_at,
                               mfa_at, mfa_method, recovery)
         VALUES ($1, 'local', $2, NOW() + make_interval(hours => $3), NOW(),
                 CASE WHEN $4 THEN NULL ELSE NOW() END,
                 CASE WHEN $4 THEN NULL ELSE 'totp' END, $4)",
    )
    .bind(account)
    .bind(session::hash_token(&token))
    .bind(SESSION_HOURS as i32)
    .bind(recovery)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE accounts SET last_login_at = NOW() WHERE id = $1")
        .bind(account)
        .execute(&mut *conn)
        .await?;
    Ok(token)
}

fn session_cookie(token: String, is_https: bool) -> Cookie<'static> {
    Cookie::build((cookie_name(is_https), token))
        .path("/")
        .http_only(true)
        .secure(is_https)
        .same_site(SameSite::Strict)
        .max_age(time::Duration::hours(SESSION_HOURS))
        .build()
}

// ---------------------------------------------------------------------------
// POST /api/v1/local-admin/login
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct LoginInput {
    username: String,
    password: Zeroizing<String>,
    /// An authenticator code, or a recovery code.
    code: Zeroizing<String>,
}

#[derive(Serialize)]
struct LoginView {
    /// Signed in with a recovery code: add a new factor before anything that needs step-up.
    recovery: bool,
    recovery_codes_left: i64,
}

async fn locked(db: &PgPool, username: &str, ip: Option<IpAddr>) -> Result<bool, AdminError> {
    let (by_user, by_ip): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*) FILTER (WHERE username = $1),
                COUNT(*) FILTER (WHERE $2::inet IS NOT NULL AND client_ip = $2::inet)
         FROM local_admin_failures
         WHERE failed_at > NOW() - make_interval(mins => $3)",
    )
    .bind(username)
    .bind(ip.map(|i| i.to_string()))
    .bind(FAILURE_WINDOW_MINUTES)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    Ok(by_user >= USER_FAILURES || by_ip >= IP_FAILURES)
}

/// Counts a failure; writes `local_admin.locked` when this one locks the username.
async fn record_failure(
    db: &PgPool,
    username: &str,
    account: Option<Uuid>,
    ip: Option<IpAddr>,
) -> Result<(), AdminError> {
    let mut tx = db.begin().await.map_err(db_error)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("local_admin:{username}"))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("DELETE FROM local_admin_failures WHERE failed_at < NOW() - INTERVAL '1 day'")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO local_admin_failures (username, client_ip) VALUES ($1, $2::inet)")
        .bind(username)
        .bind(ip.map(|i| i.to_string()))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM local_admin_failures
         WHERE username = $1 AND failed_at > NOW() - make_interval(mins => $2)",
    )
    .bind(username)
    .bind(FAILURE_WINDOW_MINUTES)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if count == USER_FAILURES
        && let Some(account) = account
    {
        crate::admin::audit(
            &mut tx,
            account,
            ip,
            "local_admin.locked",
            "account",
            account,
            json!({ "minutes": FAILURE_WINDOW_MINUTES }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_error)
}

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(input): Json<LoginInput>,
) -> Result<(CookieJar, Json<LoginView>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let failed = || (StatusCode::UNAUTHORIZED, FAILED.to_string());
    let username = input.username.trim().to_ascii_lowercase();
    if username.is_empty() || username.len() > 64 {
        return Err(failed());
    }
    if locked(&state.db, &username, ip).await? {
        return Err(failed());
    }
    let row: Option<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT account_id, password_hash, enabled FROM local_admins WHERE username = $1",
    )
    .bind(&username)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let stored = row.as_ref().map(|(_, h, _)| h.clone());
    let password = input.password.clone();
    let password_ok = tokio::task::spawn_blocking(move || {
        verify_password(&password, stored.as_deref().unwrap_or_else(|| dummy_hash()))
    })
    .await
    .unwrap_or(false);
    let account = row.as_ref().map(|(id, _, _)| *id);
    let Some((account, _, true)) = row.filter(|_| password_ok) else {
        record_failure(&state.db, &username, account, ip).await?;
        return Err(failed());
    };

    // The second factor, in the same transaction as the session.
    let mut tx = mfa::begin_attempt(&state, account).await?;
    let recovery = if is_totp_code(&input.code) {
        if !mfa::use_code(&mut tx, &state, account, input.code.trim(), true).await? {
            drop(tx);
            record_failure(&state.db, &username, Some(account), ip).await?;
            return Err(failed());
        }
        false
    } else {
        let used = sqlx::query(
            "UPDATE local_admin_recovery_codes SET used_at = NOW()
             WHERE account_id = $1 AND code_hash = $2 AND used_at IS NULL",
        )
        .bind(account)
        .bind(recovery_hash(&input.code))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
        if used != 1 {
            drop(tx);
            record_failure(&state.db, &username, Some(account), ip).await?;
            return Err(failed());
        }
        true
    };
    let token = create_session(&mut tx, account, recovery)
        .await
        .map_err(db_error)?;
    let left: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM local_admin_recovery_codes WHERE account_id = $1 AND used_at IS NULL",
    )
    .bind(account)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    crate::admin::audit(
        &mut tx,
        account,
        ip,
        if recovery {
            "local_admin.recovery_used"
        } else {
            "local_admin.login"
        },
        "account",
        account,
        json!({ "method": if recovery { "recovery_code" } else { "totp" }, "recovery_codes_left": left }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((
        jar.add(session_cookie(token, state.config.is_https())),
        Json(LoginView {
            recovery,
            recovery_codes_left: left,
        }),
    ))
}

// ---------------------------------------------------------------------------
// POST /api/v1/local-admin/logout
// ---------------------------------------------------------------------------

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let name = cookie_name(state.config.is_https());
    if let Some(c) = jar.get(name) {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1 AND kind = 'local'")
            .bind(session::hash_token(c.value()))
            .execute(&state.db)
            .await
            .map_err(db_error)?;
    }
    Ok((
        jar.remove(
            Cookie::build(name)
                .path("/")
                .secure(state.config.is_https())
                .build(),
        ),
        StatusCode::NO_CONTENT,
    ))
}

// ---------------------------------------------------------------------------
// POST /api/v1/local-admin/recovery-codes
// ---------------------------------------------------------------------------

async fn new_recovery_codes(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<Vec<String>>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if !account.local {
        return Err(bad("Only the local admin account has recovery codes"));
    }
    mfa::require_step_up(
        &state,
        &account,
        mfa::Level::Any,
        "local_admin.recovery_codes",
    )
    .await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let codes = replace_recovery_codes(&mut tx, account.account_id)
        .await
        .map_err(db_error)?;
    crate::admin::audit(
        &mut tx,
        account.account_id,
        ip,
        "local_admin.recovery_codes",
        "account",
        account.account_id,
        json!({ "count": codes.len() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(codes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert!(valid_username("ops"));
        assert!(valid_username("break.glass-1"));
        assert!(!valid_username("admin"));
        assert!(!valid_username("ab"));
        assert!(!valid_username("Ops"));
        assert!(!valid_username("-ops"));
        assert!(!valid_username("ops admin"));
        assert!(!valid_username(&"a".repeat(33)));
    }

    #[test]
    fn passwords() {
        assert!(password_problem("ops", "short").is_some());
        assert!(password_problem("averylongusername", "AVERYLONGUSERNAME").is_some());
        assert!(password_problem("ops", "correct horse battery").is_none());
    }

    #[test]
    fn password_hash_round_trip_uses_argon2id() {
        let h = hash_password("correct horse battery").unwrap();
        assert!(h.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(verify_password("correct horse battery", &h));
        assert!(!verify_password("correct horse batterz", &h));
        assert!(!verify_password("x", "not a phc string"));
    }

    #[test]
    fn recovery_codes_are_128_bit_and_forgiving_to_type() {
        let c = new_recovery_code();
        assert_eq!(c.len(), 26 + 4);
        assert_eq!(c.matches('-').count(), 4);
        let typed = c.to_ascii_lowercase().replace('-', " ");
        assert_eq!(recovery_hash(&typed), recovery_hash(&c));
        assert_ne!(new_recovery_code(), c);
    }

    #[test]
    fn totp_or_recovery() {
        assert!(is_totp_code("123456"));
        assert!(is_totp_code(" 123456 "));
        assert!(!is_totp_code("12345"));
        assert!(!is_totp_code("ABCDE-FGHIJ-KLMNO-PQRST-UVWXYZ"));
    }
}
