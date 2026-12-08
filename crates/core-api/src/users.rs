// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Admin → Users (`/api/v1/admin/users...`): every account in one searchable directory, an
//! account panel, and the actions an admin takes on an account.
//!
//! - Reading needs `admin.users.view` (or `admin.users.manage`).
//! - Changes need `admin.users.manage` and a same-origin request, and are audit-logged in the
//!   same transaction. Making or unmaking a superadmin needs a superadmin.
//! - Owners change their own main on Characters (`PUT /characters/{id}/main`).
//!
//! Blacklisting is not here: it comes with Reporter and HR
//! (docs/design/character-and-user-management.md).

use crate::{
    AppState,
    admin::{AdminError, Tx, audit, bad, db_error, not_found},
    audit::{self as auditlog, Filter, like_escape},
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
use serde_json::json;
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

pub const VIEW: &str = "admin.users.view";
pub const MANAGE: &str = "admin.users.manage";
const PAGE_SIZE: i64 = 50;
const HISTORY: i64 = 100;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(directory))
        .route("/admin/users/{id}", get(detail))
        .route("/admin/users/{id}/main", put(admin_set_main))
        .route("/admin/users/{id}/recheck", post(recheck))
        .route("/admin/users/{id}/discord-sync", post(discord_sync))
        .route("/admin/users/{id}/sign-out", post(sign_out))
        .route("/admin/users/{id}/superadmin", put(set_superadmin))
        .route("/admin/users/{id}/groups", post(add_group))
        .route("/admin/users/{id}/groups/{group_id}", delete(remove_group))
        .route(
            "/admin/users/{id}/state-override",
            put(set_state_override).delete(clear_state_override),
        )
        .route("/characters/{id}/main", put(own_set_main))
}

fn forbidden() -> AdminError {
    (StatusCode::FORBIDDEN, "Missing required permission".into())
}

fn require_view(account: &CurrentAccount) -> Result<(), AdminError> {
    if account.has_permission(VIEW) || account.has_permission(MANAGE) {
        Ok(())
    } else {
        Err(forbidden())
    }
}

fn require_manage(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    if account.has_permission(MANAGE) {
        Ok(())
    } else {
        Err(forbidden())
    }
}

async fn exists(db: &sqlx::PgPool, id: Uuid) -> Result<(), AdminError> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM accounts WHERE id = $1)")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(db_error)?;
    if found {
        Ok(())
    } else {
        Err(not_found("Account"))
    }
}

// ---------------------------------------------------------------------------
// GET /admin/users
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct DirectoryQuery {
    /// Any character's name, or part of it.
    q: Option<String>,
    /// A State's ID, or "none".
    state: Option<String>,
    group: Option<Uuid>,
    /// tokens | discord | default_state | superadmin
    problem: Option<String>,
    #[serde(default)]
    page: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct DirectoryRow {
    account_id: Uuid,
    created_at: DateTime<Utc>,
    is_superadmin: bool,
    is_active: bool,
    blacklisted: bool,
    discord_linked: bool,
    state_name: Option<String>,
    state_is_default: Option<bool>,
    main_id: Option<i64>,
    main_name: Option<String>,
    corporation_id: Option<i64>,
    alliance_id: Option<i64>,
    characters: i64,
    token_problems: i64,
    groups: i64,
    last_sign_in: Option<DateTime<Utc>>,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Choice {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
struct Directory {
    accounts: Vec<DirectoryRow>,
    total: i64,
    page: i64,
    page_size: i64,
    states: Vec<Choice>,
    groups: Vec<Choice>,
    names: HashMap<i64, String>,
    can_manage: bool,
}

const PROBLEMS: [&str; 4] = ["tokens", "discord", "default_state", "superadmin"];

async fn directory(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(dq): Query<DirectoryQuery>,
) -> Result<Json<Directory>, AdminError> {
    require_view(&account)?;
    if !(0..=200).contains(&dq.page) {
        return Err(bad("Page out of range"));
    }
    let q =
        dq.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", like_escape(s)));
    let (state_id, no_state) = match dq.state.as_deref().filter(|s| !s.is_empty()) {
        None => (None, false),
        Some("none") => (None, true),
        Some(s) => (
            Some(s.parse::<Uuid>().map_err(|_| bad("Unknown State"))?),
            false,
        ),
    };
    let problem = dq.problem.filter(|p| !p.is_empty());
    if let Some(p) = &problem
        && !PROBLEMS.contains(&p.as_str())
    {
        return Err(bad("Unknown filter"));
    }

    let accounts: Vec<DirectoryRow> = sqlx::query_as(
        "WITH acc AS (
             SELECT a.id AS account_id, a.created_at, a.is_superadmin, a.is_active,
                    a.blacklisted_at IS NOT NULL AS blacklisted,
                    a.discord_id IS NOT NULL AS discord_linked,
                    s.name AS state_name, s.is_default AS state_is_default,
                    m.character_id AS main_id, m.character_name AS main_name,
                    m.corporation_id, m.alliance_id,
                    (SELECT COUNT(*) FROM characters c WHERE c.account_id = a.id) AS characters,
                    (SELECT COUNT(*) FROM characters c
                       LEFT JOIN esi_tokens t ON t.character_id = c.character_id
                      WHERE c.account_id = a.id
                        AND (t.status IS NULL OR t.status <> 'valid')) AS token_problems,
                    (SELECT COUNT(*) FROM group_memberships g WHERE g.account_id = a.id) AS groups,
                    a.last_login_at AS last_sign_in
             FROM accounts a
             LEFT JOIN states s ON s.id = a.state_id
             LEFT JOIN characters m ON m.account_id = a.id AND m.is_main
             WHERE a.kind = 'eve'
               AND ($1::text IS NULL OR EXISTS (
                        SELECT 1 FROM characters c
                        WHERE c.account_id = a.id AND c.character_name ILIKE $1))
               AND ($2::uuid IS NULL OR a.state_id = $2)
               AND (NOT $3 OR a.state_id IS NULL)
               AND ($4::uuid IS NULL OR EXISTS (
                        SELECT 1 FROM group_memberships g WHERE g.account_id = a.id AND g.group_id = $4)))
         SELECT *, COUNT(*) OVER () AS total
         FROM acc
         WHERE CASE $5::text
                 WHEN 'tokens' THEN token_problems > 0
                 WHEN 'discord' THEN NOT discord_linked
                 WHEN 'default_state' THEN state_is_default IS NOT FALSE
                 WHEN 'superadmin' THEN is_superadmin
                 ELSE TRUE END
         ORDER BY LOWER(main_name) NULLS LAST, account_id
         LIMIT $6 OFFSET $7",
    )
    .bind(q)
    .bind(state_id)
    .bind(no_state)
    .bind(dq.group)
    .bind(problem)
    .bind(PAGE_SIZE)
    .bind(dq.page * PAGE_SIZE)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let total = accounts.first().map_or(0, |r| r.total);

    let states: Vec<Choice> = sqlx::query_as("SELECT id, name FROM states ORDER BY priority DESC")
        .fetch_all(&state.db)
        .await
        .map_err(db_error)?;
    let groups: Vec<Choice> = sqlx::query_as("SELECT id, name FROM groups ORDER BY LOWER(name)")
        .fetch_all(&state.db)
        .await
        .map_err(db_error)?;
    let ids: Vec<i64> = accounts
        .iter()
        .flat_map(|a| [a.corporation_id, a.alliance_id])
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let names: HashMap<i64, String> = state
        .names
        .resolve(&ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| (k, v.name))
        .collect();

    Ok(Json(Directory {
        accounts,
        total,
        page: dq.page,
        page_size: PAGE_SIZE,
        states,
        groups,
        names,
        can_manage: account.has_permission(MANAGE),
    }))
}

// ---------------------------------------------------------------------------
// GET /admin/users/{id}
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct AccountInfo {
    id: Uuid,
    created_at: DateTime<Utc>,
    is_superadmin: bool,
    is_active: bool,
    blacklisted: bool,
    discord_id: Option<String>,
    discord_username: Option<String>,
    discord_in_guild: Option<bool>,
    discord_synced_at: Option<DateTime<Utc>>,
    discord_sync_error: Option<String>,
    state_id: Option<Uuid>,
    state_name: Option<String>,
    state_is_default: Option<bool>,
    state_override_id: Option<Uuid>,
    state_override_name: Option<String>,
    state_override_reason: Option<String>,
    state_override_by_name: Option<String>,
    state_override_at: Option<DateTime<Utc>>,
    state_override_until: Option<DateTime<Utc>>,
    state_override_active: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct CharacterInfo {
    character_id: i64,
    character_name: String,
    is_main: bool,
    corporation_id: i64,
    alliance_id: Option<i64>,
    security_status: Option<f32>,
    created_at: DateTime<Utc>,
    last_synced_at: Option<DateTime<Utc>>,
    token_status: Option<String>,
    token_error: Option<String>,
    token_refreshed_at: Option<DateTime<Utc>>,
    scopes_granted: i32,
    missing_scopes: Vec<String>,
    restricted: Vec<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupInfo {
    id: Uuid,
    name: String,
    is_manager: bool,
    joined_at: DateTime<Utc>,
    source: String,
    added_by_name: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct RequestInfo {
    group_id: Uuid,
    group_name: String,
    created_at: DateTime<Utc>,
    note: Option<String>,
}

/// A rule of the account's State that its main matches: why it has that State.
#[derive(Serialize, sqlx::FromRow)]
struct MatchedRule {
    entity_type: String,
    entity_id: Option<i64>,
    min_standing: Option<f32>,
}

#[derive(Serialize)]
struct Sessions {
    active: i64,
    last_sign_in: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct Detail {
    account: AccountInfo,
    characters: Vec<CharacterInfo>,
    matched_rules: Vec<MatchedRule>,
    groups: Vec<GroupInfo>,
    /// Groups the account's State may join and it isn't in, for "Add to group".
    joinable: Vec<Choice>,
    requests: Vec<RequestInfo>,
    sessions: Sessions,
    history: Vec<auditlog::Entry>,
    history_more: bool,
    names: HashMap<i64, String>,
    can_manage: bool,
    can_override_state: bool,
    can_set_superadmin: bool,
    is_self: bool,
    /// States the viewer may force, empty when they cannot.
    states: Vec<Choice>,
}

async fn detail(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<Detail>, AdminError> {
    require_view(&account)?;
    let db = &state.db;
    let info: Option<AccountInfo> = sqlx::query_as(
        "SELECT a.id, a.created_at, a.is_superadmin, a.is_active,
                a.blacklisted_at IS NOT NULL AS blacklisted, a.discord_id::text AS discord_id,
                a.discord_username, a.discord_in_guild, a.discord_synced_at, a.discord_sync_error,
                a.state_id, s.name AS state_name, s.is_default AS state_is_default,
                a.state_override_id, os.name AS state_override_name, a.state_override_reason,
                ob.character_name AS state_override_by_name, a.state_override_at,
                a.state_override_until,
                (a.state_override_id IS NOT NULL
                    AND (a.state_override_until IS NULL OR a.state_override_until > NOW()))
                    AS state_override_active
         FROM accounts a
         LEFT JOIN states s ON s.id = a.state_id
         LEFT JOIN states os ON os.id = a.state_override_id
         LEFT JOIN characters ob ON ob.account_id = a.state_override_by AND ob.is_main
         WHERE a.id = $1 AND a.kind = 'eve'",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let Some(info) = info else {
        return Err(not_found("Account"));
    };

    // Only the identity category is expected of every token; other categories are granted
    // per section (docs/design/scope-model.md), so their absence isn't "missing".
    let required = crate::scopes::identity_scopes();
    let characters: Vec<CharacterInfo> = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main, c.corporation_id, c.alliance_id,
                c.security_status, c.created_at, c.last_synced_at,
                t.status::text AS token_status, t.last_error AS token_error,
                t.last_refreshed_at AS token_refreshed_at,
                COALESCE(cardinality(t.granted_scopes), 0) AS scopes_granted,
                CASE WHEN t.character_id IS NULL THEN '{}'::text[]
                     ELSE COALESCE(ARRAY(SELECT x FROM unnest($2::text[]) AS x
                                         WHERE NOT (x = ANY(COALESCE(t.ccp_scopes, '{}')))
                                         ORDER BY x), '{}')
                END AS missing_scopes,
                COALESCE(ARRAY(SELECT r.category FROM scope_restrictions r
                               WHERE r.character_id = c.character_id ORDER BY r.category), '{}') AS restricted
         FROM characters c
         LEFT JOIN esi_tokens t ON t.character_id = c.character_id
         WHERE c.account_id = $1
         ORDER BY c.is_main DESC, LOWER(c.character_name)",
    )
    .bind(id)
    .bind(&required)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    // The same matching as state_engine::evaluate_account_state, limited to the account's State.
    let matched_rules: Vec<MatchedRule> = sqlx::query_as(
        "SELECT r.entity_type::text AS entity_type, r.entity_id, r.min_standing
         FROM accounts a
         JOIN state_rules r ON r.state_id = a.state_id
         JOIN characters m ON m.account_id = a.id AND m.is_main
         WHERE a.id = $1
           AND ((r.entity_type = 'corporation' AND r.entity_id = m.corporation_id)
             OR (r.entity_type = 'alliance' AND r.entity_id = m.alliance_id)
             OR (r.entity_type = 'faction' AND r.entity_id = m.faction_id)
             OR (r.entity_type = 'standing_min' AND EXISTS (
                    SELECT 1 FROM contact_standings cs
                    WHERE cs.owner_id = r.entity_id
                      AND cs.contact_id IN (m.character_id, m.corporation_id, m.alliance_id)
                      AND cs.standing >= r.min_standing)))",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let groups: Vec<GroupInfo> = sqlx::query_as(
        "SELECT g.id, g.name, m.is_manager, m.joined_at, m.source,
                ab.character_name AS added_by_name
         FROM group_memberships m
         JOIN groups g ON g.id = m.group_id
         LEFT JOIN characters ab ON ab.account_id = m.added_by AND ab.is_main
         WHERE m.account_id = $1 ORDER BY LOWER(g.name)",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let joinable: Vec<Choice> = sqlx::query_as(
        "SELECT g.id, g.name FROM groups g
         JOIN group_eligible_states e ON e.group_id = g.id
         JOIN accounts a ON a.state_id = e.state_id AND a.id = $1
         WHERE NOT EXISTS (SELECT 1 FROM group_memberships m WHERE m.group_id = g.id AND m.account_id = $1)
         ORDER BY LOWER(g.name)",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let requests: Vec<RequestInfo> = sqlx::query_as(
        "SELECT r.group_id, g.name AS group_name, r.created_at, r.note
         FROM group_requests r JOIN groups g ON g.id = r.group_id
         WHERE r.account_id = $1 AND r.status = 'pending' ORDER BY r.created_at",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let (active, last_sign_in): (i64, Option<DateTime<Utc>>) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM sessions WHERE account_id = $1 AND expires_at > NOW()),
                (SELECT last_login_at FROM accounts WHERE id = $1)",
    )
    .bind(id)
    .fetch_one(db)
    .await
    .map_err(db_error)?;

    let (history, history_more) = auditlog::fetch(
        db,
        &Filter {
            account: Some(id),
            ..Filter::default()
        },
        HISTORY,
    )
    .await?;

    let ids: Vec<i64> = characters
        .iter()
        .flat_map(|c| [Some(c.corporation_id), c.alliance_id])
        .chain(matched_rules.iter().map(|r| r.entity_id))
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let names: HashMap<i64, String> = state
        .names
        .resolve(&ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| (k, v.name))
        .collect();

    Ok(Json(Detail {
        account: info,
        characters,
        matched_rules,
        groups,
        joinable,
        requests,
        sessions: Sessions {
            active,
            last_sign_in,
        },
        history,
        history_more,
        names,
        can_manage: account.has_permission(MANAGE),
        can_override_state: can_override_state(&account),
        can_set_superadmin: account.is_superadmin,
        is_self: account.account_id == id,
        states: if can_override_state(&account) {
            sqlx::query_as("SELECT id, name FROM states ORDER BY priority DESC, LOWER(name)")
                .fetch_all(db)
                .await
                .map_err(db_error)?
        } else {
            Vec::new()
        },
    }))
}

fn can_override_state(account: &CurrentAccount) -> bool {
    account.has_permission(crate::admin::STATE_MEMBERS)
        || account.has_permission(crate::admin::PERMISSION)
}

// ---------------------------------------------------------------------------
// Changing the main (admin, or the owner on Characters)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct MainInput {
    character_id: i64,
}

/// Makes `character_id` the main of `account_id`, audits it, then re-checks the State (which
/// follows the main) and the org pages.
async fn set_main(
    state: &AppState,
    actor: Uuid,
    ip: Option<std::net::IpAddr>,
    account_id: Uuid,
    character_id: i64,
) -> Result<(), AdminError> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let owned: Option<(bool, String)> = sqlx::query_as(
        "SELECT is_main, character_name FROM characters WHERE character_id = $1 AND account_id = $2 FOR UPDATE",
    )
    .bind(character_id)
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((already, name)) = owned else {
        return Err(not_found("Character"));
    };
    if already {
        return Ok(());
    }
    let previous: Option<i64> = sqlx::query_scalar(
        "UPDATE characters SET is_main = FALSE, updated_at = NOW()
         WHERE account_id = $1 AND is_main RETURNING character_id",
    )
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("UPDATE characters SET is_main = TRUE, updated_at = NOW() WHERE character_id = $1")
        .bind(character_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        actor,
        ip,
        "account.main_changed",
        "account",
        account_id,
        json!({ "account_id": account_id, "from": previous, "to": character_id, "character": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    crate::state_engine::evaluate_account_state(&state.db, account_id, ip)
        .await
        .map_err(db_error)?;
    Ok(())
}

async fn admin_set_main(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<MainInput>,
) -> Result<StatusCode, AdminError> {
    require_manage(&state, &account, &headers)?;
    set_main(&state, account.account_id, ip, id, input.character_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The owner picks their own main on Characters.
async fn own_set_main(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(character_id): Path<i64>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    set_main(
        &state,
        account.account_id,
        ip,
        account.account_id,
        character_id,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Re-check, Discord sync, sign-out, superadmin
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct Rechecked {
    changed: bool,
}

async fn recheck(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Rechecked>, AdminError> {
    require_manage(&state, &account, &headers)?;
    exists(&state.db, id).await?;
    let t = crate::state_engine::evaluate_account_state(&state.db, id, ip)
        .await
        .map_err(db_error)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "account.rechecked",
        "account",
        id,
        json!({ "account_id": id, "changed": t.changed }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(Rechecked { changed: t.changed }))
}

async fn discord_sync(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_manage(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let linked: Option<bool> =
        sqlx::query_scalar("SELECT discord_id IS NOT NULL FROM accounts WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    match linked {
        None => return Err(not_found("Account")),
        Some(false) => return Err(bad("This pilot hasn't linked Discord")),
        Some(true) => {}
    }
    crate::discord::queue_sync(&mut tx, id)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "account.discord_resync",
        "account",
        id,
        json!({ "account_id": id }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Serialize)]
struct SignedOut {
    sessions: u64,
}

async fn sign_out(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<SignedOut>, AdminError> {
    require_manage(&state, &account, &headers)?;
    exists(&state.db, id).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let n = sqlx::query("DELETE FROM sessions WHERE account_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
    audit(
        &mut tx,
        account.account_id,
        ip,
        "account.signed_out",
        "account",
        id,
        json!({ "account_id": id, "sessions": n }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(SignedOut { sessions: n }))
}

#[derive(Deserialize)]
pub struct SuperadminInput {
    is_superadmin: bool,
}

async fn set_superadmin(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<SuperadminInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if !account.is_superadmin {
        return Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can do that".into(),
        ));
    }
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "superadmin.change",
    )
    .await?;
    if id == account.account_id && !input.is_superadmin {
        return Err(bad(
            "You can't remove your own superadmin; ask another superadmin",
        ));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<bool> =
        sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some(before) = before else {
        return Err(not_found("Account"));
    };
    if before == input.is_superadmin {
        return Ok(StatusCode::NO_CONTENT);
    }
    sqlx::query("UPDATE accounts SET is_superadmin = $2, updated_at = NOW() WHERE id = $1")
        .bind(id)
        .bind(input.is_superadmin)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        if input.is_superadmin {
            "account.superadmin_granted"
        } else {
            "account.superadmin_removed"
        },
        "account",
        id,
        json!({ "account_id": id }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct GroupInput {
    group_id: Uuid,
}

async fn group_name(tx: &mut Tx<'_>, id: Uuid) -> Result<String, AdminError> {
    sqlx::query_scalar("SELECT name FROM groups WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
        .ok_or_else(|| not_found("Group"))
}

async fn add_group(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<GroupInput>,
) -> Result<StatusCode, AdminError> {
    require_manage(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let name = group_name(&mut tx, input.group_id).await?;
    crate::groups::ensure_may_change_member(&mut tx, &account, input.group_id, Some(id)).await?;
    if !crate::groups::account_eligible(&mut tx, input.group_id, id).await? {
        return Err(bad(format!("This pilot's State can't join {name}")));
    }
    if !crate::groups::add_membership(
        &mut tx,
        input.group_id,
        id,
        "manual",
        Some(account.account_id),
    )
    .await?
    {
        return Err((StatusCode::CONFLICT, format!("Already in {name}")));
    }
    sqlx::query(
        "UPDATE group_requests SET status = 'approved', reviewed_by = $3, reviewed_at = NOW()
         WHERE group_id = $1 AND account_id = $2 AND status = 'pending'",
    )
    .bind(input.group_id)
    .bind(id)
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
        input.group_id,
        json!({ "group": name, "account_id": id, "via": "admin.users", "source": "manual" }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, id)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_group(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, group_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AdminError> {
    require_manage(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let name = group_name(&mut tx, group_id).await?;
    crate::groups::ensure_may_change_member(&mut tx, &account, group_id, Some(id)).await?;
    let removed =
        sqlx::query("DELETE FROM group_memberships WHERE group_id = $1 AND account_id = $2")
            .bind(group_id)
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?
            .rows_affected();
    if removed == 0 {
        return Err(not_found("Membership"));
    }
    crate::groups::block_rejoin(&mut tx, group_id, id, account.account_id).await?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.member_removed",
        "group",
        group_id,
        json!({ "group": name, "account_id": id, "via": "admin.users", "source": "manual" }),
    )
    .await?;
    crate::discord::queue_sync(&mut tx, id)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

fn require_state_override(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    if can_override_state(account) {
        Ok(())
    } else {
        Err(forbidden())
    }
}

#[derive(Deserialize)]
struct OverrideInput {
    state_id: Uuid,
    reason: Option<String>,
    until: Option<DateTime<Utc>>,
}

async fn set_state_override(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<OverrideInput>,
) -> Result<StatusCode, AdminError> {
    require_state_override(&state, &account, &headers)?;
    let reason = crate::state_engine::clean_reason(input.reason).map_err(bad)?;
    let until = crate::state_engine::clean_until(input.until).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    crate::groups::ensure_may_assign_state(&mut tx, &account, input.state_id, id).await?;
    crate::state_engine::write_override(
        &mut tx,
        id,
        input.state_id,
        reason,
        until,
        account.account_id,
        ip,
    )
    .await
    .map_err(|e| match e {
        sqlx::Error::RowNotFound => not_found("Account or State"),
        other => db_error(other),
    })?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_state_override(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_state_override(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let target_super: bool = sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or_else(|| not_found("Account"))?;
    if target_super && !account.is_superadmin {
        return Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can change a superadmin's groups or State".into(),
        ));
    }
    let cleared =
        crate::state_engine::clear_override_row(&mut tx, id, None, account.account_id, ip)
            .await
            .map_err(db_error)?;
    if !cleared {
        return Err(not_found("State override"));
    }
    tx.commit().await.map_err(db_error)?;
    crate::state_engine::evaluate_account_state(&state.db, id, ip)
        .await
        .map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
