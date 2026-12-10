// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Retention for background-check findings.
//!
//! Switching a category off, or losing the token (revoked or transferred), stops Sovrel reading
//! that data and deletes the stored data itself (at once, or at the next sweep). Findings, the
//! summary and alert text already built from it are kept as a record and expire with the normal
//! retention window, counted from when the finding was last seen. While the source is withdrawn
//! the runner must not treat those findings as stale: [`withdrawn_checks`] names them.
//!
//! Reviewer-authored HR decision notes are not derived from the pilot's data and are kept.

use super::Config;
use sqlx::PgPool;
use uuid::Uuid;

/// (category, findings built from it per character, findings built from it on the account).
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

/// Account-level findings rebuilt from the findings in `DERIVED_FROM`.
const DERIVED: &[&str] = &[
    "fresh_character",
    "shared_corp_history",
    "counterparty_corp_cluster",
];
const DERIVED_FROM: &[&str] = &["isk_with_unregistered", "contract_with_unregistered"];

/// Checks whose source the account no longer shares: a category switched off on one of its
/// characters, or a revoked or transferred token. The runner keeps these findings instead of
/// deleting them as stale; retention removes them later.
pub async fn withdrawn_checks(
    db: &PgPool,
    account: Uuid,
) -> Result<Vec<&'static str>, sqlx::Error> {
    let withdrawn: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT r.category FROM scope_restrictions r
         JOIN characters c ON c.character_id = r.character_id
         WHERE c.account_id = $1",
    )
    .bind(account)
    .fetch_all(db)
    .await?;
    let token_lost: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM esi_tokens t
                        JOIN characters c ON c.character_id = t.character_id
                        WHERE c.account_id = $1 AND t.status IN ('revoked', 'owner_changed'))",
    )
    .bind(account)
    .fetch_one(db)
    .await?;
    Ok(frozen(&withdrawn, token_lost))
}

fn frozen(withdrawn: &[String], token_lost: bool) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for (category, per_character, account_level) in CATEGORIES {
        if token_lost || withdrawn.iter().any(|w| w == category) {
            out.extend_from_slice(per_character);
            out.extend_from_slice(account_level);
        }
    }
    if out.iter().any(|c| DERIVED_FROM.contains(c)) {
        out.extend_from_slice(DERIVED);
    }
    out.sort_unstable();
    out.dedup();
    out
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
    // HR snapshots share the report retention, counted from the switch-off.
    crate::hr_snapshot::purge(db, config.retention()).await?;
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::frozen;

    #[test]
    fn withdrawn_sources_freeze_their_checks() {
        assert!(frozen(&[], false).is_empty());
        let wallet = frozen(&["wallet".into()], false);
        assert!(wallet.contains(&"isk_with_unregistered"));
        assert!(wallet.contains(&"fresh_character"), "derived checks follow");
        assert!(!wallet.contains(&"hostile_mail"));
        let contacts = frozen(&["contacts".into()], false);
        assert!(contacts.contains(&"hostile_standings"));
        assert!(!contacts.contains(&"fresh_character"));
        let lost = frozen(&[], true);
        assert!(lost.contains(&"hostile_mail") && lost.contains(&"awox_kill"));
    }
}
