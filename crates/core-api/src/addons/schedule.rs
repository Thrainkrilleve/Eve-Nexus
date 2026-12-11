// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An add-on's background jobs: each `[[jobs]]` entry runs on its schedule.
//!
//! - **Claimed once.** A due job is claimed with one `UPDATE` that moves `next_run_at` on and
//!   sets `running_until`, so it never runs twice at once, even with several Sovrel processes.
//! - **Limits.** A run is a call like a request, with 60 seconds instead of 5. It shares the
//!   add-on's [`runtime::CONCURRENCY`] slots with requests; when they are all busy the run is
//!   skipped, not counted as a failure.
//! - **Paused after five errors in a row**, with the last error kept, until an admin resumes it.
//!   An update of the add-on resumes its jobs too.
//! - Only enabled add-ons run: turning one off stops its jobs at once.

use std::time::Duration;

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Manifest, package, require, runtime};
use crate::{
    AppState,
    admin::{AdminError, audit, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};

/// Errors in a row that pause a job.
pub const PAUSE_AFTER: i32 = 5;
/// How often due jobs are looked for.
const TICK: Duration = Duration::from_secs(10);
/// How long a claimed run holds the job: the run's 60 seconds, waiting for a slot, and room.
const LEASE_SECS: i32 = 180;
const MAX_ERROR: usize = 500;

/// Makes the add-on's jobs match its manifest. New jobs run straight away; an update resumes
/// paused jobs and clears their errors.
pub async fn sync(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    addon: Uuid,
    m: &Manifest,
) -> Result<(), sqlx::Error> {
    let names: Vec<String> = m.jobs.iter().map(|j| j.name.clone()).collect();
    let every: Vec<i32> = m
        .jobs
        .iter()
        .map(|j| {
            package::interval_secs(&j.every)
                .and_then(|s| i32::try_from(s).ok())
                .unwrap_or(3600)
        })
        .collect();
    sqlx::query("DELETE FROM addon_jobs WHERE addon_id = $1 AND NOT name = ANY($2)")
        .bind(addon)
        .bind(&names)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO addon_jobs (addon_id, name, every_secs)
         SELECT $1, n, e FROM UNNEST($2::TEXT[], $3::INT[]) AS x(n, e)
         ON CONFLICT (addon_id, name) DO UPDATE SET
             every_secs = EXCLUDED.every_secs,
             next_run_at = LEAST(addon_jobs.next_run_at,
                                 NOW() + make_interval(secs => EXCLUDED.every_secs)),
             failures = 0, paused = FALSE, last_error = NULL",
    )
    .bind(addon)
    .bind(&names)
    .bind(&every)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

type Claimed = (Uuid, String, String, serde_json::Value, Vec<u8>);

/// Claims every due job of an enabled add-on.
async fn claim(db: &PgPool) -> Result<Vec<Claimed>, sqlx::Error> {
    sqlx::query_as(
        "UPDATE addon_jobs j SET
             running_until = NOW() + make_interval(secs => $1),
             next_run_at = NOW() + make_interval(secs => j.every_secs),
             last_run_at = NOW()
         FROM addons a, addon_packages p
         WHERE a.id = j.addon_id AND a.status = 'enabled'
           AND p.addon_id = a.id AND p.is_current
           AND NOT j.paused AND j.next_run_at <= NOW()
           AND (j.running_until IS NULL OR j.running_until < NOW())
         RETURNING j.addon_id, j.name, a.slug, a.manifest, p.sha256",
    )
    .bind(f64::from(LEASE_SECS))
    .fetch_all(db)
    .await
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        loop {
            tick.tick().await;
            match claim(&state.db).await {
                Ok(due) => {
                    for job in due {
                        let state = state.clone();
                        tokio::spawn(async move { run(&state, job).await });
                    }
                }
                Err(e) => tracing::warn!(error = %e, "Could not look for add-on jobs"),
            }
        }
    });
}

/// What became of one run.
#[derive(Debug, PartialEq)]
enum Outcome {
    Ok,
    Failed(String),
    /// Every slot was busy: try at the next interval, no failure counted.
    Skipped,
}

async fn run(state: &AppState, (id, name, slug, manifest, sha): Claimed) {
    let db = &state.db;
    let outcome = match (
        serde_json::from_value::<Manifest>(manifest),
        <[u8; 32]>::try_from(sha),
    ) {
        (Ok(m), Ok(sha)) => {
            let target = runtime::Target {
                id,
                slug,
                name: m.name.clone(),
                reads: m.sovrel.clone(),
                wasm_sha256: sha,
                quota_mb: m.storage.quota_mb,
                hosts: m.network.hosts,
            };
            match runtime::run_job(state, &target, name.clone()).await {
                Ok(Ok(())) => Outcome::Ok,
                Ok(Err(e)) => Outcome::Failed(e),
                Err(runtime::CallError::Busy) => Outcome::Skipped,
                Err(runtime::CallError::TimedOut) => {
                    Outcome::Failed(format!("Ran longer than {} seconds", runtime::JOB_SECONDS))
                }
                Err(runtime::CallError::Failed(e)) => Outcome::Failed(e),
            }
        }
        _ => Outcome::Failed("The add-on's record is damaged".into()),
    };
    if let Err(e) = record(db, id, &name, outcome).await {
        tracing::warn!(error = %e, addon = %id, job = %name, "Could not record an add-on job run");
    }
}

async fn record(db: &PgPool, id: Uuid, name: &str, outcome: Outcome) -> Result<(), sqlx::Error> {
    match outcome {
        Outcome::Ok => {
            sqlx::query(
                "UPDATE addon_jobs SET running_until = NULL, last_ok_at = NOW(), failures = 0,
                     last_error = NULL
                 WHERE addon_id = $1 AND name = $2",
            )
            .bind(id)
            .bind(name)
            .execute(db)
            .await?;
        }
        Outcome::Skipped => {
            sqlx::query(
                "UPDATE addon_jobs SET running_until = NULL WHERE addon_id = $1 AND name = $2",
            )
            .bind(id)
            .bind(name)
            .execute(db)
            .await?;
            runtime::write_logs(
                db,
                id,
                &[(
                    runtime::Level::Warn,
                    format!("Job '{name}' skipped: the add-on was busy; it runs next time"),
                )],
            )
            .await;
        }
        Outcome::Failed(e) => {
            let e: String = e.chars().take(MAX_ERROR).collect();
            let paused: Option<bool> = sqlx::query_scalar(
                "UPDATE addon_jobs SET running_until = NULL, failures = failures + 1,
                     last_error = $3, paused = failures + 1 >= $4
                 WHERE addon_id = $1 AND name = $2 RETURNING paused",
            )
            .bind(id)
            .bind(name)
            .bind(&e)
            .bind(PAUSE_AFTER)
            .fetch_optional(db)
            .await?;
            let mut lines = vec![(runtime::Level::Error, format!("Job '{name}' failed: {e}"))];
            if paused == Some(true) {
                lines.push((
                    runtime::Level::Error,
                    format!(
                        "Job '{name}' is paused after {PAUSE_AFTER} errors in a row; resume it \
                         on Admin → Add-ons"
                    ),
                ));
            }
            runtime::write_logs(db, id, &lines).await;
        }
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
pub struct JobView {
    #[serde(skip)]
    pub addon_id: Uuid,
    pub name: String,
    pub every_secs: i32,
    pub next_run_at: DateTime<Utc>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub failures: i32,
    pub paused: bool,
    pub running: bool,
}

/// Every job, for the add-on cards.
pub async fn views(db: &PgPool) -> Result<Vec<JobView>, sqlx::Error> {
    sqlx::query_as(
        "SELECT addon_id, name, every_secs, next_run_at, last_run_at, last_ok_at, last_error,
                failures, paused, COALESCE(running_until > NOW(), FALSE) AS running
         FROM addon_jobs ORDER BY name",
    )
    .fetch_all(db)
    .await
}

/// `POST /admin/addons/{slug}/jobs/{name}/run`: runs a job at the next tick, resuming it if
/// it was paused.
pub async fn run_now(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((slug, name)): Path<(String, String)>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let found: Option<(Uuid, bool)> = sqlx::query_as(
        "UPDATE addon_jobs j SET next_run_at = NOW(), paused = FALSE, failures = 0
         FROM addons a, addon_jobs old
         WHERE a.id = j.addon_id AND a.slug = $1 AND a.status <> 'uninstalled' AND j.name = $2
           AND old.addon_id = j.addon_id AND old.name = j.name
         RETURNING a.id, old.paused",
    )
    .bind(&slug)
    .bind(&name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((id, was_paused)) = found else {
        return Err(not_found("Job"));
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        "addon.job_run",
        "addon",
        id,
        json!({ "slug": slug, "job": name, "resumed": was_paused }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
