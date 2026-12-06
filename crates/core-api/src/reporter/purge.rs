// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Deletes findings built from data a pilot no longer shares.
//!
//! Switching a category off, or losing the token (revoked or transferred), removes the
//! findings that category fed, the account-level findings rebuilt from them, and the summary.
//! Alert sentences for that account are blanked (the dedup key stays, so a still-valid item
//! is not posted again). Lookups no remaining finding cites are deleted.
//!
//! Reviewer-authored HR decision notes are not derived from the pilot's data and are kept.

use super::Config;
use sqlx::PgPool;
use uuid::Uuid;

/// (category, findings stored per character, findings stored on the account).
const CATEGORIES: &[(&str, &[&str], &[&str])] = &[
    (
        "wallet",
        &[
            "isk_with_unregistered",
            "donor_burst",
            "liquidation_then_outflow",
        ],
        &[],
    ),
    ("contracts", &["contract_with_unregistered"], &[]),
    ("mail", &["hostile_mail"], &[]),
    (
        "contacts",
        &[],
        &[
            "hostile_standings",
            "shared_watched_contact",
            "watched_contact_single",
        ],
    ),
    ("killmails", &["awox_kill", "hostile_fleet"], &[]),
];

const DERIVED: &[&str] = &[
    "fresh_character",
    "shared_corp_history",
    "counterparty_corp_cluster",
];
const DERIVED_FROM: &[&str] = &["isk_with_unregistered", "contract_with_unregistered"];

/// How many findings were removed.
#[derive(Debug, Default)]
pub struct PurgeStats {
    pub findings: u64,
    pub lookups: u64,
}

/// Drops findings whose source category is switched off or whose token is dead, then the
/// rows that only existed to describe those findings.
pub async fn purge_derived(db: &PgPool) -> Result<PurgeStats, sqlx::Error> {
    let mut stats = PurgeStats::default();
    let mut accounts: Vec<Uuid> = Vec::new();
    for (category, per_character, account_level) in CATEGORIES {
        if !per_character.is_empty() {
            let gone = delete_matching(
                db,
                "DELETE FROM reporter_findings f
                 WHERE f.character_id IS NOT NULL
                   AND f.check_name = ANY($1)
                   AND (
                     EXISTS (SELECT 1 FROM scope_restrictions r
                             WHERE r.character_id = f.character_id AND r.category = $2)
                     OR EXISTS (SELECT 1 FROM esi_tokens t
                                WHERE t.character_id = f.character_id
                                  AND t.status IN ('revoked', 'owner_changed'))
                   )
                 RETURNING f.account_id",
                per_character,
                category,
            )
            .await?;
            stats.findings += gone.len() as u64;
            accounts.extend(gone);
        }
        if !account_level.is_empty() {
            let gone = delete_matching(
                db,
                "DELETE FROM reporter_findings f
                 WHERE f.character_id IS NULL
                   AND f.check_name = ANY($1)
                   AND EXISTS (
                     SELECT 1 FROM characters c
                     WHERE c.account_id = f.account_id
                       AND (
                         EXISTS (SELECT 1 FROM scope_restrictions r
                                 WHERE r.character_id = c.character_id AND r.category = $2)
                         OR EXISTS (SELECT 1 FROM esi_tokens t
                                    WHERE t.character_id = c.character_id
                                      AND t.status IN ('revoked', 'owner_changed'))
                       )
                   )
                 RETURNING f.account_id",
                account_level,
                category,
            )
            .await?;
            stats.findings += gone.len() as u64;
            accounts.extend(gone);
        }
    }

    let derived: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM reporter_findings f
         WHERE f.check_name = ANY($1)
           AND NOT EXISTS (
             SELECT 1 FROM reporter_findings s
             WHERE s.account_id = f.account_id AND s.check_name = ANY($2)
           )
         RETURNING f.account_id",
    )
    .bind(DERIVED)
    .bind(DERIVED_FROM)
    .fetch_all(db)
    .await?;
    stats.findings += derived.len() as u64;
    accounts.extend(derived);
    accounts.sort();
    accounts.dedup();

    if !accounts.is_empty() {
        sqlx::query("DELETE FROM reporter_summaries WHERE account_id = ANY($1)")
            .bind(&accounts)
            .execute(db)
            .await?;
        // Keep the dedup key so a still-valid item is not posted a second time, but the
        // sentence was built from data the pilot withdrew.
        sqlx::query("UPDATE reporter_alerts_sent SET text = '' WHERE account_id = ANY($1)")
            .bind(&accounts)
            .execute(db)
            .await?;
        sqlx::query("UPDATE reporter_items_seen SET text = '' WHERE account_id = ANY($1)")
            .bind(&accounts)
            .execute(db)
            .await?;
    }
    stats.lookups += purge_orphan_lookups(db).await?;
    Ok(stats)
}

async fn delete_matching(
    db: &PgPool,
    sql: &'static str,
    checks: &[&str],
    category: &str,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(sql)
        .bind(checks)
        .bind(category)
        .fetch_all(db)
        .await
}

/// Lookups for counterparties no finding still mentions, and alert rows for accounts with
/// nothing left to report.
pub async fn purge_orphans(db: &PgPool) -> Result<u64, sqlx::Error> {
    let lookups = purge_orphan_lookups(db).await?;
    sqlx::query(
        "DELETE FROM reporter_alerts_sent a
         WHERE NOT EXISTS (SELECT 1 FROM reporter_findings f WHERE f.account_id = a.account_id)",
    )
    .execute(db)
    .await?;
    sqlx::query(
        "DELETE FROM reporter_items_seen i
         WHERE NOT EXISTS (SELECT 1 FROM reporter_findings f WHERE f.account_id = i.account_id)",
    )
    .execute(db)
    .await?;
    Ok(lookups)
}

async fn purge_orphan_lookups(db: &PgPool) -> Result<u64, sqlx::Error> {
    Ok(sqlx::query(
        "DELETE FROM reporter_lookups l
         WHERE NOT EXISTS (
             SELECT 1 FROM reporter_findings f WHERE f.subject_id = l.character_id
         )",
    )
    .execute(db)
    .await?
    .rows_affected())
}

/// Findings not seen within the retention window, then the rows that only described them.
pub async fn purge_expired(db: &PgPool, config: &Config) -> Result<u64, sqlx::Error> {
    let removed = sqlx::query(
        "DELETE FROM reporter_findings WHERE last_seen < NOW() - make_interval(days => $1)",
    )
    .bind(config.retention() as i32)
    .execute(db)
    .await?
    .rows_affected();
    purge_orphans(db).await?;
    Ok(removed)
}
