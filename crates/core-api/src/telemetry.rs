// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Opt-in install telemetry (`docs/design/telemetry.md`).
//!
//! Off by default. When a superadmin turns it on, Nexus posts one small report a day: a random
//! install ID, the version and three error counts. Nothing about the alliance, its domain or its
//! members is sent. The report goes through its own HTTP client, because the shared one puts
//! `PUBLIC_URL` in its User-Agent.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    mfa::{self, Level},
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
    routing::get,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use uuid::Uuid;

/// The project's receiver, used when TELEMETRY_URL is unset. `None` until it is deployed:
/// telemetry then can't be turned on unless the install sets TELEMETRY_URL.
pub const DEFAULT_RECEIVER: Option<&str> = None;

const ENABLED_KEY: &str = "telemetry.enabled";
const INSTALL_ID_KEY: &str = "telemetry.install_id";
const LAST_SENT_KEY: &str = "telemetry.last_sent_at";

/// How often the sender checks whether a report is due. A report is due 24 hours after the last.
const CHECK_INTERVAL: Duration = Duration::from_secs(3600);
const SEND_TIMEOUT: Duration = Duration::from_secs(10);
const USER_AGENT: &str = "EVE-Nexus-telemetry";

static SERVER_ERRORS: AtomicU64 = AtomicU64::new(0);
static JOB_FAILURES: AtomicU64 = AtomicU64::new(0);

/// Counts a background job attempt that returned an error.
pub fn record_job_failure() {
    JOB_FAILURES.fetch_add(1, Ordering::Relaxed);
}

/// Middleware: counts responses with a 5xx status.
pub async fn count_server_errors(req: Request, next: Next) -> Response {
    let res = next.run(req).await;
    if res.status().is_server_error() {
        SERVER_ERRORS.fetch_add(1, Ordering::Relaxed);
    }
    res
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Report {
    schema: u8,
    /// `None` only in the admin preview, before telemetry was ever turned on.
    install_id: Option<Uuid>,
    version: &'static str,
    counts: Counts,
}

#[derive(Debug, Serialize, PartialEq)]
struct Counts {
    server_errors: u64,
    job_failures: u64,
    jobs_dead_lettered: u64,
}

fn build_report(
    install_id: Option<Uuid>,
    server_errors: u64,
    job_failures: u64,
    jobs_dead_lettered: u64,
) -> Report {
    Report {
        schema: 1,
        install_id,
        version: env!("CARGO_PKG_VERSION"),
        counts: Counts {
            server_errors,
            job_failures,
            jobs_dead_lettered,
        },
    }
}

async fn read_config(db: &PgPool, key: &str) -> Result<Option<serde_json::Value>, sqlx::Error> {
    sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
        .bind(key)
        .fetch_optional(db)
        .await
}

async fn enabled(db: &PgPool) -> Result<bool, sqlx::Error> {
    Ok(read_config(db, ENABLED_KEY)
        .await?
        .and_then(|v| v.as_bool())
        .unwrap_or(false))
}

async fn install_id(db: &PgPool) -> Result<Option<Uuid>, sqlx::Error> {
    Ok(read_config(db, INSTALL_ID_KEY)
        .await?
        .and_then(|v| v.as_str().and_then(|s| s.parse().ok())))
}

async fn last_sent_at(db: &PgPool) -> Result<Option<String>, sqlx::Error> {
    Ok(read_config(db, LAST_SENT_KEY)
        .await?
        .and_then(|v| v.as_str().map(str::to_string)))
}

async fn dead_lettered(db: &PgPool) -> Result<u64, sqlx::Error> {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM background_jobs WHERE failed_at > NOW() - INTERVAL '24 hours'",
    )
    .fetch_one(db)
    .await?;
    Ok(u64::try_from(n).unwrap_or(0))
}

/// The next report as it would be sent now, without resetting the counters.
async fn preview(db: &PgPool) -> Result<Report, sqlx::Error> {
    Ok(build_report(
        install_id(db).await?,
        SERVER_ERRORS.load(Ordering::Relaxed),
        JOB_FAILURES.load(Ordering::Relaxed),
        dead_lettered(db).await?,
    ))
}

/// Takes the slot for today's report: true when the last one is 24 hours old or there was none.
/// One statement, so two processes can't both send.
async fn claim_slot(db: &PgPool) -> Result<bool, sqlx::Error> {
    let claimed = sqlx::query(
        "INSERT INTO system_config (key, value) VALUES ($1, to_jsonb(NOW()))
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()
         WHERE (system_config.value #>> '{}')::timestamptz <= NOW() - INTERVAL '24 hours'",
    )
    .bind(LAST_SENT_KEY)
    .execute(db)
    .await?;
    Ok(claimed.rows_affected() == 1)
}

/// Starts the hourly sender. Does nothing when this install has no receiver.
pub fn spawn(state: AppState) {
    let Some(url) = state.config.telemetry_url.clone() else {
        return;
    };
    let client = match reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .timeout(SEND_TIMEOUT)
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "Telemetry client could not be built; telemetry stays off");
            return;
        }
    };
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(CHECK_INTERVAL);
        loop {
            tick.tick().await;
            if let Err(e) = send_if_due(&state.db, &client, &url).await {
                tracing::debug!(error = %e, "Telemetry report not sent");
            }
        }
    });
}

async fn send_if_due(db: &PgPool, client: &reqwest::Client, url: &str) -> Result<(), String> {
    let s = |e: sqlx::Error| e.to_string();
    if !enabled(db).await.map_err(s)? {
        return Ok(());
    }
    let Some(id) = install_id(db).await.map_err(s)? else {
        return Ok(());
    };
    if !claim_slot(db).await.map_err(s)? {
        return Ok(());
    }
    let server_errors = SERVER_ERRORS.swap(0, Ordering::Relaxed);
    let job_failures = JOB_FAILURES.swap(0, Ordering::Relaxed);
    let report = build_report(
        Some(id),
        server_errors,
        job_failures,
        dead_lettered(db).await.map_err(s)?,
    );
    let sent = client
        .post(url)
        .json(&report)
        .send()
        .await
        .and_then(|r| r.error_for_status());
    if let Err(e) = sent {
        // Keep the counts for the next report. The slot stays taken, so it waits a day.
        SERVER_ERRORS.fetch_add(server_errors, Ordering::Relaxed);
        JOB_FAILURES.fetch_add(job_failures, Ordering::Relaxed);
        return Err(e.to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// GET/PUT /api/v1/admin/telemetry
// ---------------------------------------------------------------------------

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/telemetry", get(status).put(set_enabled))
}

#[derive(Serialize)]
struct StatusResponse {
    enabled: bool,
    /// Where reports go; `None` means this install can't send them (TELEMETRY_URL=off).
    receiver: Option<String>,
    last_sent_at: Option<String>,
    preview: Report,
}

async fn status(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<StatusResponse>, AdminError> {
    account
        .require("admin.system.view")
        .map_err(|(s, m)| (s, m.to_string()))?;
    let receiver = state.config.telemetry_url.clone();
    Ok(Json(StatusResponse {
        enabled: receiver.is_some() && enabled(&state.db).await.map_err(db_error)?,
        receiver,
        last_sent_at: last_sent_at(&state.db).await.map_err(db_error)?,
        preview: preview(&state.db).await.map_err(db_error)?,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnabledInput {
    enabled: bool,
}

async fn set_enabled(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<EnabledInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if !account.is_superadmin {
        return Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can do that".into(),
        ));
    }
    if input.enabled && state.config.telemetry_url.is_none() {
        return Err(bad(
            "Telemetry is switched off for this install (TELEMETRY_URL is 'off' or no receiver is set)",
        ));
    }
    mfa::require_step_up(&state, &account, Level::Any, "telemetry.enabled").await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO system_config (key, value) VALUES ($1, $2)
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(ENABLED_KEY)
    .bind(json!(input.enabled))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if input.enabled {
        // Made once and kept: turning telemetry off and on again reports as the same install.
        sqlx::query(
            "INSERT INTO system_config (key, value) VALUES ($1, to_jsonb(gen_random_uuid()::text))
             ON CONFLICT (key) DO NOTHING",
        )
        .bind(INSTALL_ID_KEY)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "telemetry.enabled_changed",
        "system_config",
        ENABLED_KEY,
        json!({ "enabled": input.enabled }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_holds_only_id_version_and_counts() {
        let id: Uuid = "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11".parse().unwrap();
        let value = serde_json::to_value(build_report(Some(id), 1, 2, 3)).unwrap();
        assert_eq!(
            value,
            json!({
                "schema": 1,
                "install_id": "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11",
                "version": env!("CARGO_PKG_VERSION"),
                "counts": { "server_errors": 1, "job_failures": 2, "jobs_dead_lettered": 3 }
            })
        );
    }

    #[test]
    fn preview_before_opt_in_has_no_id() {
        let value = serde_json::to_value(build_report(None, 0, 0, 0)).unwrap();
        assert!(value["install_id"].is_null());
    }

    #[test]
    fn no_receiver_is_built_in_yet() {
        // When the project's receiver is deployed, this must become an https:// URL.
        assert!(DEFAULT_RECEIVER.is_none_or(|u| u.starts_with("https://")));
    }
}
