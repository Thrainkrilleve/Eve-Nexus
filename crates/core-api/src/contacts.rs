// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Corporation / alliance contact lists, for `standing_min` State rules.
//!
//! A `standing_min` rule names an owner (a corp or alliance) whose contact list decides who is
//! "blue". This sync reads that list from ESI with the token of any member character who granted
//! the contacts scope, stores it in `contact_standings`, and re-evaluates States when it changed.
//! Progress per owner is kept in `contact_sync_status`.

use crate::{
    AppState, state_engine,
    tokens::{self, RefreshError},
};
use serde::Deserialize;
use sqlx::PgPool;

/// Re-read each owner's contacts this often (ESI caches them for 5 minutes).
const RESYNC_AFTER_SECS: f64 = 30.0 * 60.0;
/// Characters tried per owner before giving up (tokens may turn out revoked).
const MAX_SOURCES: i64 = 5;

pub const CORP_CONTACTS_SCOPE: &str = "esi-corporations.read_contacts.v1";
pub const ALLIANCE_CONTACTS_SCOPE: &str = "esi-alliances.read_contacts.v1";

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Contact {
    pub contact_id: i64,
    pub contact_type: String,
    pub standing: f64,
}

/// Replaces `owner`'s stored contacts. Unknown contact types are skipped and standings are
/// clamped to [-10, 10] (the table's CHECK constraints). Returns whether anything changed.
pub async fn replace(db: &PgPool, owner: i64, contacts: &[Contact]) -> Result<bool, sqlx::Error> {
    let mut wanted: Vec<(i64, String, f32)> = contacts
        .iter()
        .filter(|c| {
            matches!(
                c.contact_type.as_str(),
                "character" | "corporation" | "alliance" | "faction"
            )
        })
        .map(|c| {
            (
                c.contact_id,
                c.contact_type.clone(),
                c.standing.clamp(-10.0, 10.0) as f32,
            )
        })
        .collect();
    wanted.sort_by_key(|c| c.0);
    wanted.dedup_by_key(|c| c.0);

    let mut tx = db.begin().await?;
    let current: Vec<(i64, String, f32)> = sqlx::query_as(
        "SELECT contact_id, contact_type, standing FROM contact_standings
         WHERE owner_id = $1 ORDER BY contact_id FOR UPDATE",
    )
    .bind(owner)
    .fetch_all(&mut *tx)
    .await?;
    if current == wanted {
        sqlx::query("UPDATE contact_standings SET synced_at = NOW() WHERE owner_id = $1")
            .bind(owner)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(false);
    }

    sqlx::query("DELETE FROM contact_standings WHERE owner_id = $1")
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    let ids: Vec<i64> = wanted.iter().map(|c| c.0).collect();
    let types: Vec<String> = wanted.iter().map(|c| c.1.clone()).collect();
    let standings: Vec<f32> = wanted.iter().map(|c| c.2).collect();
    sqlx::query(
        "INSERT INTO contact_standings (owner_id, contact_id, contact_type, standing)
         SELECT $1, * FROM UNNEST($2::bigint[], $3::text[], $4::real[])",
    )
    .bind(owner)
    .bind(&ids)
    .bind(&types)
    .bind(&standings)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}

/// Outcome of syncing one owner.
enum OwnerSync {
    /// Contacts read (or confirmed unchanged by ESI's ETag).
    Synced {
        kind: &'static str,
        source: i64,
        count: Option<usize>,
        changed: bool,
    },
    /// No usable member token: nothing to read the list with.
    NoSource(String),
}

async fn sync_owner(state: &AppState, owner: i64) -> Result<OwnerSync, String> {
    // Members who granted the matching scope, most recently refreshed first.
    let candidates: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT c.character_id, c.corporation_id = $1 AS is_corp
         FROM characters c JOIN esi_tokens t USING (character_id)
         WHERE t.status IN ('valid', 'missing_scopes')
           AND ((c.corporation_id = $1 AND t.granted_scopes @> ARRAY[$2])
             OR (c.alliance_id = $1 AND t.granted_scopes @> ARRAY[$3]))
         ORDER BY t.last_refreshed_at DESC NULLS LAST
         LIMIT $4",
    )
    .bind(owner)
    .bind(CORP_CONTACTS_SCOPE)
    .bind(ALLIANCE_CONTACTS_SCOPE)
    .bind(MAX_SOURCES)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    for (character_id, is_corp) in candidates {
        let access = match tokens::access_token(state, character_id).await {
            Ok(t) => t,
            // That token is dead; try the next member.
            Err(RefreshError::Revoked(_) | RefreshError::OwnerChanged | RefreshError::NoToken) => {
                continue;
            }
            Err(RefreshError::Transient(e)) => return Err(e),
        };
        let (kind, path) = if is_corp {
            ("corporation", format!("/corporations/{owner}/contacts"))
        } else {
            ("alliance", format!("/alliances/{owner}/contacts"))
        };
        let fetched = state
            .esi
            .get_all_x_pages::<Contact>(
                &path,
                &format!("contacts:{kind}:{owner}"),
                Some(access.token.as_str()),
                None,
            )
            .await
            .map_err(|e| e.to_string())?;
        let Some(page) = fetched else {
            return Ok(OwnerSync::Synced {
                kind,
                source: character_id,
                count: None,
                changed: false,
            });
        };
        let changed = replace(&state.db, owner, &page.items)
            .await
            .map_err(|e| e.to_string())?;
        // Data is stored; only now may ESI answer 304 for it.
        if let Some(etag) = &page.etag {
            state
                .esi
                .commit_etag(etag)
                .await
                .map_err(|e| e.to_string())?;
        }
        return Ok(OwnerSync::Synced {
            kind,
            source: character_id,
            count: Some(page.items.len()),
            changed,
        });
    }

    Ok(OwnerSync::NoSource(format!(
        "No member of {owner} has a usable token with {CORP_CONTACTS_SCOPE} (corporation) or \
         {ALLIANCE_CONTACTS_SCOPE} (alliance). Turn on Corp & alliance contacts under \
         Admin → Organisation, or have a member grant it."
    )))
}

#[derive(Debug, Default)]
pub struct SweepReport {
    pub synced: usize,
    pub without_source: usize,
    pub changed: bool,
}

/// Syncs every owner named by a `standing_min` rule, and every home corporation and alliance,
/// whose list is older than 30 minutes, then
/// re-evaluates all accounts if any list changed.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let owners: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT o.id FROM (
             SELECT r.entity_id AS id FROM state_rules r WHERE r.entity_type = 'standing_min'
             -- Home corporations and alliances: their standings fill the background checks'
             -- hostile and friendly lists (reporter/lists.rs).
             UNION SELECT u.eve_id FROM org_units u
             WHERE u.kind IN ('corporation', 'alliance') AND u.eve_id IS NOT NULL
         ) o
         WHERE NOT EXISTS (
             SELECT 1 FROM contact_sync_status s
             WHERE s.owner_id = o.id
               AND s.attempted_at > NOW() - make_interval(secs => $1))",
    )
    .bind(RESYNC_AFTER_SECS)
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;

    let mut report = SweepReport::default();
    let mut errors = Vec::new();
    for owner in owners {
        let outcome = sync_owner(state, owner).await;
        let status = match &outcome {
            Ok(OwnerSync::Synced {
                kind,
                source,
                count,
                changed,
            }) => {
                report.synced += 1;
                report.changed |= changed;
                sqlx::query(
                    "INSERT INTO contact_sync_status
                         (owner_id, owner_kind, source_character_id, attempted_at, synced_at, contact_count, last_error)
                     VALUES ($1, $2, $3, NOW(), NOW(), $4, NULL)
                     ON CONFLICT (owner_id) DO UPDATE SET
                         owner_kind = EXCLUDED.owner_kind,
                         source_character_id = EXCLUDED.source_character_id,
                         attempted_at = NOW(), synced_at = NOW(),
                         contact_count = COALESCE(EXCLUDED.contact_count, contact_sync_status.contact_count),
                         last_error = NULL",
                )
                .bind(owner)
                .bind(kind)
                .bind(source)
                .bind(count.map(|c| c as i32))
                .execute(&state.db)
                .await
            }
            Ok(OwnerSync::NoSource(why)) | Err(why) => {
                if matches!(outcome, Ok(OwnerSync::NoSource(_))) {
                    report.without_source += 1;
                    tracing::warn!(owner, "{why}");
                } else {
                    errors.push(format!("{owner}: {why}"));
                }
                sqlx::query(
                    "INSERT INTO contact_sync_status (owner_id, attempted_at, last_error)
                     VALUES ($1, NOW(), $2)
                     ON CONFLICT (owner_id) DO UPDATE SET attempted_at = NOW(), last_error = EXCLUDED.last_error",
                )
                .bind(owner)
                .bind(why)
                .execute(&state.db)
                .await
            }
        };
        if let Err(e) = status {
            errors.push(format!("{owner}: could not record sync status: {e}"));
        }
    }

    if report.changed {
        // A contact list change can move any account in or out of a standings-based State.
        state_engine::reevaluate_all(&state.db).await?;
    }
    if !errors.is_empty() {
        return Err(errors.join("; "));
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

    fn contact(id: i64, kind: &str, standing: f64) -> Contact {
        Contact {
            contact_id: id,
            contact_type: kind.into(),
            standing,
        }
    }

    #[tokio::test]
    async fn replace_detects_changes_and_sanitizes() {
        let Some(db) = db().await else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let owner: i64 = 4_000_000_000 + (rand::random::<u32>() % 1_000_000) as i64;
        let count = |db: PgPool| async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM contact_standings WHERE owner_id = $1",
            )
            .bind(owner)
            .fetch_one(&db)
            .await
            .unwrap()
        };

        let list = vec![
            contact(99000001, "alliance", 10.0),
            contact(98000001, "corporation", -5.0),
            contact(2112000001, "character", 12.0), // clamped to 10
            contact(1, "unknown_type", 5.0),        // skipped
        ];
        assert!(
            replace(&db, owner, &list).await.unwrap(),
            "first write changes"
        );
        assert_eq!(count(db.clone()).await, 3);
        assert!(
            !replace(&db, owner, &list).await.unwrap(),
            "same list: no change"
        );

        let clamped: f32 = sqlx::query_scalar(
            "SELECT standing FROM contact_standings WHERE owner_id = $1 AND contact_id = 2112000001",
        )
        .bind(owner)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(clamped, 10.0);

        assert!(
            replace(&db, owner, &list[..1]).await.unwrap(),
            "shrunk list changes"
        );
        assert_eq!(count(db.clone()).await, 1);
        assert!(
            replace(&db, owner, &[]).await.unwrap(),
            "emptied list changes"
        );
        assert_eq!(count(db.clone()).await, 0);
    }
}
