// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! One check run (Reporter's `runner.py`): lists → list changes → checks per account →
//! retention → reports and summaries → alerts.
//!
//! The scheduler queues a run every few minutes; a run that isn't due (RUN_EVERY since the last
//! one) returns at once unless forced. Lookups and the blacklist sheet have their own jobs.

use super::{
    Config,
    checks::{self, Checkpoint, Ctx, Finding},
    lists::{self, EntityLists},
    load_config, save_config,
};
use crate::AppState;
use chrono::{Duration, Utc};
use esi_engine::names::NameResolver;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

/// How often a full run happens.
pub const RUN_EVERY: Duration = Duration::minutes(30);

/// Bump when the hostile matching or severity rules change, so stored findings are re-checked
/// on the next run even if the list itself is the same.
const HOSTILE_RULES_VERSION: &str = "sovrel-1";
const HOSTILE_FLAGGED: &[&str] = &[
    "isk_with_unregistered",
    "contract_with_unregistered",
    "corp_hopping",
    "hostile_corp_history",
];

/// Inserts new findings and refreshes existing ones. A reviewer's status and `first_seen` are
/// kept. Returns (created, updated).
pub async fn save_findings(db: &PgPool, findings: &[Finding]) -> Result<(u64, u64), sqlx::Error> {
    // A repeated key: the last one wins.
    let mut by_key: HashMap<&str, &Finding> = HashMap::new();
    for f in findings {
        by_key.insert(&f.dedup_key, f);
    }
    let (mut created, mut updated) = (0, 0);
    let mut tx = db.begin().await?;
    for f in by_key.values() {
        let inserted: bool = sqlx::query_scalar(
            "INSERT INTO reporter_findings (account_id, character_id, check_name, subject_id,
                                            severity, evidence, dedup_key)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (dedup_key) DO UPDATE SET account_id = EXCLUDED.account_id,
                 character_id = EXCLUDED.character_id, subject_id = EXCLUDED.subject_id,
                 severity = EXCLUDED.severity, evidence = EXCLUDED.evidence, last_seen = NOW()
             RETURNING (xmax = 0)",
        )
        .bind(f.account_id)
        .bind(f.character_id)
        .bind(f.check_name)
        .bind(f.subject_id)
        .bind(f.severity)
        .bind(&f.evidence)
        .bind(&f.dedup_key)
        .fetch_one(&mut *tx)
        .await?;
        if inserted {
            created += 1;
        } else {
            updated += 1;
        }
    }
    tx.commit().await?;
    Ok((created, updated))
}

async fn checkpoint(db: &PgPool, character: i64) -> Result<Checkpoint, sqlx::Error> {
    let row: Option<(i64, i64, Option<chrono::DateTime<Utc>>)> = sqlx::query_as(
        "SELECT last_journal_ref, last_mail_id, last_run FROM reporter_checkpoints
         WHERE character_id = $1",
    )
    .bind(character)
    .fetch_optional(db)
    .await?;
    let (since_ref, since_mail, last_run) = row.unwrap_or((0, 0, None));
    // Fix the upper bounds first, so rows stored mid-run are left for the next run.
    let (ref_high, mail_high): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE((SELECT MAX(ref_id) FROM wallet_journal WHERE character_id = $1), 0),
                COALESCE((SELECT MAX(mail_id) FROM character_mail WHERE character_id = $1), 0)",
    )
    .bind(character)
    .fetch_one(db)
    .await?;
    Ok(Checkpoint {
        character_id: character,
        since_ref,
        ref_high,
        since_mail,
        mail_high,
        last_run,
    })
}

/// Every check for one account: character checks per character, then account checks.
pub async fn run_account(
    db: &PgPool,
    resolver: &NameResolver,
    config: &Config,
    lists: &EntityLists,
    account: Uuid,
) -> Result<(u64, u64), sqlx::Error> {
    let mut ctx = Ctx::new(db, resolver, config, lists, account).await?;
    let (mut created, mut updated) = (0, 0);
    let characters: Vec<i64> = ctx.own.keys().copied().collect();
    for character in characters {
        let cp = checkpoint(db, character).await?;
        let findings = checks::character_checks(&mut ctx, &cp).await?;
        let (c, u) = save_findings(db, &findings).await?;
        created += c;
        updated += u;
        sqlx::query(
            "INSERT INTO reporter_checkpoints (character_id, last_journal_ref, last_mail_id, last_run)
             VALUES ($1, $2, $3, NOW())
             ON CONFLICT (character_id) DO UPDATE SET
                 last_journal_ref = GREATEST(reporter_checkpoints.last_journal_ref, EXCLUDED.last_journal_ref),
                 last_mail_id = GREATEST(reporter_checkpoints.last_mail_id, EXCLUDED.last_mail_id),
                 last_run = NOW()",
        )
        .bind(character)
        .bind(cp.ref_high)
        .bind(cp.mail_high)
        .execute(db)
        .await?;
    }

    let findings = checks::account_checks(&mut ctx).await?;
    let (c, u) = save_findings(db, &findings).await?;
    created += c;
    updated += u;
    // Findings from data the pilot no longer shares can't be re-produced; keep them until
    // retention instead of deleting them as stale.
    let frozen = super::purge::withdrawn_checks(db, account).await?;
    let mut tx = db.begin().await?;
    for (check, subject) in checks::superseded(&findings) {
        sqlx::query(
            "DELETE FROM reporter_findings WHERE account_id = $1 AND check_name = $2
             AND subject_id = $3 AND status = 'new'",
        )
        .bind(account)
        .bind(check)
        .bind(subject)
        .execute(&mut *tx)
        .await?;
    }
    // Current-state checks: untouched findings not produced this run are stale.
    let keys: Vec<&str> = findings.iter().map(|f| f.dedup_key.as_str()).collect();
    sqlx::query(
        "DELETE FROM reporter_findings WHERE account_id = $1 AND check_name = ANY($2)
         AND status = 'new' AND NOT (dedup_key = ANY($3)) AND NOT (check_name = ANY($4))",
    )
    .bind(account)
    .bind(checks::CURRENT_ONLY)
    .bind(&keys)
    .bind(&frozen)
    .execute(&mut *tx)
    .await?;
    // A single-character watched contact is current state too.
    sqlx::query(
        "DELETE FROM reporter_findings WHERE account_id = $1
         AND check_name IN ('shared_watched_contact', 'watched_contact_single')
         AND status = 'new' AND NOT (dedup_key = ANY($2)) AND NOT (check_name = ANY($3))",
    )
    .bind(account)
    .bind(&keys)
    .bind(&frozen)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((created, updated))
}

/// Stored in `reporter` config. Bumping `HOSTILE_RULES_VERSION` or the hostile list changes it.
fn hostile_list_fingerprint(lists: &EntityLists) -> String {
    hex::encode(Sha256::digest(
        format!("{HOSTILE_RULES_VERSION}:{}", lists.fingerprint()).as_bytes(),
    ))
}

/// Brings stored findings in line with the current hostile list, when it (or the rules) changed.
pub async fn apply_list_changes(
    db: &PgPool,
    config: &mut Config,
    lists: &EntityLists,
) -> Result<Value, sqlx::Error> {
    let fingerprint = hostile_list_fingerprint(lists);
    if fingerprint == config.hostile_fingerprint {
        return Ok(json!({ "changed": false }));
    }
    let (updated, removed) = recheck_findings(db, config, lists, None).await?;
    // Rescan mail, so newly hostile parties are found in recent mail.
    sqlx::query("UPDATE reporter_checkpoints SET last_mail_id = 0")
        .execute(db)
        .await?;
    config.hostile_fingerprint = fingerprint;
    save_config(db, config).await?;
    tracing::info!(updated, removed, "Reporter: hostile list changed");
    Ok(json!({ "changed": true, "updated": updated, "removed": removed }))
}

/// Recomputes the hostile flag and severity of stored findings (all, or those about
/// `subjects`), and removes unreviewed hostile mail findings that no longer match.
pub async fn recheck_findings(
    db: &PgPool,
    config: &Config,
    lists: &EntityLists,
    subjects: Option<&[i64]>,
) -> Result<(u64, u64), sqlx::Error> {
    let medium_at = config.threshold("isk_medium_amount");
    let mail_cutoff = Utc::now() - config.days("hostile_mail_days");
    let mut flagged: Vec<&str> = HOSTILE_FLAGGED.to_vec();
    flagged.push("hostile_mail");
    let rows: Vec<(i64, String, Option<i64>, i16, String, Value, bool)> = sqlx::query_as(
        "SELECT f.id, f.check_name, f.subject_id, f.severity, f.status, f.evidence,
                (a.state_id IS NULL OR COALESCE(s.is_default, TRUE))
         FROM reporter_findings f JOIN accounts a ON a.id = f.account_id
         LEFT JOIN states s ON s.id = a.state_id
         WHERE f.check_name = ANY($1) AND ($2::bigint[] IS NULL OR f.subject_id = ANY($2))",
    )
    .bind(&flagged)
    .bind(subjects)
    .fetch_all(db)
    .await?;
    let (mut updated, mut removed) = (0u64, 0u64);
    let mut tx = db.begin().await?;
    for (id, check, subject, severity, status, mut ev, applicant) in rows {
        let hit = subject.and_then(|s| lists.hostile_hit(s));
        if check == "hostile_mail" {
            let sent = checks::parse_time(ev["window"]["start"].as_str());
            let too_old = !applicant && sent.is_some_and(|s| s < mail_cutoff);
            match hit {
                None if status == "new" => {
                    sqlx::query("DELETE FROM reporter_findings WHERE id = $1")
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                    removed += 1;
                }
                Some(_) if too_old && status == "new" => {
                    sqlx::query("DELETE FROM reporter_findings WHERE id = $1")
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                    removed += 1;
                }
                Some(h) => {
                    let now = (
                        json!(h.via.as_str()),
                        json!(h.hit.source),
                        json!(h.entity_id),
                    );
                    if (
                        ev["hostile_via"].clone(),
                        ev["hostile_source"].clone(),
                        ev["hostile_entity_id"].clone(),
                    ) != now
                    {
                        ev["hostile_via"] = now.0;
                        ev["hostile_source"] = now.1;
                        ev["hostile_entity_id"] = now.2;
                        sqlx::query("UPDATE reporter_findings SET evidence = $2 WHERE id = $1")
                            .bind(id)
                            .bind(&ev)
                            .execute(&mut *tx)
                            .await?;
                        updated += 1;
                    }
                }
                None => {}
            }
            continue;
        }
        let flag = hit.as_ref().map(|h| h.flag()).unwrap_or(Value::Null);
        let new_severity = match check.as_str() {
            "isk_with_unregistered" => checks::isk_severity(
                ev["ref_type"].as_str().unwrap_or(""),
                ev["amount"].as_f64().unwrap_or(0.0),
                medium_at,
            ),
            "contract_with_unregistered" => {
                if ev["giveaway"].as_bool().unwrap_or(false) {
                    super::MEDIUM
                } else {
                    super::LOW
                }
            }
            _ => {
                if hit.is_some() {
                    super::MEDIUM
                } else {
                    super::LOW
                }
            }
        };
        if ev["hostile"] == flag && severity == new_severity {
            continue;
        }
        ev["hostile"] = flag;
        sqlx::query("UPDATE reporter_findings SET evidence = $2, severity = $3 WHERE id = $1")
            .bind(id)
            .bind(&ev)
            .bind(new_severity)
            .execute(&mut *tx)
            .await?;
        updated += 1;
    }
    tx.commit().await?;
    Ok((updated, removed))
}

/// One check run at a time. Held on a single pooled connection so the unlock hits the same
/// session that took it; the connection closing also releases it.
const RUN_LOCK: i64 = 918_273_645;

/// A full run, if due (or `force`). A second run started while one is going returns at once.
pub async fn run(state: &AppState, force: bool) -> Result<Value, String> {
    let err = |e: sqlx::Error| e.to_string();
    let mut guard = state.db.acquire().await.map_err(err)?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(RUN_LOCK)
        .fetch_one(&mut *guard)
        .await
        .map_err(err)?;
    if !locked {
        return Ok(json!({ "skipped": "already running" }));
    }
    let result = run_locked(state, force).await;
    let _ = sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(RUN_LOCK)
        .execute(&mut *guard)
        .await;
    result
}

async fn run_locked(state: &AppState, force: bool) -> Result<Value, String> {
    let err = |e: sqlx::Error| e.to_string();
    let mut config = load_config(&state.db).await.map_err(err)?;
    if !force
        && config
            .last_run_at
            .is_some_and(|t| Utc::now() - t < RUN_EVERY)
    {
        return Ok(json!({ "skipped": "not due" }));
    }
    let started = Utc::now();
    let lists = lists::build(&state.db, &config).await.map_err(err)?;
    let list_changes = apply_list_changes(&state.db, &mut config, &lists)
        .await
        .map_err(err)?;

    let accounts: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT c.account_id FROM characters c
         JOIN accounts a ON a.id = c.account_id
         WHERE a.blacklisted_at IS NULL
         ORDER BY c.account_id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(err)?;
    let (mut created, mut updated, mut failed) = (0, 0, 0);
    for account in &accounts {
        match run_account(&state.db, &state.names, &config, &lists, *account).await {
            Ok((c, u)) => {
                created += c;
                updated += u;
            }
            Err(e) => {
                failed += 1;
                tracing::warn!(%account, error = %e, "Reporter: checks failed for an account");
            }
        }
    }
    let purged = super::purge::purge_expired(&state.db, &config)
        .await
        .map_err(err)?;

    let mut reports = Vec::new();
    for account in &accounts {
        match super::report::build(&state.db, &config, *account, None).await {
            Ok(r) => {
                if let Err(e) = super::report::save_summary(&state.db, *account, &r).await {
                    tracing::warn!(%account, error = %e, "Reporter: saving a summary failed");
                }
                reports.push((*account, r));
            }
            Err(e) => tracing::warn!(%account, error = %e, "Reporter: report failed"),
        }
    }
    // Registrations before their report items, so the notice comes first.
    let new_users = super::alerts::send_new_users(state, &mut config)
        .await
        .unwrap_or_else(|e| json!({ "error": e }));
    let tracked = super::alerts::track_items(state, &reports)
        .await
        .unwrap_or_else(|e| json!({ "error": e }));
    let alerts = super::alerts::send_new(state, &mut config, &reports)
        .await
        .unwrap_or_else(|e| json!({ "error": e }));

    let summary = json!({
        "accounts": accounts.len(),
        "failed": failed,
        "created": created,
        "updated": updated,
        "purged": purged,
        "hostile_list": list_changes,
        "list_entries": lists.len(),
        "hostile_entries": lists.hostile_count(),
        "new_users": new_users,
        "tracked": tracked,
        "alerts": alerts,
        "seconds": (Utc::now() - started).num_milliseconds() as f64 / 1000.0,
    });
    // Reload: alerts may have saved baselines meanwhile.
    let mut fresh = load_config(&state.db).await.map_err(err)?;
    fresh.last_run_at = Some(started);
    fresh.last_run = summary.clone();
    fresh.hostile_fingerprint = config.hostile_fingerprint.clone();
    save_config(&state.db, &fresh).await.map_err(err)?;
    Ok(summary)
}

/// The lookup job: a batch of counterparty lookups, then a recheck of findings about them (a
/// lookup can reveal a counterparty's hostile corp or alliance).
pub async fn run_lookups(state: &AppState) -> Result<Value, String> {
    let (ok, failed) = super::lookups::run(state).await?;
    if ok > 0 {
        let config = load_config(&state.db).await.map_err(|e| e.to_string())?;
        let lists = lists::build(&state.db, &config)
            .await
            .map_err(|e| e.to_string())?;
        recheck_findings(&state.db, &config, &lists, None)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(json!({ "fetched": ok, "failed": failed }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reporter::lists::{ListHit, ListName};

    #[test]
    fn hostile_fingerprint_matches_sha256_vector() {
        let mut entries = HashMap::new();
        entries.insert(
            10,
            ListHit {
                list: ListName::Hostile,
                source: "standing -10 from Home".into(),
            },
        );
        let lists = EntityLists::new(entries, HashMap::new());
        // SHA-256("10"), then SHA-256("sovrel-1:" + that hex). Stored on the reporter config.
        assert_eq!(
            hostile_list_fingerprint(&lists),
            "cf854c737479a4ea7470a9f95dff30e194f55a6b86fb44056b2539dcb3e74914"
        );
    }
}
