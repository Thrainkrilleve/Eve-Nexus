// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Public ESI data on counterparties who aren't on Sovrel: current corp and alliance, birthday
//! and corporation history. Used by fresh_character, shared_corp_history,
//! counterparty_corp_cluster and the hostile lists (a counterparty in a hostile corp).
//!
//! Filled in small batches by a background job (never on page load), and refreshed after
//! `lookup_refresh_days`. Only public endpoints, no tokens.

use super::checks::Stay;
use crate::{AppState, pilot::esi_get};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Lookup {
    pub name: String,
    pub corporation_id: Option<i64>,
    pub birthday: Option<DateTime<Utc>>,
    /// Oldest first.
    pub history: Vec<Stay>,
}

fn parse_history(v: &Value) -> Vec<Stay> {
    let mut out: Vec<Stay> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            Some(Stay {
                corporation_id: e.get(0)?.as_i64()?,
                start: super::checks::parse_time(e.get(1)?.as_str())?,
            })
        })
        .collect();
    out.sort_by_key(|s| (s.start, s.corporation_id));
    out
}

/// Stored lookups for these characters (only ones fetched without error).
pub async fn for_ids(
    db: &PgPool,
    ids: impl IntoIterator<Item = i64>,
) -> Result<HashMap<i64, Lookup>, sqlx::Error> {
    let ids: Vec<i64> = ids.into_iter().collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(i64, String, Option<i64>, Option<DateTime<Utc>>, Value)> = sqlx::query_as(
        "SELECT character_id, name, corporation_id, birthday, corp_history
             FROM reporter_lookups
             WHERE character_id = ANY($1) AND fetched_at IS NOT NULL AND error = ''",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, corp, birthday, history)| {
            (
                id,
                Lookup {
                    name,
                    corporation_id: corp,
                    birthday,
                    history: parse_history(&history),
                },
            )
        })
        .collect())
}

/// Counterparties (from ISK and contract findings) not on Sovrel whose lookup is missing or due.
pub async fn due(db: &PgPool, refresh_days: f64, limit: i64) -> Result<Vec<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT DISTINCT f.subject_id FROM reporter_findings f
         LEFT JOIN reporter_lookups l ON l.character_id = f.subject_id
         WHERE f.check_name IN ('isk_with_unregistered', 'contract_with_unregistered',
                                'liquidation_then_outflow')
           AND f.subject_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM characters c WHERE c.character_id = f.subject_id)
           AND (l.fetched_at IS NULL
                OR l.fetched_at < NOW() - make_interval(secs => $1 * 86400))
         ORDER BY f.subject_id LIMIT $2",
    )
    .bind(refresh_days)
    .bind(limit)
    .fetch_all(db)
    .await
}

#[derive(Deserialize)]
struct Public {
    name: String,
    corporation_id: i64,
    alliance_id: Option<i64>,
    birthday: String,
}
#[derive(Deserialize)]
struct HistoryEntry {
    corporation_id: i64,
    start_date: String,
}

/// One batch of lookups. Returns (fetched, failed). Stops early if ESI's error budget is low.
pub async fn run(state: &AppState) -> Result<(usize, usize), String> {
    let config = super::load_config(&state.db)
        .await
        .map_err(|e| e.to_string())?;
    let ids = due(
        &state.db,
        config.threshold("lookup_refresh_days"),
        config.threshold("lookup_batch") as i64,
    )
    .await
    .map_err(|e| e.to_string())?;
    let (mut ok, mut failed) = (0, 0);
    for id in ids {
        if state.esi_limiter.error_budget_low().await {
            break;
        }
        let result: Result<(Public, Vec<HistoryEntry>), _> = async {
            let p: Public = esi_get(state, &format!("/characters/{id}"), None).await?;
            let h: Vec<HistoryEntry> =
                esi_get(state, &format!("/characters/{id}/corporationhistory"), None).await?;
            Ok::<_, esi_engine::client::EsiError>((p, h))
        }
        .await;
        match result {
            Ok((p, h)) => {
                let history: Vec<Value> = h
                    .iter()
                    .rev()
                    .map(|e| json!([e.corporation_id, e.start_date]))
                    .collect();
                sqlx::query(
                    "INSERT INTO reporter_lookups (character_id, name, corporation_id, alliance_id,
                                                   birthday, corp_history, fetched_at, error)
                     VALUES ($1, $2, $3, $4, $5::timestamptz, $6, NOW(), '')
                     ON CONFLICT (character_id) DO UPDATE SET name = EXCLUDED.name,
                         corporation_id = EXCLUDED.corporation_id,
                         alliance_id = EXCLUDED.alliance_id, birthday = EXCLUDED.birthday,
                         corp_history = EXCLUDED.corp_history, fetched_at = NOW(), error = ''",
                )
                .bind(id)
                .bind(&p.name)
                .bind(p.corporation_id)
                .bind(p.alliance_id)
                .bind(&p.birthday)
                .bind(Value::Array(history))
                .execute(&state.db)
                .await
                .map_err(|e| e.to_string())?;
                ok += 1;
            }
            Err(e) => {
                // Recorded so a deleted or bad ID isn't retried every run.
                sqlx::query(
                    "INSERT INTO reporter_lookups (character_id, fetched_at, error)
                     VALUES ($1, NOW(), $2)
                     ON CONFLICT (character_id) DO UPDATE SET fetched_at = NOW(),
                         error = EXCLUDED.error",
                )
                .bind(id)
                .bind(e.to_string().chars().take(200).collect::<String>())
                .execute(&state.db)
                .await
                .map_err(|e| e.to_string())?;
                failed += 1;
            }
        }
    }
    Ok((ok, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_sorted_oldest_first() {
        let h = parse_history(&json!([
            [2, "2025-02-01T00:00:00Z"],
            [1, "2024-01-01T00:00:00Z"],
            ["bad"]
        ]));
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].corporation_id, 1);
    }
}
