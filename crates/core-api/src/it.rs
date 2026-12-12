// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The IT page (`docs/design/it-operations.md`). It reads how the install is doing and keeps a
//! few low-risk actions: retry a failed job, check the EVE static data now, re-check everyone's
//! Discord roles, and maintenance mode. Restore, export and updates are host commands, never
//! web buttons.

use crate::{
    AppState,
    admin::{AdminError, audit, conflict, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock, atomic::Ordering};
use tokio::sync::Notify;

/// Reading the page, as System Health always was.
pub const VIEW: &str = "admin.system.view";
pub const RETRY_JOB: &str = "it.retry_job";
pub const TRIGGER_SDE_IMPORT: &str = "it.trigger_sde_import";
pub const TRIGGER_DISCORD_SYNC: &str = "it.trigger_discord_sync";
pub const MAINTENANCE_MODE: &str = "it.maintenance_mode";

/// Failed jobs listed on the page, newest first. The count covers all of them.
const FAILED_SHOWN: i64 = 50;
/// A job's last error is cut to this many characters on the page.
const ERROR_SHOWN: usize = 500;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/it", get(overview))
        .route("/admin/it/jobs/{id}/retry", post(retry_job))
        .route("/admin/it/sde-import", post(sde_import))
        .route("/admin/it/discord-sync", post(discord_sync))
        .route("/admin/it/maintenance", put(maintenance))
}

/// The IT page paths that stay open in maintenance mode: the page itself and the switch that
/// turns maintenance off. Its other actions wait until maintenance is off.
pub fn open_during_maintenance(path: &str) -> bool {
    path == "/api/v1/admin/health"
        || path == "/api/v1/admin/it"
        || path == "/api/v1/admin/it/maintenance"
}

// ---------------------------------------------------------------------------
// The EVE static data check
// ---------------------------------------------------------------------------

/// The SDE loop's last run, kept in memory: one process runs the loop.
#[derive(Serialize, Clone, Default)]
pub struct SdeStatus {
    /// A check is running now.
    running: bool,
    /// Someone asked for a check that hasn't started yet.
    requested: bool,
    last_check_at: Option<DateTime<Utc>>,
    /// Whether the last check worked; `None` before the first one finishes.
    last_ok: Option<bool>,
    /// The last check imported a new release.
    last_imported: bool,
    last_error: Option<String>,
}

fn sde_status() -> &'static Mutex<SdeStatus> {
    static STATUS: OnceLock<Mutex<SdeStatus>> = OnceLock::new();
    STATUS.get_or_init(Mutex::default)
}

/// Wakes the SDE loop early. A wake-up sent while the loop is busy is kept for its next wait.
pub fn sde_wake() -> &'static Notify {
    static WAKE: OnceLock<Notify> = OnceLock::new();
    WAKE.get_or_init(Notify::new)
}

/// Called by the SDE loop as a check starts.
pub fn sde_started() {
    let mut s = sde_status().lock().unwrap_or_else(|e| e.into_inner());
    s.running = true;
    s.requested = false;
}

/// Called by the SDE loop as a check ends: `Ok(true)` when it imported a new release.
pub fn sde_finished(result: Result<bool, String>) {
    let mut s = sde_status().lock().unwrap_or_else(|e| e.into_inner());
    s.running = false;
    s.last_check_at = Some(Utc::now());
    match result {
        Ok(imported) => {
            s.last_ok = Some(true);
            s.last_imported = imported;
            s.last_error = None;
        }
        Err(e) => {
            s.last_ok = Some(false);
            s.last_imported = false;
            s.last_error = Some(shorten(&e));
        }
    }
}

// ---------------------------------------------------------------------------
// GET /admin/it
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Overview {
    /// The newest migration applied to the database.
    schema_version: Option<i64>,
    maintenance: bool,
    discord_configured: bool,
    sde: SdeStatus,
    queues: Vec<QueueRow>,
    failed: Vec<FailedJob>,
    failed_total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct QueueRow {
    queue: String,
    /// Waiting to start, including jobs waiting to try again.
    waiting: i64,
    /// Of those waiting, the ones whose last attempt failed.
    retrying: i64,
    running: i64,
    /// Out of attempts. Kept a week, then deleted.
    failed: i64,
    next_run_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct FailedJob {
    id: i64,
    queue: String,
    attempts: i16,
    max_attempts: i16,
    last_error: Option<String>,
    failed_at: Option<DateTime<Utc>>,
}

async fn overview(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Overview>, AdminError> {
    require(&account, VIEW)?;
    let schema_version: Option<i64> =
        sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations WHERE success")
            .fetch_one(&state.db)
            .await
            .unwrap_or(None);
    let queues: Vec<QueueRow> = sqlx::query_as(
        "SELECT queue,
                COUNT(*) FILTER (WHERE failed_at IS NULL AND locked_at IS NULL) AS waiting,
                COUNT(*) FILTER (WHERE failed_at IS NULL AND locked_at IS NULL
                                 AND last_error IS NOT NULL) AS retrying,
                COUNT(*) FILTER (WHERE failed_at IS NULL AND locked_at IS NOT NULL) AS running,
                COUNT(*) FILTER (WHERE failed_at IS NOT NULL) AS failed,
                MIN(run_at) FILTER (WHERE failed_at IS NULL AND locked_at IS NULL) AS next_run_at
         FROM background_jobs
         GROUP BY queue
         ORDER BY queue",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut failed: Vec<FailedJob> = sqlx::query_as(
        "SELECT id, queue, attempts, max_attempts, last_error, failed_at
         FROM background_jobs
         WHERE failed_at IS NOT NULL
         ORDER BY failed_at DESC, id DESC
         LIMIT $1",
    )
    .bind(FAILED_SHOWN)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    for job in &mut failed {
        job.last_error = job.last_error.as_deref().map(shorten);
    }
    let failed_total = queues.iter().map(|q| q.failed).sum();
    let sde = sde_status()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    Ok(Json(Overview {
        schema_version,
        maintenance: state.maintenance.load(Ordering::Relaxed),
        discord_configured: state.config.discord.is_some(),
        sde,
        queues,
        failed,
        failed_total,
    }))
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

/// POST /admin/it/jobs/{id}/retry: a failed job gets its attempts back and runs now.
async fn retry_job(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<StatusCode, AdminError> {
    act(&state, &account, &headers, RETRY_JOB)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let queue: Option<String> = sqlx::query_scalar(
        "UPDATE background_jobs
         SET failed_at = NULL, locked_at = NULL, attempts = 0, last_error = NULL, run_at = NOW()
         WHERE id = $1 AND failed_at IS NOT NULL
         RETURNING queue",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(queue) = queue else {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM background_jobs WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        return Err(if exists {
            conflict("That job hasn't failed: it is waiting or running")
        } else {
            not_found("Job")
        });
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        "it.job_retried",
        "background_job",
        id,
        serde_json::json!({ "queue": queue }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /admin/it/sde-import: the SDE loop checks for a new release now instead of at its
/// next six-hourly check.
async fn sde_import(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    act(&state, &account, &headers, TRIGGER_SDE_IMPORT)?;
    {
        let mut s = sde_status().lock().unwrap_or_else(|e| e.into_inner());
        if s.running || s.requested {
            return Err(conflict("A static data check is already running"));
        }
        s.requested = true;
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "it.sde_import",
        "config",
        "sde",
        serde_json::json!({}),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    sde_wake().notify_one();
    Ok(StatusCode::ACCEPTED)
}

#[derive(Serialize)]
struct DiscordSync {
    accounts: i64,
}

/// POST /admin/it/discord-sync: every linked pilot's Discord roles are checked again.
async fn discord_sync(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<DiscordSync>), AdminError> {
    act(&state, &account, &headers, TRIGGER_DISCORD_SYNC)?;
    if state.config.discord.is_none() {
        return Err(conflict("Discord isn't set up on this install"));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let accounts: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE discord_id IS NOT NULL")
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    crate::discord::resync_everyone(&mut tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "it.discord_sync",
        "config",
        "discord",
        serde_json::json!({ "accounts": accounts }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::ACCEPTED, Json(DiscordSync { accounts })))
}

#[derive(Deserialize)]
struct MaintenanceInput {
    enabled: bool,
}

/// PUT /admin/it/maintenance. The page asks before sending it; Admin → Emergency keeps its own
/// switch with a typed phrase.
async fn maintenance(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<MaintenanceInput>,
) -> Result<StatusCode, AdminError> {
    act(&state, &account, &headers, MAINTENANCE_MODE)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    crate::emergency::set_maintenance_tx(&mut tx, input.enabled)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "it.maintenance",
        "config",
        "maintenance",
        serde_json::json!({ "enabled": input.enabled }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    state.maintenance.store(input.enabled, Ordering::Relaxed);
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------

fn require(account: &CurrentAccount, code: &str) -> Result<(), AdminError> {
    account
        .require(code)
        .map_err(|(status, msg)| (status, msg.to_string()))
}

/// Every action: same origin, then its own permission.
fn act(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
    code: &str,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require(account, code)
}

/// Cuts text to [`ERROR_SHOWN`] characters, on a character boundary.
fn shorten(text: &str) -> String {
    match text.char_indices().nth(ERROR_SHOWN) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_errors_are_cut_on_a_character_boundary() {
        assert_eq!(shorten("short"), "short");
        let long = "é".repeat(ERROR_SHOWN + 10);
        let cut = shorten(&long);
        assert_eq!(cut.chars().count(), ERROR_SHOWN + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn only_the_page_and_its_maintenance_switch_stay_open() {
        assert!(open_during_maintenance("/api/v1/admin/it"));
        assert!(open_during_maintenance("/api/v1/admin/it/maintenance"));
        assert!(open_during_maintenance("/api/v1/admin/health"));
        assert!(!open_during_maintenance("/api/v1/admin/it/sde-import"));
        assert!(!open_during_maintenance("/api/v1/admin/it/discord-sync"));
        assert!(!open_during_maintenance("/api/v1/admin/it/jobs/1/retry"));
    }

    #[test]
    fn a_check_clears_the_request_and_records_the_result() {
        sde_status().lock().unwrap().requested = true;
        sde_started();
        {
            let s = sde_status().lock().unwrap();
            assert!(s.running && !s.requested);
        }
        sde_finished(Err("CCP was unreachable".into()));
        {
            let s = sde_status().lock().unwrap();
            assert!(!s.running);
            assert_eq!(s.last_ok, Some(false));
            assert_eq!(s.last_error.as_deref(), Some("CCP was unreachable"));
        }
        sde_finished(Ok(true));
        let s = sde_status().lock().unwrap();
        assert_eq!(s.last_ok, Some(true));
        assert!(s.last_imported && s.last_error.is_none());
    }
}
