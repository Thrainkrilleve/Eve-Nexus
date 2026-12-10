// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Groups directory (`/api/v1/groups/...`), for every signed-in pilot.
//!
//! - **open** groups: anyone whose State is eligible joins directly.
//! - **requestable** groups: eligible pilots ask; a group manager approves or rejects.
//! - **hidden** groups: not listed to non-members; managers add members by character name.
//!
//! Managers are members with `is_manager`. `admin.states.manage` and `groups.members.manage`
//! can manage members of every group. Only `admin.states.manage` makes or unmakes managers.
//! Every change is audit-logged.
//!
//! # Membership precedence
//!
//! A **member State** has a corporation or alliance rule. Guest (the default State) and Blue
//! (standings or faction only) are non-member States.
//!
//! - **Manual add** (`source = manual`, including "add anyway") stays when the pilot moves from
//!   one member State to another, and when a group's allowed States change.
//!   [`drop_manual_left_org`] removes it when the pilot falls from a member State to a
//!   non-member State. Each of those rows is audited with reason `left organization`, and
//!   Discord sync is queued on that same transaction.
//! - **Automatic** (`source = automatic`: open join, approved request, or a row from before
//!   manual membership existed) is removed by [`prune_ineligible`] when the State is no longer
//!   eligible.
//! - **Manual remove** writes `group_membership_blocks`. Open join and request approval refuse
//!   while that row exists. The next manual add deletes it. Leaving the organisation does not
//!   write a block.
//!
//! Granting a group still requires the actor to hold every permission the group grants.
//! Only a superadmin can change membership of a superadmin, or of a group that grants
//! `admin.states.manage`.

use crate::{
    AppState,
    admin::{self, AdminError, Tx, audit, bad, db_error, not_found},
    audit::like_escape,
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use uuid::Uuid;

/// Add and remove members of any group. Group managers can do it for their own group without this.
pub const MEMBERS_PERMISSION: &str = "groups.members.manage";
const SOURCE_AUTOMATIC: &str = "automatic";
const SOURCE_MANUAL: &str = "manual";
const MEMBERS_PAGE: i64 = 50;
const PILOT_SEARCH_LIMIT: i64 = 10;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/groups", get(list))
        .route("/groups/{id}/join", post(join))
        .route("/groups/{id}/leave", post(leave))
        .route("/groups/{id}/manage", get(manage_view))
        .route("/groups/{id}/pilots", get(search_pilots))
        .route("/groups/{id}/requests/{request_id}", post(decide))
        .route("/groups/{id}/members", post(add_member))
        .route("/groups/{id}/members/{account_id}", delete(remove_member))
        .route(
            "/groups/{id}/members/{account_id}/manager",
            put(set_manager),
        )
}

fn same_origin(state: &AppState, headers: &HeaderMap) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct GroupRow {
    name: String,
    kind: String,
    eligible: bool,
    is_member: bool,
    is_manager: bool,
}

/// The group as seen by `account`, locked for the rest of the transaction.
async fn load(tx: &mut Tx<'_>, id: Uuid, account: &CurrentAccount) -> Result<GroupRow, AdminError> {
    let row: Option<GroupRow> = sqlx::query_as(
        "SELECT g.name, g.kind::text AS kind,
                EXISTS (SELECT 1 FROM group_eligible_states e WHERE e.group_id = g.id AND e.state_id = $2) AS eligible,
                m.account_id IS NOT NULL AS is_member,
                COALESCE(m.is_manager, FALSE) AS is_manager
         FROM groups g
         LEFT JOIN group_memberships m ON m.group_id = g.id AND m.account_id = $3
         WHERE g.id = $1
         FOR UPDATE OF g",
    )
    .bind(id)
    .bind(account.state_id)
    .bind(account.account_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    match row {
        // Hidden groups don't exist for non-members (unless they can manage everything).
        Some(g) if g.kind == "hidden" && !g.is_member && !holds_member_admin(account) => {
            Err(not_found("Group"))
        }
        Some(g) => Ok(g),
        None => Err(not_found("Group")),
    }
}

fn holds_member_admin(account: &CurrentAccount) -> bool {
    account.has_permission(admin::PERMISSION) || account.has_permission(MEMBERS_PERMISSION)
}

fn can_manage(g: &GroupRow, account: &CurrentAccount) -> bool {
    g.is_manager || holds_member_admin(account)
}

/// Adding a member grants every permission on the group. The actor must already hold each
/// one. An empty list (open and requestable groups) grants nothing, so anyone eligible may join.
pub async fn ensure_may_grant(
    tx: &mut crate::admin::Tx<'_>,
    account: &CurrentAccount,
    group_id: Uuid,
) -> Result<(), AdminError> {
    ensure_may_change_member(tx, account, group_id, None).await
}

/// Like [`ensure_may_grant`], and when `target` is set only a superadmin may change a
/// superadmin's membership.
pub async fn ensure_may_change_member(
    tx: &mut crate::admin::Tx<'_>,
    account: &CurrentAccount,
    group_id: Uuid,
    target: Option<Uuid>,
) -> Result<(), AdminError> {
    let perms: Vec<String> =
        sqlx::query_scalar("SELECT permission_code FROM group_permissions WHERE group_id = $1")
            .bind(group_id)
            .fetch_all(&mut **tx)
            .await
            .map_err(db_error)?;
    let target_is_superadmin = match target {
        Some(id) => target_is_superadmin(tx, id).await?,
        None => false,
    };
    admin::grant_allowed(
        account.is_superadmin,
        |code| account.has_permission(code),
        &perms,
        target_is_superadmin,
    )
    .map_err(|message| (StatusCode::FORBIDDEN, message))
}

/// A State grants its permissions to every account placed in it.
pub async fn ensure_may_assign_state(
    tx: &mut crate::admin::Tx<'_>,
    account: &CurrentAccount,
    state_id: Uuid,
    target: Uuid,
) -> Result<(), AdminError> {
    let perms: Vec<String> =
        sqlx::query_scalar("SELECT permission_code FROM state_permissions WHERE state_id = $1")
            .bind(state_id)
            .fetch_all(&mut **tx)
            .await
            .map_err(db_error)?;
    let target_is_superadmin = target_is_superadmin(tx, target).await?;
    admin::grant_allowed(
        account.is_superadmin,
        |code| account.has_permission(code),
        &perms,
        target_is_superadmin,
    )
    .map_err(|message| (StatusCode::FORBIDDEN, message))
}

async fn target_is_superadmin(tx: &mut Tx<'_>, id: Uuid) -> Result<bool, AdminError> {
    sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or_else(|| not_found("Account"))
}

fn require_manager(g: &GroupRow, account: &CurrentAccount) -> Result<(), AdminError> {
    if can_manage(g, account) {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "Only this group's managers can do that".into(),
        ))
    }
}

/// Whether `account` is in a State that may join group `id`.
pub(crate) async fn account_eligible(
    tx: &mut Tx<'_>,
    id: Uuid,
    account: Uuid,
) -> Result<bool, AdminError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM accounts a JOIN group_eligible_states e ON e.state_id = a.state_id
                        WHERE a.id = $2 AND e.group_id = $1)",
    )
    .bind(id)
    .bind(account)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)
}

pub(crate) async fn add_membership(
    tx: &mut Tx<'_>,
    id: Uuid,
    account: Uuid,
    source: &str,
    added_by: Option<Uuid>,
) -> Result<bool, AdminError> {
    sqlx::query("DELETE FROM group_membership_blocks WHERE group_id = $1 AND account_id = $2")
        .bind(id)
        .bind(account)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    let r = sqlx::query(
        "INSERT INTO group_memberships (group_id, account_id, source, added_by)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(account)
    .bind(source)
    .bind(added_by)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(r.rows_affected() == 1)
}

pub(crate) async fn membership_blocked(
    tx: &mut Tx<'_>,
    id: Uuid,
    account: Uuid,
) -> Result<bool, AdminError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM group_membership_blocks WHERE group_id = $1 AND account_id = $2)",
    )
    .bind(id)
    .bind(account)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)
}

/// A manual remove. Open join and request approval refuse until a later manual add.
pub(crate) async fn block_rejoin(
    tx: &mut Tx<'_>,
    id: Uuid,
    account: Uuid,
    by: Uuid,
) -> Result<(), AdminError> {
    sqlx::query(
        "INSERT INTO group_membership_blocks (group_id, account_id, blocked_by)
         VALUES ($1, $2, $3)
         ON CONFLICT (group_id, account_id)
         DO UPDATE SET blocked_by = EXCLUDED.blocked_by, blocked_at = NOW()",
    )
    .bind(id)
    .bind(account)
    .bind(by)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// GET /api/v1/groups
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct GroupCard {
    id: Uuid,
    slug: String,
    name: String,
    description: String,
    kind: String,
    member_count: i64,
    /// Your State may join.
    eligible: bool,
    /// "member", "manager", "pending" or "none".
    status: String,
    can_manage: bool,
    /// Pending requests, for groups you manage.
    pending_count: i64,
    /// You stopped passing the group's rules and leave it then.
    grace_until: Option<DateTime<Utc>>,
    /// The group's rules in plain words, if it has any.
    #[sqlx(skip)]
    rules: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<GroupCard>>, AdminError> {
    let is_admin = account.has_permission(admin::PERMISSION);
    let manages_members = account.has_permission(MEMBERS_PERMISSION);
    let cards: Vec<GroupCard> = sqlx::query_as(
        "SELECT g.id, g.slug, g.name, g.description, g.kind::text AS kind,
                (SELECT COUNT(*) FROM group_memberships x WHERE x.group_id = g.id) AS member_count,
                EXISTS (SELECT 1 FROM group_eligible_states e WHERE e.group_id = g.id AND e.state_id = $2) AS eligible,
                CASE WHEN m.is_manager THEN 'manager'
                     WHEN m.account_id IS NOT NULL THEN 'member'
                     WHEN EXISTS (SELECT 1 FROM group_requests r WHERE r.group_id = g.id
                                  AND r.account_id = $1 AND r.status = 'pending') THEN 'pending'
                     ELSE 'none' END AS status,
                (COALESCE(m.is_manager, FALSE) OR $3 OR $4) AS can_manage,
                CASE WHEN COALESCE(m.is_manager, FALSE) OR $3 OR $4
                     THEN (SELECT COUNT(*) FROM group_requests r WHERE r.group_id = g.id AND r.status = 'pending')
                     ELSE 0 END AS pending_count,
                (SELECT gr.expires_at FROM group_rule_grace gr
                 WHERE gr.group_id = g.id AND gr.account_id = $1) AS grace_until
         FROM groups g
         LEFT JOIN group_memberships m ON m.group_id = g.id AND m.account_id = $1
         WHERE g.kind <> 'hidden' OR m.account_id IS NOT NULL OR $3 OR $4
         ORDER BY g.name",
    )
    .bind(account.account_id)
    .bind(account.state_id)
    .bind(is_admin)
    .bind(manages_members)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let rules = crate::smart_groups::descriptions(&state.db)
        .await
        .map_err(db_error)?;
    let mut cards = cards;
    for c in &mut cards {
        c.rules = rules.get(&c.id).cloned();
    }
    Ok(Json(cards))
}

// ---------------------------------------------------------------------------
// Join / request / leave
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct JoinInput {
    #[serde(default)]
    note: Option<String>,
}

#[derive(Serialize)]
pub struct JoinResult {
    /// "joined" or "requested".
    outcome: &'static str,
}

pub async fn join(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Option<Json<JoinInput>>,
) -> Result<Json<JoinResult>, AdminError> {
    same_origin(&state, &headers)?;
    let note = body
        .and_then(|Json(b)| b.note)
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if note.as_ref().is_some_and(|n| n.chars().count() > 500) {
        return Err(bad("Keep the note under 500 characters"));
    }

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    if g.is_member {
        return Err((StatusCode::CONFLICT, "You're already a member".into()));
    }
    if !g.eligible {
        return Err((
            StatusCode::FORBIDDEN,
            "Your State can't join this group".into(),
        ));
    }
    if membership_blocked(&mut tx, id, account.account_id).await? {
        return Err((
            StatusCode::FORBIDDEN,
            "An admin removed you from this group. A manager has to add you back.".into(),
        ));
    }
    if g.kind == "auto" {
        return Err((
            StatusCode::FORBIDDEN,
            "Sovrel adds members to this group by its rules".into(),
        ));
    }
    if !crate::smart_groups::account_passes(&mut tx, id, account.account_id)
        .await
        .map_err(db_error)?
    {
        let parts = crate::smart_groups::failing_parts(&mut tx, id, account.account_id)
            .await
            .map_err(db_error)?;
        return Err(crate::smart_groups::refused(&parts));
    }
    let outcome = match g.kind.as_str() {
        "open" => {
            ensure_may_grant(&mut tx, &account, id).await?;
            add_membership(&mut tx, id, account.account_id, SOURCE_AUTOMATIC, None).await?;
            audit(
                &mut tx,
                account.account_id,
                ip,
                "group.joined",
                "group",
                id,
                serde_json::json!({ "group": g.name }),
            )
            .await?;
            "joined"
        }
        "requestable" => {
            let inserted = sqlx::query(
                "INSERT INTO group_requests (group_id, account_id, note) VALUES ($1, $2, $3)
                 ON CONFLICT (group_id, account_id) WHERE status = 'pending' DO NOTHING",
            )
            .bind(id)
            .bind(account.account_id)
            .bind(&note)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            if inserted.rows_affected() == 0 {
                return Err((StatusCode::CONFLICT, "You already asked to join".into()));
            }
            audit(
                &mut tx,
                account.account_id,
                ip,
                "group.requested",
                "group",
                id,
                serde_json::json!({ "group": g.name, "note": note }),
            )
            .await?;
            "requested"
        }
        _ => {
            return Err((
                StatusCode::FORBIDDEN,
                "Members are added to this group by its managers".into(),
            ));
        }
    };
    crate::discord::queue_sync(&mut tx, account.account_id)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(JoinResult { outcome }))
}

/// Leaves the group, or withdraws a pending request.
pub async fn leave(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    let left = sqlx::query("DELETE FROM group_memberships WHERE group_id = $1 AND account_id = $2")
        .bind(id)
        .bind(account.account_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected()
        > 0;
    let withdrawn = sqlx::query(
        "DELETE FROM group_requests WHERE group_id = $1 AND account_id = $2 AND status = 'pending'",
    )
    .bind(id)
    .bind(account.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected()
        > 0;
    if !left && !withdrawn {
        return Err(bad("You're not in this group"));
    }
    let action = if left {
        "group.left"
    } else {
        "group.request_withdrawn"
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        action,
        "group",
        id,
        serde_json::json!({ "group": g.name }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, account.account_id)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Managers
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct Person {
    account_id: Uuid,
    /// The account's main character (what other pilots know them as).
    character_id: Option<i64>,
    character_name: Option<String>,
    corporation_name: Option<String>,
    alliance_name: Option<String>,
    state_name: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct MemberView {
    #[sqlx(flatten)]
    #[serde(flatten)]
    who: Person,
    is_manager: bool,
    joined_at: DateTime<Utc>,
    /// "automatic" or "manual".
    source: String,
    added_by_name: Option<String>,
    /// When a member who stopped passing the group's rules is removed.
    grace_until: Option<DateTime<Utc>>,
    /// Passes the group's rules; None when the group has none.
    #[sqlx(skip)]
    matches_rules: Option<bool>,
}

#[derive(Serialize, sqlx::FromRow)]
struct RequestView {
    id: Uuid,
    #[sqlx(flatten)]
    #[serde(flatten)]
    who: Person,
    note: Option<String>,
    created_at: DateTime<Utc>,
    /// Still in an eligible State (approval fails otherwise).
    eligible: bool,
}

#[derive(Serialize)]
pub struct ManageView {
    members: Vec<MemberView>,
    member_total: i64,
    member_page: i64,
    requests: Vec<RequestView>,
    /// Only admins can make or unmake managers.
    can_set_managers: bool,
    /// The group's rules in plain words, if it has any.
    rules: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct MemberQuery {
    q: Option<String>,
    #[serde(default)]
    page: i64,
}

const PERSON: &str = "a.id AS account_id, c.character_id, c.character_name,
     cn.name AS corporation_name, an.name AS alliance_name, s.name AS state_name
     FROM accounts a
     LEFT JOIN characters c ON c.account_id = a.id AND c.is_main
     LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id AND cn.category = 'corporation'
     LEFT JOIN eve_entity_names an ON an.id = c.alliance_id AND an.category = 'alliance'
     LEFT JOIN states s ON s.id = a.state_id";

/// Every membership row is listed. The previous query inner-joined a lateral account lookup,
/// which dropped a membership when that lookup returned nothing while the card still counted
/// the row. This selects from `group_memberships` and left-joins the names.
pub async fn manage_view(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
    Query(query): Query<MemberQuery>,
) -> Result<Json<ManageView>, AdminError> {
    let page = crate::account::page_of(Some(query.page));
    let pattern = name_pattern(query.q.as_deref());
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    require_manager(&g, &account)?;
    let member_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM group_memberships m
         WHERE m.group_id = $1
           AND ($2::text IS NULL OR EXISTS (
                SELECT 1 FROM characters c
                WHERE c.account_id = m.account_id AND c.character_name ILIKE $2))",
    )
    .bind(id)
    .bind(&pattern)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    let members: Vec<MemberView> = sqlx::query_as(
        "SELECT m.account_id, c.character_id, c.character_name,
                cn.name AS corporation_name, an.name AS alliance_name, s.name AS state_name,
                m.is_manager, m.joined_at, m.source, ab.character_name AS added_by_name,
                gr.expires_at AS grace_until
         FROM group_memberships m
         LEFT JOIN group_rule_grace gr ON gr.group_id = m.group_id AND gr.account_id = m.account_id
         LEFT JOIN characters c ON c.account_id = m.account_id AND c.is_main
         LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id AND cn.category = 'corporation'
         LEFT JOIN eve_entity_names an ON an.id = c.alliance_id AND an.category = 'alliance'
         LEFT JOIN accounts a ON a.id = m.account_id
         LEFT JOIN states s ON s.id = a.state_id
         LEFT JOIN characters ab ON ab.account_id = m.added_by AND ab.is_main
         WHERE m.group_id = $1
           AND ($2::text IS NULL OR EXISTS (
                SELECT 1 FROM characters n
                WHERE n.account_id = m.account_id AND n.character_name ILIKE $2))
         ORDER BY m.is_manager DESC, LOWER(c.character_name) NULLS LAST, m.account_id
         LIMIT $3 OFFSET $4",
    )
    .bind(id)
    .bind(&pattern)
    .bind(MEMBERS_PAGE)
    .bind(page * MEMBERS_PAGE)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    let mut members = members;
    if let Some(pass) = crate::smart_groups::passing_set(&mut tx, id)
        .await
        .map_err(db_error)?
    {
        for m in &mut members {
            m.matches_rules = Some(pass.contains(&m.who.account_id));
        }
    }
    let rules = crate::smart_groups::description(&mut tx, id)
        .await
        .map_err(db_error)?;
    let requests: Vec<RequestView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT r.id, p.*, r.note, r.created_at,
                EXISTS (SELECT 1 FROM group_eligible_states e JOIN accounts x ON x.state_id = e.state_id
                        WHERE e.group_id = r.group_id AND x.id = r.account_id) AS eligible
         FROM group_requests r JOIN LATERAL (SELECT {PERSON} WHERE a.id = r.account_id) p ON TRUE
         WHERE r.group_id = $1 AND r.status = 'pending'
         ORDER BY r.created_at"
    )))
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(ManageView {
        members,
        member_total,
        member_page: page,
        requests,
        can_set_managers: account.has_permission(admin::PERMISSION),
        rules,
    }))
}

fn name_pattern(q: Option<&str>) -> Option<String> {
    let q = q.map(str::trim).filter(|s| !s.is_empty())?;
    Some(format!("%{}%", like_escape(q)))
}

#[derive(Serialize, sqlx::FromRow)]
struct PilotHit {
    account_id: Uuid,
    character_id: i64,
    character_name: String,
    main_character_id: i64,
    main_name: String,
    corporation_name: Option<String>,
    state_id: Option<Uuid>,
    state_name: Option<String>,
    eligible: bool,
}

/// Character search for the member add box. At least 3 characters, at most 10 hits.
/// The same shape as the emergency pilot search, plus corp, State and whether this
/// group's eligible States include the account. Gated on being able to manage this group.
async fn search_pilots(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<PilotHit>>, AdminError> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    require_manager(&g, &account)?;
    let raw = query.get("q").map(|s| s.trim()).unwrap_or("");
    if raw.chars().count() < 3 {
        tx.commit().await.map_err(db_error)?;
        return Ok(Json(Vec::new()));
    }
    let pattern = format!("%{}%", like_escape(raw));
    let rows: Vec<PilotHit> = sqlx::query_as(
        "SELECT c.account_id, c.character_id, c.character_name,
                m.character_id AS main_character_id, m.character_name AS main_name,
                cn.name AS corporation_name, a.state_id, s.name AS state_name,
                EXISTS (SELECT 1 FROM group_eligible_states e
                        WHERE e.group_id = $2 AND e.state_id = a.state_id) AS eligible
         FROM characters c
         JOIN accounts a ON a.id = c.account_id
         JOIN characters m ON m.account_id = c.account_id AND m.is_main
         LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id AND cn.category = 'corporation'
         LEFT JOIN states s ON s.id = a.state_id
         WHERE c.character_name ILIKE $1
         ORDER BY c.character_name
         LIMIT $3",
    )
    .bind(&pattern)
    .bind(id)
    .bind(PILOT_SEARCH_LIMIT)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
pub struct Decision {
    approve: bool,
}

pub async fn decide(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, request_id)): Path<(Uuid, Uuid)>,
    Json(d): Json<Decision>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    require_manager(&g, &account)?;
    let applicant: Option<Uuid> = sqlx::query_scalar(
        "SELECT account_id FROM group_requests WHERE id = $1 AND group_id = $2 AND status = 'pending' FOR UPDATE",
    )
    .bind(request_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(applicant) = applicant else {
        return Err(not_found("Pending request"));
    };
    if d.approve {
        if membership_blocked(&mut tx, id, applicant).await? {
            return Err((
                StatusCode::FORBIDDEN,
                "An admin removed this pilot from the group. Add them by hand to put them back."
                    .into(),
            ));
        }
        ensure_may_change_member(&mut tx, &account, id, Some(applicant)).await?;
        if !account_eligible(&mut tx, id, applicant).await? {
            return Err(bad(
                "This pilot's State can no longer join the group; reject the request instead",
            ));
        }
        if !crate::smart_groups::account_passes(&mut tx, id, applicant)
            .await
            .map_err(db_error)?
        {
            return Err(bad(
                "This pilot doesn't meet the group's rules. Reject the request, or add them by hand.",
            ));
        }
        add_membership(
            &mut tx,
            id,
            applicant,
            SOURCE_AUTOMATIC,
            Some(account.account_id),
        )
        .await?;
    }
    sqlx::query(
        "UPDATE group_requests SET status = $2::group_request_status, reviewed_by = $3, reviewed_at = NOW()
         WHERE id = $1",
    )
    .bind(request_id)
    .bind(if d.approve { "approved" } else { "rejected" })
    .bind(account.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    let action = if d.approve {
        "group.request_approved"
    } else {
        "group.request_rejected"
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        action,
        "group",
        id,
        serde_json::json!({ "group": g.name, "account_id": applicant, "request_id": request_id }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, applicant)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct AddMember {
    account_id: Uuid,
    /// Keep the membership even though the pilot's State is not eligible.
    /// Off unless the caller set it. A later State change does not remove it.
    #[serde(default)]
    override_eligibility: bool,
}

/// Adds the account chosen from the pilot search. Free text is not accepted: the body
/// is an account id, which the search result selected.
pub async fn add_member(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<AddMember>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    require_manager(&g, &account)?;
    let target = input.account_id;
    let found: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT c.character_name, s.name
         FROM characters c
         JOIN accounts a ON a.id = c.account_id
         LEFT JOIN states s ON s.id = a.state_id
         WHERE c.account_id = $1 AND c.is_main",
    )
    .bind(target)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((found_name, state_name)) = found else {
        return Err(not_found("Account"));
    };
    ensure_may_change_member(&mut tx, &account, id, Some(target)).await?;
    let eligible = account_eligible(&mut tx, id, target).await?;
    if !eligible && !input.override_eligibility {
        let state_name = state_name.unwrap_or_else(|| "Their State".into());
        return Err((
            StatusCode::FORBIDDEN,
            format!("State {state_name} isn't allowed in this group"),
        ));
    }
    if !add_membership(&mut tx, id, target, SOURCE_MANUAL, Some(account.account_id)).await? {
        return Err((
            StatusCode::CONFLICT,
            format!("{found_name} is already a member"),
        ));
    }
    sqlx::query(
        "UPDATE group_requests SET status = 'approved', reviewed_by = $3, reviewed_at = NOW()
         WHERE group_id = $1 AND account_id = $2 AND status = 'pending'",
    )
    .bind(id)
    .bind(target)
    .bind(account.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.member_added",
        "group",
        id,
        serde_json::json!({
            "group": g.name,
            "account_id": target,
            "character": found_name,
            "source": SOURCE_MANUAL,
            "override_eligibility": !eligible && input.override_eligibility,
        }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, target)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_member(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, target)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    require_manager(&g, &account)?;
    ensure_may_change_member(&mut tx, &account, id, Some(target)).await?;
    let was_manager: Option<bool> = sqlx::query_scalar(
        "DELETE FROM group_memberships WHERE group_id = $1 AND account_id = $2 RETURNING is_manager",
    )
    .bind(id)
    .bind(target)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    match was_manager {
        None => return Err(not_found("Member")),
        // Managers can't remove each other; that's an admin decision.
        Some(true)
            if !account.has_permission(admin::PERMISSION) && target != account.account_id =>
        {
            return Err((
                StatusCode::FORBIDDEN,
                "Only admins can remove a manager".into(),
            ));
        }
        Some(_) => {}
    }
    block_rejoin(&mut tx, id, target, account.account_id).await?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.member_removed",
        "group",
        id,
        serde_json::json!({ "group": g.name, "account_id": target, "source": "manual" }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, target)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct ManagerFlag {
    is_manager: bool,
}

pub async fn set_manager(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, target)): Path<(Uuid, Uuid)>,
    Json(f): Json<ManagerFlag>,
) -> Result<StatusCode, AdminError> {
    same_origin(&state, &headers)?;
    if !account.has_permission(admin::PERMISSION) {
        return Err((
            StatusCode::FORBIDDEN,
            "Only admins can choose group managers".into(),
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let g = load(&mut tx, id, &account).await?;
    let updated = sqlx::query(
        "UPDATE group_memberships SET is_manager = $3 WHERE group_id = $1 AND account_id = $2",
    )
    .bind(id)
    .bind(target)
    .bind(f.is_manager)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    if updated.rows_affected() == 0 {
        return Err(not_found("Member"));
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.manager_set",
        "group",
        id,
        serde_json::json!({ "group": g.name, "account_id": target, "is_manager": f.is_manager }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Eligibility upkeep
// ---------------------------------------------------------------------------

/// Removes automatic memberships in groups `state_id` may not join, and withdraws pending
/// requests to them. Manual memberships stay here; [`drop_manual_left_org`] removes those when
/// the pilot falls from a member State to a non-member State. Called whenever an account's
/// State is (re-)evaluated. Each removal is audited.
pub async fn prune_ineligible(
    tx: &mut Tx<'_>,
    account: Uuid,
    state_id: Uuid,
    ip: Option<IpAddr>,
) -> Result<u64, sqlx::Error> {
    let removed: Vec<(Uuid, String)> = sqlx::query_as(
        "DELETE FROM group_memberships m USING groups g
         WHERE m.group_id = g.id AND m.account_id = $1
           AND m.source <> 'manual'
           AND NOT EXISTS (SELECT 1 FROM group_eligible_states e WHERE e.group_id = m.group_id AND e.state_id = $2)
         RETURNING g.id, g.name",
    )
    .bind(account)
    .bind(state_id)
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE group_requests r SET status = 'rejected', reviewed_at = NOW(),
                note = COALESCE(r.note || ' ', '') || '[closed: State no longer eligible]'
         WHERE r.account_id = $1 AND r.status = 'pending'
           AND NOT EXISTS (SELECT 1 FROM group_eligible_states e WHERE e.group_id = r.group_id AND e.state_id = $2)",
    )
    .bind(account)
    .bind(state_id)
    .execute(&mut **tx)
    .await?;
    for (group, name) in &removed {
        sqlx::query(
            "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
             VALUES ('group.member_removed', 'group', $1, $2, $3::inet)",
        )
        .bind(group.to_string())
        .bind(serde_json::json!({ "group": name, "account_id": account, "reason": "state_not_eligible" }))
        .bind(ip.map(|i| i.to_string()))
        .execute(&mut **tx)
        .await?;
    }
    Ok(removed.len() as u64)
}

/// Removes every manual membership when the pilot has fallen from a member State to a
/// non-member State. Does not block a later join. Each row is audited with reason
/// `left organization`. The caller queues Discord sync when this returns more than zero.
pub async fn drop_manual_left_org(
    tx: &mut Tx<'_>,
    account: Uuid,
    ip: Option<IpAddr>,
) -> Result<u64, sqlx::Error> {
    let removed: Vec<(Uuid, String)> = sqlx::query_as(
        "DELETE FROM group_memberships m USING groups g
         WHERE m.group_id = g.id AND m.account_id = $1 AND m.source = 'manual'
         RETURNING g.id, g.name",
    )
    .bind(account)
    .fetch_all(&mut **tx)
    .await?;
    for (group, name) in &removed {
        sqlx::query(
            "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
             VALUES ('group.member_removed', 'group', $1, $2, $3::inet)",
        )
        .bind(group.to_string())
        .bind(serde_json::json!({
            "group": name,
            "account_id": account,
            "source": "manual",
            "reason": "left organization",
        }))
        .bind(ip.map(|i| i.to_string()))
        .execute(&mut **tx)
        .await?;
    }
    Ok(removed.len() as u64)
}
