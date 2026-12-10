// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The HR snapshot (docs/design/recruitment.md): when a pilot who applied switches a category
//! off, what Sovrel stored for it is copied into readable tables for leaders before the rows
//! are deleted. The pilot's own view, the background checks and every other use stop at once,
//! as without an application.

use axum::{
    Json, Router,
    extract::{Path, State},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    AppState,
    account::{access, audit_view},
    admin::{AdminError, db_error},
    client_ip::ClientIp,
    session::CurrentAccount,
};

/// Rows kept per table. A snapshot is for reading, not a full export.
pub const MAX_ROWS: i64 = 5_000;

pub fn router() -> Router<AppState> {
    Router::new().route("/accounts/{id}/hr-snapshots", get(list))
}

/// One table of a snapshot. Every query returns one JSON array per row, in `columns` order,
/// for the character in `$1`, at most `$2` rows.
struct Table {
    title: &'static str,
    columns: &'static [&'static str],
    sql: &'static str,
}

/// `eve_entity_names` name of an ID, or the ID.
macro_rules! entity {
    ($col:literal) => {
        concat!(
            "COALESCE((SELECT n.name FROM eve_entity_names n WHERE n.id = ",
            $col,
            "), ",
            $col,
            "::text)"
        )
    };
}
/// `sde_types` name of a type ID, or the ID.
macro_rules! type_name {
    ($col:literal) => {
        concat!(
            "COALESCE((SELECT y.name FROM sde_types y WHERE y.type_id = ",
            $col,
            "), ",
            $col,
            "::text)"
        )
    };
}

const SKILLS: &[Table] = &[
    Table {
        title: "Skills",
        columns: &["Skill", "Trained", "Active", "Skill points"],
        sql: concat!(
            "SELECT jsonb_build_array(",
            type_name!("s.skill_id"),
            ", s.trained_level, s.active_level, s.skillpoints)
             FROM character_skills s WHERE s.character_id = $1
             ORDER BY s.skillpoints DESC LIMIT $2"
        ),
    },
    Table {
        title: "Skill queue",
        columns: &["Skill", "To level", "Finishes"],
        sql: concat!(
            "SELECT jsonb_build_array(",
            type_name!("q.skill_id"),
            ", q.finished_level, q.finish_date)
             FROM character_skill_queue q WHERE q.character_id = $1
             ORDER BY q.queue_position LIMIT $2"
        ),
    },
    Table {
        title: "Jump clones",
        columns: &["Location", "Name", "Implants"],
        sql: concat!(
            "SELECT jsonb_build_array(",
            entity!("j.location_id"),
            ", j.name,
               (SELECT string_agg(COALESCE(y.name, i::text), ', ')
                FROM UNNEST(j.implants) i LEFT JOIN sde_types y ON y.type_id = i))
             FROM character_jump_clones j WHERE j.character_id = $1
             ORDER BY j.jump_clone_id LIMIT $2"
        ),
    },
    Table {
        title: "Skill points by day",
        columns: &["Day", "Total", "Unallocated"],
        sql: "SELECT jsonb_build_array(h.day, h.total_sp, h.unallocated_sp)
              FROM character_sp_history h WHERE h.character_id = $1
              ORDER BY h.day DESC LIMIT $2",
    },
];

const ASSETS: &[Table] = &[Table {
    title: "Assets",
    columns: &["Item", "Quantity", "Location", "Where", "Name"],
    sql: concat!(
        "SELECT jsonb_build_array(",
        type_name!("a.type_id"),
        ", a.quantity, ",
        entity!("COALESCE(a.root_location_id, a.location_id)"),
        ", a.location_flag, a.name)
         FROM character_assets a WHERE a.character_id = $1
         ORDER BY a.root_location_id, a.type_id LIMIT $2"
    ),
}];

const WALLET: &[Table] = &[
    Table {
        title: "Journal",
        columns: &["Date", "Type", "Amount", "Balance", "From", "To", "Reason"],
        sql: concat!(
            "SELECT jsonb_build_array(w.date, w.ref_type, w.amount, w.balance, ",
            entity!("w.first_party_id"),
            ", ",
            entity!("w.second_party_id"),
            ", w.reason)
             FROM wallet_journal w WHERE w.character_id = $1
             ORDER BY w.date DESC LIMIT $2"
        ),
    },
    Table {
        title: "Transactions",
        columns: &["Date", "Item", "Quantity", "Unit price", "Bought", "With"],
        sql: concat!(
            "SELECT jsonb_build_array(t.date, ",
            type_name!("t.type_id"),
            ", t.quantity, t.unit_price, t.is_buy, ",
            entity!("t.client_id"),
            ")
             FROM wallet_transactions t WHERE t.character_id = $1
             ORDER BY t.date DESC LIMIT $2"
        ),
    },
];

const CONTRACTS: &[Table] = &[Table {
    title: "Contracts",
    columns: &[
        "Issued",
        "Type",
        "Status",
        "Title",
        "Issuer",
        "Assignee",
        "Price",
        "Reward",
        "Collateral",
    ],
    sql: concat!(
        "SELECT jsonb_build_array(c.date_issued, c.kind, c.status, c.title, ",
        entity!("c.issuer_id"),
        ", ",
        entity!("c.assignee_id"),
        ", c.price, c.reward, c.collateral)
         FROM character_contracts c WHERE c.character_id = $1
         ORDER BY c.date_issued DESC LIMIT $2"
    ),
}];

const MAIL: &[Table] = &[Table {
    title: "Mail (headers only; Sovrel never stores mail text)",
    columns: &["Date", "From", "Subject"],
    sql: concat!(
        "SELECT jsonb_build_array(m.timestamp, ",
        entity!("m.from_id"),
        ", m.subject)
         FROM character_mail m WHERE m.character_id = $1
         ORDER BY m.timestamp DESC LIMIT $2"
    ),
}];

const KILLMAILS: &[Table] = &[Table {
    title: "Killmails",
    columns: &["Killmail"],
    sql: "SELECT jsonb_build_array(k.killmail_id)
          FROM character_killmails k WHERE k.character_id = $1
          ORDER BY k.killmail_id DESC LIMIT $2",
}];

const CONTACTS: &[Table] = &[
    Table {
        title: "Contacts",
        columns: &["Contact", "Type", "Standing", "Watched", "Blocked"],
        sql: concat!(
            "SELECT jsonb_build_array(",
            entity!("c.contact_id"),
            ", c.contact_type, c.standing, c.is_watched, c.is_blocked)
             FROM character_contacts c WHERE c.character_id = $1
             ORDER BY c.standing, c.contact_id LIMIT $2"
        ),
    },
    Table {
        title: "Standings",
        columns: &["From", "Type", "Standing"],
        sql: concat!(
            "SELECT jsonb_build_array(",
            entity!("s.from_id"),
            ", s.from_type, s.standing)
             FROM character_standings s WHERE s.character_id = $1
             ORDER BY s.standing DESC LIMIT $2"
        ),
    },
];

const MARKET: &[Table] = &[Table {
    title: "Market orders",
    columns: &[
        "Issued",
        "Item",
        "Side",
        "Price",
        "Remaining",
        "Total",
        "State",
    ],
    sql: concat!(
        "SELECT jsonb_build_array(o.issued, ",
        type_name!("o.type_id"),
        ", CASE WHEN o.is_buy_order THEN 'buy' ELSE 'sell' END, o.price,
           o.volume_remain, o.volume_total, o.state)
         FROM character_market_orders o WHERE o.character_id = $1
         ORDER BY o.issued DESC LIMIT $2"
    ),
}];

const NOTIFICATIONS: &[Table] = &[Table {
    title: "Notifications",
    columns: &["Date", "Type", "From"],
    sql: concat!(
        "SELECT jsonb_build_array(n.timestamp, n.kind, ",
        entity!("n.sender_id"),
        ")
         FROM character_notifications n WHERE n.character_id = $1
         ORDER BY n.timestamp DESC LIMIT $2"
    ),
}];

/// The detail tables of a category (its summary comes from `character_snapshots`).
fn tables(category: &str) -> &'static [Table] {
    match category {
        "skills" => SKILLS,
        "assets" => ASSETS,
        "wallet" => WALLET,
        "contracts" => CONTRACTS,
        "mail" => MAIL,
        "killmails" => KILLMAILS,
        "contacts" => CONTACTS,
        "market" => MARKET,
        "notifications" => NOTIFICATIONS,
        _ => &[],
    }
}

#[derive(Serialize)]
struct SnapshotTable {
    title: String,
    columns: Vec<String>,
    rows: Vec<Value>,
    truncated: bool,
}

/// Whether the account has an application that isn't withdrawn.
pub async fn has_application(
    conn: &mut sqlx::PgConnection,
    account: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM hr_applications
                        WHERE account_id = $1 AND status <> 'withdrawn')",
    )
    .bind(account)
    .fetch_one(conn)
    .await
}

/// Copies what the category stored for the character into a snapshot, when the account has an
/// application. Call it before the rows are deleted, in the same transaction. Returns whether a
/// snapshot was written (nothing stored means none).
pub async fn freeze(
    conn: &mut sqlx::PgConnection,
    account: Uuid,
    character_id: i64,
    category: &str,
    sections: &[&str],
) -> Result<bool, sqlx::Error> {
    if !has_application(&mut *conn, account).await? {
        return Ok(false);
    }
    let mut out: Vec<SnapshotTable> = Vec::new();

    // The section summaries: the scalar fields of what the last fetch stored.
    let summaries: Vec<(String, Value, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT section, data, fetched_at FROM character_snapshots
         WHERE character_id = $1 AND section = ANY($2) AND data IS NOT NULL
         ORDER BY section",
    )
    .bind(character_id)
    .bind(sections)
    .fetch_all(&mut *conn)
    .await?;
    let captured_at = summaries.iter().filter_map(|(_, _, at)| *at).max();
    for (section, data, _) in &summaries {
        let rows = summary_rows(data);
        if !rows.is_empty() {
            out.push(SnapshotTable {
                title: format!("Summary ({section})"),
                columns: vec!["Field".into(), "Value".into()],
                rows,
                truncated: false,
            });
        }
    }

    for t in tables(category) {
        let mut rows: Vec<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(t.sql))
            .bind(character_id)
            .bind(MAX_ROWS + 1)
            .fetch_all(&mut *conn)
            .await?;
        if rows.is_empty() {
            continue;
        }
        let truncated = rows.len() as i64 > MAX_ROWS;
        rows.truncate(MAX_ROWS as usize);
        out.push(SnapshotTable {
            title: t.title.into(),
            columns: t.columns.iter().map(|c| c.to_string()).collect(),
            rows,
            truncated,
        });
    }
    if out.is_empty() {
        return Ok(false);
    }
    sqlx::query(
        "INSERT INTO hr_snapshots (account_id, character_id, category, data, captured_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (character_id, category) DO UPDATE
             SET account_id = EXCLUDED.account_id, data = EXCLUDED.data,
                 captured_at = EXCLUDED.captured_at, frozen_at = NOW()",
    )
    .bind(account)
    .bind(character_id)
    .bind(category)
    .bind(serde_json::json!({ "tables": out }))
    .bind(captured_at)
    .execute(&mut *conn)
    .await?;
    Ok(true)
}

/// Switching a category back on: the live data replaces the snapshot.
pub async fn thaw(
    conn: &mut sqlx::PgConnection,
    character_id: i64,
    category: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM hr_snapshots WHERE character_id = $1 AND category = $2")
        .bind(character_id)
        .bind(category)
        .execute(conn)
        .await?;
    Ok(())
}

/// Snapshots older than the background-check retention, counted from the switch-off.
pub async fn purge(db: &sqlx::PgPool, retention_days: i64) -> Result<u64, sqlx::Error> {
    Ok(
        sqlx::query("DELETE FROM hr_snapshots WHERE frozen_at < NOW() - make_interval(days => $1)")
            .bind(retention_days as i32)
            .execute(db)
            .await?
            .rows_affected(),
    )
}

/// `[field, value]` rows for the scalar fields of a summary object.
fn summary_rows(data: &Value) -> Vec<Value> {
    let Some(obj) = data.as_object() else {
        return Vec::new();
    };
    obj.iter()
        .filter(|(_, v)| !v.is_object() && !v.is_array() && !v.is_null())
        .map(|(k, v)| Value::Array(vec![Value::String(k.replace('_', " ")), v.clone()]))
        .collect()
}

#[derive(Serialize, sqlx::FromRow)]
struct SnapshotView {
    character_id: i64,
    character_name: Option<String>,
    category: String,
    data: Value,
    captured_at: Option<DateTime<Utc>>,
    frozen_at: DateTime<Utc>,
}

/// The account's snapshots, for those who may read its overview. Never for the pilot
/// themselves: for them the category is switched off.
async fn list(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<SnapshotView>>, AdminError> {
    let leader_of = access(&state.db, &viewer, id).await?;
    if leader_of.is_none() {
        return Ok(Json(Vec::new()));
    }
    audit_view(&state, &viewer, ip, id, "hr_snapshot", &leader_of).await?;
    let rows: Vec<SnapshotView> = sqlx::query_as(
        "SELECT s.character_id, c.character_name, s.category, s.data, s.captured_at, s.frozen_at
         FROM hr_snapshots s LEFT JOIN characters c USING (character_id)
         WHERE s.account_id = $1
         ORDER BY c.is_main DESC NULLS LAST, c.character_name, s.category",
    )
    .bind(id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stored_category_has_tables() {
        for (category, _) in crate::pilot::DETAIL_TABLES {
            assert!(!tables(category).is_empty(), "{category}");
        }
    }

    #[test]
    fn columns_match_the_queries() {
        for category in crate::pilot::DETAIL_TABLES.iter().map(|(c, _)| *c) {
            for t in tables(category) {
                // Each column is one element of jsonb_build_array; count top-level commas.
                let inner = t
                    .sql
                    .split_once("jsonb_build_array(")
                    .map(|(_, rest)| rest)
                    .unwrap();
                let mut depth = 1;
                let mut commas = 0;
                for ch in inner.chars() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        ',' if depth == 1 => commas += 1,
                        _ => {}
                    }
                }
                assert_eq!(commas + 1, t.columns.len(), "{}", t.title);
            }
        }
    }

    #[test]
    fn summaries_keep_scalars() {
        let rows = summary_rows(&serde_json::json!({
            "balance": 12.5, "solar_system_id": 30000142, "nested": {"a": 1}, "list": [1], "gone": null
        }));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], serde_json::json!(["balance", 12.5]));
    }
}
