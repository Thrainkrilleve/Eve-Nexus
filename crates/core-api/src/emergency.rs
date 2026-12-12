// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Emergency revoke of ESI grants.
//!
//! A vault-key leak leaves refresh tokens usable at CCP even after the ciphertext is wiped.
//! The local kill happens first, in one transaction, and the HTTP handler returns 202.
//! CCP is told afterwards from tokens held only in memory. A failed CCP call cannot be
//! retried: the ciphertext is already gone. Reset the EVE application secret in that case.
//!
//! Access tokens CCP already issued keep working until they expire (about 20 minutes).
//! Account deletion is still SQL and must run this action first, while the ciphertext exists.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    sso, vault,
};
use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::{Deserialize, Serialize};
use std::{
    net::IpAddr,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const PERMISSION: &str = "admin.emergency.revoke";
/// Typed back by the operator. Not a secret; a guard against a mis-click.
pub const MASS_PHRASE: &str = "REVOKE ALL ESI GRANTS";
pub const ACCOUNT_PHRASE: &str = "REVOKE ESI GRANTS";
const MAINTENANCE_KEY: &str = "maintenance";

/// How hard to push CCP. Production waits between calls and retries. Tests use zeros.
#[derive(Clone, Copy)]
pub struct Pace {
    pub gap: Duration,
    pub attempts: u32,
    pub backoff: Duration,
}

fn pace_for(revoke_url: &str) -> Pace {
    if revoke_url.starts_with("http://127.0.0.1") || revoke_url.starts_with("http://localhost") {
        Pace {
            gap: Duration::ZERO,
            attempts: 4,
            backoff: Duration::ZERO,
        }
    } else {
        Pace::production()
    }
}

impl Pace {
    fn production() -> Self {
        Self {
            gap: Duration::from_millis(250),
            attempts: 4,
            backoff: Duration::from_millis(500),
        }
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/emergency/pilots", get(search_pilots))
        .route("/admin/emergency", get(status).post(mass))
        .route("/admin/emergency/maintenance", put(maintenance))
        .route("/admin/users/{id}/revoke-esi", post(one_account))
}

fn require_actor(
    state: &AppState,
    viewer: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    if viewer.has_permission(PERMISSION) {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Missing required permission".into()))
    }
}

fn phrase_ok(got: &str, expected: &str) -> bool {
    got.trim() == expected
}

#[derive(Serialize)]
struct StatusView {
    maintenance: bool,
    mass_phrase: &'static str,
    account_phrase: &'static str,
    job: Option<JobView>,
}

#[derive(Serialize, sqlx::FromRow, Clone)]
pub struct JobView {
    pub id: Uuid,
    pub total: i32,
    pub done: i32,
    pub failed: i32,
    pub status: String,
}

async fn status(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<StatusView>, AdminError> {
    if !viewer.has_permission(PERMISSION) {
        return Err((StatusCode::FORBIDDEN, "Missing required permission".into()));
    }
    let job: Option<JobView> = sqlx::query_as(
        "SELECT id, total, done, failed, status FROM emergency_revoke_jobs
         ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(StatusView {
        maintenance: state.maintenance.load(Ordering::Relaxed),
        mass_phrase: MASS_PHRASE,
        account_phrase: ACCOUNT_PHRASE,
        job,
    }))
}

#[derive(Deserialize)]
struct MassInput {
    confirm: String,
    #[serde(default)]
    maintenance: bool,
}

async fn mass(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<MassInput>,
) -> Result<(StatusCode, Json<Accepted>), AdminError> {
    require_actor(&state, &viewer, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &viewer,
        crate::mfa::Level::WebAuthn,
        "emergency.revoke_all",
    )
    .await?;
    if !phrase_ok(&input.confirm, MASS_PHRASE) {
        return Err(bad(format!("Type {MASS_PHRASE} to revoke every ESI grant")));
    }
    // Maintenance stays on for the CCP loop so a new sign-in cannot mint a token the wipe
    // already missed. The checkbox keeps it on after the loop finishes.
    let accepted = execute(
        &state,
        viewer.account_id,
        ip,
        None,
        true,
        input.maintenance,
        false,
    )
    .await?;
    ping_started(&state, &accepted, "every pilot");
    Ok((StatusCode::ACCEPTED, Json(accepted)))
}

#[derive(Deserialize)]
struct OneInput {
    confirm: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct PilotHit {
    character_name: String,
    account_id: Uuid,
    main_name: String,
}

/// Search by character name. The revoke call still takes the account id and checks it
/// in the database; this list is only so the operator can see who they picked.
async fn search_pilots(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<PilotHit>>, AdminError> {
    if !viewer.has_permission(PERMISSION) {
        return Err((StatusCode::FORBIDDEN, "Missing required permission".into()));
    }
    let raw = q.get("q").map(|s| s.trim()).unwrap_or("");
    if raw.chars().count() < 2 {
        return Ok(Json(Vec::new()));
    }
    let pattern = format!("%{}%", crate::audit::like_escape(raw));
    let rows = sqlx::query_as(
        "SELECT c.character_name, c.account_id, m.character_name AS main_name
         FROM characters c
         JOIN characters m ON m.account_id = c.account_id AND m.is_main
         WHERE c.character_name ILIKE $1
         ORDER BY c.character_name
         LIMIT 20",
    )
    .bind(pattern)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

async fn one_account(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<OneInput>,
) -> Result<(StatusCode, Json<Accepted>), AdminError> {
    require_actor(&state, &viewer, &headers)?;
    if !phrase_ok(&input.confirm, ACCOUNT_PHRASE) {
        return Err(bad(format!(
            "Type {ACCOUNT_PHRASE} to revoke this pilot's ESI grants"
        )));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM accounts WHERE id = $1)")
        .bind(id)
        .fetch_one(&state.db)
        .await
        .map_err(db_error)?;
    if !exists {
        return Err(not_found("Account"));
    }
    let accepted = execute(&state, viewer.account_id, ip, Some(id), false, false, false).await?;
    ping_started(&state, &accepted, "one pilot");
    Ok((StatusCode::ACCEPTED, Json(accepted)))
}

#[derive(Deserialize)]
struct MaintenanceInput {
    enabled: bool,
    confirm: String,
}

async fn maintenance(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<MaintenanceInput>,
) -> Result<StatusCode, AdminError> {
    require_actor(&state, &viewer, &headers)?;
    let expected = if input.enabled {
        "ENABLE MAINTENANCE"
    } else {
        "DISABLE MAINTENANCE"
    };
    if !phrase_ok(&input.confirm, expected) {
        return Err(bad(format!("Type {expected} to change maintenance mode")));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    set_maintenance_tx(&mut tx, input.enabled)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "emergency.maintenance",
        "config",
        "maintenance",
        serde_json::json!({ "enabled": input.enabled }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    state.maintenance.store(input.enabled, Ordering::Relaxed);
    Ok(StatusCode::NO_CONTENT)
}

fn ping_started(state: &AppState, accepted: &Accepted, who: &str) {
    let state = state.clone();
    let text = format!(
        "Sovrel emergency revoke started ({who}): {} stored grants wiped locally, {} sessions ended. CCP revoke is running in the background (job {}). Maintenance: {}.",
        accepted.wiped,
        accepted.sessions,
        accepted.job_id,
        if accepted.maintenance { "on" } else { "off" }
    );
    tokio::spawn(async move {
        if let Err(e) = crate::reporter::alerts::notify_incident(&state, &text).await
            && e != "no webhook"
        {
            tracing::warn!(error = %e, "emergency revoke was not posted to Discord");
        }
    });
}

/// A refresh token held only in memory, between decrypt and the CCP call. Dropped after use.
pub(crate) struct Held {
    character_id: i64,
    account_id: Uuid,
    token: Option<Zeroizing<String>>,
}

#[derive(Serialize)]
pub struct Accepted {
    pub job_id: Uuid,
    pub characters: u32,
    pub wiped: u64,
    pub sessions: u64,
    pub oidc_access: u64,
    pub oidc_refresh: u64,
    pub maintenance: bool,
    pub status: &'static str,
}

/// Decrypt, commit the local kill, then tell CCP. `inline` waits for CCP (tests). The HTTP
/// handlers pass `inline = false` and return 202 as soon as the local kill commits.
pub async fn execute(
    state: &AppState,
    actor: Uuid,
    ip: Option<IpAddr>,
    scope: Option<Uuid>,
    arm_maintenance: bool,
    leave_maintenance: bool,
    inline: bool,
) -> Result<Accepted, AdminError> {
    if state.config.eve_client_id.trim().is_empty() {
        return Err(bad(
            "EVE_CLIENT_ID is not set, so CCP cannot be told to revoke. Refusing to destroy the stored tokens.",
        ));
    }
    let held = decrypt_all(state, scope).await.map_err(db_error)?;
    let ids: Vec<i64> = held.iter().map(|h| h.character_id).collect();
    let job_id = Uuid::new_v4();
    let running = !held.is_empty();
    // The in-memory gate has to flip before commit. An SSO callback that lands after
    // the database says maintenance is on, but before this flag is set, would store a
    // refresh token that is not in `held` and will never be wiped. Drop restores the
    // previous value if the transaction does not commit.
    let mut gate = MaintenanceGate::arm(&state.maintenance, arm_maintenance);
    let mut tx = state.db.begin().await.map_err(db_error)?;
    if arm_maintenance {
        set_maintenance_tx(&mut tx, true).await.map_err(db_error)?;
    }
    // Scope-wide, not just the rows decrypted above: a grant committed after the SELECT
    // is still inside this transaction and must not survive it.
    let wiped = wipe_scope(&mut tx, scope).await.map_err(db_error)?;
    let sessions = delete_sessions(&mut tx, scope).await.map_err(db_error)?;
    let (oidc_access, oidc_refresh) = revoke_oidc(&mut tx, scope).await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO emergency_revoke_jobs
            (id, actor_account_id, scope_account_id, total, status, maintenance, sessions, oidc_access, oidc_refresh, wiped, finished_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, CASE WHEN $11 THEN NULL ELSE NOW() END)",
    )
    .bind(job_id)
    .bind(actor)
    .bind(scope)
    .bind(held.len() as i32)
    .bind(if running { "running" } else { "finished" })
    .bind(arm_maintenance)
    .bind(sessions as i64)
    .bind(oidc_access as i64)
    .bind(oidc_refresh as i64)
    .bind(wiped as i64)
    .bind(running)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    // The kill must commit even when the audit insert fails. A failed statement aborts the
    // transaction, so the audit sits in a savepoint that can be rolled back on its own.
    if let Err(e) = audit_in_savepoint(
        &mut tx,
        actor,
        ip,
        "emergency.revoke",
        "config",
        "esi",
        serde_json::json!({
            "scope": scope.map(|id| id.to_string()).unwrap_or_else(|| "all".into()),
            "job_id": job_id,
            "characters": held.len(),
            "sessions": sessions,
            "oidc_access": oidc_access,
            "oidc_refresh": oidc_refresh,
            "wiped": wiped,
            "maintenance": arm_maintenance,
        }),
    )
    .await
    {
        tracing::error!(error = ?e, %job_id, "emergency summary audit failed; committing the local kill anyway");
    }
    // One more pass immediately before commit. READ COMMITTED can see a sign-in that
    // landed while the statements above were running; this is the last write.
    let wiped = wiped + wipe_scope(&mut tx, scope).await.map_err(db_error)?;
    let sessions = sessions + delete_sessions(&mut tx, scope).await.map_err(db_error)?;
    let (more_access, more_refresh) = revoke_oidc(&mut tx, scope).await.map_err(db_error)?;
    let oidc_access = oidc_access + more_access;
    let oidc_refresh = oidc_refresh + more_refresh;
    sqlx::query(
        "UPDATE emergency_revoke_jobs SET wiped = $2, sessions = $3, oidc_access = $4, oidc_refresh = $5 WHERE id = $1",
    )
    .bind(job_id)
    .bind(wiped as i64)
    .bind(sessions as i64)
    .bind(oidc_access as i64)
    .bind(oidc_refresh as i64)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    gate.keep();
    for id in &ids {
        state.token_cache.forget(*id);
    }
    let accepted = Accepted {
        job_id,
        characters: held.len() as u32,
        wiped,
        sessions,
        oidc_access,
        oidc_refresh,
        maintenance: arm_maintenance,
        status: if held.is_empty() {
            "finished"
        } else {
            "running"
        },
    };
    let clear_maintenance = arm_maintenance && !leave_maintenance;
    let pace = pace_for(&state.config.eve_revoke_url);
    if inline {
        drive_ccp(state.clone(), job_id, actor, held, pace, clear_maintenance).await;
    } else if !held.is_empty() {
        let state = state.clone();
        tokio::spawn(async move {
            drive_ccp(state, job_id, actor, held, pace, clear_maintenance).await;
        });
    } else if clear_maintenance {
        let _ = clear_maintenance_now(state).await;
    }
    Ok(accepted)
}

/// Tokens for one account, decrypted before a ban wipes them. The caller commits the ban,
/// then [`drive_ccp`].
pub(crate) async fn decrypt_for_ban(
    state: &AppState,
    account: Uuid,
) -> Result<Vec<Held>, sqlx::Error> {
    decrypt_all(state, Some(account)).await
}

/// Job row for a ban, written in the same transaction as the wipe. A crash after commit
/// still leaves a `running` row for startup to mark `interrupted`.
pub(crate) async fn insert_ban_job(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: Uuid,
    account: Uuid,
    total: i32,
) -> Result<Uuid, sqlx::Error> {
    let job_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO emergency_revoke_jobs (id, actor_account_id, scope_account_id, total, status)
         VALUES ($1, $2, $3, $4, 'running')",
    )
    .bind(job_id)
    .bind(actor)
    .bind(account)
    .bind(total)
    .execute(&mut **tx)
    .await?;
    Ok(job_id)
}

pub(crate) fn spawn_ban_ccp(state: &AppState, actor: Uuid, job_id: Uuid, held: Vec<Held>) {
    if held.is_empty() {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        drive_ccp(state, job_id, actor, held, Pace::production(), false).await;
    });
}

/// In-memory maintenance flag for the duration of [`execute`]'s transaction.
struct MaintenanceGate<'a> {
    flag: &'a std::sync::atomic::AtomicBool,
    /// Previous value. Restored on drop unless [`MaintenanceGate::keep`] ran.
    previous: Option<bool>,
}

impl<'a> MaintenanceGate<'a> {
    fn arm(flag: &'a std::sync::atomic::AtomicBool, arm: bool) -> Self {
        if !arm {
            return Self {
                flag,
                previous: None,
            };
        }
        let previous = flag.swap(true, Ordering::Relaxed);
        Self {
            flag,
            previous: Some(previous),
        }
    }

    fn keep(&mut self) {
        self.previous = None;
    }
}

impl Drop for MaintenanceGate<'_> {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            self.flag.store(previous, Ordering::Relaxed);
        }
    }
}

async fn decrypt_all(state: &AppState, scope: Option<Uuid>) -> Result<Vec<Held>, sqlx::Error> {
    let sealed: Vec<Sealed> = sqlx::query_as(
        "SELECT t.character_id, c.account_id, t.key_version,
                t.encrypted_refresh_token AS ciphertext, t.nonce
         FROM esi_tokens t
         JOIN characters c USING (character_id)
         WHERE octet_length(t.encrypted_refresh_token) > 1
           AND ($1::uuid IS NULL OR c.account_id = $1)
         ORDER BY t.character_id",
    )
    .bind(scope)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::with_capacity(sealed.len());
    for row in sealed {
        let token = state
            .vault
            .decrypt(
                row.key_version,
                &row.ciphertext,
                &row.nonce,
                &vault::esi_token_aad(row.character_id),
            )
            .ok();
        out.push(Held {
            character_id: row.character_id,
            account_id: row.account_id,
            token,
        });
    }
    Ok(out)
}

async fn drive_ccp(
    state: AppState,
    job_id: Uuid,
    actor: Uuid,
    held: Vec<Held>,
    pace: Pace,
    clear_maintenance: bool,
) {
    let mut next_ok = Instant::now();
    for row in held {
        let error = match row.token {
            None => Some("stored token can't be opened; CCP was not called".to_string()),
            Some(token) => {
                let wait = next_ok.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                let result = revoke_one(
                    &state.http,
                    &state.config.eve_revoke_url,
                    &state.config.eve_client_id,
                    state.config.eve_client_secret.as_deref(),
                    &token,
                    &pace,
                )
                .await;
                next_ok = Instant::now() + pace.gap;
                result.err()
            }
        };
        let failed = error.is_some();
        if let Err(e) = sqlx::query(
            "UPDATE emergency_revoke_jobs
             SET done = done + 1, failed = failed + $2,
                 status = CASE WHEN done + 1 >= total THEN 'finished' ELSE status END,
                 finished_at = CASE WHEN done + 1 >= total THEN NOW() ELSE finished_at END
             WHERE id = $1",
        )
        .bind(job_id)
        .bind(i32::from(failed))
        .execute(&state.db)
        .await
        {
            tracing::error!(error = %e, %job_id, "CCP progress was not saved");
        }
        if let Err(e) = record_character(
            &state,
            actor,
            row.character_id,
            row.account_id,
            error.as_deref(),
        )
        .await
        {
            tracing::error!(error = %e, character_id = row.character_id, "per-character revoke audit failed");
        }
    }
    if clear_maintenance && let Err(e) = clear_maintenance_now(&state).await {
        tracing::error!(error = %e, "maintenance was not turned off after the CCP loop");
    }
}

async fn record_character(
    state: &AppState,
    actor: Uuid,
    character_id: i64,
    account_id: Uuid,
    error: Option<&str>,
) -> Result<(), sqlx::Error> {
    let mut tx = state.db.begin().await?;
    let result = audit(
        &mut tx,
        actor,
        None,
        "emergency.character_revoked",
        "character",
        character_id,
        serde_json::json!({
            "account_id": account_id,
            "ccp": if error.is_none() { "revoked" } else { "failed" },
            "error": error,
        }),
    )
    .await;
    if result.is_err() {
        tracing::error!(character_id, "per-character audit insert failed");
        let _ = tx.rollback().await;
        return Ok(());
    }
    tx.commit().await
}

async fn clear_maintenance_now(state: &AppState) -> Result<(), sqlx::Error> {
    let mut tx = state.db.begin().await?;
    set_maintenance_tx(&mut tx, false).await?;
    tx.commit().await?;
    state.maintenance.store(false, Ordering::Relaxed);
    Ok(())
}

/// Jobs still marked running when the process starts cannot continue: the refresh tokens
/// were only in memory. Mark them so the page does not claim CCP is still being called.
pub async fn interrupt_running(db: &sqlx::PgPool) {
    if let Err(e) = sqlx::query(
        "UPDATE emergency_revoke_jobs SET status = 'interrupted', finished_at = COALESCE(finished_at, NOW())
         WHERE status = 'running'",
    )
    .execute(db)
    .await
    {
        tracing::error!(error = %e, "running ESI revoke jobs were not marked interrupted");
    }
}

async fn audit_in_savepoint(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: Uuid,
    ip: Option<IpAddr>,
    action: &str,
    target_type: &str,
    target_id: &str,
    metadata: serde_json::Value,
) -> Result<(), AdminError> {
    sqlx::query("SAVEPOINT emergency_audit")
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    match audit(tx, actor, ip, action, target_type, target_id, metadata).await {
        Ok(()) => {
            sqlx::query("RELEASE SAVEPOINT emergency_audit")
                .execute(&mut **tx)
                .await
                .map_err(db_error)?;
            Ok(())
        }
        Err(e) => {
            let _ = sqlx::query("ROLLBACK TO SAVEPOINT emergency_audit")
                .execute(&mut **tx)
                .await;
            Err(e)
        }
    }
}

/// During maintenance, only a superadmin or a holder of `admin.emergency.revoke` may finish
/// sign-in. Anyone else is refused before a token or a session is written.
pub async fn reject_maintenance_sign_in(
    state: &AppState,
    character_id: i64,
) -> Result<(), (StatusCode, String)> {
    if !state.maintenance.load(Ordering::Relaxed) {
        return Ok(());
    }
    match may_sign_in_during_maintenance(&state.db, character_id).await {
        Ok(true) => Ok(()),
        Ok(false) => Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Sovrel is in maintenance mode".into(),
        )),
        Err(e) => {
            tracing::error!(error = %e, "maintenance sign-in check failed closed");
            Err((
                StatusCode::SERVICE_UNAVAILABLE,
                "Sovrel is in maintenance mode".into(),
            ))
        }
    }
}

pub async fn may_sign_in_during_maintenance(
    db: &sqlx::PgPool,
    character_id: i64,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT a.is_superadmin OR EXISTS (
             SELECT 1 FROM state_permissions sp
             WHERE sp.state_id = a.state_id AND sp.permission_code = $2
         ) OR EXISTS (
             SELECT 1 FROM group_permissions gp
             JOIN group_memberships gm ON gm.group_id = gp.group_id
             WHERE gm.account_id = a.id AND gp.permission_code = $2
         )
         FROM characters c JOIN accounts a ON a.id = c.account_id
         WHERE c.character_id = $1",
    )
    .bind(character_id)
    .bind(PERMISSION)
    .fetch_optional(db)
    .await
    .map(|v| v.unwrap_or(false))
}

#[derive(sqlx::FromRow)]
struct Sealed {
    character_id: i64,
    account_id: Uuid,
    key_version: i16,
    ciphertext: Vec<u8>,
    nonce: Vec<u8>,
}

async fn revoke_one(
    http: &reqwest::Client,
    endpoint: &str,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
    pace: &Pace,
) -> Result<(), String> {
    let mut attempt = 0u32;
    let max = pace.attempts.max(1);
    loop {
        attempt += 1;
        let sent =
            sso::token_revoke_request(http, endpoint, client_id, client_secret, refresh_token)
                .send()
                .await;
        let response = match sent {
            Ok(response) => response,
            Err(e) => {
                if attempt >= max {
                    return Err(format!("could not reach EVE SSO: {}", e.without_url()));
                }
                tokio::time::sleep(pace.backoff.saturating_mul(attempt)).await;
                continue;
            }
        };
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        if status.as_u16() == 400 {
            let body = response.text().await.unwrap_or_default();
            if body.contains("invalid_token") || body.contains("invalid_grant") {
                return Ok(());
            }
            return Err("EVE SSO rejected the revoke request".into());
        }
        // A bad client id or secret will not start working on the next token.
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err(format!(
                "EVE SSO rejected the application ({})",
                status.as_u16()
            ));
        }
        if attempt >= max {
            return Err(format!("EVE SSO returned {}", status.as_u16()));
        }
        let retry_after = response
            .headers()
            .get(axum::http::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(pace.backoff.saturating_mul(attempt));
        tokio::time::sleep(retry_after.min(Duration::from_secs(30))).await;
    }
}

pub(crate) async fn wipe_scope(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    let n = sqlx::query(
        "UPDATE esi_tokens t SET status = 'revoked', last_error = 'emergency revoke',
                encrypted_refresh_token = decode('00', 'hex'), nonce = decode('00', 'hex'),
                updated_at = NOW()
         FROM characters c
         WHERE t.character_id = c.character_id
           AND octet_length(t.encrypted_refresh_token) > 1
           AND ($1::uuid IS NULL OR c.account_id = $1)",
    )
    .bind(scope)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok(n)
}

async fn delete_sessions(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    let n = sqlx::query("DELETE FROM sessions WHERE ($1::uuid IS NULL OR account_id = $1)")
        .bind(scope)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    Ok(n)
}

pub(crate) async fn revoke_oidc_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: Option<Uuid>,
) -> Result<(u64, u64), sqlx::Error> {
    revoke_oidc(tx, scope).await
}

async fn revoke_oidc(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: Option<Uuid>,
) -> Result<(u64, u64), sqlx::Error> {
    let access = sqlx::query(
        "UPDATE oidc_access_tokens SET revoked_at = COALESCE(revoked_at, NOW())
         WHERE revoked_at IS NULL AND ($1::uuid IS NULL OR account_id = $1)",
    )
    .bind(scope)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    let refresh = sqlx::query(
        "UPDATE oidc_refresh_tokens SET revoked_at = COALESCE(revoked_at, NOW())
         WHERE revoked_at IS NULL AND ($1::uuid IS NULL OR account_id = $1)",
    )
    .bind(scope)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    Ok((access, refresh))
}

pub(crate) async fn set_maintenance_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    enabled: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO system_config (key, value, is_secret) VALUES ($1, $2, FALSE)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, is_secret = FALSE, updated_at = NOW()",
    )
    .bind(MAINTENANCE_KEY)
    .bind(serde_json::json!({ "enabled": enabled }))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub async fn read_maintenance(db: &sqlx::PgPool) -> Result<bool, sqlx::Error> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(MAINTENANCE_KEY)
            .fetch_optional(db)
            .await?;
    Ok(value
        .and_then(|v| v.get("enabled").and_then(|e| e.as_bool()))
        .unwrap_or(false))
}

/// While maintenance is on, pilots cannot use the API. Sign-in, health, the IT page and the emergency
/// actions stay available so a superadmin can get back in and turn it off.
pub async fn gate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !state.maintenance.load(Ordering::Relaxed) {
        return next.run(request).await;
    }
    let path = request.uri().path();
    if open_during_maintenance(path) {
        return next.run(request).await;
    }
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "Sovrel is in maintenance mode",
    )
        .into_response()
}

pub fn open_during_maintenance(path: &str) -> bool {
    path == "/api/v1/health"
        || path == "/api/v1/me"
        || path.starts_with("/api/v1/admin/emergency")
        || crate::it::open_during_maintenance(path)
        || (path.starts_with("/api/v1/admin/users/") && path.ends_with("/revoke-esi"))
        || path == "/sso"
        || path.starts_with("/sso/")
        || !(path.starts_with("/api/")
            || path.starts_with("/oauth/")
            || path.starts_with("/ext/")
            || path.starts_with("/discord/")
            || path.starts_with("/.well-known/"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[tokio::test]
    async fn maintenance_callback_allows_only_emergency_holders() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        let admin = insert_account(&db).await;
        sqlx::query("UPDATE accounts SET is_superadmin = TRUE WHERE id = $1")
            .bind(admin)
            .execute(&db)
            .await
            .unwrap();
        let member = insert_account(&db).await;
        let holder = insert_account(&db).await;
        let cid = 2_160_000_000 + rand::random::<u32>() as i64;
        insert_character(&db, cid, admin, "Maint Admin").await;
        insert_character(&db, cid + 1, member, "Maint Member").await;
        insert_character(&db, cid + 2, holder, "Maint Holder").await;
        let state_id: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Emergency', $2) RETURNING id",
        )
        .bind(format!("emerg-{}", &holder.to_string()[..8]))
        .bind(80_000 + (rand::random::<i32>() % 10_000))
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO state_permissions (state_id, permission_code) VALUES ($1, $2)")
            .bind(state_id)
            .bind(PERMISSION)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE accounts SET state_id = $2 WHERE id = $1")
            .bind(holder)
            .bind(state_id)
            .execute(&db)
            .await
            .unwrap();
        assert!(may_sign_in_during_maintenance(&db, cid).await.unwrap());
        assert!(!may_sign_in_during_maintenance(&db, cid + 1).await.unwrap());
        assert!(may_sign_in_during_maintenance(&db, cid + 2).await.unwrap());
        assert!(!may_sign_in_during_maintenance(&db, cid + 9).await.unwrap());
        // The callback calls this before it writes a token or a session.
        let vault = vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let app = test_state(db.clone(), vault, "http://127.0.0.1/revoke".into()).await;
        app.maintenance.store(true, Ordering::Relaxed);
        let refused = reject_maintenance_sign_in(&app, cid + 1).await.unwrap_err();
        assert_eq!(refused.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(reject_maintenance_sign_in(&app, cid).await.is_ok());
        assert!(reject_maintenance_sign_in(&app, cid + 2).await.is_ok());
        let stored_tokens: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM esi_tokens WHERE character_id = $1")
                .bind(cid + 1)
                .fetch_one(&db)
                .await
                .unwrap();
        let stored_sessions: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE account_id = $1")
                .bind(member)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            stored_tokens, 0,
            "a refused callback stores no refresh token"
        );
        assert_eq!(stored_sessions, 0, "a refused callback stores no session");
        app.maintenance.store(false, Ordering::Relaxed);
        assert!(reject_maintenance_sign_in(&app, cid + 1).await.is_ok());
        sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
            .bind(vec![admin, member, holder])
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM states WHERE id = $1")
            .bind(state_id)
            .execute(&db)
            .await
            .unwrap();
    }

    #[test]
    fn maintenance_gate_restores_unless_the_kill_commits() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        {
            let mut gate = MaintenanceGate::arm(&flag, true);
            assert!(flag.load(Ordering::Relaxed));
            gate.keep();
        }
        assert!(
            flag.load(Ordering::Relaxed),
            "a committed kill leaves the gate on"
        );
        {
            let _gate = MaintenanceGate::arm(&flag, true);
        }
        assert!(
            flag.load(Ordering::Relaxed),
            "a failed kill does not turn off a gate that was already on"
        );
        flag.store(false, Ordering::Relaxed);
        {
            let _gate = MaintenanceGate::arm(&flag, true);
            assert!(flag.load(Ordering::Relaxed));
        }
        assert!(
            !flag.load(Ordering::Relaxed),
            "a failed kill clears a gate this call turned on"
        );
        {
            let _gate = MaintenanceGate::arm(&flag, false);
        }
        assert!(!flag.load(Ordering::Relaxed));
    }

    #[tokio::test]
    async fn failed_mass_revoke_does_not_leave_the_maintenance_gate_on() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        let vault = vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let account = insert_account(&db).await;
        let state = test_state(db.clone(), vault, "http://127.0.0.1/revoke".into()).await;
        // The actor is not an account, so the job insert fails and the transaction rolls back.
        let failed = execute(
            &state,
            Uuid::new_v4(),
            None,
            Some(account),
            true,
            true,
            true,
        )
        .await;
        assert!(failed.is_err());
        assert!(!state.maintenance.load(Ordering::Relaxed));
        assert!(!read_maintenance(&db).await.unwrap());
        state.maintenance.store(true, Ordering::Relaxed);
        let failed_again = execute(
            &state,
            Uuid::new_v4(),
            None,
            Some(account),
            true,
            true,
            true,
        )
        .await;
        assert!(failed_again.is_err());
        assert!(state.maintenance.load(Ordering::Relaxed));
        assert!(!read_maintenance(&db).await.unwrap());
        state.maintenance.store(false, Ordering::Relaxed);
        let accepted = execute(&state, account, None, Some(account), true, true, true)
            .await
            .unwrap();
        assert!(accepted.maintenance);
        assert!(state.maintenance.load(Ordering::Relaxed));
        assert!(read_maintenance(&db).await.unwrap());
        sqlx::query("DELETE FROM system_config WHERE key = $1")
            .bind(MAINTENANCE_KEY)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM emergency_revoke_jobs WHERE actor_account_id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
    }

    #[test]
    fn phrases_are_exact() {
        assert!(phrase_ok("  REVOKE ALL ESI GRANTS\n", MASS_PHRASE));
        assert!(!phrase_ok("revoke all esi grants", MASS_PHRASE));
        assert!(!phrase_ok("REVOKE ESI GRANTS", MASS_PHRASE));
        assert!(phrase_ok("REVOKE ESI GRANTS", ACCOUNT_PHRASE));
    }

    #[test]
    fn maintenance_allows_sign_in_and_the_kill_switch_only() {
        assert!(open_during_maintenance("/api/v1/health"));
        assert!(open_during_maintenance("/api/v1/me"));
        assert!(open_during_maintenance("/api/v1/admin/emergency"));
        assert!(open_during_maintenance(
            "/api/v1/admin/users/00000000-0000-0000-0000-000000000001/revoke-esi"
        ));
        assert!(open_during_maintenance("/sso/login"));
        assert!(open_during_maintenance("/admin/emergency"));
        assert!(!open_during_maintenance("/api/v1/accounts/x/mail"));
        assert!(!open_during_maintenance("/oauth/token"));
        // The IT page and its maintenance switch stay open; its other actions don't.
        assert!(open_during_maintenance("/api/v1/admin/it/maintenance"));
        assert!(!open_during_maintenance("/api/v1/admin/it/jobs/1/retry"));
        assert!(!open_during_maintenance("/discord/callback"));
        assert!(!open_during_maintenance(
            "/.well-known/openid-configuration"
        ));
    }

    #[tokio::test]
    async fn revoke_retries_429_and_sends_the_refresh_token_once_it_succeeds() {
        use std::sync::{Arc, Mutex};
        let seen: Arc<Mutex<Vec<(u16, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let hits = Arc::clone(&seen);
        let app = Router::new().route(
            "/revoke",
            post({
                let hits = Arc::clone(&hits);
                move |headers: HeaderMap, body: String| {
                    let hits = Arc::clone(&hits);
                    async move {
                        let n = {
                            let mut g = hits.lock().unwrap();
                            g.push((
                                0,
                                format!(
                                    "{}|{}",
                                    headers
                                        .get(axum::http::header::AUTHORIZATION)
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or(""),
                                    body
                                ),
                            ));
                            g.len()
                        };
                        if n == 1 {
                            (
                                StatusCode::TOO_MANY_REQUESTS,
                                [("retry-after", "0")],
                                "slow",
                            )
                                .into_response()
                        } else {
                            StatusCode::OK.into_response()
                        }
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = reqwest::Client::new();
        revoke_one(
            &http,
            &format!("http://{addr}/revoke"),
            "client",
            Some("secret"),
            "refresh-token-value",
            &Pace {
                gap: Duration::ZERO,
                attempts: 3,
                backoff: Duration::ZERO,
            },
        )
        .await
        .unwrap();
        let got = seen.lock().unwrap().clone();
        assert_eq!(got.len(), 2, "a 429 is retried");
        assert!(
            got[1].1.contains("refresh-token-value"),
            "the refresh token is posted to CCP"
        );
        assert!(
            got[1].1.starts_with("Basic "),
            "a confidential client uses HTTP Basic, got {}",
            got[1].1
        );
        assert!(!got[1].1.contains("client_id=client"));
    }

    #[tokio::test]
    async fn stored_grants_are_revoked_wiped_and_scoped_to_one_account() {
        let url = match std::env::var("DATABASE_URL") {
            Ok(url) => url,
            Err(_) => {
                eprintln!("DATABASE_URL not set; skipping");
                return;
            }
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.expect("connect");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("migrate");

        let hits: std::sync::Arc<std::sync::Mutex<Vec<String>>> =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = std::sync::Arc::clone(&hits);
        let app = Router::new().route(
            "/v2/oauth/revoke",
            post(move |body: String| {
                let recorded = std::sync::Arc::clone(&recorded);
                async move {
                    recorded.lock().unwrap().push(body);
                    StatusCode::OK
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let vault = vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let a = insert_account(&db).await;
        let b = insert_account(&db).await;
        let char_a = 2_140_000_000 + rand::random::<u32>() as i64;
        let char_b = char_a + 1;
        insert_character(&db, char_a, a, "Demo Revoke").await;
        insert_character(&db, char_b, b, "Demo Other").await;
        seal(&db, &vault, char_a, "refresh-a").await;
        seal(&db, &vault, char_b, "refresh-b").await;
        let hash_a: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        let hash_b: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        sqlx::query(
            "INSERT INTO sessions (account_id, token_hash, expires_at) VALUES ($1, $2, NOW() + INTERVAL '1 day'), ($3, $4, NOW() + INTERVAL '1 day')",
        )
        .bind(a)
        .bind(&hash_a)
        .bind(b)
        .bind(&hash_b)
        .execute(&db)
        .await
        .unwrap();
        let client: Uuid = sqlx::query_scalar(
            "INSERT INTO oidc_clients (client_id, name, kind, redirect_uris, allowed_scopes)
             VALUES ($1, 'Demo', 'public', '{https://example.com/cb}', '{openid}') RETURNING id",
        )
        .bind(format!("demo-{char_a}"))
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO oidc_access_tokens (token_hash, client_id, account_id, scopes, expires_at)
             VALUES ($1, $2, $3, '{openid}', NOW() + INTERVAL '1 hour')",
        )
        .bind((0..32).map(|_| rand::random::<u8>()).collect::<Vec<u8>>())
        .bind(client)
        .bind(a)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO oidc_refresh_tokens (family_id, token_hash, client_id, account_id, scopes, expires_at)
             VALUES (gen_random_uuid(), $1, $2, $3, '{openid}', NOW() + INTERVAL '1 day')",
        )
        .bind((0..32).map(|_| rand::random::<u8>()).collect::<Vec<u8>>())
        .bind(client)
        .bind(a)
        .execute(&db)
        .await
        .unwrap();

        let endpoint = format!("http://{addr}/v2/oauth/revoke");
        let state = test_state(db.clone(), vault, endpoint).await;
        let accepted = execute(&state, a, None, Some(a), false, false, true)
            .await
            .unwrap();
        assert_eq!(accepted.sessions, 1);
        assert_eq!(accepted.oidc_access, 1);
        assert_eq!(accepted.oidc_refresh, 1);
        assert_eq!(accepted.wiped, 1);
        let bodies = hits.lock().unwrap().clone();
        assert!(
            bodies
                .iter()
                .any(|b| b.contains("refresh-a") && b.contains("client_id=eve-client")),
            "execute posts the refresh token to the revoke URL: {bodies:?}"
        );
        assert!(
            !bodies.iter().any(|b| b.contains("refresh-b")),
            "the other pilot's token is not sent"
        );
        let job: (i32, i32, String) =
            sqlx::query_as("SELECT done, failed, status FROM emergency_revoke_jobs WHERE id = $1")
                .bind(accepted.job_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(job, (1, 0, "finished".into()));
        let left: String = sqlx::query_scalar(
            "SELECT encode(encrypted_refresh_token, 'hex') FROM esi_tokens WHERE character_id = $1",
        )
        .bind(char_a)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(left, "00");
        let other: i32 = sqlx::query_scalar(
            "SELECT octet_length(encrypted_refresh_token) FROM esi_tokens WHERE character_id = $1",
        )
        .bind(char_b)
        .fetch_one(&db)
        .await
        .unwrap();
        assert!(other > 1, "the other pilot's ciphertext stays");
        let other_session: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE account_id = $1")
                .bind(b)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(other_session, 1);
        // Nothing left to send: the job is finished in the same transaction, not left running.
        let empty = execute(&state, a, None, Some(a), false, false, true)
            .await
            .unwrap();
        assert_eq!(empty.characters, 0);
        assert_eq!(empty.status, "finished");
        let empty_status: String =
            sqlx::query_scalar("SELECT status FROM emergency_revoke_jobs WHERE id = $1")
                .bind(empty.job_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(empty_status, "finished");

        sqlx::query("DELETE FROM oidc_clients WHERE id = $1")
            .bind(client)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
            .bind(vec![a, b])
            .execute(&db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn local_kill_commits_when_the_summary_audit_fails() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let _lock = crate::exclusive_db_test(&url).await;
        let db = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        sqlx::query(
            "CREATE OR REPLACE FUNCTION test_block_emergency_audit() RETURNS trigger
             LANGUAGE plpgsql AS $$
             BEGIN
               IF NEW.action = 'emergency.revoke' THEN
                 RAISE EXCEPTION 'audit blocked';
               END IF;
               RETURN NEW;
             END $$",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TRIGGER test_block_emergency_audit BEFORE INSERT ON audit_logs
             FOR EACH ROW EXECUTE FUNCTION test_block_emergency_audit()",
        )
        .execute(&db)
        .await
        .unwrap();

        let vault = vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let account = insert_account(&db).await;
        let character = 2_150_000_000 + rand::random::<u32>() as i64;
        insert_character(&db, character, account, "Audit Fail").await;
        seal(&db, &vault, character, "refresh-audit").await;
        let hash: Vec<u8> = (0..32).map(|_| rand::random::<u8>()).collect();
        sqlx::query(
            "INSERT INTO sessions (account_id, token_hash, expires_at) VALUES ($1, $2, NOW() + INTERVAL '1 day')",
        )
        .bind(account)
        .bind(&hash)
        .execute(&db)
        .await
        .unwrap();
        let state = test_state(db.clone(), vault, "http://127.0.0.1:9/revoke".into()).await;
        let outcome = execute(&state, account, None, Some(account), false, false, true).await;
        sqlx::query("DROP TRIGGER IF EXISTS test_block_emergency_audit ON audit_logs")
            .execute(&db)
            .await
            .unwrap();
        let accepted =
            outcome.expect("the kill commits even though the summary audit was rejected");
        assert!(accepted.wiped >= 1);
        assert_eq!(accepted.sessions, 1);
        let left: String = sqlx::query_scalar(
            "SELECT encode(encrypted_refresh_token, 'hex') FROM esi_tokens WHERE character_id = $1",
        )
        .bind(character)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(left, "00");
        let sessions: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sessions WHERE account_id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(sessions, 0);
        let summary: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE action = 'emergency.revoke' AND metadata->>'job_id' = $1",
        )
        .bind(accepted.job_id.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(
            summary, 0,
            "the rejected summary row is not left half-written"
        );
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
    }

    pub(crate) async fn test_state(
        db: sqlx::PgPool,
        vault: vault::TokenVault,
        revoke_url: String,
    ) -> crate::AppState {
        use std::sync::{Arc, atomic::AtomicBool};
        let http = reqwest::Client::new();
        let config = Arc::new(crate::config::AppConfig {
            bind_addr: "127.0.0.1:8080".into(),
            public_url: "http://localhost:8080".into(),
            source_url: "https://example.com/src".into(),
            database_url: "postgres://unused".into(),
            database_migrate_url: None,
            eve_client_id: "eve-client".into(),
            eve_client_secret: None,
            vault_master_keys: "1:00".into(),
            trust_cloudflare_ips: false,
            trusted_proxies: vec!["127.0.0.1/32".into()],
            cf_header_peers: vec![],
            hsts_include_subdomains: false,
            consent_policy_version: "2".into(),
            discord: None,
            affiliation_interval_mins: 60,
            tunnel_external: false,
            tunnel_origin: None,
            oidc_authorize_per_minute: 30,
            oidc_token_per_minute: 30,
            oidc_token_ip_per_minute: 30,
            oidc_jwks_per_minute: 30,
            eve_revoke_url: revoke_url,
            telemetry_url: None,
            update_check: false,
        });
        let limiter = esi_engine::rate_limit::RateLimitTracker::default();
        let vault = Arc::new(vault);
        crate::AppState {
            names: esi_engine::names::NameResolver::new(http.clone(), db.clone(), limiter.clone()),
            esi: esi_engine::client::EsiClient::new(db.clone(), "Sovrel-test", None)
                .unwrap()
                .with_limiter(limiter.clone()),
            esi_limiter: limiter,
            lookup_throttle: Arc::new(crate::throttle::AccountThrottle::new(10)),
            sign_in_throttle: Arc::new(crate::throttle::OptionalIpThrottle::new(10)),
            oidc_authorize_throttle: Arc::new(crate::throttle::OptionalIpThrottle::new(10)),
            oidc_token_throttle: Arc::new(crate::throttle::Throttle::new(10)),
            oidc_token_ip_throttle: Arc::new(crate::throttle::OptionalIpThrottle::new(10)),
            oidc_jwks_throttle: Arc::new(crate::throttle::OptionalIpThrottle::new(10)),
            oidc_userinfo_throttle: Arc::new(crate::throttle::OptionalIpThrottle::new(10)),
            mail_read_throttle: Arc::new(crate::throttle::AccountThrottle::new(10)),
            esi_loan_cache: Arc::new(crate::oidc::LoanCache::default()),
            token_cache: Arc::default(),
            db,
            config,
            vault: Arc::clone(&vault),
            http,
            proxy_trust: Arc::new(
                crate::client_ip::ProxyTrust::new(&["127.0.0.1/32".into()], false, &[]).unwrap(),
            ),
            jwks: Arc::new(crate::sso::JwksCache::new()),
            cookie_key: axum_extra::extract::cookie::Key::from(
                &vault.derive_subkey("cookie-private")[..],
            ),
            maintenance: Arc::new(AtomicBool::new(false)),
        }
    }

    async fn insert_account(db: &sqlx::PgPool) -> Uuid {
        sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(db)
            .await
            .unwrap()
    }

    async fn insert_character(db: &sqlx::PgPool, id: i64, account: Uuid, name: &str) {
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
             VALUES ($1, $2, $3, $4, TRUE, 1000001)",
        )
        .bind(id)
        .bind(account)
        .bind(name)
        .bind(format!("hash-{id}"))
        .execute(db)
        .await
        .unwrap();
    }

    async fn seal(db: &sqlx::PgPool, vault: &vault::TokenVault, id: i64, token: &str) {
        let sealed = vault.encrypt(token, &vault::esi_token_aad(id)).unwrap();
        sqlx::query(
            "INSERT INTO esi_tokens (character_id, key_version, encrypted_refresh_token, nonce, granted_scopes, status)
             VALUES ($1, $2, $3, $4, '{publicData}', 'valid')",
        )
        .bind(id)
        .bind(sealed.key_version)
        .bind(&sealed.ciphertext)
        .bind(&sealed.nonce)
        .execute(db)
        .await
        .unwrap();
    }
}
