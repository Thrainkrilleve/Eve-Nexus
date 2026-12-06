// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Corporation / alliance / faction membership, from ESI `POST /characters/affiliation`.
//!
//! Sign-in looks up the one character signing in. The periodic sweep re-checks every
//! character (1000 per ESI call, oldest first) so that leaving a corporation or alliance changes
//! the account's State without the pilot signing in again.

use crate::{AppState, state_engine};
use esi_engine::client::{DEFAULT_COMPATIBILITY_DATE, ESI_BASE_URL};
use serde::Deserialize;
use sqlx::PgPool;
use std::collections::{BTreeSet, HashSet};
use uuid::Uuid;

/// Most character IDs ESI accepts in one affiliation call.
const BATCH: i64 = 1000;
/// Upper bound on ESI calls per sweep, so one job stays well inside its lock lease.
const MAX_BATCHES_PER_SWEEP: usize = 10;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Affiliation {
    pub character_id: i64,
    pub corporation_id: i64,
    pub alliance_id: Option<i64>,
    pub faction_id: Option<i64>,
}

/// One public ESI call for up to 1000 characters.
async fn fetch(state: &AppState, ids: &[i64]) -> Result<Vec<Affiliation>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    // Don't add to an exhausted error budget; callers retry later.
    if state.esi_limiter.error_budget_low().await {
        return Err("ESI error budget is low".into());
    }
    let res = state
        .http
        .post(format!("{ESI_BASE_URL}/characters/affiliation"))
        .header("X-Compatibility-Date", DEFAULT_COMPATIBILITY_DATE)
        .json(ids)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    state
        .esi_limiter
        .record_headers(res.status().as_u16(), res.headers())
        .await;
    if !res.status().is_success() {
        let status = res.status();
        let body = res.text().await.unwrap_or_default();
        return Err(format!("ESI affiliation returned {status}: {body}"));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// Stores affiliations and stamps `last_synced_at` on every character in `requested` (also ones
/// ESI left out, so a bad ID can't hold the sweep on the same batch forever).
/// Returns the accounts whose characters actually changed corporation, alliance or faction.
pub async fn apply(
    db: &PgPool,
    requested: &[i64],
    rows: &[Affiliation],
) -> Result<Vec<Uuid>, sqlx::Error> {
    let ids: Vec<i64> = rows.iter().map(|r| r.character_id).collect();
    let corps: Vec<i64> = rows.iter().map(|r| r.corporation_id).collect();
    let alliances: Vec<Option<i64>> = rows.iter().map(|r| r.alliance_id).collect();
    let factions: Vec<Option<i64>> = rows.iter().map(|r| r.faction_id).collect();

    let mut tx = db.begin().await?;
    // Every part of one statement sees the same snapshot, so `changed` compares against the
    // values from before the UPDATE.
    let changed: Vec<Uuid> = sqlx::query_scalar(
        "WITH incoming AS (
             SELECT * FROM UNNEST($1::bigint[], $2::bigint[], $3::bigint[], $4::bigint[])
                 AS t(character_id, corporation_id, alliance_id, faction_id)
         ),
         changed AS (
             SELECT c.account_id
             FROM characters c JOIN incoming i USING (character_id)
             WHERE (c.corporation_id, c.alliance_id, c.faction_id)
                   IS DISTINCT FROM (i.corporation_id, i.alliance_id, i.faction_id)
         ),
         updated AS (
             UPDATE characters c
             SET corporation_id = i.corporation_id,
                 alliance_id = i.alliance_id,
                 faction_id = i.faction_id,
                 last_synced_at = NOW(),
                 updated_at = NOW()
             FROM incoming i
             WHERE c.character_id = i.character_id
         )
         SELECT DISTINCT account_id FROM changed",
    )
    .bind(&ids)
    .bind(&corps)
    .bind(&alliances)
    .bind(&factions)
    .fetch_all(&mut *tx)
    .await?;

    let returned: HashSet<i64> = ids.into_iter().collect();
    let missing: Vec<i64> = requested
        .iter()
        .copied()
        .filter(|id| !returned.contains(id))
        .collect();
    if !missing.is_empty() {
        tracing::warn!(count = missing.len(), ids = ?missing, "ESI returned no affiliation for some characters");
        sqlx::query("UPDATE characters SET last_synced_at = NOW() WHERE character_id = ANY($1)")
            .bind(&missing)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(changed)
}

/// Sign-in path: look up one character now.
pub async fn refresh_one(state: &AppState, character_id: i64) -> Result<(), String> {
    let rows = fetch(state, &[character_id]).await?;
    if !rows.iter().any(|r| r.character_id == character_id) {
        return Err("character missing from affiliation response".into());
    }
    apply(&state.db, &[character_id], &rows)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug, Default)]
pub struct SweepReport {
    pub checked: usize,
    pub accounts_changed: usize,
}

/// Re-checks the characters whose affiliation is oldest (or never synced), then re-evaluates
/// the State of every account where something changed.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let mut report = SweepReport::default();
    let mut accounts: BTreeSet<Uuid> = BTreeSet::new();

    for _ in 0..MAX_BATCHES_PER_SWEEP {
        let due: Vec<i64> = sqlx::query_scalar(
            "SELECT character_id FROM characters
             WHERE last_synced_at IS NULL
                OR last_synced_at < NOW() - make_interval(secs => $1)
             ORDER BY last_synced_at ASC NULLS FIRST
             LIMIT $2",
        )
        .bind(f64::from(state.config.affiliation_interval_mins) * 60.0)
        .bind(BATCH)
        .fetch_all(&state.db)
        .await
        .map_err(|e| e.to_string())?;
        if due.is_empty() {
            break;
        }

        let rows = fetch(state, &due).await?;
        let changed = apply(&state.db, &due, &rows)
            .await
            .map_err(|e| e.to_string())?;
        report.checked += due.len();
        accounts.extend(changed);

        if (due.len() as i64) < BATCH {
            break;
        }
    }

    report.accounts_changed = accounts.len();
    let mut failures = 0;
    for account in accounts {
        if let Err(e) = state_engine::evaluate_account_state(&state.db, account, None).await {
            failures += 1;
            tracing::error!(%account, error = %e, "Could not re-evaluate account State");
        }
    }
    if failures > 0 {
        return Err(format!("{failures} account State evaluations failed"));
    }
    Ok(report)
}

#[cfg(test)]
mod pg_tests {
    use super::*;

    async fn db() -> Option<PgPool> {
        let url = std::env::var("DATABASE_URL").ok()?;
        let db = PgPool::connect(&url).await.expect("connect DATABASE_URL");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("apply migrations");
        Some(db)
    }

    #[tokio::test]
    async fn apply_reports_only_changed_accounts_and_stamps_missing() {
        let Some(db) = db().await else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let n: i64 = 3_000_000_000 + (rand::random::<u32>() % 1_000_000) as i64;
        let (a, b, gone) = (n, n + 1, n + 2);

        let mut accounts = Vec::new();
        for cid in [a, b, gone] {
            let acc: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id, alliance_id)
                 VALUES ($1, $2, $3, 'h', TRUE, 98000001, 99000001)",
            )
            .bind(cid)
            .bind(acc)
            .bind(format!("aff-test-{cid}"))
            .execute(&db)
            .await
            .unwrap();
            accounts.push(acc);
        }

        let rows = vec![
            // a: unchanged
            Affiliation {
                character_id: a,
                corporation_id: 98000001,
                alliance_id: Some(99000001),
                faction_id: None,
            },
            // b: left the alliance
            Affiliation {
                character_id: b,
                corporation_id: 98000001,
                alliance_id: None,
                faction_id: None,
            },
            // gone: ESI omitted it
        ];
        let changed = apply(&db, &[a, b, gone], &rows).await.unwrap();
        assert_eq!(changed, vec![accounts[1]]);

        let synced: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM characters WHERE character_id = ANY($1) AND last_synced_at IS NOT NULL",
        )
        .bind(vec![a, b, gone])
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(synced, 3, "every requested character is stamped");
        let alliance: Option<i64> =
            sqlx::query_scalar("SELECT alliance_id FROM characters WHERE character_id = $1")
                .bind(b)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(alliance, None);

        // Applying the same data again changes nothing.
        assert!(apply(&db, &[a, b], &rows).await.unwrap().is_empty());

        sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
            .bind(&accounts)
            .execute(&db)
            .await
            .unwrap();
    }
}
