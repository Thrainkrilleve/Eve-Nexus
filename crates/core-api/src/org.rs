// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The org tree: coalition › alliances › corporations, one page each (migration 0009,
//! docs/design/coalition-structure.md).
//!
//! - **Membership** follows each account's main: `org_base_unit(corp, alliance)` is the deepest
//!   unit it belongs to, and its ancestors are the rest. Alts never widen what a pilot sees.
//! - **Leadership** is the `org_unit_leaders` view: the corp's CEO and directors, the executor
//!   corp's CEO and directors for an alliance, and each unit's leadership group. Superadmins lead
//!   the root. Leading a unit means leading everything below it.
//! - **Visibility** is checked here, on the server: a pilot sees their own chain of units and
//!   everything they lead, never sibling alliances or corporations. Units a pilot can't see
//!   answer 404, so their existence doesn't leak.
//! - **Corporation units** are created automatically (`place`) when the main of a pilot in a
//!   member alliance is evaluated, and move with the corp if it joins another member alliance.
//! - **Holding corps** (`is_holding`, migration 0037) hang under the corporation that added
//!   them. Only that corporation's leaders, the holding corp's own leaders and superadmins lead
//!   one: leadership flowing down from an alliance or coalition stops above it, and roll-ups
//!   from above leave it out. Nobody belongs to one; pilots belong where their main is.
//! - **The org sync** (`sweep`, queue `org.sync`) reads public corp / alliance info (CEO,
//!   executor) hourly, and directors' roles from pilots who granted
//!   `esi-characters.read_corporation_roles.v1`.

use crate::{
    AppState,
    admin::{AdminError, Tx, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use esi_engine::{
    client::{EsiError, EsiResponse, EtagCommit},
    worker,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::PgPool;
use uuid::Uuid;

pub const PERMISSION: &str = "admin.org.manage";
pub const SYNC_QUEUE: &str = "org.sync";
pub const ROLES_SCOPE: &str = "esi-characters.read_corporation_roles.v1";

/// Public corp / alliance info and roles are re-read this often (ESI caches them for an hour).
const RESYNC_AFTER_SECS: f64 = 3600.0;
const MAX_CORPS_PER_SWEEP: i64 = 100;
const MAX_ALLIANCES_PER_SWEEP: i64 = 50;
const MAX_ROLES_PER_SWEEP: i64 = 200;
/// Members listed on a unit page; the full list belongs to the leadership tools (step 5).
const MAX_MEMBERS_LISTED: i64 = 1000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/org", get(my_org))
        .route("/org/units/{id}", get(unit_detail))
        .route(
            "/org/units/{id}/holdings",
            get(list_holdings).post(add_holding),
        )
        .route(
            "/org/units/{id}/holdings/{holding}",
            axum::routing::delete(remove_holding),
        )
        .route("/org/holdings/lookup", get(lookup_holding))
        .route("/admin/org", get(admin_overview))
        .route("/admin/org/root", post(create_root))
        .route("/admin/org/alliances", post(add_alliance))
        .route(
            "/admin/org/units/{id}",
            put(update_unit).delete(delete_unit),
        )
        .route("/admin/org/sync", post(sync_now))
}

// ---------------------------------------------------------------------------
// Placement and access (also used by other modules)
// ---------------------------------------------------------------------------

/// Creates the corporation unit of each main in a member alliance, or moves it under the
/// alliance it is in now. `account = None` places every main. A root corporation never moves.
pub async fn place(tx: &mut Tx<'_>, account: Option<Uuid>) -> Result<u64, sqlx::Error> {
    let done = sqlx::query(
        "INSERT INTO org_units (kind, parent_id, eve_id, name, slug)
         SELECT DISTINCT ON (c.corporation_id)
                'corporation', au.id, c.corporation_id,
                COALESCE(i.name, n.name, 'Corporation ' || c.corporation_id),
                'corp-' || c.corporation_id
         FROM characters c
         JOIN org_units au ON au.kind = 'alliance' AND au.eve_id = c.alliance_id
         LEFT JOIN eve_corporation_info i ON i.corporation_id = c.corporation_id
         LEFT JOIN eve_entity_names n ON n.id = c.corporation_id AND n.name IS NOT NULL
         WHERE c.is_main AND ($1::uuid IS NULL OR c.account_id = $1)
         ORDER BY c.corporation_id
         ON CONFLICT (kind, eve_id) DO UPDATE
             SET parent_id = EXCLUDED.parent_id, updated_at = NOW()
             WHERE org_units.parent_id IS NOT NULL AND NOT org_units.is_holding
               AND org_units.parent_id IS DISTINCT FROM EXCLUDED.parent_id",
    )
    .bind(account)
    .execute(&mut **tx)
    .await?;
    Ok(done.rows_affected())
}

/// Places every main in its own transaction (after an alliance is added).
pub async fn place_all(db: &PgPool) -> Result<u64, sqlx::Error> {
    let mut tx = db.begin().await?;
    let n = place(&mut tx, None).await?;
    tx.commit().await?;
    Ok(n)
}

/// Queues the org sync now (new units need their CEO / executor read).
pub async fn queue_sync(db: &PgPool) {
    if let Err(e) = worker::enqueue_unless_waiting(db, SYNC_QUEUE, "standard", 3).await {
        tracing::warn!(error = %e, "Could not queue org sync");
    }
}

/// The units the account belongs to, root first. Empty when its main is outside the org.
pub async fn member_chain(db: &PgPool, account: Uuid) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT a.id
         FROM characters c, org_ancestors(org_base_unit(c.corporation_id, c.alliance_id)) a
         WHERE c.account_id = $1 AND c.is_main
         ORDER BY a.depth DESC",
    )
    .bind(account)
    .fetch_all(db)
    .await
}

/// Every unit the account leads: the ones it leads directly and everything below them, except
/// holding corps, which only their own corporation's leaders (and superadmins) lead.
pub async fn led_units(
    db: &PgPool,
    account: Uuid,
    is_superadmin: bool,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "WITH RECURSIVE direct AS (
             SELECT org_unit_id AS id FROM org_unit_leaders WHERE account_id = $1
             UNION
             SELECT id FROM org_units WHERE parent_id IS NULL AND $2
         ),
         down AS (
             SELECT id, 0 AS depth FROM direct
             UNION
             SELECT u.id, down.depth + 1 FROM org_units u JOIN down ON u.parent_id = down.id
             WHERE down.depth < 8 AND NOT u.is_holding
         )
         SELECT id FROM down
         UNION
         SELECT h.id FROM org_units h
         WHERE h.is_holding AND ($2 OR h.parent_id IN (SELECT id FROM direct))",
    )
    .bind(account)
    .bind(is_superadmin)
    .fetch_all(db)
    .await
}

/// Whether the account leads `unit` or any unit above it (superadmins lead everything). For a
/// holding corp, only its own leaders and those of the corporation it belongs to.
pub async fn can_lead(
    db: &PgPool,
    account: Uuid,
    is_superadmin: bool,
    unit: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM org_units WHERE id = $2 AND $3)
             OR EXISTS (
                 SELECT 1 FROM org_ancestors($2) a
                 JOIN org_unit_leaders l ON l.org_unit_id = a.id
                 WHERE l.account_id = $1
                   AND (a.depth <= 1 OR NOT EXISTS (
                        SELECT 1 FROM org_units h WHERE h.id = $2 AND h.is_holding)))",
    )
    .bind(account)
    .bind(unit)
    .bind(is_superadmin)
    .fetch_one(db)
    .await
}

/// The holding corps the account leads, for roll-ups from their corporation's page.
pub async fn led_holdings(
    db: &PgPool,
    account: Uuid,
    is_superadmin: bool,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let led = led_units(db, account, is_superadmin).await?;
    sqlx::query_scalar("SELECT id FROM org_units WHERE is_holding AND id = ANY($1)")
        .bind(&led)
        .fetch_all(db)
        .await
}

/// Whether the account may see `unit`: one of its own units, or one it leads.
pub async fn can_see(
    db: &PgPool,
    account: Uuid,
    is_superadmin: bool,
    unit: Uuid,
) -> Result<bool, sqlx::Error> {
    if member_chain(db, account).await?.contains(&unit) {
        return Ok(true);
    }
    can_lead(db, account, is_superadmin, unit).await
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow, Clone, Debug)]
pub struct UnitSummary {
    id: Uuid,
    kind: String,
    name: String,
    slug: String,
    eve_id: Option<i64>,
    parent_id: Option<Uuid>,
    #[sqlx(default)]
    is_holding: bool,
}

const SUMMARY_COLS: &str = "id, kind, name, slug, eve_id, parent_id, is_holding";

async fn summaries(db: &PgPool, ids: &[Uuid]) -> Result<Vec<UnitSummary>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY_COLS} FROM org_units WHERE id = ANY($1)
         ORDER BY CASE kind WHEN 'coalition' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, name"
    )))
    .bind(ids)
    .fetch_all(db)
    .await
}

#[derive(Serialize, sqlx::FromRow)]
struct LeaderView {
    source: String,
    character_id: Option<i64>,
    character_name: Option<String>,
}

async fn leaders_of(db: &PgPool, unit: Uuid) -> Result<Vec<LeaderView>, sqlx::Error> {
    sqlx::query_as(
        "SELECT l.source, ch.character_id, ch.character_name
         FROM org_unit_leaders l
         LEFT JOIN characters m ON m.account_id = l.account_id AND m.is_main
         LEFT JOIN characters ch ON ch.character_id = COALESCE(l.character_id, m.character_id)
         WHERE l.org_unit_id = $1
         ORDER BY CASE l.source WHEN 'ceo' THEN 0 WHEN 'executor_ceo' THEN 0
                                WHEN 'group' THEN 2 ELSE 1 END,
                  ch.character_name",
    )
    .bind(unit)
    .fetch_all(db)
    .await
}

/// Mains whose chain includes the unit.
const MEMBERS_WHERE: &str = "c.is_main AND $1 IN (
        SELECT a.id FROM org_ancestors(org_base_unit(c.corporation_id, c.alliance_id)) a)";

async fn member_count(db: &PgPool, unit: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COUNT(*) FROM characters c WHERE {MEMBERS_WHERE}"
    )))
    .bind(unit)
    .fetch_one(db)
    .await
}

fn internal(e: sqlx::Error) -> AdminError {
    db_error(e)
}

// ---------------------------------------------------------------------------
// GET /api/v1/org — the pilot's own units and the ones they lead
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct MyOrg {
    /// Whether an org has been set up at all.
    configured: bool,
    /// The pilot's own units, root first.
    chain: Vec<UnitSummary>,
    /// Units the pilot leads (and everything below them).
    leads: Vec<UnitSummary>,
}

async fn my_org(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<MyOrg>, AdminError> {
    let db = &state.db;
    let configured: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units)")
        .fetch_one(db)
        .await
        .map_err(internal)?;
    let chain_ids = member_chain(db, account.account_id)
        .await
        .map_err(internal)?;
    let mut chain = summaries(db, &chain_ids).await.map_err(internal)?;
    chain.sort_by_key(|u| chain_ids.iter().position(|id| *id == u.id));
    let led = led_units(db, account.account_id, account.is_superadmin)
        .await
        .map_err(internal)?;
    let leads = summaries(db, &led).await.map_err(internal)?;
    Ok(Json(MyOrg {
        configured,
        chain,
        leads,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/org/units/{id}
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct MemberView {
    character_id: i64,
    character_name: String,
    corporation_id: i64,
    alliance_id: Option<i64>,
    /// valid | missing_scopes | revoked | owner_changed | null (no token)
    token_status: Option<String>,
    /// Scope categories the pilot switched off for their main.
    restricted_categories: Vec<String>,
}

#[derive(Serialize)]
struct ChildView {
    #[serde(flatten)]
    unit: UnitSummary,
    member_count: i64,
}

#[derive(Serialize)]
struct UnitDetail {
    unit: UnitSummary,
    about: String,
    /// Units above this one, root first.
    path: Vec<UnitSummary>,
    can_lead: bool,
    leaders: Vec<LeaderView>,
    member_count: i64,
    /// Only for leaders: the units directly below.
    children: Option<Vec<ChildView>>,
    /// Only for leaders: the pilots (mains) who belong here.
    members: Option<Vec<MemberView>>,
}

async fn unit_detail(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<UnitDetail>, AdminError> {
    let db = &state.db;
    if !can_see(db, account.account_id, account.is_superadmin, id)
        .await
        .map_err(internal)?
    {
        return Err(not_found("Page"));
    }
    let unit: UnitSummary = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {SUMMARY_COLS} FROM org_units WHERE id = $1"
    )))
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(internal)?
    .ok_or_else(|| not_found("Page"))?;
    let about: String = sqlx::query_scalar("SELECT about FROM org_units WHERE id = $1")
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(internal)?;
    let path: Vec<UnitSummary> = sqlx::query_as(
        "SELECT u.id, u.kind, u.name, u.slug, u.eve_id, u.parent_id
         FROM org_ancestors($1) a JOIN org_units u ON u.id = a.id
         WHERE a.depth > 0 ORDER BY a.depth DESC",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(internal)?;
    let lead = can_lead(db, account.account_id, account.is_superadmin, id)
        .await
        .map_err(internal)?;

    let (children, members) = if lead {
        let holdings = led_holdings(db, account.account_id, account.is_superadmin)
            .await
            .map_err(internal)?;
        // Holding corps only for those who lead them, not for leaders of the alliance above.
        let kids: Vec<UnitSummary> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT {SUMMARY_COLS} FROM org_units
             WHERE parent_id = $1 AND (NOT is_holding OR id = ANY($2)) ORDER BY name"
        )))
        .bind(id)
        .bind(&holdings)
        .fetch_all(db)
        .await
        .map_err(internal)?;
        let mut children = Vec::with_capacity(kids.len());
        for unit in kids {
            let member_count = member_count(db, unit.id).await.map_err(internal)?;
            children.push(ChildView { unit, member_count });
        }
        let members: Vec<MemberView> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT c.character_id, c.character_name, c.corporation_id, c.alliance_id,
                    (SELECT t.status::text FROM esi_tokens t WHERE t.character_id = c.character_id) AS token_status,
                    ARRAY(SELECT r.category FROM scope_restrictions r
                          WHERE r.character_id = c.character_id ORDER BY r.category) AS restricted_categories
             FROM characters c WHERE {MEMBERS_WHERE}
             ORDER BY c.character_name LIMIT {MAX_MEMBERS_LISTED}"
        )))
        .bind(id)
        .fetch_all(db)
        .await
        .map_err(internal)?;
        (Some(children), Some(members))
    } else {
        (None, None)
    };

    Ok(Json(UnitDetail {
        member_count: member_count(db, id).await.map_err(internal)?,
        leaders: leaders_of(db, id).await.map_err(internal)?,
        unit,
        about,
        path,
        can_lead: lead,
        children,
        members,
    }))
}

// ---------------------------------------------------------------------------
// Admin: GET /api/v1/admin/org
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Holding corps: /api/v1/org/units/{corp}/holdings
// ---------------------------------------------------------------------------

/// Holding corps a corporation may have.
const MAX_HOLDINGS: i64 = 20;
/// Public corp info newer than this is used as it is when a holding corp is added.
const FRESH_CORP_INFO_SECS: f64 = 3600.0;

/// The corporation whose holding corps the account manages: a member corporation (not itself a
/// holding corp) that the account leads directly, as CEO, director or through its leadership
/// group, or any for superadmins. Leading the alliance above isn't enough: holding corps stay
/// inside their corporation. 404 otherwise.
async fn holding_owner(
    db: &PgPool,
    account: &CurrentAccount,
    corp: Uuid,
) -> Result<(), AdminError> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM org_units u
             WHERE u.id = $1 AND u.kind = 'corporation' AND NOT u.is_holding
               AND ($3 OR EXISTS (SELECT 1 FROM org_unit_leaders l
                                  WHERE l.org_unit_id = u.id AND l.account_id = $2)))",
    )
    .bind(corp)
    .bind(account.account_id)
    .bind(account.is_superadmin)
    .fetch_one(db)
    .await
    .map_err(internal)?;
    if ok { Ok(()) } else { Err(not_found("Page")) }
}

#[derive(Serialize, sqlx::FromRow)]
struct HoldingView {
    id: Uuid,
    corporation_id: i64,
    name: String,
    /// From EVE's public data; `None` until read.
    alliance_id: Option<i64>,
    member_count: Option<i32>,
    /// Characters registered in Sovrel that are in the holding corp.
    registered_characters: i64,
}

async fn list_holdings(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(corp): Path<Uuid>,
) -> Result<Json<Vec<HoldingView>>, AdminError> {
    holding_owner(&state.db, &account, corp).await?;
    let rows: Vec<HoldingView> = sqlx::query_as(
        "SELECT u.id, u.eve_id AS corporation_id, u.name, i.alliance_id, i.member_count,
                (SELECT COUNT(*) FROM characters c WHERE c.corporation_id = u.eve_id)
                    AS registered_characters
         FROM org_units u
         LEFT JOIN eve_corporation_info i ON i.corporation_id = u.eve_id
         WHERE u.parent_id = $1 AND u.is_holding
         ORDER BY u.name",
    )
    .bind(corp)
    .fetch_all(&state.db)
    .await
    .map_err(internal)?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct LookupQuery {
    name: String,
}

/// Corporations by name, for corporation leaders adding a holding corp.
async fn lookup_holding(
    State(state): State<AppState>,
    account: CurrentAccount,
    axum::extract::Query(q): axum::extract::Query<LookupQuery>,
) -> Result<Json<Vec<crate::admin::LookupHit>>, AdminError> {
    let directly_leads: bool = account.is_superadmin
        || sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM org_unit_leaders l JOIN org_units u ON u.id = l.org_unit_id
                            WHERE l.account_id = $1 AND u.kind = 'corporation' AND NOT u.is_holding)",
        )
        .bind(account.account_id)
        .fetch_one(&state.db)
        .await
        .map_err(internal)?;
    if !directly_leads {
        return Err(not_found("Page"));
    }
    let hits = crate::admin::find_entities(&state, account.account_id, &q.name).await?;
    Ok(Json(
        hits.into_iter()
            .filter(|h| h.category == "corporation")
            .collect(),
    ))
}

#[derive(Deserialize)]
struct HoldingInput {
    corporation_id: i64,
}

/// Public info of a corporation: what Sovrel read in the last hour, or a fresh read from ESI.
async fn corp_info(state: &AppState, id: i64) -> Result<CorpInfo, AdminError> {
    let known: Option<CorpInfo> = sqlx::query_as(
        "SELECT name, ceo_id, alliance_id, member_count FROM eve_corporation_info
         WHERE corporation_id = $1 AND synced_at > NOW() - make_interval(secs => $2)",
    )
    .bind(id)
    .bind(FRESH_CORP_INFO_SECS)
    .fetch_optional(&state.db)
    .await
    .map_err(internal)?;
    if let Some(info) = known {
        return Ok(info);
    }
    // The ETag is never committed under this key, so ESI always answers in full.
    let key = format!("holding:corporation:{id}");
    match fetch::<CorpInfo>(state, &format!("/corporations/{id}"), &key, None).await {
        Ok(Some((info, _))) => {
            sqlx::query(
                "INSERT INTO eve_corporation_info (corporation_id, name, ceo_id, alliance_id, member_count, synced_at)
                 VALUES ($1, $2, $3, $4, $5, NOW())
                 ON CONFLICT (corporation_id) DO UPDATE SET name = EXCLUDED.name,
                     ceo_id = EXCLUDED.ceo_id, alliance_id = EXCLUDED.alliance_id,
                     member_count = EXCLUDED.member_count, synced_at = NOW()",
            )
            .bind(id)
            .bind(&info.name)
            .bind(info.ceo_id)
            .bind(info.alliance_id)
            .bind(info.member_count)
            .execute(&state.db)
            .await
            .map_err(internal)?;
            Ok(info)
        }
        Ok(None) => Err(bad("EVE's API didn't return that corporation; try again")),
        Err(EsiError::ApiStatus(400 | 404, _)) => Err(bad("EVE has no corporation with that ID")),
        Err(e) => {
            tracing::warn!(corporation_id = id, error = %e, "Could not read corporation info");
            Err((
                StatusCode::BAD_GATEWAY,
                "Could not read the corporation from EVE's API; try again in a minute".into(),
            ))
        }
    }
}

async fn add_holding(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(corp): Path<Uuid>,
    Json(input): Json<HoldingInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    holding_owner(&state.db, &account, corp).await?;
    if input.corporation_id <= 0 {
        return Err(bad("Pick the corporation from EVE"));
    }
    let info = corp_info(&state, input.corporation_id).await?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    // Lock the owner so the count below holds.
    let owner_eve: i64 =
        sqlx::query_scalar("SELECT eve_id FROM org_units WHERE id = $1 FOR UPDATE")
            .bind(corp)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if owner_eve == input.corporation_id {
        return Err(bad("A corporation can't be its own holding corp"));
    }
    if let Some(alliance) = info.alliance_id {
        let member: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM org_units WHERE kind = 'alliance' AND eve_id = $1)",
        )
        .bind(alliance)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
        if member {
            return Err(bad(
                "That corporation is in a member alliance, so it already has its own page",
            ));
        }
    }
    let existing: Option<(Uuid, bool, Option<Uuid>)> = sqlx::query_as(
        "SELECT id, is_holding, parent_id FROM org_units WHERE kind = 'corporation' AND eve_id = $1",
    )
    .bind(input.corporation_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    match existing {
        Some((_, true, Some(p))) if p == corp => {
            return Err(bad("That corporation is already one of your holding corps"));
        }
        Some((_, true, _)) => {
            return Err(bad(
                "That corporation is already another corporation's holding corp",
            ));
        }
        Some(_) => return Err(bad("That corporation already has its own page in Sovrel")),
        None => {}
    }
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM org_units WHERE parent_id = $1 AND is_holding")
            .bind(corp)
            .fetch_one(&mut *tx)
            .await
            .map_err(internal)?;
    if count >= MAX_HOLDINGS {
        return Err(bad(format!(
            "A corporation can have at most {MAX_HOLDINGS} holding corps"
        )));
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO org_units (kind, parent_id, eve_id, name, slug, is_holding)
         VALUES ('corporation', $1, $2, $3, $4, TRUE) RETURNING id",
    )
    .bind(corp)
    .bind(input.corporation_id)
    .bind(&info.name)
    .bind(slug_for("corporation", Some(input.corporation_id)))
    .fetch_one(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.holding_added",
        "org_unit",
        id,
        serde_json::json!({
            "corporation_id": input.corporation_id,
            "name": info.name,
            "holding_of": corp,
        }),
    )
    .await?;
    tx.commit().await.map_err(internal)?;
    queue_sync(&state.db).await;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

async fn remove_holding(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((corp, holding)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    holding_owner(&state.db, &account, corp).await?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    let gone: Option<(i64, String)> = sqlx::query_as(
        "DELETE FROM org_units WHERE id = $1 AND parent_id = $2 AND is_holding
         RETURNING eve_id, name",
    )
    .bind(holding)
    .bind(corp)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let Some((eve_id, name)) = gone else {
        return Err(not_found("Holding corp"));
    };
    // Its wallet and structure connections go with its page, as when they're disconnected:
    // nothing keeps reading a corporation Sovrel no longer shows. Structure rows and events
    // follow structure_sources.
    for sql in [
        "DELETE FROM corp_wallet_sources WHERE corporation_id = $1",
        "DELETE FROM corp_wallet_journal WHERE corporation_id = $1",
        "DELETE FROM corp_wallet_balances WHERE corporation_id = $1",
        "DELETE FROM structure_sources WHERE corporation_id = $1",
    ] {
        sqlx::query(sql)
            .bind(eve_id)
            .execute(&mut *tx)
            .await
            .map_err(internal)?;
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.holding_removed",
        "org_unit",
        holding,
        serde_json::json!({ "corporation_id": eve_id, "name": name, "holding_of": corp }),
    )
    .await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

fn require_admin(account: &CurrentAccount) -> Result<(), AdminError> {
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))
}

fn require_admin_write(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require_admin(account)
}

#[derive(Serialize)]
struct AdminUnit {
    #[serde(flatten)]
    unit: UnitSummary,
    leader_group_id: Option<Uuid>,
    leader_group_name: Option<String>,
    member_count: i64,
    leaders: Vec<LeaderView>,
    /// When the CEO / executor was last read from EVE.
    info_synced_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupChoice {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
struct AdminOrg {
    units: Vec<AdminUnit>,
    groups: Vec<GroupChoice>,
    /// Characters that granted the roles scope, so directors can be recognised.
    roles_scope_granted: i64,
    roles_scope: &'static str,
    /// Alliances and corporations of pilots' mains, with pilot counts: one-click picks.
    known: Vec<KnownEntity>,
}

#[derive(Serialize, sqlx::FromRow)]
struct KnownEntity {
    id: i64,
    name: String,
    category: String,
    pilots: i64,
}

async fn admin_overview(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<AdminOrg>, AdminError> {
    require_admin(&account)?;
    let db = &state.db;
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        kind: String,
        name: String,
        slug: String,
        eve_id: Option<i64>,
        parent_id: Option<Uuid>,
        leader_group_id: Option<Uuid>,
        leader_group_name: Option<String>,
        info_synced_at: Option<DateTime<Utc>>,
        is_holding: bool,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT u.id, u.kind, u.name, u.slug, u.eve_id, u.parent_id, u.leader_group_id,
                u.is_holding, g.name AS leader_group_name,
                COALESCE(ci.synced_at, ai.synced_at) AS info_synced_at
         FROM org_units u
         LEFT JOIN groups g ON g.id = u.leader_group_id
         LEFT JOIN eve_corporation_info ci ON u.kind = 'corporation' AND ci.corporation_id = u.eve_id
         LEFT JOIN eve_alliance_info ai ON u.kind = 'alliance' AND ai.alliance_id = u.eve_id
         ORDER BY CASE u.kind WHEN 'coalition' THEN 0 WHEN 'alliance' THEN 1 ELSE 2 END, u.name",
    )
    .fetch_all(db)
    .await
    .map_err(internal)?;
    let mut units = Vec::with_capacity(rows.len());
    for r in rows {
        units.push(AdminUnit {
            member_count: member_count(db, r.id).await.map_err(internal)?,
            leaders: leaders_of(db, r.id).await.map_err(internal)?,
            leader_group_id: r.leader_group_id,
            leader_group_name: r.leader_group_name,
            info_synced_at: r.info_synced_at,
            unit: UnitSummary {
                id: r.id,
                kind: r.kind,
                name: r.name,
                slug: r.slug,
                eve_id: r.eve_id,
                parent_id: r.parent_id,
                is_holding: r.is_holding,
            },
        });
    }
    let groups: Vec<GroupChoice> = sqlx::query_as("SELECT id, name FROM groups ORDER BY name")
        .fetch_all(db)
        .await
        .map_err(internal)?;
    let known: Vec<KnownEntity> = sqlx::query_as(
        "SELECT x.id, COALESCE(n.name, '#' || x.id) AS name, x.category, COUNT(*) AS pilots
         FROM (
             SELECT alliance_id AS id, 'alliance' AS category FROM characters
             WHERE is_main AND alliance_id IS NOT NULL
             UNION ALL
             SELECT corporation_id, 'corporation' FROM characters
             WHERE is_main AND corporation_id >= 98000000
         ) x
         LEFT JOIN eve_entity_names n ON n.id = x.id AND n.name IS NOT NULL
         GROUP BY x.id, n.name, x.category
         ORDER BY COUNT(*) DESC, name
         LIMIT 40",
    )
    .fetch_all(db)
    .await
    .map_err(internal)?;
    let roles_scope_granted: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM esi_tokens
         WHERE status IN ('valid', 'missing_scopes') AND granted_scopes @> ARRAY[$1]",
    )
    .bind(ROLES_SCOPE)
    .fetch_one(db)
    .await
    .map_err(internal)?;
    Ok(Json(AdminOrg {
        units,
        groups,
        roles_scope_granted,
        roles_scope: ROLES_SCOPE,
        known,
    }))
}

// ---------------------------------------------------------------------------
// Admin: create the root, add alliances, edit, delete
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct RootInput {
    /// coalition | alliance | corporation
    kind: String,
    name: String,
    eve_id: Option<i64>,
}

#[derive(Serialize)]
struct Created {
    id: Uuid,
}

fn clean_name(name: &str) -> Result<String, AdminError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(bad("Name must be 1-80 characters"));
    }
    Ok(name.to_string())
}

/// `(kind, eve_id)` for a root, checked: a coalition has no EVE ID, the others need one.
fn check_root(kind: &str, eve_id: Option<i64>) -> Result<Option<i64>, AdminError> {
    match (kind, eve_id) {
        ("coalition", None) => Ok(None),
        ("coalition", Some(_)) => Err(bad("A coalition has no EVE ID")),
        ("alliance" | "corporation", Some(id)) if id > 0 => Ok(Some(id)),
        ("alliance" | "corporation", _) => Err(bad("Pick the alliance or corporation from EVE")),
        _ => Err(bad("Kind must be coalition, alliance or corporation")),
    }
}

fn slug_for(kind: &str, eve_id: Option<i64>) -> String {
    match (kind, eve_id) {
        ("alliance", Some(id)) => format!("alliance-{id}"),
        ("corporation", Some(id)) => format!("corp-{id}"),
        _ => "coalition".to_string(),
    }
}

fn conflict(e: sqlx::Error) -> AdminError {
    if let sqlx::Error::Database(d) = &e
        && d.code().as_deref() == Some("23505")
    {
        let c = d.constraint().unwrap_or_default();
        if c.contains("one_root") {
            return (
                StatusCode::CONFLICT,
                "The organisation is already set up".into(),
            );
        }
        if c.contains("leader_group") {
            return (
                StatusCode::CONFLICT,
                "That group already leads another page".into(),
            );
        }
        return (StatusCode::CONFLICT, "That one is already added".into());
    }
    db_error(e)
}

async fn create_root(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<RootInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_admin_write(&state, &account, &headers)?;
    let eve_id = check_root(&input.kind, input.eve_id)?;
    let name = clean_name(&input.name)?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units)")
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    if exists {
        return Err((
            StatusCode::CONFLICT,
            "The organisation is already set up".into(),
        ));
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO org_units (kind, eve_id, name, slug) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(&input.kind)
    .bind(eve_id)
    .bind(&name)
    .bind(slug_for(&input.kind, eve_id))
    .fetch_one(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.root_created",
        "org_unit",
        id,
        serde_json::json!({ "kind": input.kind, "name": name, "eve_id": eve_id }),
    )
    .await?;
    // A single-alliance install places its corps straight away.
    place(&mut tx, None).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    queue_sync(&state.db).await;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize)]
struct AllianceInput {
    eve_id: i64,
    name: String,
}

async fn add_alliance(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<AllianceInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_admin_write(&state, &account, &headers)?;
    if input.eve_id <= 0 {
        return Err(bad("Pick the alliance from EVE"));
    }
    let name = clean_name(&input.name)?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    let root: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM org_units WHERE parent_id IS NULL AND kind = 'coalition' FOR UPDATE",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let Some(root) = root else {
        return Err(bad("Alliances can only be added to a coalition"));
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO org_units (kind, parent_id, eve_id, name, slug)
         VALUES ('alliance', $1, $2, $3, $4) RETURNING id",
    )
    .bind(root)
    .bind(input.eve_id)
    .bind(&name)
    .bind(slug_for("alliance", Some(input.eve_id)))
    .fetch_one(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.alliance_added",
        "org_unit",
        id,
        serde_json::json!({ "alliance_id": input.eve_id, "name": name }),
    )
    .await?;
    place(&mut tx, None).await.map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    queue_sync(&state.db).await;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize)]
struct UnitInput {
    /// Only a coalition's name can be changed; alliances and corps keep their in-game name.
    name: Option<String>,
    leader_group_id: Option<Uuid>,
}

async fn update_unit(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<UnitInput>,
) -> Result<StatusCode, AdminError> {
    require_admin_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    let before: Option<(String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT kind, name, leader_group_id FROM org_units WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let Some((kind, old_name, old_group)) = before else {
        return Err(not_found("Page"));
    };
    let name = match input.name.as_deref() {
        Some(n) if kind == "coalition" => clean_name(n)?,
        Some(n) if n.trim() != old_name => {
            return Err(bad(
                "Alliance and corporation pages keep their in-game name",
            ));
        }
        _ => old_name.clone(),
    };
    sqlx::query(
        "UPDATE org_units SET name = $2, leader_group_id = $3, updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.leader_group_id)
    .execute(&mut *tx)
    .await
    .map_err(conflict)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.unit_updated",
        "org_unit",
        id,
        serde_json::json!({
            "name": { "from": old_name, "to": name },
            "leader_group_id": { "from": old_group, "to": input.leader_group_id },
        }),
    )
    .await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_unit(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_admin_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(internal)?;
    let row: Option<(String, String, Option<i64>, Option<Uuid>)> = sqlx::query_as(
        "SELECT kind, name, eve_id, parent_id FROM org_units WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let Some((kind, name, eve_id, parent)) = row else {
        return Err(not_found("Page"));
    };
    if kind == "corporation" && parent.is_some() {
        return Err(bad(
            "Corporation pages follow their alliance: remove the alliance instead",
        ));
    }
    let removed: i64 = sqlx::query_scalar(
        "WITH RECURSIVE down AS (
             SELECT id FROM org_units WHERE id = $1
             UNION SELECT u.id FROM org_units u JOIN down ON u.parent_id = down.id)
         SELECT COUNT(*) FROM down",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(internal)?;
    sqlx::query("DELETE FROM org_units WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.unit_deleted",
        "org_unit",
        id,
        serde_json::json!({ "kind": kind, "name": name, "eve_id": eve_id, "pages_removed": removed }),
    )
    .await?;
    tx.commit().await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync_now(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    require_admin_write(&state, &account, &headers)?;
    place_all(&state.db).await.map_err(internal)?;
    queue_sync(&state.db).await;
    Ok(StatusCode::ACCEPTED)
}

// ---------------------------------------------------------------------------
// Org sync: CEO, executor and director roles from ESI
// ---------------------------------------------------------------------------

#[derive(Deserialize, sqlx::FromRow)]
struct CorpInfo {
    name: String,
    ceo_id: Option<i64>,
    alliance_id: Option<i64>,
    member_count: Option<i32>,
}

#[derive(Deserialize)]
struct AllianceInfo {
    name: String,
    executor_corporation_id: Option<i64>,
}

#[derive(Deserialize)]
struct CharacterRoles {
    #[serde(default)]
    roles: Vec<String>,
}

#[derive(Debug, Default)]
pub struct SyncReport {
    pub corporations: usize,
    pub alliances: usize,
    pub roles: usize,
    pub failed: usize,
}

/// `Ok(None)` means ESI answered 304 (what is stored is current).
async fn fetch<T: DeserializeOwned>(
    state: &AppState,
    path: &str,
    key: &str,
    token: Option<&str>,
) -> Result<Option<(T, Option<EtagCommit>)>, EsiError> {
    match state.esi.get_cached::<T>(path, key, token, None).await? {
        EsiResponse::Modified { data, etag, .. } => Ok(Some((data, etag))),
        EsiResponse::NotModified => Ok(None),
    }
}

/// After a 304: stamp the stored row, or (if it is gone) drop the ETag so the next run
/// fetches the data in full.
async fn not_modified(
    state: &AppState,
    stamp_sql: &'static str,
    id: i64,
    key: &str,
) -> Result<(), String> {
    let stamped = sqlx::query(stamp_sql)
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?
        .rows_affected();
    if stamped == 0 {
        sqlx::query("DELETE FROM esi_etag_cache WHERE cache_key = $1")
            .bind(key)
            .execute(&state.db)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn commit(state: &AppState, etag: Option<EtagCommit>) {
    if let Some(etag) = etag
        && let Err(e) = state.esi.commit_etag(&etag).await
    {
        tracing::warn!(error = %e, "Could not store ETag");
    }
}

pub async fn sweep(state: &AppState) -> Result<SyncReport, String> {
    let mut report = SyncReport::default();
    let db = &state.db;
    let e = |e: sqlx::Error| e.to_string();

    // 1. Alliances first, so their executor corp is known before corps are read.
    let alliances: Vec<i64> = sqlx::query_scalar(
        "SELECT u.eve_id FROM org_units u
         LEFT JOIN eve_alliance_info i ON i.alliance_id = u.eve_id
         WHERE u.kind = 'alliance'
           AND (i.synced_at IS NULL OR i.synced_at < NOW() - make_interval(secs => $1))
         ORDER BY i.synced_at NULLS FIRST LIMIT $2",
    )
    .bind(RESYNC_AFTER_SECS)
    .bind(MAX_ALLIANCES_PER_SWEEP)
    .fetch_all(db)
    .await
    .map_err(e)?;
    for id in alliances {
        if state.esi_limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let key = format!("org:alliance:{id}");
        match fetch::<AllianceInfo>(state, &format!("/alliances/{id}"), &key, None).await {
            Ok(Some((info, etag))) => {
                let mut tx = db.begin().await.map_err(e)?;
                sqlx::query(
                    "INSERT INTO eve_alliance_info (alliance_id, name, executor_corporation_id, synced_at)
                     VALUES ($1, $2, $3, NOW())
                     ON CONFLICT (alliance_id) DO UPDATE SET name = EXCLUDED.name,
                         executor_corporation_id = EXCLUDED.executor_corporation_id, synced_at = NOW()",
                )
                .bind(id)
                .bind(&info.name)
                .bind(info.executor_corporation_id)
                .execute(&mut *tx)
                .await
                .map_err(e)?;
                sqlx::query(
                    "UPDATE org_units SET name = $2, updated_at = NOW()
                     WHERE kind = 'alliance' AND eve_id = $1 AND name <> $2",
                )
                .bind(id)
                .bind(&info.name)
                .execute(&mut *tx)
                .await
                .map_err(e)?;
                tx.commit().await.map_err(e)?;
                commit(state, etag).await;
                report.alliances += 1;
            }
            Ok(None) => {
                not_modified(
                    state,
                    "UPDATE eve_alliance_info SET synced_at = NOW() WHERE alliance_id = $1",
                    id,
                    &key,
                )
                .await?;
                report.alliances += 1;
            }
            Err(err) => {
                report.failed += 1;
                tracing::warn!(alliance_id = id, error = %err, "Could not read alliance info");
            }
        }
    }

    // 2. Corporations with a page, and each member alliance's executor corp.
    let corps: Vec<i64> = sqlx::query_scalar(
        "SELECT x.id FROM (
             SELECT eve_id AS id FROM org_units WHERE kind = 'corporation'
             UNION
             SELECT a.executor_corporation_id FROM eve_alliance_info a
             JOIN org_units u ON u.kind = 'alliance' AND u.eve_id = a.alliance_id
             WHERE a.executor_corporation_id IS NOT NULL
         ) x
         LEFT JOIN eve_corporation_info i ON i.corporation_id = x.id
         WHERE i.synced_at IS NULL OR i.synced_at < NOW() - make_interval(secs => $1)
         ORDER BY i.synced_at NULLS FIRST LIMIT $2",
    )
    .bind(RESYNC_AFTER_SECS)
    .bind(MAX_CORPS_PER_SWEEP)
    .fetch_all(db)
    .await
    .map_err(e)?;
    for id in corps {
        if state.esi_limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let key = format!("org:corporation:{id}");
        match fetch::<CorpInfo>(state, &format!("/corporations/{id}"), &key, None).await {
            Ok(Some((info, etag))) => {
                let mut tx = db.begin().await.map_err(e)?;
                sqlx::query(
                    "INSERT INTO eve_corporation_info (corporation_id, name, ceo_id, alliance_id, member_count, synced_at)
                     VALUES ($1, $2, $3, $4, $5, NOW())
                     ON CONFLICT (corporation_id) DO UPDATE SET name = EXCLUDED.name,
                         ceo_id = EXCLUDED.ceo_id, alliance_id = EXCLUDED.alliance_id,
                         member_count = EXCLUDED.member_count, synced_at = NOW()",
                )
                .bind(id)
                .bind(&info.name)
                .bind(info.ceo_id)
                .bind(info.alliance_id)
                .bind(info.member_count)
                .execute(&mut *tx)
                .await
                .map_err(e)?;
                sqlx::query(
                    "UPDATE org_units SET name = $2, updated_at = NOW()
                     WHERE kind = 'corporation' AND eve_id = $1 AND name <> $2",
                )
                .bind(id)
                .bind(&info.name)
                .execute(&mut *tx)
                .await
                .map_err(e)?;
                tx.commit().await.map_err(e)?;
                commit(state, etag).await;
                report.corporations += 1;
            }
            Ok(None) => {
                not_modified(
                    state,
                    "UPDATE eve_corporation_info SET synced_at = NOW() WHERE corporation_id = $1",
                    id,
                    &key,
                )
                .await?;
                report.corporations += 1;
            }
            Err(err) => {
                report.failed += 1;
                tracing::warn!(corporation_id = id, error = %err, "Could not read corporation info");
            }
        }
    }

    // 3. Director roles, from pilots in those corps who granted the roles scope.
    let due: Vec<i64> = sqlx::query_scalar(
        "SELECT c.character_id
         FROM characters c
         JOIN esi_tokens t USING (character_id)
         LEFT JOIN character_corp_roles r USING (character_id)
         WHERE t.status IN ('valid', 'missing_scopes') AND t.granted_scopes @> ARRAY[$1]
           AND (c.corporation_id IN (SELECT eve_id FROM org_units WHERE kind = 'corporation')
                OR c.corporation_id IN (
                    SELECT a.executor_corporation_id FROM eve_alliance_info a
                    JOIN org_units u ON u.kind = 'alliance' AND u.eve_id = a.alliance_id))
           AND (r.synced_at IS NULL OR r.corporation_id <> c.corporation_id
                OR r.synced_at < NOW() - make_interval(secs => $2))
         ORDER BY r.synced_at NULLS FIRST LIMIT $3",
    )
    .bind(ROLES_SCOPE)
    .bind(RESYNC_AFTER_SECS)
    .bind(MAX_ROLES_PER_SWEEP)
    .fetch_all(db)
    .await
    .map_err(e)?;
    for id in due {
        if state.esi_limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let access = match tokens::access_token(state, id).await {
            Ok(t) => t,
            Err(RefreshError::Revoked(_) | RefreshError::OwnerChanged | RefreshError::NoToken) => {
                forget_roles(db, id).await?;
                continue;
            }
            Err(RefreshError::Transient(err)) => {
                report.failed += 1;
                tracing::warn!(character_id = id, error = %err, "Could not get a token for roles");
                continue;
            }
        };
        let key = format!("org:roles:{id}");
        match fetch::<CharacterRoles>(
            state,
            &format!("/characters/{id}/roles"),
            &key,
            Some(access.token.as_str()),
        )
        .await
        {
            Ok(Some((data, etag))) => {
                sqlx::query(
                    "INSERT INTO character_corp_roles (character_id, corporation_id, roles, synced_at)
                     SELECT character_id, corporation_id, $2, NOW() FROM characters WHERE character_id = $1
                     ON CONFLICT (character_id) DO UPDATE SET corporation_id = EXCLUDED.corporation_id,
                         roles = EXCLUDED.roles, synced_at = NOW()",
                )
                .bind(id)
                .bind(&data.roles)
                .execute(db)
                .await
                .map_err(e)?;
                commit(state, etag).await;
                report.roles += 1;
            }
            Ok(None) => {
                // Only still valid if the character hasn't changed corporation since.
                not_modified(
                    state,
                    "UPDATE character_corp_roles r SET synced_at = NOW()
                     FROM characters c
                     WHERE r.character_id = $1 AND c.character_id = r.character_id
                       AND c.corporation_id = r.corporation_id",
                    id,
                    &key,
                )
                .await?;
                report.roles += 1;
            }
            Err(EsiError::TokenInvalid) => forget_roles(db, id).await?,
            Err(err) => {
                report.failed += 1;
                tracing::warn!(character_id = id, error = %err, "Could not read corporation roles");
            }
        }
    }
    Ok(report)
}

async fn forget_roles(db: &PgPool, character_id: i64) -> Result<(), String> {
    sqlx::query("DELETE FROM character_corp_roles WHERE character_id = $1")
        .bind(character_id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_shapes() {
        assert_eq!(check_root("coalition", None).unwrap(), None);
        assert!(check_root("coalition", Some(1)).is_err());
        assert_eq!(check_root("alliance", Some(99)).unwrap(), Some(99));
        assert!(check_root("alliance", None).is_err());
        assert!(check_root("corporation", Some(0)).is_err());
        assert!(check_root("faction", Some(5)).is_err());
        assert_eq!(slug_for("alliance", Some(7)), "alliance-7");
        assert_eq!(slug_for("corporation", Some(7)), "corp-7");
        assert_eq!(slug_for("coalition", None), "coalition");
    }
}

/// Runs against a real migrated database when `DATABASE_URL` is set (skipped otherwise).
/// The org tree has one root per database, so these tests take the root only if there is none
/// and remove everything they made.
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

    async fn pilot(db: &PgPool, cid: i64, corp: i64, alliance: Option<i64>) -> Uuid {
        let acc: Uuid = sqlx::query_scalar("INSERT INTO accounts DEFAULT VALUES RETURNING id")
            .fetch_one(db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id, alliance_id)
             VALUES ($1, $2, $3, 'h', TRUE, $4, $5)",
        )
        .bind(cid)
        .bind(acc)
        .bind(format!("org-test-{cid}"))
        .bind(corp)
        .bind(alliance)
        .execute(db)
        .await
        .unwrap();
        let mut tx = db.begin().await.unwrap();
        place(&mut tx, Some(acc)).await.unwrap();
        tx.commit().await.unwrap();
        acc
    }

    async fn unit(db: &PgPool, kind: &str, eve_id: i64) -> Uuid {
        sqlx::query_scalar("SELECT id FROM org_units WHERE kind = $1 AND eve_id = $2")
            .bind(kind)
            .bind(eve_id)
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn visibility_follows_the_main_and_leadership_flows_down() {
        let Some(db) = db().await else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let has_root: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM org_units WHERE parent_id IS NULL)")
                .fetch_one(&db)
                .await
                .unwrap();
        if has_root {
            eprintln!("org root already exists in this database; skipping");
            return;
        }

        let n: i64 = 4_000_000_000 + (rand::random::<u32>() % 1_000_000) as i64 * 10;
        let (all_a, all_b) = (n, n + 1);
        let (corp_a1, corp_a2, corp_b1, corp_out) = (n + 2, n + 3, n + 4, n + 5);

        let root: Uuid = sqlx::query_scalar(
            "INSERT INTO org_units (kind, name, slug) VALUES ('coalition', 'Test Coalition', 'coalition') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        for a in [all_a, all_b] {
            sqlx::query(
                "INSERT INTO org_units (kind, parent_id, eve_id, name, slug) VALUES ('alliance', $1, $2, $3, $4)",
            )
            .bind(root)
            .bind(a)
            .bind(format!("Alliance {a}"))
            .bind(slug_for("alliance", Some(a)))
            .execute(&db)
            .await
            .unwrap();
        }

        let p_a1 = pilot(&db, n + 10, corp_a1, Some(all_a)).await;
        let p_a2 = pilot(&db, n + 11, corp_a2, Some(all_a)).await;
        let p_b1 = pilot(&db, n + 12, corp_b1, Some(all_b)).await;
        let p_out = pilot(&db, n + 13, corp_out, None).await;
        let accounts = [p_a1, p_a2, p_b1, p_out];

        let (ua, ub) = (
            unit(&db, "alliance", all_a).await,
            unit(&db, "alliance", all_b).await,
        );
        let (ua1, ua2, ub1) = (
            unit(&db, "corporation", corp_a1).await,
            unit(&db, "corporation", corp_a2).await,
            unit(&db, "corporation", corp_b1).await,
        );
        let no_corp_unit: bool =
            sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM org_units WHERE eve_id = $1)")
                .bind(corp_out)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(no_corp_unit, "corps outside member alliances get no page");

        // Members: own corp, own alliance, coalition; never siblings.
        assert_eq!(member_chain(&db, p_a1).await.unwrap(), vec![root, ua, ua1]);
        for (acc, unit, visible) in [
            (p_a1, ua1, true),
            (p_a1, ua, true),
            (p_a1, root, true),
            (p_a1, ua2, false),
            (p_a1, ub, false),
            (p_a1, ub1, false),
            (p_out, root, false),
        ] {
            assert_eq!(can_see(&db, acc, false, unit).await.unwrap(), visible);
        }
        assert!(!can_lead(&db, p_a1, false, ua1).await.unwrap());

        // CEO of corp A1 leads A1 only.
        sqlx::query(
            "INSERT INTO eve_corporation_info (corporation_id, name, ceo_id) VALUES ($1, 'A1', $2)",
        )
        .bind(corp_a1)
        .bind(n + 10)
        .execute(&db)
        .await
        .unwrap();
        assert!(can_lead(&db, p_a1, false, ua1).await.unwrap());
        assert!(!can_lead(&db, p_a1, false, ua).await.unwrap());
        assert!(!can_see(&db, p_a1, false, ua2).await.unwrap());

        // Making corp A1 the executor of alliance A: its CEO now leads A and every corp in it.
        sqlx::query(
            "INSERT INTO eve_alliance_info (alliance_id, name, executor_corporation_id) VALUES ($1, 'A', $2)",
        )
        .bind(all_a)
        .bind(corp_a1)
        .execute(&db)
        .await
        .unwrap();
        assert!(can_lead(&db, p_a1, false, ua).await.unwrap());
        assert!(can_see(&db, p_a1, false, ua2).await.unwrap());
        assert!(
            !can_see(&db, p_a1, false, ub).await.unwrap(),
            "never the other alliance"
        );
        let led = led_units(&db, p_a1, false).await.unwrap();
        assert!(led.contains(&ua) && led.contains(&ua1) && led.contains(&ua2));
        assert!(!led.contains(&root) && !led.contains(&ub1));

        // A coalition leadership group sees everything.
        let group: Uuid = sqlx::query_scalar(
            "INSERT INTO groups (slug, name, kind) VALUES ($1, 'Coalition leadership', 'hidden') RETURNING id",
        )
        .bind(format!("org-test-{n}"))
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("UPDATE org_units SET leader_group_id = $1 WHERE id = $2")
            .bind(group)
            .bind(root)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO group_memberships (group_id, account_id) VALUES ($1, $2)")
            .bind(group)
            .bind(p_b1)
            .execute(&db)
            .await
            .unwrap();
        for u in [root, ua, ua1, ua2, ub, ub1] {
            assert!(can_lead(&db, p_b1, false, u).await.unwrap());
        }
        // Superadmins lead the root.
        assert!(can_lead(&db, p_out, true, ua2).await.unwrap());

        // Corp A2 moves to alliance B: its page moves with it.
        sqlx::query("UPDATE characters SET alliance_id = $1 WHERE character_id = $2")
            .bind(all_b)
            .bind(n + 11)
            .execute(&db)
            .await
            .unwrap();
        place_all(&db).await.unwrap();
        assert_eq!(member_chain(&db, p_a2).await.unwrap(), vec![root, ub, ua2]);

        // Corp B1 leaves the coalition: its pilot loses every page.
        sqlx::query("UPDATE characters SET alliance_id = NULL WHERE character_id = $1")
            .bind(n + 12)
            .execute(&db)
            .await
            .unwrap();
        assert!(member_chain(&db, p_b1).await.unwrap().is_empty());
        assert!(!can_see(&db, p_a1, false, ub1).await.unwrap());

        // Clean up.
        sqlx::query("DELETE FROM org_units WHERE id = $1")
            .bind(root)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM groups WHERE id = $1")
            .bind(group)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM eve_corporation_info WHERE corporation_id = $1")
            .bind(corp_a1)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM eve_alliance_info WHERE alliance_id = $1")
            .bind(all_a)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("DELETE FROM accounts WHERE id = ANY($1)")
            .bind(&accounts[..])
            .execute(&db)
            .await
            .unwrap();
    }
}
