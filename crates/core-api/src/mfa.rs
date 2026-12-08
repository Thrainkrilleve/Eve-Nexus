// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Admin MFA, part 1 (docs/design/admin-mfa.md): passkeys and security keys (WebAuthn) and an
//! authenticator app (TOTP) on EVE accounts, and step-up for dangerous actions.
//!
//! A session proves a factor (`sessions.mfa_at`, `mfa_method`). [`require_step_up`] lets a
//! dangerous action through only when that happened in the last five minutes, and answers
//! `401 step_up_required:<level>:<action>` otherwise, which the web app turns into a prompt.
//! An account with no factor passes (the UI nags) until `admin_mfa_required` is on; from then
//! on anyone without one is refused. All checks are here, on the server.
//!
//! - A proof covers the whole session for five minutes, not one action. The action name a
//!   client sends with a proof is only written to the audit log.
//! - Adding or removing a factor is itself a step-up action, at passkey level once the account
//!   has a passkey, so an authenticator code can never mint or delete a passkey. Enrolling the
//!   first factor needs an EVE sign-in from the last ten minutes instead, so a copied session
//!   can't enroll the thief's factor and lock the owner out. Enrolling proves nothing by itself.
//! - Lockout, the last-factor rule and the key limit run under a per-account lock in one
//!   transaction with their audit rows, so parallel requests can't slip past them.
//! - Lockout counts per account only (five misses in fifteen minutes). Anyone holding the
//!   session can trigger it, which locks the owner out of step-up for that long. The per-IP
//!   count in the design is not built yet.
//! - A lost factor is reset from the server: `core-api mfa-reset <main character name>`.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sha1::Sha1;
use sqlx::{PgConnection, PgPool};
use std::net::IpAddr;
use uuid::Uuid;
use webauthn_rs::prelude::{
    CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential, RequestChallengeResponse, Url, Webauthn,
    WebauthnBuilder, WebauthnError,
};

/// How long a proven factor lets dangerous actions through.
pub const STEP_UP_SECS: i64 = 300;
const CHALLENGE_SECS: i64 = 300;
const LOCKOUT_FAILURES: i64 = 5;
const LOCKOUT_MINUTES: i64 = 15;
const MAX_CREDENTIALS: i64 = 10;
/// The first factor needs an EVE sign-in at most this old.
const FIRST_FACTOR_SIGN_IN_SECS: i64 = 600;
/// Clock difference allowed between the database (which stamps proofs) and this process.
const CLOCK_SKEW_SECS: i64 = 5;
/// `system_config` key: when true, accounts without a factor are refused step-up actions.
pub const REQUIRED_KEY: &str = "admin_mfa_required";
pub(crate) const TOTP_STEP: i64 = 30;
pub(crate) const ISSUER: &str = "Sovrel";

/// What a dangerous action accepts as proof.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    /// Actions that move secrets or grant power: a passkey or security key only.
    WebAuthn,
    /// Lower actions: a passkey, security key or authenticator code.
    Any,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::WebAuthn => "webauthn",
            Level::Any => "any",
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me/mfa", get(status))
        .route("/me/mfa/webauthn/register/start", post(register_start))
        .route("/me/mfa/webauthn/register/finish", post(register_finish))
        .route("/me/mfa/webauthn/{id}", delete(remove_webauthn))
        .route("/me/mfa/totp/start", post(totp_start))
        .route("/me/mfa/totp/confirm", post(totp_confirm))
        .route("/me/mfa/totp", delete(remove_totp))
        .route("/me/mfa/verify/webauthn/start", post(verify_start))
        .route("/me/mfa/verify/webauthn/finish", post(verify_finish))
        .route("/me/mfa/verify/totp", post(verify_totp))
        .route("/admin/mfa/required", put(set_required))
}

// ---------------------------------------------------------------------------
// Step-up
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Factors {
    pub webauthn: i64,
    pub totp: bool,
}

impl Factors {
    fn any(self) -> bool {
        self.webauthn > 0 || self.totp
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Allow,
    StepUp,
    Refuse,
}

/// The step-up rule, without the database.
fn decide(
    level: Level,
    mfa_at: Option<DateTime<Utc>>,
    mfa_method: Option<&str>,
    now: DateTime<Utc>,
    factors: Factors,
    required: bool,
) -> Decision {
    let recent = mfa_at.is_some_and(|t| {
        t <= now + Duration::seconds(CLOCK_SKEW_SECS) && now - t <= Duration::seconds(STEP_UP_SECS)
    });
    let right_kind = level == Level::Any || mfa_method == Some("webauthn");
    if recent && right_kind {
        return Decision::Allow;
    }
    let can_prove = match level {
        Level::WebAuthn => factors.webauthn > 0,
        Level::Any => factors.any(),
    };
    if can_prove {
        Decision::StepUp
    } else if required {
        // Anyone reaching a step-up action holds a dangerous permission, superadmin or not.
        Decision::Refuse
    } else {
        // Grace: nothing enrolled that could answer, and MFA isn't required yet.
        Decision::Allow
    }
}

/// Call first in a dangerous action. `action` names it in the prompt and the audit log
/// (a constant, lowercase with dots).
pub async fn require_step_up(
    state: &AppState,
    account: &CurrentAccount,
    level: Level,
    action: &str,
) -> Result<(), AdminError> {
    if account.recovery {
        return Err((
            StatusCode::FORBIDDEN,
            "You signed in with a recovery code. Add a new passkey or authenticator app under              Security, then confirm with it."
                .into(),
        ));
    }
    let f = factors(&state.db, account.account_id)
        .await
        .map_err(db_error)?;
    // The local account gets no grace period: it always needs its factor.
    let required = account.local || required(&state.db).await.map_err(db_error)?;
    match decide(
        level,
        account.mfa_at,
        account.mfa_method.as_deref(),
        Utc::now(),
        f,
        required,
    ) {
        Decision::Allow => Ok(()),
        Decision::StepUp => Err((
            StatusCode::UNAUTHORIZED,
            format!("step_up_required:{}:{action}", level.as_str()),
        )),
        Decision::Refuse => Err((
            StatusCode::FORBIDDEN,
            match level {
                Level::WebAuthn => {
                    "This needs a passkey or security key. Add one under Security first."
                }
                Level::Any => "This needs a second factor. Add one under Security first.",
            }
            .into(),
        )),
    }
}

/// The proof that adding or removing a factor needs once the account has one: a passkey as
/// soon as there is a passkey, so a phished code can't add or remove one.
fn change_level(f: Factors) -> Level {
    if f.webauthn > 0 {
        Level::WebAuthn
    } else {
        Level::Any
    }
}

/// Gate for adding a factor: step-up when the account has one, otherwise a recent EVE sign-in.
async fn may_add_factor(
    state: &AppState,
    account: &CurrentAccount,
    f: Factors,
) -> Result<(), AdminError> {
    // A recovery-code sign-in exists to add a new factor.
    if account.recovery {
        return Ok(());
    }
    if f.any() {
        return require_step_up(state, account, change_level(f), "mfa.add").await;
    }
    if Utc::now() - account.authenticated_at > Duration::seconds(FIRST_FACTOR_SIGN_IN_SECS) {
        return Err((
            StatusCode::FORBIDDEN,
            "To add your first factor, sign out, sign in with EVE again, \
             and add it within 10 minutes."
                .into(),
        ));
    }
    Ok(())
}

/// Serialises one account's MFA checks and writes until the transaction ends.
async fn lock_account(conn: &mut PgConnection, account: Uuid) -> Result<(), AdminError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("mfa:{account}"))
        .execute(conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

pub async fn factors<'e>(
    db: impl sqlx::PgExecutor<'e>,
    account: Uuid,
) -> Result<Factors, sqlx::Error> {
    let (webauthn, totp): (i64, bool) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM mfa_webauthn_credentials WHERE account_id = $1),
                EXISTS (SELECT 1 FROM mfa_totp WHERE account_id = $1 AND confirmed_at IS NOT NULL)",
    )
    .bind(account)
    .fetch_one(db)
    .await?;
    Ok(Factors { webauthn, totp })
}

pub async fn required(db: &PgPool) -> Result<bool, sqlx::Error> {
    let v: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(REQUIRED_KEY)
            .fetch_optional(db)
            .await?;
    Ok(v.and_then(|v| v.as_bool()).unwrap_or(false))
}

/// Records a proof on the session. A code doesn't replace a passkey proof that is still fresh,
/// and doesn't extend it either. The `COALESCE` matters: on a session that never proved a
/// factor both columns are NULL, the guard would be NULL, and the proof would silently not stick.
async fn mark_session(
    conn: &mut PgConnection,
    session: Uuid,
    method: &str,
) -> Result<(), AdminError> {
    sqlx::query(
        "UPDATE sessions SET mfa_at = NOW(), mfa_method = $2
         WHERE id = $1
           AND NOT COALESCE($2 = 'totp' AND mfa_method = 'webauthn'
                             AND mfa_at > NOW() - make_interval(secs => $3), FALSE)",
    )
    .bind(session)
    .bind(method)
    .bind(STEP_UP_SECS as f64)
    .execute(conn)
    .await
    .map_err(db_error)?;
    Ok(())
}

/// A recovery-code session can add a factor but not prove one it had.
fn refuse_recovery(account: &CurrentAccount) -> Result<(), AdminError> {
    if account.recovery {
        return Err((
            StatusCode::FORBIDDEN,
            "You signed in with a recovery code. Add a new passkey or authenticator app first."
                .into(),
        ));
    }
    Ok(())
}

/// Once a recovery-code session has added a new factor, it may prove factors again (still
/// one at a time: adding proves nothing).
async fn end_recovery(conn: &mut PgConnection, session: Uuid) -> Result<(), AdminError> {
    sqlx::query("UPDATE sessions SET recovery = FALSE WHERE id = $1 AND recovery")
        .bind(session)
        .execute(conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// After a factor is removed, no session of the account keeps a proof made with it.
async fn forget_proofs(conn: &mut PgConnection, account: Uuid) -> Result<(), AdminError> {
    sqlx::query("UPDATE sessions SET mfa_at = NULL, mfa_method = NULL WHERE account_id = $1")
        .bind(account)
        .execute(conn)
        .await
        .map_err(db_error)?;
    Ok(())
}

async fn log(
    tx: &mut crate::admin::Tx<'_>,
    actor: Uuid,
    ip: Option<IpAddr>,
    action: &str,
    metadata: serde_json::Value,
) -> Result<(), AdminError> {
    audit(tx, actor, ip, action, "account", actor, metadata).await
}

/// Only names from code reach the log; anything else is dropped.
fn action_name(raw: Option<&str>) -> Option<String> {
    raw.filter(|a| {
        (1..=64).contains(&a.len())
            && a.bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'.' || b == b'_')
    })
    .map(str::to_string)
}

// ---------------------------------------------------------------------------
// Lockout
// ---------------------------------------------------------------------------

fn locked_error() -> AdminError {
    (
        StatusCode::TOO_MANY_REQUESTS,
        format!("Too many wrong tries. Wait {LOCKOUT_MINUTES} minutes and try again."),
    )
}

async fn failures<'e>(db: impl sqlx::PgExecutor<'e>, account: Uuid) -> Result<i64, AdminError> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM mfa_failures
         WHERE account_id = $1 AND failed_at > NOW() - make_interval(mins => $2)",
    )
    .bind(account)
    .bind(LOCKOUT_MINUTES as i32)
    .fetch_one(db)
    .await
    .map_err(db_error)
}

/// Starts a verification: takes the account lock, then refuses if it is locked out. Every
/// check and write of the attempt happens in the returned transaction, so parallel guesses
/// queue behind each other and see each other's failures. A success does not clear earlier
/// failures; they age out.
pub(crate) async fn begin_attempt(
    state: &AppState,
    account: Uuid,
) -> Result<crate::admin::Tx<'static>, AdminError> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    lock_account(&mut tx, account).await?;
    if failures(&mut *tx, account).await? >= LOCKOUT_FAILURES {
        return Err(locked_error());
    }
    Ok(tx)
}

/// Records a failed attempt and commits it, then gives back `err` for the caller to return.
pub(crate) async fn fail_attempt(
    mut tx: crate::admin::Tx<'_>,
    account: Uuid,
    ip: Option<IpAddr>,
    err: AdminError,
) -> AdminError {
    let result: Result<(), AdminError> = async {
        sqlx::query(
            "DELETE FROM mfa_failures WHERE account_id = $1 AND failed_at < NOW() - INTERVAL '1 day'",
        )
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query("INSERT INTO mfa_failures (account_id) VALUES ($1)")
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        // Under the account lock the count is exact: this row is written once, on the way in.
        if failures(&mut *tx, account).await? == LOCKOUT_FAILURES {
            log(&mut tx, account, ip, "mfa.locked", json!({ "minutes": LOCKOUT_MINUTES })).await?;
        }
        tx.commit().await.map_err(db_error)
    }
    .await;
    match result {
        Ok(()) => err,
        Err(e) => e,
    }
}

// ---------------------------------------------------------------------------
// GET /me/mfa
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct CredentialView {
    id: Uuid,
    name: String,
    created_at: DateTime<Utc>,
    last_used_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct StatusView {
    credentials: Vec<CredentialView>,
    totp: bool,
    required: bool,
    is_superadmin: bool,
    /// Until when this session may do step-up actions, and with which kind of proof.
    fresh_until: Option<DateTime<Utc>>,
    fresh_method: Option<String>,
    /// Passkeys need Sovrel on https (or `localhost` during development).
    passkeys_available: bool,
    locked: bool,
}

async fn status(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<StatusView>, AdminError> {
    let credentials: Vec<CredentialView> = sqlx::query_as(
        "SELECT id, name, created_at, last_used_at FROM mfa_webauthn_credentials
         WHERE account_id = $1 ORDER BY created_at",
    )
    .bind(account.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let f = factors(&state.db, account.account_id)
        .await
        .map_err(db_error)?;
    let fresh_until = account
        .mfa_at
        .map(|t| t + Duration::seconds(STEP_UP_SECS))
        .filter(|t| *t > Utc::now());
    Ok(Json(StatusView {
        credentials,
        totp: f.totp,
        required: required(&state.db).await.map_err(db_error)?,
        is_superadmin: account.is_superadmin,
        fresh_method: fresh_until.and(account.mfa_method.clone()),
        fresh_until,
        passkeys_available: webauthn(&state).is_ok(),
        locked: failures(&state.db, account.account_id).await? >= LOCKOUT_FAILURES,
    }))
}

// ---------------------------------------------------------------------------
// WebAuthn
// ---------------------------------------------------------------------------

fn config_error() -> AdminError {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "PUBLIC_URL isn't a valid address".to_string(),
    )
}

/// Relying party: the host of PUBLIC_URL, on its origin. Plain http only for `localhost`:
/// WebAuthn needs a domain name, so 127.0.0.1 and ::1 can't be used at all.
fn webauthn(state: &AppState) -> Result<Webauthn, AdminError> {
    let url = Url::parse(&state.config.public_url).map_err(|_| config_error())?;
    let host = url.host_str().unwrap_or_default().to_string();
    if url.scheme() != "https" && host != "localhost" {
        return Err((
            StatusCode::CONFLICT,
            "Passkeys need Sovrel on https (PUBLIC_URL).".into(),
        ));
    }
    let origin = Url::parse(&state.config.public_origin()).map_err(|_| config_error())?;
    WebauthnBuilder::new(&host, &origin)
        .and_then(|b| b.rp_name(ISSUER).build())
        .map_err(|e| {
            tracing::error!(error = %e, "WebAuthn relying party not usable");
            (
                StatusCode::CONFLICT,
                "Passkeys can't be used with this PUBLIC_URL.".to_string(),
            )
        })
}

async fn save_challenge(
    db: &PgPool,
    account: &CurrentAccount,
    kind: &str,
    state: &impl Serialize,
) -> Result<Uuid, AdminError> {
    // Expired ones, and this session's earlier one of the same kind: one open at a time.
    sqlx::query(
        "DELETE FROM mfa_challenges
         WHERE expires_at < NOW() OR (session_id = $1 AND kind = $2)",
    )
    .bind(account.session_id)
    .bind(kind)
    .execute(db)
    .await
    .map_err(db_error)?;
    let value = serde_json::to_value(state).map_err(|e| {
        tracing::error!(error = %e, "WebAuthn state not serialisable");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal error".to_string(),
        )
    })?;
    sqlx::query_scalar(
        "INSERT INTO mfa_challenges (account_id, session_id, kind, state, expires_at)
         VALUES ($1, $2, $3, $4, NOW() + make_interval(secs => $5))
         RETURNING id",
    )
    .bind(account.account_id)
    .bind(account.session_id)
    .bind(kind)
    .bind(value)
    .bind(CHALLENGE_SECS as f64)
    .fetch_one(db)
    .await
    .map_err(db_error)
}

/// Single use: the row is deleted as it is read, and only by the session that started it.
async fn take_challenge<'e, T: DeserializeOwned>(
    db: impl sqlx::PgExecutor<'e>,
    account: &CurrentAccount,
    id: Uuid,
    kind: &str,
) -> Result<T, AdminError> {
    let value: Option<serde_json::Value> = sqlx::query_scalar(
        "DELETE FROM mfa_challenges
         WHERE id = $1 AND account_id = $2 AND session_id = $3 AND kind = $4
           AND expires_at > NOW()
         RETURNING state",
    )
    .bind(id)
    .bind(account.account_id)
    .bind(account.session_id)
    .bind(kind)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    value
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| bad("That request expired. Try again."))
}

async fn passkeys(db: &PgPool, account: Uuid) -> Result<Vec<(Uuid, Passkey)>, AdminError> {
    let rows: Vec<(Uuid, serde_json::Value)> =
        sqlx::query_as("SELECT id, passkey FROM mfa_webauthn_credentials WHERE account_id = $1")
            .bind(account)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, v)| match serde_json::from_value(v) {
            Ok(p) => Some((id, p)),
            Err(e) => {
                tracing::error!(credential = %id, error = %e, "Stored passkey unreadable; skipped");
                None
            }
        })
        .collect())
}

async fn main_name(db: &PgPool, account: Uuid) -> Result<String, AdminError> {
    // The local account has no characters: its username.
    let name: Option<String> = sqlx::query_scalar(
        "SELECT character_name FROM characters WHERE account_id = $1 AND is_main
         UNION ALL SELECT username FROM local_admins WHERE account_id = $1",
    )
    .bind(account)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    Ok(name.unwrap_or_else(|| "Sovrel account".into()))
}

#[derive(Deserialize)]
struct RegisterStartInput {
    name: String,
}

#[derive(Serialize, Deserialize)]
struct RegisterState {
    reg: PasskeyRegistration,
    name: String,
}

#[derive(Serialize)]
struct RegisterStartView {
    challenge_id: Uuid,
    options: CreationChallengeResponse,
}

async fn register_start(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Json(input): Json<RegisterStartInput>,
) -> Result<Json<RegisterStartView>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let name = input.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err(bad("Give the key a name of up to 64 characters"));
    }
    let wa = webauthn(&state)?;
    let f = factors(&state.db, account.account_id)
        .await
        .map_err(db_error)?;
    may_add_factor(&state, &account, f).await?;
    if f.webauthn >= MAX_CREDENTIALS {
        return Err(bad(format!(
            "An account can hold {MAX_CREDENTIALS} keys; remove one first"
        )));
    }
    let existing = passkeys(&state.db, account.account_id).await?;
    let exclude = existing.iter().map(|(_, p)| p.cred_id().clone()).collect();
    let user = main_name(&state.db, account.account_id).await?;
    let (options, reg) = wa
        .start_passkey_registration(account.account_id, &user, &user, Some(exclude))
        .map_err(|e| {
            tracing::warn!(error = %e, "WebAuthn registration not started");
            bad("Couldn't start adding the key. Try again.")
        })?;
    let challenge_id = save_challenge(
        &state.db,
        &account,
        "register",
        &RegisterState { reg, name },
    )
    .await?;
    Ok(Json(RegisterStartView {
        challenge_id,
        options,
    }))
}

#[derive(Deserialize)]
struct RegisterFinishInput {
    challenge_id: Uuid,
    credential: RegisterPublicKeyCredential,
}

async fn register_finish(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<RegisterFinishInput>,
) -> Result<Json<serde_json::Value>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let wa = webauthn(&state)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    lock_account(&mut tx, account.account_id).await?;
    let saved: RegisterState =
        take_challenge(&mut *tx, &account, input.challenge_id, "register").await?;
    // Counted again here: several starts could otherwise finish past the limit.
    if factors(&mut *tx, account.account_id)
        .await
        .map_err(db_error)?
        .webauthn
        >= MAX_CREDENTIALS
    {
        return Err(bad(format!(
            "An account can hold {MAX_CREDENTIALS} keys; remove one first"
        )));
    }
    let passkey = wa
        .finish_passkey_registration(&input.credential, &saved.reg)
        .map_err(|e| {
            tracing::info!(error = %e, "WebAuthn registration refused");
            bad("The key's answer didn't check out. Try again.")
        })?;
    let value = serde_json::to_value(&passkey).map_err(|e| {
        tracing::error!(error = %e, "Passkey not serialisable");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal error".to_string(),
        )
    })?;
    let cred_id: &[u8] = passkey.cred_id().as_ref();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO mfa_webauthn_credentials (account_id, credential_id, passkey, name)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(account.account_id)
    .bind(cred_id)
    .bind(value)
    .bind(&saved.name)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            bad("That key is already registered")
        }
        e => db_error(e),
    })?;
    // Not a step-up proof: enrolling must never grant passkey-level freshness by itself.
    log(
        &mut tx,
        account.account_id,
        ip,
        "mfa.enrolled",
        json!({ "method": "webauthn", "credential": id, "name": saved.name }),
    )
    .await?;
    end_recovery(&mut tx, account.session_id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({ "id": id })))
}

async fn remove_webauthn(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    // Removing a passkey takes a passkey: an authenticator code can't delete the owner's keys.
    require_step_up(&state, &account, Level::WebAuthn, "mfa.remove").await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    lock_account(&mut tx, account.account_id).await?;
    keep_last_factor(&mut tx, &state, &account).await?;
    let name: Option<String> = sqlx::query_scalar(
        "DELETE FROM mfa_webauthn_credentials WHERE id = $1 AND account_id = $2 RETURNING name",
    )
    .bind(id)
    .bind(account.account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(name) = name else {
        return Err((StatusCode::NOT_FOUND, "Key not found".into()));
    };
    forget_proofs(&mut tx, account.account_id).await?;
    log(
        &mut tx,
        account.account_id,
        ip,
        "mfa.removed",
        json!({ "method": "webauthn", "credential": id, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// While MFA is required, a superadmin can't remove their only factor. Runs under the account
/// lock, in the transaction that deletes.
async fn keep_last_factor(
    tx: &mut PgConnection,
    state: &AppState,
    account: &CurrentAccount,
) -> Result<(), AdminError> {
    if !account.is_superadmin || !required(&state.db).await.map_err(db_error)? {
        return Ok(());
    }
    let f = factors(&mut *tx, account.account_id)
        .await
        .map_err(db_error)?;
    if f.webauthn + i64::from(f.totp) <= 1 {
        return Err(bad(
            "MFA is required for superadmins: add another factor before removing this one",
        ));
    }
    Ok(())
}

#[derive(Serialize)]
struct VerifyStartView {
    challenge_id: Uuid,
    options: RequestChallengeResponse,
}

async fn verify_start(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
) -> Result<Json<VerifyStartView>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    refuse_recovery(&account)?;
    if failures(&state.db, account.account_id).await? >= LOCKOUT_FAILURES {
        return Err(locked_error());
    }
    let wa = webauthn(&state)?;
    let keys: Vec<Passkey> = passkeys(&state.db, account.account_id)
        .await?
        .into_iter()
        .map(|(_, p)| p)
        .collect();
    if keys.is_empty() {
        return Err(bad("No passkey or security key on this account"));
    }
    let (options, auth) = wa.start_passkey_authentication(&keys).map_err(|e| {
        tracing::warn!(error = %e, "WebAuthn authentication not started");
        bad("Couldn't start. Try again.")
    })?;
    let challenge_id = save_challenge(&state.db, &account, "authenticate", &auth).await?;
    Ok(Json(VerifyStartView {
        challenge_id,
        options,
    }))
}

#[derive(Deserialize)]
struct VerifyFinishInput {
    challenge_id: Uuid,
    credential: PublicKeyCredential,
    action: Option<String>,
}

async fn verify_finish(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<VerifyFinishInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let wa = webauthn(&state)?;
    let mut tx = begin_attempt(&state, account.account_id).await?;
    let auth: PasskeyAuthentication =
        take_challenge(&mut *tx, &account, input.challenge_id, "authenticate").await?;
    let result = match wa.finish_passkey_authentication(&input.credential, &auth) {
        Ok(r) => r,
        Err(e) => {
            if matches!(e, WebauthnError::CredentialPossibleCompromise) {
                // A sign count that went backwards on a key that can't be synced: possibly
                // a cloned key. Nothing is deleted; the assertion is refused and logged with
                // the key's id so an admin can remove it.
                log(
                    &mut tx,
                    account.account_id,
                    ip,
                    "mfa.counter_regressed",
                    json!({ "credential_id": input.credential.id }),
                )
                .await?;
            }
            tracing::info!(error = %e, "WebAuthn assertion refused");
            let err = bad("The key's answer didn't check out. Try again.");
            return Err(fail_attempt(tx, account.account_id, ip, err).await);
        }
    };
    let cred_id: &[u8] = result.cred_id().as_ref();
    let row: Option<(Uuid, serde_json::Value)> = sqlx::query_as(
        "SELECT id, passkey FROM mfa_webauthn_credentials
         WHERE account_id = $1 AND credential_id = $2",
    )
    .bind(account.account_id)
    .bind(cred_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((id, value)) = row else {
        let err = bad("That key isn't on this account");
        return Err(fail_attempt(tx, account.account_id, ip, err).await);
    };
    // Keep the stored sign count and backup flags current.
    let mut passkey: Passkey = serde_json::from_value(value).map_err(|e| {
        tracing::error!(error = %e, "Stored passkey unreadable");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Internal error".to_string(),
        )
    })?;
    let updated = passkey.update_credential(&result) == Some(true);
    let new_value = if updated {
        serde_json::to_value(&passkey).ok()
    } else {
        None
    };
    sqlx::query(
        "UPDATE mfa_webauthn_credentials
         SET last_used_at = NOW(), passkey = COALESCE($2, passkey) WHERE id = $1",
    )
    .bind(id)
    .bind(new_value)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    mark_session(&mut tx, account.session_id, "webauthn").await?;
    log(
        &mut tx,
        account.account_id,
        ip,
        "mfa.step_up",
        json!({ "method": "webauthn", "credential": id, "for": action_name(input.action.as_deref()) }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// TOTP
// ---------------------------------------------------------------------------

pub(crate) fn totp_aad(account: Uuid) -> Vec<u8> {
    format!("mfa_totp:{account}").into_bytes()
}

/// RFC 4226 HOTP, six digits.
fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(secret).expect("HMAC takes any key");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[h.len() - 1] & 0x0f) as usize;
    let bin = (u32::from(h[off]) & 0x7f) << 24
        | u32::from(h[off + 1]) << 16
        | u32::from(h[off + 2]) << 8
        | u32::from(h[off + 3]);
    bin % 1_000_000
}

/// RFC 6238 with one step either side. Returns the matching step, which must be newer than
/// `last_step` so a code is accepted once.
pub(crate) fn check_totp(secret: &[u8], code: &str, now_secs: i64, last_step: i64) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let want: u32 = code.parse().ok()?;
    let step = now_secs.div_euclid(TOTP_STEP);
    (step - 1..=step + 1).find(|&s| s > last_step && s >= 0 && hotp(secret, s as u64) == want)
}

/// RFC 4648 base32 without padding (authenticator apps take it as is).
pub(crate) fn base32(data: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &b in data {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buffer >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub(crate) fn percent(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[derive(Serialize)]
struct TotpStartView {
    /// Shown once. Not stored outside the vault.
    secret: String,
    uri: String,
    qr_svg: String,
}

async fn totp_start(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
) -> Result<Json<TotpStartView>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let confirmed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM mfa_totp WHERE account_id = $1 AND confirmed_at IS NOT NULL)",
    )
    .bind(account.account_id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if confirmed {
        return Err(bad(
            "An authenticator app is already set up; remove it first",
        ));
    }
    let f = factors(&state.db, account.account_id)
        .await
        .map_err(db_error)?;
    may_add_factor(&state, &account, f).await?;
    let mut secret = zeroize::Zeroizing::new([0u8; 20]);
    rand::rng().fill_bytes(&mut secret[..]);
    let sealed = state
        .vault
        .encrypt_bytes(&secret[..], &totp_aad(account.account_id))
        .map_err(|e| {
            tracing::error!(error = ?e, "TOTP secret not sealed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal error".to_string(),
            )
        })?;
    // Replaces only an unfinished setup, so a start racing a confirm can't wipe a factor.
    let written = sqlx::query(
        "INSERT INTO mfa_totp (account_id, key_version, encrypted_secret, nonce)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account_id) DO UPDATE
         SET key_version = EXCLUDED.key_version, encrypted_secret = EXCLUDED.encrypted_secret,
             nonce = EXCLUDED.nonce, confirmed_at = NULL, last_step = 0, created_at = NOW()
         WHERE mfa_totp.confirmed_at IS NULL",
    )
    .bind(account.account_id)
    .bind(sealed.key_version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .execute(&state.db)
    .await
    .map_err(db_error)?
    .rows_affected();
    if written == 0 {
        return Err(bad(
            "An authenticator app is already set up; remove it first",
        ));
    }
    let encoded = base32(&secret[..]);
    let label = main_name(&state.db, account.account_id).await?;
    let uri = format!(
        "otpauth://totp/{}:{}?secret={encoded}&issuer={}&algorithm=SHA1&digits=6&period={TOTP_STEP}",
        percent(ISSUER),
        percent(&label),
        percent(ISSUER),
    );
    let qr_svg = qrcode::QrCode::new(uri.as_bytes())
        .map(|q| {
            q.render::<qrcode::render::svg::Color>()
                .min_dimensions(200, 200)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_else(|e| {
            // The app still shows the secret and link to type in by hand.
            tracing::warn!(error = %e, "TOTP QR code not drawn");
            String::new()
        });
    Ok(Json(TotpStartView {
        secret: encoded,
        uri,
        qr_svg,
    }))
}

#[derive(Deserialize)]
struct CodeInput {
    code: String,
    action: Option<String>,
}

/// Checks a code against the stored secret and, if it matches, records its step.
/// `confirmed` picks the enrolled secret or the one being set up.
pub(crate) async fn use_code(
    tx: &mut PgConnection,
    state: &AppState,
    account: Uuid,
    code: &str,
    confirmed: bool,
) -> Result<bool, AdminError> {
    let row: Option<(i16, Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT key_version, encrypted_secret, nonce, last_step FROM mfa_totp
         WHERE account_id = $1 AND (confirmed_at IS NOT NULL) = $2",
    )
    .bind(account)
    .bind(confirmed)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((version, ciphertext, nonce, last_step)) = row else {
        return Err(bad(if confirmed {
            "No authenticator app on this account"
        } else {
            "Start setting up the authenticator app first"
        }));
    };
    let secret = state
        .vault
        .decrypt_bytes(version, &ciphertext, &nonce, &totp_aad(account))
        .map_err(|e| {
            tracing::error!(error = ?e, "TOTP secret not unsealed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal error".to_string(),
            )
        })?;
    let Some(step) = check_totp(&secret, code, Utc::now().timestamp(), last_step) else {
        return Ok(false);
    };
    // Conditional on the old step, so two requests can't both spend one code.
    let done = sqlx::query(
        "UPDATE mfa_totp SET last_step = $2,
                confirmed_at = COALESCE(confirmed_at, NOW())
         WHERE account_id = $1 AND last_step < $2",
    )
    .bind(account)
    .bind(step)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected();
    Ok(done == 1)
}

async fn totp_confirm(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<CodeInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let mut tx = begin_attempt(&state, account.account_id).await?;
    if !use_code(&mut tx, &state, account.account_id, &input.code, false).await? {
        let err = bad("That code didn't match. Check the time on your phone and try again.");
        return Err(fail_attempt(tx, account.account_id, ip, err).await);
    }
    // Not a step-up proof: enrolling must never count as one.
    log(
        &mut tx,
        account.account_id,
        ip,
        "mfa.enrolled",
        json!({ "method": "totp" }),
    )
    .await?;
    end_recovery(&mut tx, account.session_id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn verify_totp(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<CodeInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    refuse_recovery(&account)?;
    let mut tx = begin_attempt(&state, account.account_id).await?;
    if !use_code(&mut tx, &state, account.account_id, &input.code, true).await? {
        let err = bad("That code didn't match. Try the next one.");
        return Err(fail_attempt(tx, account.account_id, ip, err).await);
    }
    mark_session(&mut tx, account.session_id, "totp").await?;
    log(
        &mut tx,
        account.account_id,
        ip,
        "mfa.step_up",
        json!({ "method": "totp", "for": action_name(input.action.as_deref()) }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_totp(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let confirmed: Option<bool> =
        sqlx::query_scalar("SELECT confirmed_at IS NOT NULL FROM mfa_totp WHERE account_id = $1")
            .bind(account.account_id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    let Some(confirmed) = confirmed else {
        return Err((StatusCode::NOT_FOUND, "No authenticator app set up".into()));
    };
    // An unfinished setup isn't a factor; cancelling it needs no proof.
    if confirmed {
        let f = factors(&state.db, account.account_id)
            .await
            .map_err(db_error)?;
        require_step_up(&state, &account, change_level(f), "mfa.remove").await?;
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    lock_account(&mut tx, account.account_id).await?;
    if confirmed {
        keep_last_factor(&mut tx, &state, &account).await?;
    }
    // Deletes only the row state that was checked above.
    let removed = sqlx::query(
        "DELETE FROM mfa_totp WHERE account_id = $1 AND (confirmed_at IS NOT NULL) = $2",
    )
    .bind(account.account_id)
    .bind(confirmed)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected();
    if removed == 0 {
        return Err((
            StatusCode::CONFLICT,
            "That changed meanwhile. Reload and try again.".into(),
        ));
    }
    if confirmed {
        forget_proofs(&mut tx, account.account_id).await?;
        log(
            &mut tx,
            account.account_id,
            ip,
            "mfa.removed",
            json!({ "method": "totp" }),
        )
        .await?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// PUT /admin/mfa/required
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct RequiredInput {
    required: bool,
}

async fn set_required(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<RequiredInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if !account.is_superadmin {
        return Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can do that".into(),
        ));
    }
    if input.required
        && factors(&state.db, account.account_id)
            .await
            .map_err(db_error)?
            .webauthn
            == 0
    {
        return Err(bad(
            "Add a passkey or security key to your own account first. An authenticator app alone isn't enough: the most sensitive actions only accept a passkey, so you'd be locked out of them",
        ));
    }
    require_step_up(&state, &account, Level::WebAuthn, "mfa.required").await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO system_config (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(REQUIRED_KEY)
    .bind(json!(input.required))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "mfa.required_changed",
        "system_config",
        REQUIRED_KEY,
        json!({ "required": input.required }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// core-api mfa-reset
// ---------------------------------------------------------------------------

/// Removes every factor of the account whose main is `main_name`, for an admin who lost their
/// only key or phone. Run on the server (`core-api mfa-reset <name>`): shell access to the
/// install is the proof. Writes `mfa.reset` to the audit log with no actor.
pub async fn reset(db: &PgPool, main_name: &str) -> Result<String, String> {
    let fail = |e: sqlx::Error| format!("database error: {e}");
    let mut tx = db.begin().await.map_err(fail)?;
    let account: Option<Uuid> = sqlx::query_scalar(
        "SELECT account_id FROM characters WHERE character_name = $1 AND is_main",
    )
    .bind(main_name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(fail)?;
    let Some(account) = account else {
        return Err(format!(
            "No account has the main character {main_name:?} (the exact name, as in EVE)"
        ));
    };
    lock_account(&mut tx, account).await.map_err(|(_, m)| m)?;
    let keys = sqlx::query("DELETE FROM mfa_webauthn_credentials WHERE account_id = $1")
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(fail)?
        .rows_affected();
    let totp = sqlx::query("DELETE FROM mfa_totp WHERE account_id = $1")
        .bind(account)
        .execute(&mut *tx)
        .await
        .map_err(fail)?
        .rows_affected();
    for sql in [
        "DELETE FROM mfa_challenges WHERE account_id = $1",
        "DELETE FROM mfa_failures WHERE account_id = $1",
    ] {
        sqlx::query(sql)
            .bind(account)
            .execute(&mut *tx)
            .await
            .map_err(fail)?;
    }
    forget_proofs(&mut tx, account).await.map_err(|(_, m)| m)?;
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata)
         VALUES (NULL, 'mfa.reset', 'account', $1, $2)",
    )
    .bind(account.to_string())
    .bind(json!({ "via": "cli", "keys": keys, "totp": totp > 0 }))
    .execute(&mut *tx)
    .await
    .map_err(fail)?;
    tx.commit().await.map_err(fail)?;
    Ok(format!(
        "Removed {keys} passkey(s) and {} authenticator app(s) from {main_name:?}. \
         They can add a new factor after a fresh EVE sign-in.",
        totp
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_matches_rfc_6238() {
        let secret = b"12345678901234567890";
        // RFC 6238 appendix B (SHA-1), last six digits.
        for (t, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ] {
            assert_eq!(check_totp(secret, code, t, 0), Some(t / 30), "t={t}");
        }
    }

    #[test]
    fn totp_takes_one_step_either_side_once() {
        let secret = b"12345678901234567890";
        let now = 1_234_567_890;
        let step = now / 30;
        let prev = format!("{:06}", hotp(secret, (step - 1) as u64));
        let far = format!("{:06}", hotp(secret, (step - 2) as u64));
        assert_eq!(check_totp(secret, &prev, now, 0), Some(step - 1));
        assert_eq!(check_totp(secret, &far, now, 0), None);
        // Spent: a code at or below the last accepted step is refused.
        assert_eq!(check_totp(secret, &prev, now, step - 1), None);
        assert_eq!(check_totp(secret, "12345", now, 0), None);
        assert_eq!(check_totp(secret, "abcdef", now, 0), None);
        assert_eq!(check_totp(secret, " 005 924 ", now, 0), Some(step));
    }

    #[test]
    fn base32_matches_rfc_4648() {
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(
            base32(b"12345678901234567890"),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
    }

    #[test]
    fn step_up_rule() {
        let now = Utc::now();
        let key = Factors {
            webauthn: 1,
            totp: false,
        };
        let app = Factors {
            webauthn: 0,
            totp: true,
        };
        let none = Factors::default();
        let recent = Some(now - Duration::seconds(60));
        let stale = Some(now - Duration::seconds(STEP_UP_SECS + 1));
        use Decision::*;
        use Level::*;
        // Fresh proof of the right kind passes.
        assert_eq!(
            decide(WebAuthn, recent, Some("webauthn"), now, key, false),
            Allow
        );
        assert_eq!(decide(Any, recent, Some("totp"), now, app, true), Allow);
        // A code doesn't satisfy a passkey-only action.
        assert_eq!(
            decide(WebAuthn, recent, Some("totp"), now, key, false),
            StepUp
        );
        // Stale or missing proof asks again when a factor could answer.
        assert_eq!(
            decide(Any, stale, Some("webauthn"), now, key, false),
            StepUp
        );
        assert_eq!(decide(Any, None, None, now, app, false), StepUp);
        // A proof dated in the future doesn't count, beyond a few seconds of clock skew.
        let future = Some(now + Duration::seconds(60));
        assert_eq!(decide(Any, future, Some("totp"), now, app, false), StepUp);
        let skewed = Some(now + Duration::seconds(CLOCK_SKEW_SECS - 1));
        assert_eq!(decide(Any, skewed, Some("totp"), now, app, false), Allow);
        // Grace: nothing enrolled that could answer, MFA not required.
        assert_eq!(decide(WebAuthn, None, None, now, none, false), Allow);
        assert_eq!(decide(WebAuthn, None, None, now, app, false), Allow);
        // Required: anyone without the right factor is refused, superadmin or not.
        assert_eq!(decide(WebAuthn, None, None, now, none, true), Refuse);
        assert_eq!(
            decide(WebAuthn, recent, Some("totp"), now, app, true),
            Refuse
        );
        assert_eq!(decide(Any, None, None, now, none, true), Refuse);
    }

    #[test]
    fn a_code_never_changes_passkeys() {
        let key = Factors {
            webauthn: 1,
            totp: true,
        };
        let app = Factors {
            webauthn: 0,
            totp: true,
        };
        assert_eq!(change_level(key), Level::WebAuthn);
        assert_eq!(change_level(app), Level::Any);
    }

    #[test]
    fn only_code_names_reach_the_log() {
        assert_eq!(
            action_name(Some("tunnel.restart")).as_deref(),
            Some("tunnel.restart")
        );
        assert_eq!(action_name(Some("Tunnel <b>")), None);
        assert_eq!(action_name(Some("")), None);
        assert_eq!(action_name(None), None);
    }

    /// End to end on a real database (DATABASE_URL): enroll an authenticator app, refuse a
    /// replayed code, ask again once the proof is stale, then lock out after five misses.
    #[tokio::test]
    async fn totp_enroll_step_up_and_lockout() {
        use axum::body::{Body, to_bytes};
        use axum::http::Request;
        use tower::ServiceExt;

        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let db = PgPool::connect(&url).await.expect("connect");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("migrate");
        let vault = crate::vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let state =
            crate::emergency::tests::test_state(db.clone(), vault, "http://127.0.0.1:9".into())
                .await;
        let account: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
        let token = format!("mfa-test-{}", Uuid::new_v4());
        sqlx::query(
            "INSERT INTO sessions (account_id, token_hash, expires_at)
             VALUES ($1, $2, NOW() + INTERVAL '1 hour')",
        )
        .bind(account)
        .bind(crate::session::hash_token(&token))
        .execute(&db)
        .await
        .unwrap();
        let app = Router::new().nest("/api/v1", router()).with_state(state);
        let call = |method: &'static str, path: &'static str, body: serde_json::Value| {
            let app = app.clone();
            let cookie = format!("{}={token}", crate::session::SESSION_COOKIE_NAME);
            async move {
                let res = app
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(path)
                            .header("cookie", cookie)
                            .header("origin", "http://localhost:8080")
                            .header("content-type", "application/json")
                            .body(Body::from(body.to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let status = res.status();
                let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
                (status, String::from_utf8_lossy(&bytes).to_string())
            }
        };
        let decode = |s: &str| -> Vec<u8> {
            const A: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
            let (mut out, mut buf, mut bits) = (Vec::new(), 0u32, 0u32);
            for c in s.chars() {
                buf = (buf << 5) | A.find(c).unwrap() as u32;
                bits += 5;
                if bits >= 8 {
                    out.push((buf >> (bits - 8)) as u8);
                    bits -= 8;
                }
            }
            out
        };
        let code_at = |secret: &[u8], offset: i64| {
            format!(
                "{:06}",
                hotp(
                    secret,
                    ((Utc::now().timestamp() / TOTP_STEP) + offset) as u64
                )
            )
        };

        // The first factor needs a recent EVE sign-in.
        sqlx::query(
            "UPDATE sessions SET authenticated_at = NOW() - INTERVAL '20 minutes' WHERE account_id = $1",
        )
        .bind(account)
        .execute(&db)
        .await
        .unwrap();
        let (st, _) = call("POST", "/api/v1/me/mfa/totp/start", json!({})).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "stale sign-in can't add a first factor"
        );
        sqlx::query("UPDATE sessions SET authenticated_at = NOW() WHERE account_id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();

        // Enroll.
        let (st, body) = call("POST", "/api/v1/me/mfa/totp/start", json!({})).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let started: serde_json::Value = serde_json::from_str(&body).unwrap();
        let secret = decode(started["secret"].as_str().unwrap());
        assert_eq!(secret.len(), 20);
        assert!(started["qr_svg"].as_str().unwrap().starts_with("<?xml"));
        let stored: Vec<u8> =
            sqlx::query_scalar("SELECT encrypted_secret FROM mfa_totp WHERE account_id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            !stored.windows(20).any(|w| w == secret.as_slice()),
            "secret is sealed"
        );
        let code = code_at(&secret, 0);
        let (st, body) = call(
            "POST",
            "/api/v1/me/mfa/totp/confirm",
            json!({ "code": code }),
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT, "{body}");
        let proof: Option<DateTime<Utc>> =
            sqlx::query_scalar("SELECT mfa_at FROM sessions WHERE account_id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(proof.is_none(), "enrolling is not a step-up proof");

        // A second start can't overwrite the confirmed secret.
        let (st, _) = call("POST", "/api/v1/me/mfa/totp/start", json!({})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // The same code is spent.
        let (st, _) = call(
            "POST",
            "/api/v1/me/mfa/verify/totp",
            json!({ "code": code }),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        // No proof yet on this session: removing the factor asks for one first.
        let (st, body) = call("DELETE", "/api/v1/me/mfa/totp", json!({})).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(body, "step_up_required:any:mfa.remove");
        let next = code_at(&secret, 1);
        let (st, body) = call(
            "POST",
            "/api/v1/me/mfa/verify/totp",
            json!({ "code": next, "action": "mfa.remove" }),
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT, "{body}");
        let (proof, method): (Option<DateTime<Utc>>, Option<String>) =
            sqlx::query_as("SELECT mfa_at, mfa_method FROM sessions WHERE account_id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            proof.is_some(),
            "a code proves a session that never proved anything"
        );
        assert_eq!(method.as_deref(), Some("totp"));
        let logged: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT metadata FROM audit_logs WHERE actor_account_id = $1 AND action = 'mfa.step_up'",
        )
        .bind(account)
        .fetch_optional(&db)
        .await
        .unwrap();
        assert_eq!(logged.unwrap()["for"], "mfa.remove");

        // Wrong codes sent all at once: the account lock makes them queue, so exactly five
        // are checked and the rest are refused as locked.
        sqlx::query("DELETE FROM mfa_failures WHERE account_id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
        let mut tries = tokio::task::JoinSet::new();
        for _ in 0..LOCKOUT_FAILURES * 2 {
            tries.spawn(call(
                "POST",
                "/api/v1/me/mfa/verify/totp",
                json!({ "code": "000000" }),
            ));
        }
        let results = tries.join_all().await;
        let checked = results
            .iter()
            .filter(|(st, _)| *st == StatusCode::BAD_REQUEST)
            .count() as i64;
        let refused = results
            .iter()
            .filter(|(st, _)| *st == StatusCode::TOO_MANY_REQUESTS)
            .count() as i64;
        assert_eq!((checked, refused), (LOCKOUT_FAILURES, LOCKOUT_FAILURES));
        let (st, _) = call(
            "POST",
            "/api/v1/me/mfa/verify/totp",
            json!({ "code": code_at(&secret, 0) }),
        )
        .await;
        assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
        let locked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE actor_account_id = $1 AND action = 'mfa.locked'",
        )
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(locked, 1, "one row on the way into lockout");

        // The server-side reset refuses a name that isn't a main.
        assert!(
            reset(&db, &format!("no-such-main-{account}"))
                .await
                .is_err()
        );

        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
    }
}
