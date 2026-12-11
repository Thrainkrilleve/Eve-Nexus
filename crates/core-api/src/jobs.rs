// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Runs the Postgres background job queue (`background_jobs`).
//!
//! - The **worker** claims due jobs in priority order and dispatches them by queue name.
//! - The **scheduler** queues the periodic sweeps (affiliation, token refresh, contacts) every
//!   few minutes, never more than one pending job per sweep. Each sweep decides for itself what
//!   is due, so running it early is harmless.
//! - The **janitor** expires the locks of jobs whose worker died mid-run, and deletes
//!   dead-lettered jobs after a week.

use crate::{
    AppState, affiliation, buyback, contacts, corp_wallet, discord, fleets, org, pilot, reporter,
    smart_groups, state_engine, structures, timers, tokens,
};
use esi_engine::worker::{self, BackgroundJob};
use std::time::Duration;
use uuid::Uuid;

/// Looks up one character's corporation / alliance / faction and re-evaluates the account's
/// State. Queued by sign-in when the live lookup fails.
pub const AFFILIATION_QUEUE: &str = "esi.character.affiliation";
/// Re-checks the affiliation of every character not checked within AFFILIATION_INTERVAL_MINUTES.
pub const AFFILIATION_SWEEP_QUEUE: &str = "esi.affiliation.sweep";
/// Refreshes tokens not refreshed in the last day.
pub const TOKEN_SWEEP_QUEUE: &str = "esi.token.refresh_sweep";
/// Re-reads the contact lists that `standing_min` State rules depend on.
pub const CONTACTS_SWEEP_QUEUE: &str = "esi.contacts.sweep";
/// Re-evaluates every account's State. Queued by the admin pages when States or rules change.
pub const STATES_REEVALUATE_QUEUE: &str = "states.reevaluate_all";

/// (queue, priority) for each periodic sweep. Affiliation decides access, so it goes first.
const SWEEPS: [(&str, &str); 16] = [
    (AFFILIATION_SWEEP_QUEUE, "standard"),
    (CONTACTS_SWEEP_QUEUE, "standard"),
    (org::SYNC_QUEUE, "background"),
    (discord::SWEEP_QUEUE, "background"),
    (smart_groups::SWEEP_QUEUE, "background"),
    (pilot::SWEEP_QUEUE, "background"),
    (corp_wallet::SWEEP_QUEUE, "background"),
    // Structure attacks should reach Discord quickly.
    (structures::SWEEP_QUEUE, "standard"),
    // Timer reminders go out an hour ahead; the sweep runs every 5 minutes.
    (timers::SWEEP_QUEUE, "standard"),
    // Tracked fleets are read every 5 minutes.
    (fleets::TRACK_QUEUE, "standard"),
    // Buyback contracts are matched every 5 minutes.
    (buyback::SWEEP_QUEUE, "standard"),
    (TOKEN_SWEEP_QUEUE, "background"),
    // Background checks: each job returns at once when it isn't due.
    (reporter::SHEET_QUEUE, "background"),
    (reporter::RUN_QUEUE, "background"),
    (reporter::LOOKUP_QUEUE, "background"),
    (reporter::DIGEST_QUEUE, "background"),
];
/// Attempts per sweep job. A failed sweep is simply queued again at the next tick.
const SWEEP_ATTEMPTS: i16 = 3;
/// How often the scheduler queues sweeps.
const SCHEDULE_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// How long the worker sleeps when the queue is empty (or the database is unreachable).
const IDLE_POLL: Duration = Duration::from_secs(5);
/// How often the janitor runs.
const JANITOR_INTERVAL: Duration = Duration::from_secs(60);
/// A job still locked after this long is assumed abandoned. Must exceed any job's runtime.
const LOCK_LEASE: Duration = Duration::from_secs(10 * 60);
/// Dead-lettered jobs are kept this long for inspection, then deleted.
const DEAD_LETTER_RETENTION: Duration = Duration::from_secs(7 * 24 * 3600);

pub fn spawn(state: AppState) {
    // Add-on jobs keep their own schedule (down to a minute) in `addon_jobs`.
    crate::addons::schedule::spawn(state.db.clone());

    let db = state.db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(JANITOR_INTERVAL);
        loop {
            tick.tick().await;
            if let Err(e) = worker::release_stale_locks(&db, LOCK_LEASE).await {
                tracing::warn!(error = %e, "Stale job lock sweep failed");
            }
            match worker::purge_dead_letters(&db, DEAD_LETTER_RETENTION).await {
                Ok(n) if n > 0 => tracing::info!(removed = n, "Old dead-lettered jobs removed"),
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "Dead-letter purge failed"),
            }
        }
    });

    let db = state.db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SCHEDULE_INTERVAL);
        loop {
            tick.tick().await;
            for (queue, priority) in SWEEPS {
                if let Err(e) = worker::enqueue_if_idle(&db, queue, priority, SWEEP_ATTEMPTS).await
                {
                    tracing::warn!(queue, error = %e, "Could not schedule sweep");
                }
            }
        }
    });

    tokio::spawn(async move {
        loop {
            match worker::claim_next_job(&state.db).await {
                Ok(Some(job)) => run_job(&state, job).await,
                Ok(None) => tokio::time::sleep(IDLE_POLL).await,
                Err(e) => {
                    tracing::warn!(error = %e, "Could not claim a background job");
                    tokio::time::sleep(IDLE_POLL).await;
                }
            }
        }
    });
}

async fn run_job(state: &AppState, job: BackgroundJob) {
    let result = match job.queue.as_str() {
        AFFILIATION_QUEUE => sync_affiliation(state, &job.payload).await,
        AFFILIATION_SWEEP_QUEUE => affiliation::sweep(state).await.map(|r| {
            tracing::info!(
                checked = r.checked,
                accounts_changed = r.accounts_changed,
                "Affiliation sweep done"
            );
        }),
        TOKEN_SWEEP_QUEUE => tokens::sweep(state).await.map(|r| {
            tracing::info!(
                refreshed = r.refreshed,
                revoked = r.revoked,
                owner_changed = r.owner_changed,
                failed = r.failed,
                "Token refresh sweep done"
            );
        }),
        CONTACTS_SWEEP_QUEUE => contacts::sweep(state).await.map(|r| {
            tracing::info!(
                synced = r.synced,
                without_source = r.without_source,
                changed = r.changed,
                "Contacts sweep done"
            );
        }),
        STATES_REEVALUATE_QUEUE => state_engine::reevaluate_all(&state.db)
            .await
            .map(|changed| tracing::info!(changed, "All account States re-evaluated")),
        org::SYNC_QUEUE => org::sweep(state).await.map(|r| {
            if r.corporations + r.alliances + r.roles + r.failed > 0 {
                tracing::info!(
                    corporations = r.corporations,
                    alliances = r.alliances,
                    roles = r.roles,
                    failed = r.failed,
                    "Org sync done"
                );
            }
        }),
        discord::SYNC_QUEUE => match job
            .payload
            .get("account_id")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<Uuid>().ok())
        {
            Some(account) => discord::sync_account(state, account).await,
            None => Err("discord sync job without a valid account_id".into()),
        },
        smart_groups::SWEEP_QUEUE => smart_groups::sweep(state).await.map(|r| {
            if r.added + r.removed > 0 {
                tracing::info!(
                    groups = r.groups,
                    added = r.added,
                    removed = r.removed,
                    "Smart groups checked"
                );
            }
        }),
        discord::SWEEP_QUEUE => discord::sweep(state).await.map(|r| {
            if r.synced + r.failed > 0 {
                tracing::info!(synced = r.synced, failed = r.failed, "Discord sweep done");
            }
        }),
        pilot::SWEEP_QUEUE => pilot::sweep(state).await.map(|r| {
            if r.fetched + r.failed > 0 || r.removed > 0 {
                tracing::info!(
                    fetched = r.fetched,
                    failed = r.failed,
                    removed = r.removed,
                    "Character sweep done"
                );
            }
        }),
        corp_wallet::SWEEP_QUEUE => corp_wallet::sweep(state).await.map(|r| {
            if r.fetched + r.failed > 0 || r.removed > 0 {
                tracing::info!(
                    fetched = r.fetched,
                    failed = r.failed,
                    removed = r.removed,
                    "Corporation wallet sweep done"
                );
            }
        }),
        structures::SWEEP_QUEUE => structures::sweep(state).await.map(|r| {
            if r.read + r.events > 0 {
                let db = state.db.clone();
                tokio::spawn(async move { timers::sweep_soon(&db).await });
            }
            if r.read + r.failed + r.events + r.posted > 0 {
                tracing::info!(
                    read = r.read,
                    failed = r.failed,
                    events = r.events,
                    posted = r.posted,
                    "Structures sweep done"
                );
            }
        }),
        fleets::TRACK_QUEUE => fleets::sweep(state).await.map(|r| {
            if r.tracked + r.failed > 0 || r.stopped + r.deleted > 0 {
                tracing::info!(
                    tracked = r.tracked,
                    added = r.added,
                    failed = r.failed,
                    stopped = r.stopped,
                    deleted = r.deleted,
                    "Fleet tracking sweep done"
                );
            }
        }),
        buyback::SWEEP_QUEUE => buyback::sweep(state).await.map(|r| {
            if r.matched + r.problems + r.failed > 0 || r.expired > 0 {
                tracing::info!(
                    programs = r.programs,
                    matched = r.matched,
                    problems = r.problems,
                    expired = r.expired,
                    failed = r.failed,
                    "Buyback sweep done"
                );
            }
        }),
        timers::SWEEP_QUEUE => timers::sweep(state).await.map(|r| {
            if r.added + r.removed > 0 || r.posted + r.failed > 0 {
                tracing::info!(
                    added = r.added,
                    removed = r.removed,
                    posted = r.posted,
                    failed = r.failed,
                    "Timers sweep done"
                );
            }
        }),
        reporter::RUN_QUEUE => {
            let force = job.payload["force"].as_bool().unwrap_or(false);
            reporter::runner::run(state, force).await.map(|r| {
                if r.get("skipped").is_none() {
                    tracing::info!(summary = %r, "Background checks done");
                }
            })
        }
        reporter::LOOKUP_QUEUE => reporter::runner::run_lookups(state).await.map(|r| {
            if r["fetched"].as_u64().unwrap_or(0) + r["failed"].as_u64().unwrap_or(0) > 0 {
                tracing::info!(summary = %r, "Counterparty lookups done");
            }
        }),
        reporter::SHEET_QUEUE => match reporter::load_config(&state.db).await {
            Ok(c) if reporter::sheet_due(&c, chrono::Utc::now()) => {
                reporter::blacklist::sync_alliance_sheet(state)
                    .await
                    .map(|m| tracing::info!(result = %m, "Alliance blacklist sheet"))
            }
            Ok(_) => Ok(()),
            Err(e) => Err(e.to_string()),
        },
        reporter::DIGEST_QUEUE => reporter::alerts::send_digest(state, false).await.map(|m| {
            if m == "Digest sent." {
                tracing::info!("Background checks digest sent");
            }
        }),
        other => Err(format!("No handler for queue '{other}'")),
    };

    let outcome = match result {
        Ok(()) => {
            tracing::debug!(job_id = job.id, queue = %job.queue, "Background job done");
            worker::complete_job(&state.db, job.id).await
        }
        Err(e) => {
            tracing::warn!(job_id = job.id, queue = %job.queue, attempt = job.attempts, error = %e, "Background job failed");
            crate::telemetry::record_job_failure();
            worker::fail_job(&state.db, &job, &e).await
        }
    };
    if let Err(e) = outcome {
        // The janitor will pick the job up again after the lease expires.
        tracing::error!(job_id = job.id, error = %e, "Could not record background job result");
    }
}

/// Character IDs are positive; anything else is a malformed payload.
fn character_id_from(payload: &serde_json::Value) -> Result<i64, String> {
    payload
        .get("character_id")
        .and_then(serde_json::Value::as_i64)
        .filter(|id| *id > 0)
        .ok_or_else(|| format!("payload has no valid character_id: {payload}"))
}

async fn sync_affiliation(state: &AppState, payload: &serde_json::Value) -> Result<(), String> {
    let character_id = character_id_from(payload)?;

    let account_id: Option<Uuid> =
        sqlx::query_scalar("SELECT account_id FROM characters WHERE character_id = $1")
            .bind(character_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| e.to_string())?;
    let Some(account_id) = account_id else {
        // The character was deleted since the job was queued: nothing left to do.
        return Ok(());
    };

    affiliation::refresh_one(state, character_id).await?;
    crate::state_engine::evaluate_account_state(&state.db, account_id, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_character_id_from_payload() {
        assert_eq!(
            character_id_from(&json!({ "character_id": 2112625428 })),
            Ok(2112625428)
        );
        assert!(character_id_from(&json!({})).is_err());
        assert!(character_id_from(&json!({ "character_id": "2112625428" })).is_err());
        assert!(character_id_from(&json!({ "character_id": 0 })).is_err());
    }
}
