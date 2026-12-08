// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Audit log viewer (`GET /api/v1/admin/audit`), and the per-account history the Users page shows.
//!
//! The log is append-only (see 0004_hardening.sql); this module only reads it. Entries name
//! their actor and target by ID, so labels (a main character, a group or State name) are looked
//! up when the page is built: a renamed group shows its current name.

use crate::{
    AppState,
    admin::{AdminError, bad, db_error},
    session::CurrentAccount,
};
use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub const PERMISSION: &str = "admin.audit.view";
pub const PAGE_SIZE: i64 = 50;

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/audit", get(list))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Entry {
    pub id: i64,
    pub created_at: DateTime<Utc>,
    pub action: String,
    pub actor_account_id: Option<Uuid>,
    pub target_type: String,
    pub target_id: String,
    pub metadata: serde_json::Value,
    pub client_ip: Option<String>,
    /// Filled in by `label`: the actor's main character.
    #[sqlx(skip)]
    pub actor_name: Option<String>,
    /// Filled in by `label`: what the target is called now.
    #[sqlx(skip)]
    pub target_label: Option<String>,
}

/// The filters the viewer offers. All optional; combined with AND.
#[derive(Deserialize, Default)]
pub struct Filter {
    /// Exact action, or a prefix ending in "." (`group.` = every group action).
    pub action: Option<String>,
    /// Entries this account did.
    pub actor: Option<Uuid>,
    /// Entries about this account: as the target, in the metadata, about one of its
    /// characters, or done by it.
    pub account: Option<Uuid>,
    /// Text in the target ID or the metadata.
    pub q: Option<String>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    /// 0-based.
    #[serde(default)]
    pub page: i64,
}

/// `%` and `_` typed by an admin match literally.
pub fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// One page of entries, newest first, plus whether an older page exists.
pub async fn fetch(
    db: &sqlx::PgPool,
    f: &Filter,
    limit: i64,
) -> Result<(Vec<Entry>, bool), AdminError> {
    if f.page < 0 || f.page > 200 {
        return Err(bad("Page out of range"));
    }
    let (action_exact, action_prefix) =
        match f.action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(a) if a.ends_with('.') => (None, Some(format!("{}%", like_escape(a)))),
            Some(a) => (Some(a.to_string()), None),
            None => (None, None),
        };
    let q =
        f.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", like_escape(s)));
    let account = f.account.map(|a| a.to_string());

    let mut rows: Vec<Entry> = sqlx::query_as(
        "SELECT id, created_at, action, actor_account_id, target_type, target_id, metadata,
                host(client_ip) AS client_ip
         FROM audit_logs l
         WHERE ($1::text IS NULL OR l.action = $1)
           AND ($2::text IS NULL OR l.action LIKE $2)
           AND ($3::uuid IS NULL OR l.actor_account_id = $3)
           AND ($4::text IS NULL
                OR (l.target_type = 'account' AND l.target_id = $4)
                OR l.actor_account_id::text = $4
                OR (l.metadata ? 'account_id' AND l.metadata->>'account_id' = $4)
                OR (l.metadata ? 'owner_account_id' AND l.metadata->>'owner_account_id' = $4)
                OR (l.target_type = 'character' AND l.target_id IN
                    (SELECT character_id::text FROM characters WHERE account_id::text = $4)))
           AND ($5::text IS NULL OR l.target_id ILIKE $5 OR l.metadata::text ILIKE $5)
           AND ($6::timestamptz IS NULL OR l.created_at >= $6)
           AND ($7::timestamptz IS NULL OR l.created_at < $7)
         ORDER BY l.id DESC
         LIMIT $8 OFFSET $9",
    )
    .bind(action_exact)
    .bind(action_prefix)
    .bind(f.actor)
    .bind(account)
    .bind(q)
    .bind(f.since)
    .bind(f.until)
    .bind(limit + 1)
    .bind(f.page * limit)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let more = rows.len() as i64 > limit;
    rows.truncate(limit as usize);
    label(db, &mut rows).await?;
    Ok((rows, more))
}

/// Fills in actor and target names with one query per kind of target.
async fn label(db: &sqlx::PgPool, rows: &mut [Entry]) -> Result<(), AdminError> {
    let mut accounts: Vec<Uuid> = rows.iter().filter_map(|r| r.actor_account_id).collect();
    let mut by_type: HashMap<&'static str, Vec<String>> = HashMap::new();
    for r in rows.iter() {
        let kind = match r.target_type.as_str() {
            "account" => {
                if let Ok(a) = r.target_id.parse() {
                    accounts.push(a);
                }
                continue;
            }
            "character" => "character",
            "group" => "group",
            "state" => "state",
            "org_unit" => "org_unit",
            "oidc_client" => "oidc_client",
            _ => continue,
        };
        by_type.entry(kind).or_default().push(r.target_id.clone());
    }
    accounts.sort();
    accounts.dedup();

    let mains: HashMap<Uuid, String> = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT account_id, character_name FROM characters WHERE is_main AND account_id = ANY($1)
         UNION ALL
         SELECT account_id, username || ' (local admin)' FROM local_admins WHERE account_id = ANY($1)",
    )
    .bind(&accounts)
    .fetch_all(db)
    .await
    .map_err(db_error)?
    .into_iter()
    .collect();

    let mut targets: HashMap<(&'static str, String), String> = HashMap::new();
    for (kind, ids) in &by_type {
        let sql = match *kind {
            "character" => {
                "SELECT character_id::text, character_name FROM characters WHERE character_id::text = ANY($1)"
            }
            "group" => "SELECT id::text, name FROM groups WHERE id::text = ANY($1)",
            "state" => "SELECT id::text, name FROM states WHERE id::text = ANY($1)",
            "oidc_client" => "SELECT id::text, name FROM oidc_clients WHERE id::text = ANY($1)",
            _ => "SELECT id::text, name FROM org_units WHERE id::text = ANY($1)",
        };
        let found: Vec<(String, String)> = sqlx::query_as(sql)
            .bind(ids)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
        for (id, name) in found {
            targets.insert((kind, id), name);
        }
    }

    for r in rows.iter_mut() {
        r.actor_name = r.actor_account_id.and_then(|a| mains.get(&a).cloned());
        r.target_label = match r.target_type.as_str() {
            "account" => r
                .target_id
                .parse()
                .ok()
                .and_then(|a: Uuid| mains.get(&a).cloned()),
            "character" | "group" | "state" | "org_unit" | "oidc_client" => {
                let kind: &'static str = match r.target_type.as_str() {
                    "character" => "character",
                    "group" => "group",
                    "state" => "state",
                    "oidc_client" => "oidc_client",
                    _ => "org_unit",
                };
                targets.get(&(kind, r.target_id.clone())).cloned()
            }
            _ => None,
        };
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Page {
    entries: Vec<Entry>,
    page: i64,
    has_more: bool,
    /// Every action seen so far, for the filter.
    actions: Vec<String>,
}

pub async fn list(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(filter): Query<Filter>,
) -> Result<Json<Page>, AdminError> {
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    let (entries, has_more) = fetch(&state.db, &filter, PAGE_SIZE).await?;
    // Loose index scan: one probe per distinct action instead of reading the whole log.
    let actions: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE a AS (
             (SELECT action FROM audit_logs ORDER BY action LIMIT 1)
             UNION ALL
             SELECT (SELECT l.action FROM audit_logs l WHERE l.action > a.action ORDER BY l.action LIMIT 1)
             FROM a WHERE a.action IS NOT NULL)
         SELECT action FROM a WHERE action IS NOT NULL",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(Page {
        entries,
        page: filter.page,
        has_more,
        actions,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn like_escape_makes_wildcards_literal() {
        assert_eq!(like_escape("50%_off\\"), "50\\%\\_off\\\\");
        assert_eq!(like_escape("plain"), "plain");
    }
}
