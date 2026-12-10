// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Postgres, Transaction};
use std::net::IpAddr;
use uuid::Uuid;

#[derive(Debug)]
#[allow(dead_code)] // returned for callers (Discord sync, admin tooling) that react to changes
pub struct StateTransition {
    pub account_id: Uuid,
    pub previous_state_id: Option<Uuid>,
    pub new_state_id: Uuid,
    pub changed: bool,
}

/// Makes sure an account that still owns characters has exactly one Main.
/// Needed after a character transfer moves an account's Main away. Promotes the
/// longest-linked remaining character.
pub async fn ensure_main(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE characters SET is_main = TRUE, updated_at = NOW()
         WHERE character_id = (
             SELECT character_id FROM characters
             WHERE account_id = $1
             ORDER BY created_at ASC, character_id ASC
             LIMIT 1
         )
         AND NOT EXISTS (SELECT 1 FROM characters WHERE account_id = $1 AND is_main)",
    )
    .bind(account_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Evaluates the highest-priority State an account qualifies for based on its Main character.
/// ESI scopes are the organisation's categories, not this State's, so a State change does not
/// touch token status.
///
/// Rule types:
/// - `corporation` / `alliance` / `faction`: the Main's affiliation equals `entity_id`.
/// - `standing_min`: on `entity_id`'s contact list (`contact_standings`), the Main's character,
///   corporation, or alliance holds a standing >= `min_standing`.
pub async fn evaluate_account_state(
    db: &PgPool,
    account_id: Uuid,
    client_ip: Option<IpAddr>,
) -> Result<StateTransition, sqlx::Error> {
    let mut tx = db.begin().await?;

    let locked: LockedAccount = sqlx::query_as(
        "SELECT state_id,
                blacklisted_at IS NOT NULL AS blacklisted,
                state_override_id,
                (state_override_until IS NOT NULL AND state_override_until <= NOW()) AS override_expired
         FROM accounts WHERE id = $1 FOR UPDATE",
    )
    .bind(account_id)
    .fetch_one(&mut *tx)
    .await?;

    // An expired override is cleared first. A live one is applied after affiliation is known,
    // so leaving the organisation can expire a non-member override or flag a member one.
    if locked.state_override_id.is_some() && locked.override_expired {
        clear_override_columns(&mut tx, account_id).await?;
    }
    let mut override_id = if locked.override_expired {
        None
    } else {
        locked.state_override_id
    };

    ensure_main(&mut tx, account_id).await?;
    // Give the main's corporation its page if it is in a member alliance.
    crate::org::place(&mut tx, Some(account_id)).await?;

    let main_char: Option<(i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT character_id, corporation_id, alliance_id, faction_id
         FROM characters
         WHERE account_id = $1 AND is_main = TRUE",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await?;

    // A blacklisted account matches no rule: it stays in the default State.
    let matched_state: Option<(Uuid,)> = match main_char.filter(|_| !locked.blacklisted) {
        Some((char_id, corp_id, alliance_id, faction_id)) => {
            sqlx::query_as(
                "SELECT s.id
                 FROM states s
                 JOIN state_rules r ON r.state_id = s.id
                 WHERE (r.entity_type = 'corporation' AND r.entity_id = $1)
                    OR (r.entity_type = 'alliance'    AND r.entity_id = $2)
                    OR (r.entity_type = 'faction'     AND r.entity_id = $3)
                    OR (r.entity_type = 'standing_min' AND EXISTS (
                            SELECT 1 FROM contact_standings cs
                            WHERE cs.owner_id = r.entity_id
                              AND cs.contact_id IN ($4, $1, $2)
                              AND cs.standing >= r.min_standing))
                 ORDER BY s.priority DESC
                 LIMIT 1",
            )
            .bind(corp_id)
            .bind(alliance_id)
            .bind(faction_id)
            .bind(char_id)
            .fetch_optional(&mut *tx)
            .await?
        }
        None => None,
    };

    // Fall back to the single default state ('guest') if no rule matches.
    let new_state_id = match matched_state {
        Some((id,)) => id,
        None => {
            let default_state: (Uuid,) =
                sqlx::query_as("SELECT id FROM states WHERE is_default = TRUE")
                    .fetch_one(&mut *tx)
                    .await?;
            default_state.0
        }
    };

    let natural_state_id = new_state_id;
    if let Some(forced) = override_id {
        let natural_member = is_member_state(&mut tx, natural_state_id).await?;
        let forced_member = is_member_state(&mut tx, forced).await?;
        if !natural_member && forced_member {
            flag_member_override(&mut tx, account_id, forced, natural_state_id, client_ip).await?;
        } else if !natural_member {
            clear_override_columns(&mut tx, account_id).await?;
            sqlx::query(
                "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
                 VALUES ('user.state_override_expired', 'account', $1, $2, $3::inet)",
            )
            .bind(account_id.to_string())
            .bind(serde_json::json!({
                "previous_state_id": forced,
                "natural_state_id": natural_state_id,
                "reason": "left organization",
            }))
            .bind(client_ip.map(|ip| ip.to_string()))
            .execute(&mut *tx)
            .await?;
            override_id = None;
        }
    }

    let effective = override_id.unwrap_or(natural_state_id);
    let previous_member = match locked.state_id {
        Some(id) => is_member_state(&mut tx, id).await?,
        None => false,
    };
    let effective_member = is_member_state(&mut tx, effective).await?;
    let dropped = if previous_member && !effective_member {
        crate::groups::drop_manual_left_org(&mut tx, account_id, client_ip).await?
    } else {
        0
    };

    let changed = locked.state_id != Some(effective);

    // Automatic groups follow the effective State. Manual ones were dropped above when the
    // pilot fell out of a member State.
    let pruned = crate::groups::prune_ineligible(&mut tx, account_id, effective, client_ip).await?;
    // Discord roles, the next request's permissions, and OIDC claims follow this transaction.
    if changed || pruned > 0 || dropped > 0 {
        crate::discord::queue_sync(&mut tx, account_id).await?;
    }

    if changed {
        sqlx::query("UPDATE accounts SET state_id = $1, updated_at = NOW() WHERE id = $2")
            .bind(effective)
            .bind(account_id)
            .execute(&mut *tx)
            .await?;

        sqlx::query(
            "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
             VALUES ('user.state_changed', 'account', $1, $2, $3::inet)",
        )
        .bind(account_id.to_string())
        .bind(serde_json::json!({
            "previous_state_id": locked.state_id,
            "new_state_id": effective,
            "reason": if override_id.is_some() { "state_override" } else { "affiliation" }
        }))
        .bind(client_ip.map(|ip| ip.to_string()))
        .execute(&mut *tx)
        .await?;
    }

    // Smart groups follow the State and everything else their rules read.
    crate::smart_groups::check_account(&mut tx, account_id, client_ip).await?;

    tx.commit().await?;

    Ok(StateTransition {
        account_id,
        previous_state_id: locked.state_id,
        new_state_id: effective,
        changed,
    })
}

/// A member State names a corporation or an alliance. Guest (no such rule) and Blue
/// (standings or faction only) are not.
async fn is_member_state(
    tx: &mut Transaction<'_, Postgres>,
    state_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM state_rules
            WHERE state_id = $1 AND entity_type IN ('corporation', 'alliance')
         )",
    )
    .bind(state_id)
    .fetch_one(&mut **tx)
    .await
}

/// One flag per override while affiliation stays outside the organisation.
async fn flag_member_override(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    forced: Uuid,
    natural: Uuid,
    client_ip: Option<IpAddr>,
) -> Result<(), sqlx::Error> {
    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM audit_logs
            WHERE action = 'user.state_override_held'
              AND target_type = 'account' AND target_id = $1
              AND metadata->>'state_id' = $2
              AND created_at >= COALESCE(
                    (SELECT state_override_at FROM accounts WHERE id = $3), NOW())
         )",
    )
    .bind(account_id.to_string())
    .bind(forced.to_string())
    .bind(account_id)
    .fetch_one(&mut **tx)
    .await?;
    if already {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
         VALUES ('user.state_override_held', 'account', $1, $2, $3::inet)",
    )
    .bind(account_id.to_string())
    .bind(serde_json::json!({
        "state_id": forced,
        "natural_state_id": natural,
        "reason": "left organization",
        "held_member_state": true,
    }))
    .bind(client_ip.map(|ip| ip.to_string()))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct LockedAccount {
    state_id: Option<Uuid>,
    blacklisted: bool,
    state_override_id: Option<Uuid>,
    override_expired: bool,
}

async fn clear_override_columns(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE accounts
         SET state_override_id = NULL, state_override_reason = NULL,
             state_override_by = NULL, state_override_at = NULL,
             state_override_until = NULL, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(account_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub fn clean_reason(reason: Option<String>) -> Result<Option<String>, &'static str> {
    let Some(reason) = reason else {
        return Ok(None);
    };
    let reason = reason.trim();
    if reason.is_empty() {
        return Ok(None);
    }
    if reason.chars().count() > 500 {
        return Err("Keep the reason under 500 characters");
    }
    Ok(Some(reason.to_string()))
}

pub fn clean_until(until: Option<DateTime<Utc>>) -> Result<Option<DateTime<Utc>>, &'static str> {
    if let Some(until) = until
        && until <= Utc::now()
    {
        return Err("Expiry has to be in the future");
    }
    Ok(until)
}

/// Forces `state_id` and records the override. Caller has already checked permission and
/// that the actor may grant this State. Prunes automatic groups and queues Discord sync.
pub async fn write_override(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    state_id: Uuid,
    reason: Option<String>,
    until: Option<DateTime<Utc>>,
    actor: Uuid,
    ip: Option<IpAddr>,
) -> Result<StateTransition, sqlx::Error> {
    let row: Option<(Option<Uuid>,)> =
        sqlx::query_as("SELECT state_id FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(account_id)
            .fetch_optional(&mut **tx)
            .await?;
    let Some((previous,)) = row else {
        return Err(sqlx::Error::RowNotFound);
    };
    let state_exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM states WHERE id = $1)")
            .bind(state_id)
            .fetch_one(&mut **tx)
            .await?;
    if !state_exists {
        return Err(sqlx::Error::RowNotFound);
    }
    sqlx::query(
        "UPDATE accounts
         SET state_id = $2, state_override_id = $2, state_override_reason = $3,
             state_override_by = $4, state_override_at = NOW(), state_override_until = $5,
             updated_at = NOW()
         WHERE id = $1",
    )
    .bind(account_id)
    .bind(state_id)
    .bind(&reason)
    .bind(actor)
    .bind(until)
    .execute(&mut **tx)
    .await?;
    let changed = previous != Some(state_id);
    let previous_member = match previous {
        Some(id) => is_member_state(tx, id).await?,
        None => false,
    };
    let dropped = if previous_member && !is_member_state(tx, state_id).await? {
        crate::groups::drop_manual_left_org(tx, account_id, ip).await?
    } else {
        0
    };
    let pruned = crate::groups::prune_ineligible(tx, account_id, state_id, ip).await?;
    if changed || pruned > 0 || dropped > 0 {
        crate::discord::queue_sync(tx, account_id).await?;
    }
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, 'user.state_overridden', 'account', $2, $3, $4::inet)",
    )
    .bind(actor)
    .bind(account_id.to_string())
    .bind(serde_json::json!({
        "previous_state_id": previous,
        "state_id": state_id,
        "reason": reason,
        "until": until,
    }))
    .bind(ip.map(|i| i.to_string()))
    .execute(&mut **tx)
    .await?;
    crate::smart_groups::check_account(tx, account_id, ip).await?;
    Ok(StateTransition {
        account_id,
        previous_state_id: previous,
        new_state_id: state_id,
        changed,
    })
}

/// Clears an override inside `tx` and audits it. Returns false when there was nothing to
/// clear (or it was for a different State when `only_state` is set). The caller commits
/// and then runs [`evaluate_account_state`] so the account goes back to affiliation.
pub async fn clear_override_row(
    tx: &mut Transaction<'_, Postgres>,
    account_id: Uuid,
    only_state: Option<Uuid>,
    actor: Uuid,
    ip: Option<IpAddr>,
) -> Result<bool, sqlx::Error> {
    let cleared: Option<(Uuid,)> = sqlx::query_as(
        "UPDATE accounts
         SET state_override_id = NULL, state_override_reason = NULL,
             state_override_by = NULL, state_override_at = NULL,
             state_override_until = NULL, updated_at = NOW()
         WHERE id = $1 AND state_override_id IS NOT NULL
           AND ($2::uuid IS NULL OR state_override_id = $2)
         RETURNING state_override_id",
    )
    .bind(account_id)
    .bind(only_state)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((previous,)) = cleared else {
        return Ok(false);
    };
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, 'user.state_override_cleared', 'account', $2, $3, $4::inet)",
    )
    .bind(actor)
    .bind(account_id.to_string())
    .bind(serde_json::json!({ "previous_state_id": previous }))
    .bind(ip.map(|i| i.to_string()))
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

/// Re-evaluates every account's State, e.g. after rules or contact lists changed.
/// Returns how many accounts changed State.
pub async fn reevaluate_all(db: &PgPool) -> Result<usize, String> {
    let accounts: Vec<Uuid> =
        sqlx::query_scalar("SELECT DISTINCT account_id FROM characters WHERE is_main")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    let (mut changed, mut failures) = (0, 0);
    for account in accounts {
        match evaluate_account_state(db, account, None).await {
            Ok(t) if t.changed => changed += 1,
            Ok(_) => {}
            Err(e) => {
                failures += 1;
                tracing::error!(%account, error = %e, "Could not re-evaluate account State");
            }
        }
    }
    if failures > 0 {
        return Err(format!("{failures} account State evaluations failed"));
    }
    Ok(changed)
}

/// Runs against a real migrated database when `DATABASE_URL` is set (skipped otherwise).
/// Uses random entity ids so it doesn't collide with other data, and cleans up after itself.
#[cfg(test)]
mod pg_tests {
    use super::*;

    async fn db() -> Option<PgPool> {
        let url = std::env::var("DATABASE_URL").ok()?;
        let db = PgPool::connect(&url).await.expect("connect DATABASE_URL");
        // Apply migrations so a fresh database (e.g. a CI service container) works.
        // sqlx takes an advisory lock, so parallel tests migrating at once is safe.
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("apply migrations");
        Some(db)
    }

    async fn state_slug(db: &PgPool, account: Uuid) -> String {
        sqlx::query_scalar(
            "SELECT s.slug FROM accounts a JOIN states s ON s.id = a.state_id WHERE a.id = $1",
        )
        .bind(account)
        .fetch_one(db)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn evaluates_affiliation_standings_scopes_and_main() {
        let Some(db) = db().await else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let n: i64 = 1_000_000 + (rand::random::<u32>() % 1_000_000) as i64;
        let (corp, other_corp, alliance, owner, char_a, char_b) =
            (n, n + 1, n + 2, n + 3, n + 4, n + 5);
        let tag = format!("t{n}");

        let member: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Member', $2) RETURNING id",
        )
        .bind(format!("{tag}-member"))
        .bind((n % 100_000) as i32 + 1_000_000)
        .fetch_one(&db)
        .await
        .unwrap();
        let blue: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Blue', $2) RETURNING id",
        )
        .bind(format!("{tag}-blue"))
        .bind((n % 100_000) as i32 + 500_000)
        .fetch_one(&db)
        .await
        .unwrap();

        sqlx::query("INSERT INTO state_rules (state_id, entity_type, entity_id) VALUES ($1, 'corporation', $2)")
            .bind(member).bind(corp).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO state_rules (state_id, entity_type, entity_id, min_standing) VALUES ($1, 'standing_min', $2, 5)")
            .bind(blue).bind(owner).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO contact_standings (owner_id, contact_id, contact_type, standing) VALUES ($1, $2, 'alliance', 7.5)")
            .bind(owner).bind(alliance).execute(&db).await.unwrap();

        let account: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
        // Two characters, neither marked main: ensure_main must promote the oldest (char_a).
        for (cid, age) in [(char_a, "2 days"), (char_b, "1 day")] {
            sqlx::query(
                "INSERT INTO characters (character_id, account_id, character_name, owner_hash, corporation_id, created_at)
                 VALUES ($1, $2, $3, 'h', $4, NOW() - $5::interval)",
            )
            .bind(cid).bind(account).bind(format!("{tag}-{cid}")).bind(corp).bind(age)
            .execute(&db).await.unwrap();
            sqlx::query(r"INSERT INTO esi_tokens (character_id, encrypted_refresh_token, nonce, granted_scopes) VALUES ($1, '\x00', '\x00', '{publicData}')")
                .bind(cid).execute(&db).await.unwrap();
        }

        // 1. Corp rule -> Member. Scopes are not a State concern: tokens stay valid.
        let t = evaluate_account_state(&db, account, Some("198.51.100.7".parse().unwrap()))
            .await
            .unwrap();
        assert!(t.changed);
        assert_eq!(state_slug(&db, account).await, format!("{tag}-member"));
        let main: i64 = sqlx::query_scalar(
            "SELECT character_id FROM characters WHERE account_id = $1 AND is_main",
        )
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(main, char_a, "oldest character promoted to main");
        let flagged: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM esi_tokens WHERE character_id IN ($1, $2) AND status = 'missing_scopes'",
        ).bind(char_a).bind(char_b).fetch_one(&db).await.unwrap();
        assert_eq!(
            flagged, 0,
            "a State change does not mark tokens missing scopes"
        );
        let ip: String = sqlx::query_scalar(
            "SELECT host(client_ip) FROM audit_logs WHERE action = 'user.state_changed' AND target_id = $1 ORDER BY id DESC LIMIT 1",
        ).bind(account.to_string()).fetch_one(&db).await.unwrap();
        assert_eq!(ip, "198.51.100.7", "client IP written as inet");

        // A group only Members may join, with this account in it and another pending request.
        let group: Uuid = sqlx::query_scalar(
            "INSERT INTO groups (slug, name, kind) VALUES ($1, 'Members only', 'requestable') RETURNING id",
        )
        .bind(format!("{tag}-group"))
        .fetch_one(&db)
        .await
        .unwrap();
        let blue_group: Uuid = sqlx::query_scalar(
            "INSERT INTO groups (slug, name, kind) VALUES ($1, 'Blues welcome', 'open') RETURNING id",
        )
        .bind(format!("{tag}-bluegroup"))
        .fetch_one(&db)
        .await
        .unwrap();
        for (g, st) in [(group, member), (blue_group, member), (blue_group, blue)] {
            sqlx::query("INSERT INTO group_eligible_states (group_id, state_id) VALUES ($1, $2)")
                .bind(g)
                .bind(st)
                .execute(&db)
                .await
                .unwrap();
        }
        for g in [group, blue_group] {
            sqlx::query("INSERT INTO group_memberships (group_id, account_id) VALUES ($1, $2)")
                .bind(g)
                .bind(account)
                .execute(&db)
                .await
                .unwrap();
        }

        // 2. Leave corp, join a blue alliance -> standings rule -> Blue; tokens valid again.
        sqlx::query(
            "UPDATE characters SET corporation_id = $1, alliance_id = $2 WHERE character_id = $3",
        )
        .bind(other_corp)
        .bind(alliance)
        .bind(char_a)
        .execute(&db)
        .await
        .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(state_slug(&db, account).await, format!("{tag}-blue"));
        let valid: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM esi_tokens WHERE character_id IN ($1, $2) AND status = 'valid'",
        )
        .bind(char_a)
        .bind(char_b)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(valid, 2);
        let groups: Vec<Uuid> =
            sqlx::query_scalar("SELECT group_id FROM group_memberships WHERE account_id = $1")
                .bind(account)
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(
            groups,
            vec![blue_group],
            "Members-only group dropped, Blue-eligible group kept"
        );
        let audited: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs WHERE action = 'group.member_removed' AND target_id = $1",
        )
        .bind(group.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(audited, 1);

        // 3. Standing drops below the threshold -> default state.
        sqlx::query("UPDATE contact_standings SET standing = 2 WHERE owner_id = $1")
            .bind(owner)
            .execute(&db)
            .await
            .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(state_slug(&db, account).await, "guest");

        // Cleanup (audit rows are append-only by design and stay).
        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM contact_standings WHERE owner_id = $1")
            .bind(owner)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM groups WHERE id IN ($1, $2)")
            .bind(group)
            .bind(blue_group)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM states WHERE id IN ($1, $2)")
            .bind(member)
            .bind(blue)
            .execute(&db)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn manual_add_survives_member_states_and_drops_on_leaving() {
        let Some(db) = db().await else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let n: i64 = 2_000_000 + (rand::random::<u32>() % 1_000_000) as i64;
        let tag = format!("leave{n}");
        let (corp_a, corp_b, outsider, char_id) = (n, n + 1, n + 2, n + 3);
        let priority = (n % 80_000) as i32 + 2_000_000;

        let member_a: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Member A', $2) RETURNING id",
        )
        .bind(format!("{tag}-a"))
        .bind(priority)
        .fetch_one(&db)
        .await
        .unwrap();
        let member_b: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Member B', $2) RETURNING id",
        )
        .bind(format!("{tag}-b"))
        .bind(priority + 1)
        .fetch_one(&db)
        .await
        .unwrap();
        let blue: Uuid = sqlx::query_scalar(
            "INSERT INTO states (slug, name, priority) VALUES ($1, 'Blue', $2) RETURNING id",
        )
        .bind(format!("{tag}-blue"))
        .bind(priority + 2)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO state_rules (state_id, entity_type, entity_id) VALUES ($1, 'corporation', $2), ($3, 'corporation', $4)",
        )
        .bind(member_a)
        .bind(corp_a)
        .bind(member_b)
        .bind(corp_b)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO state_rules (state_id, entity_type, entity_id, min_standing) VALUES ($1, 'standing_min', $2, 0)",
        )
        .bind(blue)
        .bind(outsider)
        .execute(&db)
        .await
        .unwrap();

        let account: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
             VALUES ($1, $2, $3, 'h', TRUE, $4)",
        )
        .bind(char_id)
        .bind(account)
        .bind(format!("{tag}-pilot"))
        .bind(corp_a)
        .execute(&db)
        .await
        .unwrap();

        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(state_slug(&db, account).await, format!("{tag}-a"));

        let group: Uuid = sqlx::query_scalar(
            "INSERT INTO groups (slug, name, kind) VALUES ($1, 'IT', 'hidden') RETURNING id",
        )
        .bind(format!("{tag}-it"))
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO group_memberships (group_id, account_id, source) VALUES ($1, $2, 'manual')",
        )
        .bind(group)
        .bind(account)
        .execute(&db)
        .await
        .unwrap();

        // Member State A to member State B keeps the manual add.
        sqlx::query("UPDATE characters SET corporation_id = $1 WHERE character_id = $2")
            .bind(corp_b)
            .bind(char_id)
            .execute(&db)
            .await
            .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(state_slug(&db, account).await, format!("{tag}-b"));
        let still: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM group_memberships WHERE group_id = $1 AND account_id = $2 AND source = 'manual'",
        )
        .bind(group)
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(still, 1, "manual add stays between member States");

        // Falling to Guest removes it and audits the reason.
        sqlx::query("UPDATE characters SET corporation_id = $1 WHERE character_id = $2")
            .bind(outsider)
            .bind(char_id)
            .execute(&db)
            .await
            .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(state_slug(&db, account).await, "guest");
        let gone: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM group_memberships WHERE account_id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(gone, 0, "manual add removed on leaving");
        let reason: String = sqlx::query_scalar(
            "SELECT metadata->>'reason' FROM audit_logs
             WHERE action = 'group.member_removed' AND target_id = $1
             ORDER BY id DESC LIMIT 1",
        )
        .bind(group.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(reason, "left organization");

        // Back in a member State, with a manual add and an override that forces one.
        sqlx::query("UPDATE characters SET corporation_id = $1 WHERE character_id = $2")
            .bind(corp_a)
            .bind(char_id)
            .execute(&db)
            .await
            .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        sqlx::query(
            "INSERT INTO group_memberships (group_id, account_id, source) VALUES ($1, $2, 'manual')",
        )
        .bind(group)
        .bind(account)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE accounts SET state_id = $2, state_override_id = $2, state_override_at = NOW()
             WHERE id = $1",
        )
        .bind(account)
        .bind(member_b)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("UPDATE characters SET corporation_id = $1 WHERE character_id = $2")
            .bind(outsider)
            .bind(char_id)
            .execute(&db)
            .await
            .unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        evaluate_account_state(&db, account, None).await.unwrap();
        assert_eq!(
            state_slug(&db, account).await,
            format!("{tag}-b"),
            "a member-State override is not cleared when affiliation leaves the org"
        );
        let kept: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM group_memberships WHERE group_id = $1 AND account_id = $2",
        )
        .bind(group)
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(
            kept, 1,
            "manual add stays while the override forces a member State"
        );
        let flags: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs
             WHERE action = 'user.state_override_held' AND target_id = $1
               AND metadata->>'reason' = 'left organization'",
        )
        .bind(account.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(flags, 1, "the held member override is flagged once");

        // A non-member override expires once affiliation itself is non-member.
        sqlx::query(
            "UPDATE accounts SET state_id = $2, state_override_id = $2, state_override_at = NOW()
             WHERE id = $1",
        )
        .bind(account)
        .bind(blue)
        .execute(&db)
        .await
        .unwrap();
        // Affiliation is still the outsider corp, so natural state is Guest, and Blue is not a
        // member State: the override expires on the next check.
        evaluate_account_state(&db, account, None).await.unwrap();
        let override_left: Option<Uuid> =
            sqlx::query_scalar("SELECT state_override_id FROM accounts WHERE id = $1")
                .bind(account)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(
            override_left.is_none(),
            "non-member override expires on leaving"
        );
        let expired: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM audit_logs
             WHERE action = 'user.state_override_expired' AND target_id = $1
               AND metadata->>'reason' = 'left organization'",
        )
        .bind(account.to_string())
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(expired, 1);

        sqlx::query("DELETE FROM accounts WHERE id = $1")
            .bind(account)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM groups WHERE id = $1")
            .bind(group)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM states WHERE id IN ($1, $2, $3)")
            .bind(member_a)
            .bind(member_b)
            .bind(blue)
            .execute(&db)
            .await
            .unwrap();
    }
}
