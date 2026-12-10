// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The account overview (`/account/<id>`): one page per account, with tabs and a character
//! switcher (docs/design/character-and-user-management.md, section A).
//!
//! - **Who:** the owner; a leader of the unit the owner's main belongs to (or any unit above
//!   it) who does not hold a strictly lower post than the target; a superadmin. A director
//!   cannot open a CEO. Anyone else gets 404, the same answer as a missing account. The rank
//!   rule is the one reports use (`strictly_outranks`). It fails closed: a leader whose post
//!   cannot be loaded is refused.
//! - **Audit:** a leader's or superadmin's view is written to the audit log
//!   (`account.viewed`, with the tab), at most once per viewer, account and tab every 10 minutes,
//!   so paging and searching don't flood the log.
//! - **Categories:** a tab only lists characters whose token grants its category now. The rows
//!   are also deleted when that stops (pilot.rs), so this is a second line of defence.
//! - Lists are paged at 50 with a total, like the rest of the site.

use crate::{
    AppState,
    admin::{AdminError, audit, db_error, not_found},
    client_ip::ClientIp,
    pilot::{self, CHARACTER_COLS, CharacterRow},
    scopes,
    session::CurrentAccount,
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    routing::get,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    net::IpAddr,
};
use uuid::Uuid;

pub const PAGE_SIZE: i64 = 50;
/// EVE's inventory category for ships.
const SHIP_CATEGORY: i32 = 6;
/// An item's estimated value: CCP's average price, nothing for blueprint copies.
const VALUE: &str =
    "CASE WHEN a.is_blueprint_copy THEN 0 ELSE a.quantity * COALESCE(p.average_price, 0) END";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/characters/{id}/account", get(account_of))
        .route("/accounts/{id}", get(overview))
        .route("/accounts/{id}/skills", get(skills))
        .route("/accounts/{id}/clones", get(clones))
        .route("/accounts/{id}/assets", get(assets))
        .route("/accounts/{id}/wallet", get(wallet))
        .route("/skills/{id}", get(skill_links))
}

// ---------------------------------------------------------------------------
// Access and audit
// ---------------------------------------------------------------------------

/// `None`: the viewer owns the account. `Some(unit)`: a leader who does not outrank the
/// target, or a superadmin, may view it. Anyone else, a lower post, or an unknown account: 404.
/// Superadmins are not subject to the rank rule, including when they also hold a lower post.
pub(crate) async fn access(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
    owner: Uuid,
) -> Result<Option<String>, AdminError> {
    if owner == viewer.account_id {
        return Ok(None);
    }
    // The closest unit at or above the owner's (by their main) that the viewer leads.
    let led: Option<String> = sqlx::query_scalar(
        "SELECT u.name FROM characters m
         CROSS JOIN LATERAL org_ancestors(org_base_unit(m.corporation_id, m.alliance_id)) a
         JOIN org_units u ON u.id = a.id
         WHERE m.account_id = $1 AND m.is_main
           AND EXISTS (SELECT 1 FROM org_unit_leaders l
                       WHERE l.org_unit_id = a.id AND l.account_id = $2)
         ORDER BY a.depth LIMIT 1",
    )
    .bind(owner)
    .bind(viewer.account_id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    if viewer.is_superadmin {
        if let Some(name) = led {
            return Ok(Some(name));
        }
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM accounts WHERE id = $1)")
                .bind(owner)
                .fetch_one(db)
                .await
                .map_err(db_error)?;
        if exists {
            return Ok(Some("Sovrel (superadmin)".to_string()));
        }
        return Err(not_found("Account"));
    }
    if let Some(name) = led {
        // A database error here is a denial (the caller returns it), never a grant.
        let viewer_post = best_post(db, viewer.account_id).await.map_err(db_error)?;
        let target_post = best_post(db, owner).await.map_err(db_error)?;
        if leader_may_read(viewer_post, target_post) {
            return Ok(Some(name));
        }
    }
    // The reviewers of an open application read the applicant: applying shares everything
    // with that corporation (docs/design/recruitment.md).
    match crate::recruitment::application_access(db, viewer, owner)
        .await
        .map_err(db_error)?
    {
        Some(how) => Ok(Some(how)),
        None => Err(not_found("Account")),
    }
}

/// Whether a leader who is not the owner and not a superadmin may read this account.
/// Same rule as reports: a strictly higher post is refused, an equal post is allowed.
/// No post for the viewer is a refusal, even when the leadership view just matched them.
pub(crate) fn leader_may_read(
    viewer: Option<LeadershipPost>,
    target: Option<LeadershipPost>,
) -> bool {
    viewer.is_some() && !strictly_outranks(viewer, target)
}

/// Highest post of each account, for roster redaction. Smaller is higher.
pub(crate) async fn leadership_posts(
    db: &sqlx::PgPool,
    accounts: &[Uuid],
) -> Result<HashMap<Uuid, LeadershipPost>, sqlx::Error> {
    let rows: Vec<(Uuid, i32, i16)> = sqlx::query_as(
        "SELECT l.account_id,
                (SELECT COUNT(*)::int - 1 FROM org_ancestors(l.org_unit_id)),
                CASE l.source
                    WHEN 'ceo' THEN 0
                    WHEN 'executor_ceo' THEN 0
                    WHEN 'group' THEN 0
                    ELSE 1
                END::smallint
         FROM org_unit_leaders l
         WHERE l.account_id = ANY($1)",
    )
    .bind(accounts)
    .fetch_all(db)
    .await?;
    let mut best: HashMap<Uuid, LeadershipPost> = HashMap::new();
    for (id, depth, role) in rows {
        let post = LeadershipPost { depth, role };
        best.entry(id)
            .and_modify(|current| {
                if post < *current {
                    *current = post;
                }
            })
            .or_insert(post);
    }
    Ok(best)
}

/// One leadership post. Smaller is higher: depth 0 is the root of the org tree, role 0 is a
/// CEO, an executor CEO or an appointed leadership group, and role 1 is a director.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LeadershipPost {
    pub depth: i32,
    pub role: i16,
}

/// The highest post this account holds, if it leads anything.
pub(crate) async fn best_post(
    db: &sqlx::PgPool,
    account: Uuid,
) -> Result<Option<LeadershipPost>, sqlx::Error> {
    let row: Option<(i32, i16)> = sqlx::query_as(
        "SELECT (SELECT COUNT(*)::int - 1 FROM org_ancestors(l.org_unit_id)),
                CASE l.source
                    WHEN 'ceo' THEN 0
                    WHEN 'executor_ceo' THEN 0
                    WHEN 'group' THEN 0
                    ELSE 1
                END::smallint
         FROM org_unit_leaders l
         WHERE l.account_id = $1
         ORDER BY 1, 2
         LIMIT 1",
    )
    .bind(account)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(depth, role)| LeadershipPost { depth, role }))
}

/// `target` holds a strictly higher post than `actor`. A leader outranks a member; a member
/// outranks nobody.
pub(crate) fn strictly_outranks(
    actor: Option<LeadershipPost>,
    target: Option<LeadershipPost>,
) -> bool {
    match (target, actor) {
        (Some(_), None) => true,
        (Some(target), Some(actor)) => target < actor,
        _ => false,
    }
}

/// A leader can be blacklisted only by someone who strictly outranks them. Peers are protected
/// from each other, and a member with `blacklist.manage` cannot lock out a CEO or director.
pub(crate) fn blacklist_protected(
    actor: Option<LeadershipPost>,
    target: Option<LeadershipPost>,
) -> bool {
    match target {
        None => false,
        Some(target) => actor.is_none_or(|actor| target <= actor),
    }
}

/// Records a leader's view of one tab, unless the same viewer saw it in the last 10 minutes.
pub(crate) async fn audit_view(
    state: &AppState,
    viewer: &CurrentAccount,
    ip: Option<IpAddr>,
    owner: Uuid,
    tab: &str,
    leader_of: &Option<String>,
) -> Result<(), AdminError> {
    let Some(unit) = leader_of else {
        return Ok(());
    };
    let recent: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM audit_logs
         WHERE action = 'account.viewed' AND target_type = 'account' AND target_id = $1
           AND actor_account_id = $2 AND metadata->>'tab' = $3
           AND created_at > NOW() - INTERVAL '10 minutes')",
    )
    .bind(owner.to_string())
    .bind(viewer.account_id)
    .bind(tab)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if recent {
        return Ok(());
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "account.viewed",
        "account",
        owner,
        json!({ "tab": tab, "as_leader_of": unit }),
    )
    .await?;
    tx.commit().await.map_err(db_error)
}

/// `Some(viewer)` when a leader who is not the owner and not a superadmin is reading.
/// Those callers only see characters whose own corporation or alliance sits in a unit they lead.
pub(crate) fn leader_scope(viewer: &CurrentAccount, owner: Uuid) -> Option<Uuid> {
    (viewer.account_id != owner && !viewer.is_superadmin).then_some(viewer.account_id)
}

/// Characters of the account whose token grants `category` now.
pub(crate) async fn visible(
    db: &sqlx::PgPool,
    owner: Uuid,
    category: &str,
    leader: Option<Uuid>,
) -> Result<Vec<i64>, AdminError> {
    let scopes: Vec<String> = scopes::category(category)
        .map(|c| c.scopes.iter().map(|s| s.to_string()).collect())
        .unwrap_or_default();
    sqlx::query_scalar(
        "SELECT c.character_id FROM characters c JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1 AND t.status IN ('valid', 'missing_scopes')
           AND t.granted_scopes @> $2
           AND ($3::uuid IS NULL OR EXISTS (
                SELECT 1 FROM org_ancestors(org_base_unit(c.corporation_id, c.alliance_id)) a
                JOIN org_unit_leaders l ON l.org_unit_id = a.id
                WHERE l.account_id = $3))
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(owner)
    .bind(&scopes)
    .bind(leader)
    .fetch_all(db)
    .await
    .map_err(db_error)
}

/// The characters a tab lists: the one asked for (if its category is on), or all of them.
pub(crate) fn pick(visible: &[i64], character: Option<i64>) -> Vec<i64> {
    match character {
        Some(c) => visible.iter().copied().filter(|v| *v == c).collect(),
        None => visible.to_vec(),
    }
}

pub(crate) async fn names_for(
    state: &AppState,
    ids: impl IntoIterator<Item = i64>,
) -> Result<HashMap<i64, String>, AdminError> {
    let ids: Vec<i64> = ids
        .into_iter()
        .filter(|i| *i > 0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut out: HashMap<i64, String> = state
        .names
        .resolve(&ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| (k, v.name))
        .collect();
    // Registered characters, and names cached earlier, are shown even when EVE can't be asked.
    let missing: Vec<i64> = ids.into_iter().filter(|i| !out.contains_key(i)).collect();
    if !missing.is_empty() {
        let known: Vec<(i64, String)> = sqlx::query_as(
            "SELECT character_id, character_name FROM characters WHERE character_id = ANY($1)
             UNION
             SELECT id, name FROM eve_entity_names WHERE id = ANY($1) AND name IS NOT NULL",
        )
        .bind(&missing)
        .fetch_all(&state.db)
        .await
        .map_err(db_error)?;
        out.extend(known);
    }
    Ok(out)
}

/// A location that might be a player structure, and which character's token may name it.
pub(crate) struct StructurePlace {
    pub character_id: i64,
    pub structure_id: i64,
    pub solar_system_id: Option<i64>,
}

/// Fills `names` with structure labels. `true` when a structure is still unnamed because
/// that character has not granted `esi-universe.read_structures.v1`. ESI or token trouble
/// leaves the ID unnamed and does not fail the page. A database error does.
pub(crate) async fn resolve_structure_names(
    state: &AppState,
    names: &mut HashMap<i64, String>,
    places: &[StructurePlace],
) -> Result<bool, AdminError> {
    let mut by_char: HashMap<i64, Vec<esi_engine::structures::StructureAsk>> = HashMap::new();
    for place in places {
        if !esi_engine::structures::is_player_structure(place.structure_id)
            || names.contains_key(&place.structure_id)
        {
            continue;
        }
        by_char
            .entry(place.character_id)
            .or_default()
            .push(esi_engine::structures::StructureAsk {
                structure_id: place.structure_id,
                solar_system_id: place.solar_system_id.and_then(|id| i32::try_from(id).ok()),
            });
    }
    if by_char.is_empty() {
        return Ok(false);
    }
    let char_ids: Vec<i64> = by_char.keys().copied().collect();
    let scope_rows: Vec<(i64, Vec<String>)> = sqlx::query_as(
        "SELECT character_id, granted_scopes FROM esi_tokens
         WHERE character_id = ANY($1) AND status IN ('valid', 'missing_scopes')",
    )
    .bind(&char_ids)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let granted: HashMap<i64, Vec<String>> = scope_rows.into_iter().collect();

    let mut missing_scope = false;
    for (character_id, asks) in by_char {
        let has_scope = granted
            .get(&character_id)
            .is_some_and(|list| list.iter().any(|s| s == scopes::STRUCTURE_NAMES_SCOPE));
        let held = if has_scope {
            match tokens::access_token(state, character_id).await {
                Ok(token) => Some(token),
                Err(e) => {
                    tracing::warn!(
                        character_id,
                        reason = structure_token_reason(&e),
                        "Structure names skipped"
                    );
                    None
                }
            }
        } else {
            None
        };
        let resolved = state
            .names
            .resolve_structures(character_id, held.as_ref().map(|t| t.token.as_str()), &asks)
            .await
            .map_err(db_error)?;
        if !has_scope && !resolved.unresolved.is_empty() {
            missing_scope = true;
        }
        names.extend(resolved.names);
    }
    Ok(missing_scope)
}

fn structure_token_reason(e: &RefreshError) -> &'static str {
    match e {
        RefreshError::NoToken => "no token",
        RefreshError::Revoked(_) => "revoked",
        RefreshError::OwnerChanged => "owner changed",
        RefreshError::Transient(_) => "temporary",
    }
}

#[derive(Serialize)]
pub(crate) struct TypeView {
    name: String,
    group: Option<String>,
}

pub(crate) async fn types_for(
    state: &AppState,
    ids: impl IntoIterator<Item = i32>,
) -> Result<HashMap<i32, TypeView>, AdminError> {
    let ids: Vec<i32> = ids
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(state
        .names
        .resolve_types(&ids)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                TypeView {
                    name: v.name,
                    group: v.group_name,
                },
            )
        })
        .collect())
}

pub(crate) fn page_of(page: Option<i64>) -> i64 {
    page.unwrap_or(0).clamp(0, 200)
}

// ---------------------------------------------------------------------------
// GET /characters/{id}/account: which account overview a character link opens
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AccountOf {
    account_id: Uuid,
}

/// Same access rule as the overview; not audited (the overview it leads to is).
async fn account_of(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<i64>,
) -> Result<Json<AccountOf>, AdminError> {
    let owner: Uuid =
        sqlx::query_scalar("SELECT account_id FROM characters WHERE character_id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?
            .ok_or_else(|| not_found("Character"))?;
    access(&state.db, &viewer, owner)
        .await
        .map_err(|_| not_found("Character"))?;
    Ok(Json(AccountOf { account_id: owner }))
}

// ---------------------------------------------------------------------------
// GET /accounts/{id}: header, characters and totals
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct OverviewCharacter {
    #[serde(flatten)]
    row: CharacterRow,
    /// Section state per category (`on`, `off`, `no_token`, ...), as on the character page.
    sections: HashMap<&'static str, &'static str>,
    total_sp: Option<i64>,
    balance: Option<f64>,
    assets_value: Option<f64>,
    ships: Option<i64>,
    /// The `location` summary: system, station, ship, online.
    location: Option<Value>,
    birthday: Option<String>,
    security_status: Option<f64>,
    skills_fetched_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, Default)]
struct Totals {
    total_sp: i64,
    balance: f64,
    assets_value: f64,
    ships: i64,
}

#[derive(Serialize)]
struct Overview {
    account_id: Uuid,
    own: bool,
    viewing_as_leader_of: Option<String>,
    characters: Vec<OverviewCharacter>,
    totals: Totals,
    names: HashMap<i64, String>,
    types: HashMap<i32, TypeView>,
}

#[derive(sqlx::FromRow)]
struct SnapshotRow {
    character_id: i64,
    section: String,
    data: Option<Value>,
    fetched_at: DateTime<Utc>,
}

async fn overview(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<Json<Overview>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "overview", &leader_of).await?;

    let rows: Vec<CharacterRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {CHARACTER_COLS} FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.account_id = $1 ORDER BY c.is_main DESC, c.character_name"
    )))
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let ids: Vec<i64> = rows.iter().map(|r| r.character_id).collect();
    let enabled = scopes::enabled_categories(db).await.map_err(db_error)?;

    let snaps: Vec<SnapshotRow> = sqlx::query_as(
        "SELECT character_id, section, data, fetched_at FROM character_snapshots
         WHERE character_id = ANY($1) AND section IN ('public', 'skills', 'wallet', 'location')",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let mut snap: HashMap<(i64, String), SnapshotRow> = HashMap::new();
    for s in snaps {
        snap.insert((s.character_id, s.section.clone()), s);
    }

    let assets: Vec<(i64, f64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT a.character_id, COALESCE(SUM({VALUE}), 0)::float8,
                COUNT(*) FILTER (WHERE a.is_singleton AND g.category_id = {SHIP_CATEGORY})
         FROM character_assets a
         LEFT JOIN market_prices p ON p.type_id = a.type_id
         LEFT JOIN sde_types t ON t.type_id = a.type_id
         LEFT JOIN sde_groups g ON g.group_id = t.group_id
         WHERE a.character_id = ANY($1)
         GROUP BY a.character_id"
    )))
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let assets: HashMap<i64, (f64, i64)> =
        assets.into_iter().map(|(c, v, s)| (c, (v, s))).collect();

    let mut totals = Totals::default();
    let mut name_ids: BTreeSet<i64> = BTreeSet::new();
    let mut type_ids: BTreeSet<i32> = BTreeSet::new();
    let mut characters = Vec::new();
    for row in rows {
        let cid = row.character_id;
        let mut sections = HashMap::new();
        for key in [
            "skills",
            "wallet",
            "assets",
            "location",
            "contracts",
            "mail",
            "killmails",
            "contacts",
            "market",
            "notifications",
        ] {
            sections.insert(key, pilot::section_state(key, &row, &enabled));
        }
        let on = |k: &str| sections.get(k) == Some(&"on");
        let data = |k: &str| snap.get(&(cid, k.to_string())).and_then(|s| s.data.clone());

        let total_sp = on("skills")
            .then(|| data("skills"))
            .flatten()
            .and_then(|d| d.get("total_sp").and_then(Value::as_i64));
        let skills_fetched_at = on("skills")
            .then(|| snap.get(&(cid, "skills".to_string())).map(|s| s.fetched_at))
            .flatten();
        let balance = on("wallet")
            .then(|| data("wallet"))
            .flatten()
            .and_then(|d| d.get("balance").and_then(Value::as_f64));
        let (assets_value, ships) = match (on("assets"), assets.get(&cid)) {
            (true, Some((v, s))) => (Some(*v), Some(*s)),
            _ => (None, None),
        };
        let location = on("location").then(|| data("location")).flatten();
        let public = data("public");

        totals.total_sp += total_sp.unwrap_or(0);
        totals.balance += balance.unwrap_or(0.0);
        totals.assets_value += assets_value.unwrap_or(0.0);
        totals.ships += ships.unwrap_or(0);

        name_ids.insert(row.corporation_id);
        name_ids.extend(row.alliance_id);
        if let Some(l) = &location {
            name_ids.extend(l.get("solar_system_id").and_then(Value::as_i64));
            name_ids.extend(l.get("station_id").and_then(Value::as_i64));
            type_ids.extend(
                l.get("ship_type_id")
                    .and_then(Value::as_i64)
                    .map(|t| t as i32),
            );
        }
        characters.push(OverviewCharacter {
            birthday: public
                .as_ref()
                .and_then(|p| p.get("birthday").and_then(Value::as_str).map(String::from)),
            security_status: public
                .as_ref()
                .and_then(|p| p.get("security_status").and_then(Value::as_f64)),
            row,
            sections,
            total_sp,
            balance,
            assets_value,
            ships,
            location,
            skills_fetched_at,
        });
    }

    Ok(Json(Overview {
        account_id: id,
        own: leader_of.is_none(),
        viewing_as_leader_of: leader_of,
        characters,
        totals,
        names: names_for(&state, name_ids).await?,
        types: types_for(&state, type_ids).await?,
    }))
}

// ---------------------------------------------------------------------------
// GET /skills/{id}: what a skill needs and what it unlocks (static SDE data)
// ---------------------------------------------------------------------------

/// EVE's inventory category for skills.
const SKILL_CATEGORY: i32 = 16;

#[derive(Serialize, sqlx::FromRow)]
struct Requirement {
    type_id: i32,
    name: Option<String>,
    group_name: Option<String>,
    level: i16,
}

#[derive(Serialize, sqlx::FromRow)]
struct Unlock {
    type_id: i32,
    name: String,
    group_name: Option<String>,
    category_id: i32,
    /// The level of this skill it needs.
    level: i16,
    /// Every skill it needs, as `[skill, level]`, so the page can say who can use it.
    needs: sqlx::types::Json<Vec<(i32, i16)>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct OtherUnlocks {
    category: String,
    count: i64,
}

#[derive(Serialize)]
struct SkillLinks {
    skill_id: i32,
    name: Option<String>,
    group_name: Option<String>,
    requires: Vec<Requirement>,
    /// Skills and ships that need this skill.
    unlocks: Vec<Unlock>,
    /// Everything else that needs it (modules, charges, structures…), counted by category.
    other: Vec<OtherUnlocks>,
}

/// Any signed-in pilot: this is CCP's public static data, nothing about anyone.
async fn skill_links(
    State(state): State<AppState>,
    _viewer: CurrentAccount,
    Path(id): Path<i32>,
) -> Result<Json<SkillLinks>, AdminError> {
    let db = &state.db;
    let skill: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT t.name, g.name FROM sde_types t JOIN sde_groups g ON g.group_id = t.group_id
         WHERE t.type_id = $1 AND g.category_id = $2",
    )
    .bind(id)
    .bind(SKILL_CATEGORY)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let Some((name, group_name)) = skill else {
        return Err(not_found("Skill"));
    };
    let requires = sqlx::query_as(
        "SELECT r.skill_id AS type_id, t.name, g.name AS group_name, r.level
         FROM sde_type_skills r
         LEFT JOIN sde_types t ON t.type_id = r.skill_id
         LEFT JOIN sde_groups g ON g.group_id = t.group_id
         WHERE r.type_id = $1 ORDER BY t.name",
    )
    .bind(id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let unlocks = sqlx::query_as(
        "SELECT t.type_id, t.name, g.name AS group_name, g.category_id, r.level,
                (SELECT COALESCE(json_agg(json_build_array(n.skill_id, n.level)), '[]')
                 FROM sde_type_skills n WHERE n.type_id = t.type_id) AS needs
         FROM sde_type_skills r
         JOIN sde_types t ON t.type_id = r.type_id AND t.published
         JOIN sde_groups g ON g.group_id = t.group_id
         WHERE r.skill_id = $1 AND g.category_id IN ($2, $3)
         ORDER BY g.category_id DESC, r.level, g.name, t.name",
    )
    .bind(id)
    .bind(SKILL_CATEGORY)
    .bind(SHIP_CATEGORY)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let other = sqlx::query_as(
        "SELECT c.name AS category, count(*) AS count
         FROM sde_type_skills r
         JOIN sde_types t ON t.type_id = r.type_id AND t.published
         JOIN sde_groups g ON g.group_id = t.group_id
         JOIN sde_categories c ON c.category_id = g.category_id
         WHERE r.skill_id = $1 AND g.category_id NOT IN ($2, $3)
         GROUP BY c.name ORDER BY count(*) DESC",
    )
    .bind(id)
    .bind(SKILL_CATEGORY)
    .bind(SHIP_CATEGORY)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    Ok(Json(SkillLinks {
        skill_id: id,
        name: Some(name),
        group_name,
        requires,
        unlocks,
        other,
    }))
}

// ---------------------------------------------------------------------------
// GET /accounts/{id}/skills?character=
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct CharacterQuery {
    character: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct SkillRow {
    skill_id: i32,
    name: Option<String>,
    group_name: Option<String>,
    trained_level: i16,
    active_level: i16,
    skillpoints: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct QueueRow {
    queue_position: i32,
    skill_id: i32,
    name: Option<String>,
    group_name: Option<String>,
    finished_level: i16,
    start_date: Option<DateTime<Utc>>,
    finish_date: Option<DateTime<Utc>>,
    level_start_sp: Option<i64>,
    level_end_sp: Option<i64>,
    training_start_sp: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct SpPoint {
    day: NaiveDate,
    total_sp: i64,
}

#[derive(Serialize)]
struct SkillsView {
    /// Characters whose skills are shared, main first.
    characters: Vec<i64>,
    /// The character shown; `None` when no character shares skills.
    character_id: Option<i64>,
    total_sp: Option<i64>,
    unallocated_sp: Option<i64>,
    fetched_at: Option<DateTime<Utc>>,
    skills: Vec<SkillRow>,
    queue: Vec<QueueRow>,
    history: Vec<SpPoint>,
}

async fn skills(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<CharacterQuery>,
) -> Result<Json<SkillsView>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "skills", &leader_of).await?;
    let characters = visible(db, id, "skills", leader_scope(&viewer, id)).await?;
    let shown = match q.character {
        Some(c) => characters.contains(&c).then_some(c),
        None => characters.first().copied(),
    };
    let mut view = SkillsView {
        characters: characters.clone(),
        character_id: shown,
        total_sp: None,
        unallocated_sp: None,
        fetched_at: None,
        skills: vec![],
        queue: vec![],
        history: vec![],
    };
    let Some(cid) = shown else {
        return Ok(Json(view));
    };
    let snap: Option<(Option<Value>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT data, fetched_at FROM character_snapshots WHERE character_id = $1 AND section = 'skills'",
    )
    .bind(cid)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    if let Some((data, at)) = snap {
        view.fetched_at = Some(at);
        view.total_sp = data
            .as_ref()
            .and_then(|d| d.get("total_sp").and_then(Value::as_i64));
        view.unallocated_sp = data
            .as_ref()
            .and_then(|d| d.get("unallocated_sp").and_then(Value::as_i64));
    }
    view.skills = sqlx::query_as(
        "SELECT s.skill_id, t.name, g.name AS group_name, s.trained_level, s.active_level, s.skillpoints
         FROM character_skills s
         LEFT JOIN sde_types t ON t.type_id = s.skill_id
         LEFT JOIN sde_groups g ON g.group_id = t.group_id
         WHERE s.character_id = $1
         ORDER BY g.name, t.name",
    )
    .bind(cid)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    view.queue = sqlx::query_as(
        "SELECT q.queue_position, q.skill_id, t.name, g.name AS group_name, q.finished_level,
                q.start_date, q.finish_date, q.level_start_sp, q.level_end_sp, q.training_start_sp
         FROM character_skill_queue q
         LEFT JOIN sde_types t ON t.type_id = q.skill_id
         LEFT JOIN sde_groups g ON g.group_id = t.group_id
         WHERE q.character_id = $1 AND (q.finish_date IS NULL OR q.finish_date > NOW())
         ORDER BY q.queue_position",
    )
    .bind(cid)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    view.history = sqlx::query_as(
        "SELECT day, total_sp FROM character_sp_history WHERE character_id = $1 ORDER BY day",
    )
    .bind(cid)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    Ok(Json(view))
}

// ---------------------------------------------------------------------------
// GET /accounts/{id}/clones
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct JumpCloneRow {
    jump_clone_id: i64,
    location_id: i64,
    location_type: String,
    name: Option<String>,
    implants: Vec<i32>,
}

#[derive(Serialize)]
struct CharacterClones {
    character_id: i64,
    home_location_id: Option<i64>,
    last_clone_jump: Option<String>,
    implants: Vec<i32>,
    jump_clones: Vec<JumpCloneRow>,
    fetched_at: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct ClonesView {
    characters: Vec<CharacterClones>,
    names: HashMap<i64, String>,
    types: HashMap<i32, TypeView>,
    /// A player structure is shown and that character has not granted structure names.
    structure_scope_missing: bool,
}

async fn clones(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<Json<ClonesView>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "clones", &leader_of).await?;
    let ids = visible(db, id, "skills", leader_scope(&viewer, id)).await?;

    let snaps: Vec<SnapshotRow> = sqlx::query_as(
        "SELECT character_id, section, data, fetched_at FROM character_snapshots
         WHERE character_id = ANY($1) AND section = 'skills'",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let snaps: HashMap<i64, SnapshotRow> = snaps.into_iter().map(|s| (s.character_id, s)).collect();
    let rows: Vec<(i64, JumpCloneRow)> =
        sqlx::query_as::<_, (i64, i64, i64, String, Option<String>, Vec<i32>)>(
            "SELECT character_id, jump_clone_id, location_id, location_type, name, implants
         FROM character_jump_clones WHERE character_id = ANY($1) ORDER BY location_id",
        )
        .bind(&ids)
        .fetch_all(db)
        .await
        .map_err(db_error)?
        .into_iter()
        .map(
            |(c, jump_clone_id, location_id, location_type, name, implants)| {
                (
                    c,
                    JumpCloneRow {
                        jump_clone_id,
                        location_id,
                        location_type,
                        name,
                        implants,
                    },
                )
            },
        )
        .collect();
    let mut by_char: HashMap<i64, Vec<JumpCloneRow>> = HashMap::new();
    for (c, r) in rows {
        by_char.entry(c).or_default().push(r);
    }

    let (mut name_ids, mut type_ids) = (BTreeSet::new(), BTreeSet::new());
    let mut out = Vec::new();
    for cid in &ids {
        let cid = *cid;
        let s = snaps.get(&cid);
        let d = s.and_then(|s| s.data.as_ref());
        let home = d.and_then(|d| d.get("home_location_id").and_then(Value::as_i64));
        let implants: Vec<i32> = d
            .and_then(|d| d.get("implants"))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let jump_clones = by_char.remove(&cid).unwrap_or_default();
        name_ids.extend(home);
        type_ids.extend(implants.iter().copied());
        for j in &jump_clones {
            name_ids.insert(j.location_id);
            type_ids.extend(j.implants.iter().copied());
        }
        out.push(CharacterClones {
            character_id: cid,
            home_location_id: home,
            last_clone_jump: d
                .and_then(|d| d.get("last_clone_jump").and_then(Value::as_str))
                .map(String::from),
            implants,
            jump_clones,
            fetched_at: s.map(|s| s.fetched_at),
        });
    }
    let located: Vec<(i64, Value)> = sqlx::query_as(
        "SELECT character_id, data FROM character_snapshots
         WHERE character_id = ANY($1) AND section = 'location' AND data IS NOT NULL",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let docked: HashMap<i64, (i64, i64)> = located
        .into_iter()
        .filter_map(|(cid, data)| {
            let structure = data.get("structure_id").and_then(Value::as_i64)?;
            let system = data.get("solar_system_id").and_then(Value::as_i64)?;
            Some((cid, (structure, system)))
        })
        .collect();
    let mut places = Vec::new();
    for c in &out {
        let system_of = |loc: i64| {
            docked
                .get(&c.character_id)
                .filter(|(structure, _)| *structure == loc)
                .map(|(_, system)| *system)
        };
        if let Some(home) = c.home_location_id {
            places.push(StructurePlace {
                character_id: c.character_id,
                structure_id: home,
                solar_system_id: system_of(home),
            });
        }
        for j in &c.jump_clones {
            places.push(StructurePlace {
                character_id: c.character_id,
                structure_id: j.location_id,
                solar_system_id: system_of(j.location_id),
            });
        }
    }
    let mut names = names_for(&state, name_ids).await?;
    let structure_scope_missing = resolve_structure_names(&state, &mut names, &places).await?;
    Ok(Json(ClonesView {
        characters: out,
        names,
        types: types_for(&state, type_ids).await?,
        structure_scope_missing,
    }))
}

// ---------------------------------------------------------------------------
// GET /accounts/{id}/assets?character=&location=&container=&q=&ships=&page=
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AssetQuery {
    character: Option<i64>,
    /// A station, structure or system: the items directly in it.
    location: Option<i64>,
    /// A ship or container: what is in it.
    container: Option<i64>,
    q: Option<String>,
    #[serde(default)]
    ships: bool,
    page: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct PlaceRow {
    location_id: i64,
    stacks: i64,
    value: f64,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct ItemRow {
    character_id: i64,
    item_id: i64,
    type_id: i32,
    type_name: Option<String>,
    group_name: Option<String>,
    name: Option<String>,
    quantity: i64,
    location_id: i64,
    location_flag: String,
    root_location_id: i64,
    is_singleton: bool,
    is_blueprint_copy: bool,
    value: f64,
    contents: i64,
    contents_value: f64,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize)]
struct AssetsView {
    characters: Vec<i64>,
    /// `places` (by location) or `items`.
    mode: &'static str,
    places: Vec<PlaceRow>,
    items: Vec<ItemRow>,
    /// For `container`: the container and the ones it is in, outermost first.
    path: Vec<ItemRow>,
    total: i64,
    total_value: f64,
    page: i64,
    names: HashMap<i64, String>,
}

const ITEM_COLS: &str =
    "a.character_id, a.item_id, a.type_id, t.name AS type_name, g.name AS group_name,
       a.name, a.quantity, a.location_id, a.location_flag, a.root_location_id, a.is_singleton,
       a.is_blueprint_copy";

fn item_query(filter: &str, order: &str) -> String {
    format!(
        "SELECT {ITEM_COLS}, ({VALUE})::float8 AS value,
                COALESCE(k.n, 0) AS contents, COALESCE(k.v, 0)::float8 AS contents_value,
                COUNT(*) OVER () AS total
         FROM character_assets a
         LEFT JOIN market_prices p ON p.type_id = a.type_id
         LEFT JOIN sde_types t ON t.type_id = a.type_id
         LEFT JOIN sde_groups g ON g.group_id = t.group_id
         LEFT JOIN LATERAL (
             SELECT COUNT(*) AS n,
                    SUM(CASE WHEN c.is_blueprint_copy THEN 0 ELSE c.quantity * COALESCE(cp.average_price, 0) END) AS v
             FROM character_assets c LEFT JOIN market_prices cp ON cp.type_id = c.type_id
             WHERE c.character_id = a.character_id AND c.location_id = a.item_id
         ) k ON a.is_singleton
         WHERE a.character_id = ANY($1) AND {filter}
         ORDER BY {order}
         LIMIT {PAGE_SIZE} OFFSET $2"
    )
}

async fn assets(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<AssetQuery>,
) -> Result<Json<AssetsView>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "assets", &leader_of).await?;
    let characters = visible(db, id, "assets", leader_scope(&viewer, id)).await?;
    let ids = pick(&characters, q.character);
    let page = page_of(q.page);
    let offset = page * PAGE_SIZE;
    let search =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", crate::audit::like_escape(s)));

    let mut view = AssetsView {
        characters: characters.clone(),
        mode: "items",
        places: vec![],
        items: vec![],
        path: vec![],
        total: 0,
        total_value: 0.0,
        page,
        names: HashMap::new(),
    };
    let order = format!("({VALUE}) + COALESCE(k.v, 0) DESC, a.item_id");

    if let Some(container) = q.container {
        view.items = sqlx::query_as(sqlx::AssertSqlSafe(item_query(
            "a.location_id = $3",
            &order,
        )))
        .bind(&ids)
        .bind(offset)
        .bind(container)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
        // The container and its parents, outermost first.
        let mut next = Some(container);
        for _ in 0..16 {
            let Some(item) = next else { break };
            let found: Option<ItemRow> = sqlx::query_as(sqlx::AssertSqlSafe(item_query(
                "a.item_id = $3",
                "a.item_id",
            )))
            .bind(&ids)
            .bind(0_i64)
            .bind(item)
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
            next = found.as_ref().map(|f| f.location_id);
            match found {
                Some(f) => view.path.insert(0, f),
                None => break,
            }
        }
        if view.path.is_empty() {
            return Err(not_found("Container"));
        }
    } else if let Some(location) = q.location {
        view.items = sqlx::query_as(sqlx::AssertSqlSafe(item_query(
            "a.root_location_id = $3 AND a.location_id = $3",
            &order,
        )))
        .bind(&ids)
        .bind(offset)
        .bind(location)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    } else if let Some(s) = &search {
        view.items = sqlx::query_as(sqlx::AssertSqlSafe(item_query(
            "(t.name ILIKE $3 OR a.name ILIKE $3 OR g.name ILIKE $3)",
            &order,
        )))
        .bind(&ids)
        .bind(offset)
        .bind(s)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    } else if q.ships {
        view.items = sqlx::query_as(sqlx::AssertSqlSafe(item_query(
            &format!("a.is_singleton AND g.category_id = {SHIP_CATEGORY}"),
            "g.name, t.name, a.item_id",
        )))
        .bind(&ids)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    } else {
        view.mode = "places";
        view.places = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT a.root_location_id AS location_id, COUNT(*) AS stacks,
                    COALESCE(SUM({VALUE}), 0)::float8 AS value, COUNT(*) OVER () AS total
             FROM character_assets a LEFT JOIN market_prices p ON p.type_id = a.type_id
             WHERE a.character_id = ANY($1)
             GROUP BY a.root_location_id
             ORDER BY value DESC, location_id
             LIMIT {PAGE_SIZE} OFFSET $2"
        )))
        .bind(&ids)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    }
    view.total = view
        .places
        .first()
        .map(|p| p.total)
        .or(view.items.first().map(|i| i.total))
        .unwrap_or(0);
    view.total_value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT COALESCE(SUM({VALUE}), 0)::float8 FROM character_assets a
         LEFT JOIN market_prices p ON p.type_id = a.type_id WHERE a.character_id = ANY($1)"
    )))
    .bind(&ids)
    .fetch_one(db)
    .await
    .map_err(db_error)?;

    let mut name_ids: BTreeSet<i64> = view.places.iter().map(|p| p.location_id).collect();
    name_ids.extend(view.items.iter().map(|i| i.root_location_id));
    name_ids.extend(view.path.iter().map(|i| i.root_location_id));
    name_ids.extend(q.location);
    view.names = names_for(&state, name_ids).await?;
    Ok(Json(view))
}

// ---------------------------------------------------------------------------
// GET /accounts/{id}/wallet?character=&view=journal|transactions|parties|breakdown&q=&ref_type=&page=&days=
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct WalletQuery {
    character: Option<i64>,
    view: Option<String>,
    q: Option<String>,
    ref_type: Option<String>,
    page: Option<i64>,
    /// Breakdown period in days; 0 means everything Sovrel keeps.
    days: Option<i32>,
}

#[derive(Serialize, sqlx::FromRow)]
struct BalanceRow {
    character_id: i64,
    balance: Option<f64>,
    income_30d: f64,
    spent_30d: f64,
    fetched_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct JournalRow {
    character_id: i64,
    ref_id: i64,
    date: DateTime<Utc>,
    ref_type: String,
    amount: Option<f64>,
    balance: Option<f64>,
    first_party_id: Option<i64>,
    second_party_id: Option<i64>,
    description: String,
    reason: Option<String>,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TransactionRow {
    character_id: i64,
    transaction_id: i64,
    date: DateTime<Utc>,
    type_id: i32,
    type_name: Option<String>,
    quantity: i32,
    unit_price: f64,
    client_id: i64,
    location_id: i64,
    is_buy: bool,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct PartyRow {
    party_id: i64,
    received: f64,
    sent: f64,
    entries: i64,
    last_date: DateTime<Utc>,
    /// One of the account's own characters.
    own: bool,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TypeFlow {
    ref_type: String,
    income: f64,
    spent: f64,
    entries: i64,
    /// The biggest counterparties for this type, as `[party, net amount]`.
    top: sqlx::types::Json<Vec<(i64, f64)>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct DayFlow {
    day: NaiveDate,
    income: f64,
    spent: f64,
}

#[derive(Serialize)]
struct WalletView {
    characters: Vec<i64>,
    balances: Vec<BalanceRow>,
    view: &'static str,
    journal: Vec<JournalRow>,
    transactions: Vec<TransactionRow>,
    parties: Vec<PartyRow>,
    by_type: Vec<TypeFlow>,
    daily: Vec<DayFlow>,
    days: i32,
    ref_types: Vec<String>,
    total: i64,
    page: i64,
    names: HashMap<i64, String>,
    keep_days: i32,
}

async fn wallet(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Query(q): Query<WalletQuery>,
) -> Result<Json<WalletView>, AdminError> {
    let db = &state.db;
    let leader_of = access(db, &viewer, id).await?;
    audit_view(&state, &viewer, ip, id, "wallet", &leader_of).await?;
    let characters = visible(db, id, "wallet", leader_scope(&viewer, id)).await?;
    let ids = pick(&characters, q.character);
    let page = page_of(q.page);
    let offset = page * PAGE_SIZE;
    let search =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", crate::audit::like_escape(s)));
    let ref_type = q.ref_type.as_deref().filter(|s| !s.is_empty());

    let balances: Vec<BalanceRow> = sqlx::query_as(
        "SELECT c.id AS character_id, (s.data->>'balance')::float8 AS balance,
                COALESCE((SELECT SUM(amount) FROM wallet_journal j
                          WHERE j.character_id = c.id AND j.amount > 0
                            AND j.date > NOW() - INTERVAL '30 days'), 0)::float8 AS income_30d,
                COALESCE((SELECT -SUM(amount) FROM wallet_journal j
                          WHERE j.character_id = c.id AND j.amount < 0
                            AND j.date > NOW() - INTERVAL '30 days'), 0)::float8 AS spent_30d,
                s.fetched_at
         FROM UNNEST($1::bigint[]) WITH ORDINALITY AS c(id, n)
         LEFT JOIN character_snapshots s ON s.character_id = c.id AND s.section = 'wallet'
         ORDER BY c.n",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let mut out = WalletView {
        characters: characters.clone(),
        balances,
        view: "journal",
        journal: vec![],
        transactions: vec![],
        parties: vec![],
        by_type: vec![],
        daily: vec![],
        days: 0,
        ref_types: vec![],
        total: 0,
        page,
        names: HashMap::new(),
        keep_days: pilot::KEEP_DAYS,
    };
    let mut name_ids: BTreeSet<i64> = BTreeSet::new();

    match q.view.as_deref() {
        Some("transactions") => {
            out.view = "transactions";
            out.transactions = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT x.character_id, x.transaction_id, x.date, x.type_id, t.name AS type_name,
                        x.quantity, x.unit_price, x.client_id, x.location_id, x.is_buy,
                        COUNT(*) OVER () AS total
                 FROM wallet_transactions x LEFT JOIN sde_types t ON t.type_id = x.type_id
                 WHERE x.character_id = ANY($1) AND ($3::text IS NULL OR t.name ILIKE $3)
                 ORDER BY x.date DESC, x.transaction_id DESC
                 LIMIT {PAGE_SIZE} OFFSET $2"
            )))
            .bind(&ids)
            .bind(offset)
            .bind(&search)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.total = out.transactions.first().map(|r| r.total).unwrap_or(0);
            for r in &out.transactions {
                name_ids.insert(r.client_id);
                name_ids.insert(r.location_id);
            }
        }
        Some("breakdown") => {
            out.view = "breakdown";
            out.days = q.days.unwrap_or(30).clamp(0, pilot::KEEP_DAYS);
            let since =
                (out.days > 0).then(|| Utc::now() - chrono::Duration::days(out.days.into()));
            out.by_type = sqlx::query_as(
                "WITH j AS (
                     SELECT j.ref_type, j.amount,
                            CASE WHEN j.first_party_id = j.character_id THEN j.second_party_id
                                 ELSE j.first_party_id END AS party_id
                     FROM wallet_journal j
                     WHERE j.character_id = ANY($1) AND j.amount IS NOT NULL AND j.amount <> 0
                       AND ($2::timestamptz IS NULL OR j.date >= $2)
                 ),
                 p AS (
                     SELECT ref_type, party_id, SUM(amount) AS net,
                            ROW_NUMBER() OVER (PARTITION BY ref_type ORDER BY SUM(ABS(amount)) DESC) AS n
                     FROM j WHERE party_id IS NOT NULL GROUP BY ref_type, party_id
                 )
                 SELECT j.ref_type,
                        COALESCE(SUM(j.amount) FILTER (WHERE j.amount > 0), 0)::float8 AS income,
                        COALESCE(-SUM(j.amount) FILTER (WHERE j.amount < 0), 0)::float8 AS spent,
                        COUNT(*) AS entries,
                        COALESCE((SELECT json_agg(json_build_array(p.party_id, p.net::float8) ORDER BY p.n)
                                  FROM p WHERE p.ref_type = j.ref_type AND p.n <= 5), '[]') AS top
                 FROM j GROUP BY j.ref_type
                 ORDER BY SUM(ABS(j.amount)) DESC",
            )
            .bind(&ids)
            .bind(since)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.daily = sqlx::query_as(
                "SELECT (j.date AT TIME ZONE 'UTC')::date AS day,
                        COALESCE(SUM(j.amount) FILTER (WHERE j.amount > 0), 0)::float8 AS income,
                        COALESCE(-SUM(j.amount) FILTER (WHERE j.amount < 0), 0)::float8 AS spent
                 FROM wallet_journal j
                 WHERE j.character_id = ANY($1) AND ($2::timestamptz IS NULL OR j.date >= $2)
                 GROUP BY 1 ORDER BY 1",
            )
            .bind(&ids)
            .bind(since)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            for t in &out.by_type {
                name_ids.extend(t.top.0.iter().map(|(p, _)| *p));
            }
        }
        Some("parties") => {
            out.view = "parties";
            out.parties = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "WITH flows AS (
                     SELECT CASE WHEN j.first_party_id = j.character_id THEN j.second_party_id
                                 ELSE j.first_party_id END AS party_id,
                            j.amount, j.date
                     FROM wallet_journal j
                     WHERE j.character_id = ANY($1) AND j.amount IS NOT NULL AND j.amount <> 0
                       AND ($3::text IS NULL OR j.ref_type = $3)
                 )
                 SELECT f.party_id,
                        COALESCE(SUM(f.amount) FILTER (WHERE f.amount > 0), 0)::float8 AS received,
                        COALESCE(-SUM(f.amount) FILTER (WHERE f.amount < 0), 0)::float8 AS sent,
                        COUNT(*) AS entries, MAX(f.date) AS last_date,
                        EXISTS (SELECT 1 FROM characters o WHERE o.character_id = f.party_id
                                AND o.account_id = $4) AS own,
                        COUNT(*) OVER () AS total
                 FROM flows f WHERE f.party_id IS NOT NULL
                 GROUP BY f.party_id
                 ORDER BY SUM(ABS(f.amount)) DESC, f.party_id
                 LIMIT {PAGE_SIZE} OFFSET $2"
            )))
            .bind(&ids)
            .bind(offset)
            .bind(ref_type)
            .bind(id)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.total = out.parties.first().map(|r| r.total).unwrap_or(0);
            name_ids.extend(out.parties.iter().map(|p| p.party_id));
        }
        _ => {
            out.journal = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT j.character_id, j.ref_id, j.date, j.ref_type, j.amount, j.balance,
                        j.first_party_id, j.second_party_id, j.description, j.reason,
                        COUNT(*) OVER () AS total
                 FROM wallet_journal j
                 WHERE j.character_id = ANY($1)
                   AND ($3::text IS NULL OR j.description ILIKE $3 OR j.reason ILIKE $3)
                   AND ($4::text IS NULL OR j.ref_type = $4)
                 ORDER BY j.date DESC, j.ref_id DESC
                 LIMIT {PAGE_SIZE} OFFSET $2"
            )))
            .bind(&ids)
            .bind(offset)
            .bind(&search)
            .bind(ref_type)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.total = out.journal.first().map(|r| r.total).unwrap_or(0);
            for r in &out.journal {
                name_ids.extend(r.first_party_id);
                name_ids.extend(r.second_party_id);
            }
        }
    }
    out.ref_types = sqlx::query_scalar(
        "SELECT DISTINCT ref_type FROM wallet_journal WHERE character_id = ANY($1) ORDER BY 1",
    )
    .bind(&ids)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    out.names = names_for(&state, name_ids).await?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn pick_only_shared_characters() {
        assert_eq!(pick(&[1, 2, 3], None), vec![1, 2, 3]);
        assert_eq!(pick(&[1, 2, 3], Some(2)), vec![2]);
        // A character whose category is off can't be asked for directly.
        assert!(pick(&[1, 2, 3], Some(9)).is_empty());
    }

    fn post(depth: i32, role: i16) -> LeadershipPost {
        LeadershipPost { depth, role }
    }

    #[test]
    fn rank_rule_matches_reports_and_fails_closed() {
        let ceo = post(1, 0);
        let director = post(1, 1);
        let other_director = post(1, 1);
        let alliance = post(0, 0);
        // A director does not read a CEO. A CEO reads a director. Peers read each other.
        assert!(!leader_may_read(Some(director), Some(ceo)));
        assert!(leader_may_read(Some(ceo), Some(director)));
        assert!(leader_may_read(Some(director), Some(other_director)));
        assert!(leader_may_read(Some(alliance), Some(ceo)));
        assert!(!leader_may_read(Some(director), Some(alliance)));
        // A member (no post) is visible to a leader and outranks nobody.
        assert!(leader_may_read(Some(director), None));
        // No loaded post for the viewer is a refusal, not a grant.
        assert!(!leader_may_read(None, None));
        assert!(!leader_may_read(None, Some(ceo)));
    }

    #[test]
    fn leader_scope_skips_the_owner_and_a_superadmin() {
        let owner = Uuid::from_u128(1);
        let other = Uuid::from_u128(2);
        let viewer = CurrentAccount {
            account_id: owner,
            state_id: None,
            is_superadmin: false,
            permissions: HashSet::new(),
            authenticated_at: Utc::now(),
            session_id: Uuid::nil(),
            mfa_at: None,
            mfa_method: None,
            local: false,
            recovery: false,
            guest: false,
        };
        assert_eq!(leader_scope(&viewer, owner), None);
        assert_eq!(leader_scope(&viewer, other), Some(owner));
        let admin = CurrentAccount {
            is_superadmin: true,
            ..viewer
        };
        assert_eq!(leader_scope(&admin, other), None);
    }

    #[test]
    fn page_offsets_stay_shallow() {
        assert_eq!(page_of(None), 0);
        assert_eq!(page_of(Some(-4)), 0);
        assert_eq!(page_of(Some(3)), 3);
        assert_eq!(page_of(Some(10_000)), 200);
    }
}
