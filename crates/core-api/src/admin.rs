// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Access control admin (`/api/v1/admin/...`): States with their rules and permissions; Groups
//! with their eligible States and permissions; the permission catalogue. ESI scopes are the
//! categories on Admin → Organisation, not a field on a State.
//!
//! Every route needs `admin.states.manage`. Every change also needs a same-origin request, is
//! written to the audit log in the same transaction, and (for States) queues a re-evaluation of
//! every account so the change takes effect without waiting for the hourly affiliation sweep.

use crate::{AppState, client_ip::ClientIp, jobs, session, session::CurrentAccount};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post, put},
};
use esi_engine::{
    client::{DEFAULT_COMPATIBILITY_DATE, ESI_BASE_URL},
    worker,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, net::IpAddr};
use uuid::Uuid;

pub const PERMISSION: &str = "admin.states.manage";
pub const STATE_MEMBERS: &str = "states.members.manage";

pub(crate) type AdminError = (StatusCode, String);

pub(crate) fn bad(msg: impl Into<String>) -> AdminError {
    (StatusCode::BAD_REQUEST, msg.into())
}

pub(crate) fn not_found(what: &str) -> AdminError {
    (StatusCode::NOT_FOUND, format!("{what} not found"))
}

pub(crate) fn conflict(msg: impl Into<String>) -> AdminError {
    (StatusCode::CONFLICT, msg.into())
}

/// Turns constraint violations into messages an admin can act on; anything else is logged.
pub(crate) fn db_error(e: sqlx::Error) -> AdminError {
    if let sqlx::Error::Database(d) = &e {
        let constraint = d.constraint().unwrap_or_default();
        match d.code().as_deref() {
            Some("23505") if constraint.contains("priority") => {
                return (
                    StatusCode::CONFLICT,
                    "Another State already has that priority".into(),
                );
            }
            Some("23505") if constraint.contains("slug") => {
                return (StatusCode::CONFLICT, "That slug is already in use".into());
            }
            Some("23505") if constraint.contains("discord") => {
                return (
                    StatusCode::CONFLICT,
                    "Another group already uses that Discord role".into(),
                );
            }
            _ => {}
        }
    }
    tracing::error!(error = %e, "Database error");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/access", get(overview))
        .route("/admin/lookup", get(lookup))
        .route("/admin/states", post(create_state))
        .route("/admin/states/{id}", put(update_state).delete(delete_state))
        .route("/admin/states/{id}/rules", post(add_rule))
        .route("/admin/states/{id}/rules/{rule_id}", delete(delete_rule))
        .route(
            "/admin/states/{id}/members",
            get(state_members).post(add_state_member),
        )
        .route(
            "/admin/states/{id}/members/{account_id}",
            delete(clear_state_member),
        )
        .route("/admin/states/{id}/pilots", get(search_state_pilots))
        .route("/admin/groups", post(create_group))
        .route("/admin/groups/{id}", put(update_group).delete(delete_group))
}

pub(crate) fn require_read(account: &CurrentAccount) -> Result<(), AdminError> {
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))
}

pub(crate) fn require_write(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require_read(account)
}

// ---------------------------------------------------------------------------
// Validation (pure, unit-tested below)
// ---------------------------------------------------------------------------

fn validate_slug(slug: &str) -> Result<(), AdminError> {
    let ok = (1..=40).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-');
    if ok {
        Ok(())
    } else {
        Err(bad(
            "Slug must be 1-40 lowercase letters, digits or dashes (not starting or ending with a dash)",
        ))
    }
}

fn clean_name(name: &str) -> Result<String, AdminError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 {
        return Err(bad("Name must be 1-80 characters"));
    }
    Ok(name.to_string())
}

const RULE_TYPES: [&str; 4] = ["corporation", "alliance", "faction", "standing_min"];

fn validate_rule(r: &RuleInput) -> Result<(), AdminError> {
    if !RULE_TYPES.contains(&r.entity_type.as_str()) {
        return Err(bad(
            "Rule type must be corporation, alliance, faction or standing_min",
        ));
    }
    if r.entity_id <= 0 {
        return Err(bad("Pick a corporation, alliance or faction"));
    }
    match (r.entity_type.as_str(), r.min_standing) {
        ("standing_min", Some(s)) if s.is_finite() && (-10.0..=10.0).contains(&s) => Ok(()),
        ("standing_min", _) => Err(bad("Minimum standing must be between -10 and 10")),
        (_, Some(_)) => Err(bad("Only standings rules take a minimum standing")),
        _ => Ok(()),
    }
}

/// Which name categories a rule's entity may be. A standings rule names the corporation or
/// alliance whose contact list is read.
fn allowed_categories(entity_type: &str) -> &'static [&'static str] {
    match entity_type {
        "corporation" => &["corporation"],
        "alliance" => &["alliance"],
        "faction" => &["faction"],
        _ => &["corporation", "alliance"],
    }
}

const GROUP_KINDS: [&str; 4] = ["open", "requestable", "hidden", "auto"];

fn parse_discord_role(raw: Option<&str>) -> Result<Option<i64>, AdminError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => s
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| {
                bad("Discord role ID must be a number (right-click the role, Copy Role ID)")
            }),
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

pub(crate) type Tx<'a> = sqlx::Transaction<'a, sqlx::Postgres>;

pub(crate) async fn audit(
    tx: &mut Tx<'_>,
    actor: Uuid,
    ip: Option<IpAddr>,
    action: &str,
    target_type: &str,
    target_id: impl ToString,
    metadata: serde_json::Value,
) -> Result<(), AdminError> {
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, $2, $3, $4, $5, $6::inet)",
    )
    .bind(actor)
    .bind(action)
    .bind(target_type)
    .bind(target_id.to_string())
    .bind(metadata)
    .bind(ip.map(|i| i.to_string()))
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

/// Rejects permission codes that aren't in the catalogue; returns them sorted and deduplicated.
async fn check_permissions(tx: &mut Tx<'_>, codes: &[String]) -> Result<Vec<String>, AdminError> {
    let mut codes: Vec<String> = codes.to_vec();
    codes.sort();
    codes.dedup();
    let known: Vec<String> =
        sqlx::query_scalar("SELECT code FROM permissions WHERE code = ANY($1)")
            .bind(&codes)
            .fetch_all(&mut **tx)
            .await
            .map_err(db_error)?;
    if let Some(unknown) = codes.iter().find(|c| !known.contains(c)) {
        return Err(bad(format!("Unknown permission '{unknown}'")));
    }
    Ok(codes)
}

/// Re-check every account after a State change. Failure to queue isn't fatal: the hourly
/// affiliation sweep re-evaluates changed characters anyway.
async fn queue_reevaluation(state: &AppState) {
    if let Err(e) =
        worker::enqueue_unless_waiting(&state.db, jobs::STATES_REEVALUATE_QUEUE, "standard", 3)
            .await
    {
        tracing::warn!(error = %e, "Could not queue State re-evaluation");
    }
}

// ---------------------------------------------------------------------------
// GET /api/v1/admin/access
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct AccessOverview {
    states: Vec<StateView>,
    groups: Vec<GroupView>,
    permissions: Vec<PermissionView>,
    /// True while a re-evaluation of every account is queued or running.
    reevaluating: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct StateRow {
    id: Uuid,
    slug: String,
    name: String,
    priority: i32,
    is_default: bool,
    permissions: Vec<String>,
    account_count: i64,
    /// String: Discord snowflakes don't fit in a JavaScript number.
    discord_role_id: Option<String>,
}

#[derive(Serialize)]
struct StateView {
    #[serde(flatten)]
    row: StateRow,
    rules: Vec<RuleView>,
}

#[derive(Serialize, sqlx::FromRow)]
struct RuleView {
    id: Uuid,
    #[serde(skip)]
    state_id: Uuid,
    entity_type: String,
    entity_id: Option<i64>,
    #[sqlx(skip)]
    entity_name: Option<String>,
    min_standing: Option<f32>,
    /// For standings rules: the state of the contact-list sync that feeds it.
    contacts_synced_at: Option<chrono::DateTime<chrono::Utc>>,
    contacts_count: Option<i32>,
    contacts_error: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupView {
    id: Uuid,
    slug: String,
    name: String,
    description: String,
    kind: String,
    /// String: Discord snowflakes don't fit in a JavaScript number.
    discord_role_id: Option<String>,
    eligible_state_ids: Vec<Uuid>,
    permissions: Vec<String>,
    member_count: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct PermissionView {
    code: String,
    description: String,
}

pub async fn overview(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<AccessOverview>, AdminError> {
    require_read(&account)?;

    let rows: Vec<StateRow> = sqlx::query_as(
        "SELECT s.id, s.slug, s.name, s.priority, s.is_default,
                ARRAY(SELECT permission_code FROM state_permissions sp
                      WHERE sp.state_id = s.id ORDER BY 1) AS permissions,
                (SELECT COUNT(*) FROM accounts a WHERE a.state_id = s.id) AS account_count,
                s.discord_role_id::text AS discord_role_id
         FROM states s ORDER BY s.priority DESC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;

    let mut rules: Vec<RuleView> = sqlx::query_as(
        "SELECT r.id, r.state_id, r.entity_type::text AS entity_type, r.entity_id, r.min_standing,
                cs.synced_at AS contacts_synced_at, cs.contact_count AS contacts_count,
                cs.last_error AS contacts_error
         FROM state_rules r
         LEFT JOIN contact_sync_status cs
                ON r.entity_type = 'standing_min' AND cs.owner_id = r.entity_id
         ORDER BY r.created_at, r.id",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let ids: Vec<i64> = rules.iter().filter_map(|r| r.entity_id).collect();
    let names = state.names.resolve(&ids).await.map_err(db_error)?;
    for r in &mut rules {
        r.entity_name = r
            .entity_id
            .and_then(|id| names.get(&id))
            .map(|n| n.name.clone());
    }

    let mut by_state: HashMap<Uuid, Vec<RuleView>> = HashMap::new();
    for r in rules {
        by_state.entry(r.state_id).or_default().push(r);
    }
    let states = rows
        .into_iter()
        .map(|row| StateView {
            rules: by_state.remove(&row.id).unwrap_or_default(),
            row,
        })
        .collect();

    let groups: Vec<GroupView> = sqlx::query_as(
        "SELECT g.id, g.slug, g.name, g.description, g.kind::text AS kind,
                g.discord_role_id::text AS discord_role_id,
                ARRAY(SELECT state_id FROM group_eligible_states e WHERE e.group_id = g.id) AS eligible_state_ids,
                ARRAY(SELECT permission_code FROM group_permissions gp
                      WHERE gp.group_id = g.id ORDER BY 1) AS permissions,
                (SELECT COUNT(*) FROM group_memberships m WHERE m.group_id = g.id) AS member_count
         FROM groups g ORDER BY g.name",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;

    let permissions: Vec<PermissionView> =
        sqlx::query_as("SELECT code, description FROM permissions ORDER BY code")
            .fetch_all(&state.db)
            .await
            .map_err(db_error)?;

    let reevaluating: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM background_jobs WHERE queue = $1 AND failed_at IS NULL)",
    )
    .bind(jobs::STATES_REEVALUATE_QUEUE)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;

    Ok(Json(AccessOverview {
        states,
        groups,
        permissions,
        reevaluating,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/admin/lookup?name=... — exact-name search for rule targets
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct LookupQuery {
    name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LookupHit {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub category: String,
}

#[derive(Deserialize, Default)]
struct IdsResponse {
    #[serde(default)]
    corporations: Vec<LookupHit>,
    #[serde(default)]
    alliances: Vec<LookupHit>,
    #[serde(default)]
    factions: Vec<LookupHit>,
}

/// Corporations, alliances and factions whose name is exactly `name` (ESI `/universe/ids`,
/// case-insensitive). Admins know names, not IDs.
pub async fn lookup(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(q): Query<LookupQuery>,
) -> Result<Json<Vec<LookupHit>>, AdminError> {
    // Org admins look up alliances too.
    if !account.has_permission(crate::org::PERMISSION) {
        require_read(&account)?;
    }
    find_entities(&state, account.account_id, &q.name)
        .await
        .map(Json)
}

/// Corporations, alliances and factions matching `name`: any part of a name Sovrel already
/// knows, or exactly at ESI. Throttled per account. Callers check who may look up.
pub async fn find_entities(
    state: &AppState,
    account: Uuid,
    name: &str,
) -> Result<Vec<LookupHit>, AdminError> {
    let name = name.trim();
    if name.chars().count() < 3 || name.chars().count() > 100 {
        return Err(bad("Type at least 3 characters of the name"));
    }
    if !state.lookup_throttle.allow(account) {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            "Too many lookups; try again in a minute".into(),
        ));
    }

    // Names Sovrel already knows (the corps and alliances of pilots who signed in) match on any
    // part of the name, so "exam" finds "Example Alliance.".
    let mut hits: Vec<LookupHit> = sqlx::query_as::<_, (i64, String, String)>(
        "SELECT id, name, category FROM eve_entity_names
         WHERE category IN ('alliance', 'corporation', 'faction')
           AND name ILIKE '%' || $1 || '%'
         ORDER BY (lower(name) = lower($1)) DESC, length(name), name
         LIMIT 10",
    )
    .bind(escape_like(name))
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?
    .into_iter()
    .map(|(id, name, category)| LookupHit { id, name, category })
    .collect();

    match esi_exact_names(state, name).await {
        Ok(found) => {
            for hit in found {
                if !hits.iter().any(|h| h.id == hit.id) {
                    hits.push(hit);
                }
            }
        }
        // What Sovrel already knows is still useful when EVE's API is unavailable.
        Err(e) if hits.is_empty() => return Err(e),
        Err((_, msg)) => tracing::warn!(error = %msg, "Name lookup fell back to known names"),
    }
    Ok(hits)
}

/// Escapes `%`, `_` and `\` for an ILIKE pattern.
fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The spellings to try at ESI, which only matches whole names: as typed, and with or without a
/// trailing dot (many alliance names end in one, like `Example Alliance.`).
fn name_variants(name: &str) -> Vec<String> {
    let mut out = vec![name.to_string()];
    match name.strip_suffix('.') {
        Some(bare) if !bare.is_empty() => out.push(bare.to_string()),
        Some(_) => {}
        None => out.push(format!("{name}.")),
    }
    out
}

/// ESI `/universe/ids`: corporations, alliances and factions with exactly one of the names
/// (case-insensitive).
async fn esi_exact_names(state: &AppState, name: &str) -> Result<Vec<LookupHit>, AdminError> {
    if state.esi_limiter.error_budget_low().await {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "EVE's API is rate-limiting Sovrel right now; try again in a minute".into(),
        ));
    }
    let res = state
        .http
        .post(format!("{ESI_BASE_URL}/universe/ids"))
        .header("X-Compatibility-Date", DEFAULT_COMPATIBILITY_DATE)
        .json(&name_variants(name))
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "ESI /universe/ids unreachable");
            (
                StatusCode::BAD_GATEWAY,
                "Could not reach EVE's API".to_string(),
            )
        })?;
    state
        .esi_limiter
        .record_headers(res.status().as_u16(), res.headers())
        .await;
    if !res.status().is_success() {
        return Err((
            StatusCode::BAD_GATEWAY,
            format!("EVE's API returned {}", res.status()),
        ));
    }
    let body: IdsResponse = res.json().await.unwrap_or_default();
    let mut hits = Vec::new();
    for (list, category) in [
        (body.alliances, "alliance"),
        (body.corporations, "corporation"),
        (body.factions, "faction"),
    ] {
        hits.extend(list.into_iter().map(|h| LookupHit {
            category: category.to_string(),
            ..h
        }));
    }
    Ok(hits)
}

// ---------------------------------------------------------------------------
// States
// ---------------------------------------------------------------------------

#[derive(Deserialize, Serialize)]
pub struct StateInput {
    /// Ignored on update: slugs are stable identifiers.
    #[serde(default)]
    slug: String,
    name: String,
    priority: i32,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    discord_role_id: Option<String>,
}

async fn set_state_permissions(
    tx: &mut Tx<'_>,
    id: Uuid,
    codes: &[String],
) -> Result<(), AdminError> {
    sqlx::query("DELETE FROM state_permissions WHERE state_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO state_permissions (state_id, permission_code) SELECT $1, UNNEST($2::text[])",
    )
    .bind(id)
    .bind(codes)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

#[derive(Serialize)]
pub struct Created {
    id: Uuid,
}

pub async fn create_state(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<StateInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_write(&state, &account, &headers)?;
    validate_slug(&input.slug)?;
    let name = clean_name(&input.name)?;
    let role = parse_discord_role(input.discord_role_id.as_deref())?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let perms = check_permissions(&mut tx, &input.permissions).await?;
    must_hold(&account, &perms)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO states (slug, name, priority, discord_role_id)
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(&input.slug)
    .bind(&name)
    .bind(input.priority)
    .bind(role)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    set_state_permissions(&mut tx, id, &perms).await?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "state.created",
        "state",
        id,
        serde_json::json!({ "slug": input.slug, "name": name, "priority": input.priority,
                            "permissions": perms,
                            "discord_role_id": role.map(|r| r.to_string()) }),
    )
    .await?;
    if role.is_some() {
        crate::discord::resync_everyone(&mut tx)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    // A new State has no rules yet, so nobody moves; rules trigger the re-evaluation.
    Ok((StatusCode::CREATED, Json(Created { id })))
}

/// name, priority, permissions, Discord role
type StateBefore = (String, i32, Vec<String>, Option<i64>);

pub async fn update_state(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<StateInput>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    let name = clean_name(&input.name)?;
    let role = parse_discord_role(input.discord_role_id.as_deref())?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<StateBefore> = sqlx::query_as(
        "SELECT name, priority,
                ARRAY(SELECT permission_code FROM state_permissions WHERE state_id = $1 ORDER BY 1),
                discord_role_id
         FROM states WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((old_name, old_priority, old_perms, old_role)) = before else {
        return Err(not_found("State"));
    };
    let perms = check_permissions(&mut tx, &input.permissions).await?;
    must_hold(&account, &perms)?;
    sqlx::query(
        "UPDATE states SET name = $2, priority = $3, discord_role_id = $4, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.priority)
    .bind(role)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    set_state_permissions(&mut tx, id, &perms).await?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "state.updated",
        "state",
        id,
        serde_json::json!({
            "before": { "name": old_name, "priority": old_priority,
                        "permissions": old_perms, "discord_role_id": old_role.map(|r| r.to_string()) },
            "after": { "name": name, "priority": input.priority,
                       "permissions": perms, "discord_role_id": role.map(|r| r.to_string()) },
        }),
    )
    .await?;
    if old_role != role {
        match old_role {
            Some(old) => crate::discord::retire_role(&mut tx, old).await,
            None => crate::discord::resync_everyone(&mut tx).await,
        }
        .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    // Priority decides which State wins.
    if old_priority != input.priority {
        queue_reevaluation(&state).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_state(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<(String, String, bool, Option<i64>)> = sqlx::query_as(
        "SELECT slug, name, is_default, discord_role_id FROM states WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((slug, name, is_default, role)) = row else {
        return Err(not_found("State"));
    };
    if is_default {
        return Err(bad(
            "The default State can't be deleted: pilots who match no rule are placed in it",
        ));
    }
    sqlx::query("DELETE FROM states WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "state.deleted",
        "state",
        id,
        serde_json::json!({ "slug": slug, "name": name }),
    )
    .await?;
    if let Some(role) = role {
        crate::discord::retire_role(&mut tx, role)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    // Its pilots now have no State (ON DELETE SET NULL) until re-evaluated.
    queue_reevaluation(&state).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Serialize)]
pub struct RuleInput {
    entity_type: String,
    entity_id: i64,
    #[serde(default)]
    min_standing: Option<f32>,
}

pub async fn add_rule(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(state_id): Path<Uuid>,
    Json(input): Json<RuleInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_write(&state, &account, &headers)?;
    validate_rule(&input)?;

    // Catch typos: the ID must be a known entity of the right kind.
    let names = state
        .names
        .resolve(&[input.entity_id])
        .await
        .map_err(db_error)?;
    let allowed = allowed_categories(&input.entity_type);
    let entity = names
        .get(&input.entity_id)
        .filter(|n| allowed.contains(&n.category.as_str()))
        .ok_or_else(|| {
            bad(format!(
                "{} is not a known {}",
                input.entity_id,
                allowed.join(" or ")
            ))
        })?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    // Lock the State so it can't be deleted while the rule is added.
    let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM states WHERE id = $1 FOR UPDATE")
        .bind(state_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
    if exists.is_none() {
        return Err(not_found("State"));
    }
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM state_rules
                        WHERE state_id = $1 AND entity_type = $2::state_rule_entity_type AND entity_id = $3)",
    )
    .bind(state_id)
    .bind(&input.entity_type)
    .bind(input.entity_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    if duplicate {
        return Err((
            StatusCode::CONFLICT,
            "This State already has that rule".into(),
        ));
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO state_rules (state_id, entity_type, entity_id, min_standing)
         VALUES ($1, $2::state_rule_entity_type, $3, $4) RETURNING id",
    )
    .bind(state_id)
    .bind(&input.entity_type)
    .bind(input.entity_id)
    .bind(input.min_standing)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "state.rule_added",
        "state",
        state_id,
        serde_json::json!({ "rule_id": id, "entity_type": input.entity_type,
                            "entity_id": input.entity_id, "entity_name": entity.name,
                            "min_standing": input.min_standing }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    queue_reevaluation(&state).await;
    if input.entity_type == "standing_min" {
        // Read the contact list now rather than at the next 5-minute tick.
        let _ = worker::enqueue_if_idle(&state.db, jobs::CONTACTS_SWEEP_QUEUE, "standard", 3).await;
    }
    Ok((StatusCode::CREATED, Json(Created { id })))
}

pub async fn delete_rule(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((state_id, rule_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let removed: Option<(String, Option<i64>, Option<f32>)> = sqlx::query_as(
        "DELETE FROM state_rules WHERE id = $1 AND state_id = $2
         RETURNING entity_type::text, entity_id, min_standing",
    )
    .bind(rule_id)
    .bind(state_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((entity_type, entity_id, min_standing)) = removed else {
        return Err(not_found("Rule"));
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        "state.rule_removed",
        "state",
        state_id,
        serde_json::json!({ "rule_id": rule_id, "entity_type": entity_type,
                            "entity_id": entity_id, "min_standing": min_standing }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    queue_reevaluation(&state).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------

#[derive(Deserialize, Serialize)]
pub struct GroupInput {
    /// Ignored on update.
    #[serde(default)]
    slug: String,
    name: String,
    #[serde(default)]
    description: String,
    kind: String,
    #[serde(default)]
    discord_role_id: Option<String>,
    #[serde(default)]
    eligible_state_ids: Vec<Uuid>,
    #[serde(default)]
    permissions: Vec<String>,
}

struct CleanGroup {
    name: String,
    description: String,
    discord_role_id: Option<i64>,
}

/// Whether `actor` may put `permissions` on someone.
///
/// A superadmin holds every permission. Anyone else must already hold each one, and cannot
/// grant `admin.states.manage` (that is the access-control permission: only a superadmin
/// touches a group or State that carries it). Only a superadmin can change a superadmin's
/// own groups or State.
pub(crate) fn grant_allowed(
    actor_is_superadmin: bool,
    actor_has: impl Fn(&str) -> bool,
    permissions: &[String],
    target_is_superadmin: bool,
) -> Result<(), String> {
    if target_is_superadmin && !actor_is_superadmin {
        return Err("Only a superadmin can change a superadmin's groups or State".into());
    }
    if actor_is_superadmin {
        return Ok(());
    }
    if permissions.iter().any(|p| p == PERMISSION) {
        return Err(
            "Only a superadmin can assign a group or State that grants access control".into(),
        );
    }
    if let Some(missing) = permissions.iter().find(|p| !actor_has(p)) {
        return Err(format!("You can't grant {missing}: you don't hold it"));
    }
    Ok(())
}

fn must_hold(account: &CurrentAccount, perms: &[String]) -> Result<(), AdminError> {
    grant_allowed(
        account.is_superadmin,
        |code| account.has_permission(code),
        perms,
        false,
    )
    .map_err(|message| (StatusCode::FORBIDDEN, message))
}

/// Open and requestable groups are joined without an admin, so they cannot carry permissions.
/// Hidden groups are filled by managers and automatic groups by rules an admin wrote.
/// A permission can be attached only by someone who already holds it (a superadmin holds all).
async fn permissions_for_group(
    account: &CurrentAccount,
    kind: &str,
    requested: &[String],
    tx: &mut Tx<'_>,
) -> Result<Vec<String>, AdminError> {
    let perms = check_permissions(tx, requested).await?;
    if !matches!(kind, "hidden" | "auto") && !perms.is_empty() {
        return Err(bad(
            "Open and requestable groups can't grant permissions. Use a hidden or automatic group.",
        ));
    }
    must_hold(account, &perms)?;
    Ok(perms)
}

fn clean_group(input: &GroupInput) -> Result<CleanGroup, AdminError> {
    if !GROUP_KINDS.contains(&input.kind.as_str()) {
        return Err(bad("Kind must be open, requestable, hidden or automatic"));
    }
    let description = input.description.trim().to_string();
    if description.chars().count() > 500 {
        return Err(bad("Description must be at most 500 characters"));
    }
    Ok(CleanGroup {
        name: clean_name(&input.name)?,
        description,
        discord_role_id: parse_discord_role(input.discord_role_id.as_deref())?,
    })
}

async fn set_group_links(
    tx: &mut Tx<'_>,
    id: Uuid,
    states: &[Uuid],
    perms: &[String],
) -> Result<(), AdminError> {
    let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM states WHERE id = ANY($1)")
        .bind(states)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    let mut unique = states.to_vec();
    unique.sort();
    unique.dedup();
    if known as usize != unique.len() {
        return Err(bad(
            "One of the eligible States no longer exists; reload the page",
        ));
    }
    for sql in [
        "DELETE FROM group_eligible_states WHERE group_id = $1",
        "DELETE FROM group_permissions WHERE group_id = $1",
    ] {
        sqlx::query(sql)
            .bind(id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    sqlx::query(
        "INSERT INTO group_eligible_states (group_id, state_id) SELECT $1, UNNEST($2::uuid[])",
    )
    .bind(id)
    .bind(&unique)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO group_permissions (group_id, permission_code) SELECT $1, UNNEST($2::text[])",
    )
    .bind(id)
    .bind(perms)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

pub async fn create_group(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<GroupInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_write(&state, &account, &headers)?;
    validate_slug(&input.slug)?;
    let g = clean_group(&input)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let perms = permissions_for_group(&account, &input.kind, &input.permissions, &mut tx).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO groups (slug, name, description, kind, discord_role_id)
         VALUES ($1, $2, $3, $4::group_kind, $5) RETURNING id",
    )
    .bind(&input.slug)
    .bind(&g.name)
    .bind(&g.description)
    .bind(&input.kind)
    .bind(g.discord_role_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    set_group_links(&mut tx, id, &input.eligible_state_ids, &perms).await?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.created",
        "group",
        id,
        serde_json::json!({ "slug": input.slug, "name": g.name, "kind": input.kind,
                            "eligible_state_ids": input.eligible_state_ids, "permissions": perms }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

pub async fn update_group(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<GroupInput>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    let g = clean_group(&input)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object(
                    'name', name, 'kind', kind, 'discord_role_id', discord_role_id::text,
                    'eligible_state_ids', ARRAY(SELECT state_id FROM group_eligible_states WHERE group_id = $1),
                    'permissions', ARRAY(SELECT permission_code FROM group_permissions WHERE group_id = $1 ORDER BY 1))
         FROM groups WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(before) = before else {
        return Err(not_found("Group"));
    };
    let perms = permissions_for_group(&account, &input.kind, &input.permissions, &mut tx).await?;
    sqlx::query(
        "UPDATE groups SET name = $2, description = $3, kind = $4::group_kind, discord_role_id = $5,
                           updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&g.name)
    .bind(&g.description)
    .bind(&input.kind)
    .bind(g.discord_role_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    set_group_links(&mut tx, id, &input.eligible_state_ids, &perms).await?;
    // Members whose State is no longer eligible leave the group.
    let removed: Vec<Uuid> = sqlx::query_scalar(
        "DELETE FROM group_memberships m WHERE m.group_id = $1
           AND m.source <> 'manual'
           AND NOT EXISTS (SELECT 1 FROM accounts a JOIN group_eligible_states e ON e.state_id = a.state_id
                           WHERE a.id = m.account_id AND e.group_id = $1)
         RETURNING account_id",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.updated",
        "group",
        id,
        serde_json::json!({
            "before": before,
            "after": { "name": g.name, "kind": input.kind,
                       "discord_role_id": g.discord_role_id.map(|r| r.to_string()),
                       "eligible_state_ids": input.eligible_state_ids, "permissions": perms },
            "members_removed_not_eligible": removed,
        }),
    )
    .await?;
    let old_role: Option<i64> = before
        .get("discord_role_id")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse().ok());
    if old_role != g.discord_role_id {
        match old_role {
            Some(old) => crate::discord::retire_role(&mut tx, old).await,
            None => crate::discord::resync_everyone(&mut tx).await,
        }
        .map_err(db_error)?;
    }
    for member in &removed {
        crate::discord::queue_sync(&mut tx, *member)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_group(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let removed: Option<(String, String, i64, Option<i64>)> = sqlx::query_as(
        "WITH m AS (SELECT COUNT(*) AS n FROM group_memberships WHERE group_id = $1)
         DELETE FROM groups WHERE id = $1 RETURNING slug, name, (SELECT n FROM m), discord_role_id",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some((slug, name, members, role)) = removed else {
        return Err(not_found("Group"));
    };
    if let Some(role) = role {
        crate::discord::retire_role(&mut tx, role)
            .await
            .map_err(db_error)?;
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.deleted",
        "group",
        id,
        serde_json::json!({ "slug": slug, "name": name, "members": members }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

const STATE_PAGE: i64 = 50;

fn require_state_read(account: &CurrentAccount) -> Result<(), AdminError> {
    if account.has_permission(STATE_MEMBERS) || account.has_permission(PERMISSION) {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Missing required permission".into()))
    }
}

fn require_state_write(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require_state_read(account)
}

#[derive(Deserialize)]
struct MemberPageQuery {
    q: Option<String>,
    #[serde(default)]
    page: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct StateMember {
    account_id: Uuid,
    character_id: Option<i64>,
    character_name: Option<String>,
    corporation_name: Option<String>,
    alliance_name: Option<String>,
    source: String,
    reason: Option<String>,
    added_by_name: Option<String>,
    added_at: Option<chrono::DateTime<chrono::Utc>>,
    until: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Serialize)]
struct StateMemberPage {
    members: Vec<StateMember>,
    total: i64,
    page: i64,
}

async fn state_members(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
    Query(query): Query<MemberPageQuery>,
) -> Result<Json<StateMemberPage>, AdminError> {
    require_state_read(&account)?;
    let page = crate::account::page_of(Some(query.page));
    let pattern = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{}%", crate::audit::like_escape(s)));
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts a
         WHERE a.state_id = $1
           AND ($2::text IS NULL OR EXISTS (
                SELECT 1 FROM characters c
                WHERE c.account_id = a.id AND c.character_name ILIKE $2))",
    )
    .bind(id)
    .bind(&pattern)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    let members: Vec<StateMember> = sqlx::query_as(
        "SELECT account_id, character_id, character_name, corporation_name, alliance_name,
                CASE WHEN manual THEN 'manual' ELSE 'automatic' END AS source,
                CASE WHEN manual THEN reason END AS reason,
                CASE WHEN manual THEN added_at END AS added_at,
                CASE WHEN manual THEN until END AS until,
                CASE WHEN manual THEN added_by_name END AS added_by_name
         FROM (
            SELECT a.id AS account_id, c.character_id, c.character_name,
                   cn.name AS corporation_name, an.name AS alliance_name,
                   ((a.state_override_id = $1
                     AND (a.state_override_until IS NULL OR a.state_override_until > NOW())) IS TRUE)
                     AS manual,
                   a.state_override_reason AS reason,
                   a.state_override_at AS added_at,
                   a.state_override_until AS until,
                   ab.character_name AS added_by_name
            FROM accounts a
            LEFT JOIN characters c ON c.account_id = a.id AND c.is_main
            LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id AND cn.category = 'corporation'
            LEFT JOIN eve_entity_names an ON an.id = c.alliance_id AND an.category = 'alliance'
            LEFT JOIN characters ab ON ab.account_id = a.state_override_by AND ab.is_main
            WHERE a.state_id = $1
              AND ($2::text IS NULL OR EXISTS (
                   SELECT 1 FROM characters n
                   WHERE n.account_id = a.id AND n.character_name ILIKE $2))
         ) listed
         ORDER BY LOWER(character_name) NULLS LAST, account_id
         LIMIT $3 OFFSET $4",
    )
    .bind(id)
    .bind(&pattern)
    .bind(STATE_PAGE)
    .bind(page * STATE_PAGE)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(StateMemberPage {
        members,
        total,
        page,
    }))
}

#[derive(Serialize, sqlx::FromRow)]
struct StatePilotHit {
    account_id: Uuid,
    character_id: i64,
    character_name: String,
    main_name: String,
    corporation_name: Option<String>,
    state_name: Option<String>,
}

async fn search_state_pilots(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(_id): Path<Uuid>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Vec<StatePilotHit>>, AdminError> {
    require_state_read(&account)?;
    let raw = query.get("q").map(|s| s.trim()).unwrap_or("");
    if raw.chars().count() < 3 {
        return Ok(Json(Vec::new()));
    }
    let pattern = format!("%{}%", crate::audit::like_escape(raw));
    let rows = sqlx::query_as(
        "SELECT c.account_id, c.character_id, c.character_name,
                m.character_name AS main_name, cn.name AS corporation_name, s.name AS state_name
         FROM characters c
         JOIN characters m ON m.account_id = c.account_id AND m.is_main
         JOIN accounts a ON a.id = c.account_id
         LEFT JOIN eve_entity_names cn ON cn.id = c.corporation_id AND cn.category = 'corporation'
         LEFT JOIN states s ON s.id = a.state_id
         WHERE c.character_name ILIKE $1
         ORDER BY c.character_name
         LIMIT 10",
    )
    .bind(pattern)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct ForceState {
    account_id: Uuid,
    reason: Option<String>,
    until: Option<chrono::DateTime<chrono::Utc>>,
}

async fn add_state_member(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<ForceState>,
) -> Result<StatusCode, AdminError> {
    require_state_write(&state, &account, &headers)?;
    let reason = crate::state_engine::clean_reason(input.reason).map_err(bad)?;
    let until = crate::state_engine::clean_until(input.until).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    crate::groups::ensure_may_assign_state(&mut tx, &account, id, input.account_id).await?;
    crate::state_engine::write_override(
        &mut tx,
        input.account_id,
        id,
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

async fn clear_state_member(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path((id, account_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, AdminError> {
    require_state_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let target_super: bool = sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
        .bind(account_id)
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
    let cleared = crate::state_engine::clear_override_row(
        &mut tx,
        account_id,
        Some(id),
        account.account_id,
        ip,
    )
    .await
    .map_err(db_error)?;
    if !cleared {
        return Err(bad(
            "This pilot has no manual override for this State. Affiliation put them here.",
        ));
    }
    tx.commit().await.map_err(db_error)?;
    crate::state_engine::evaluate_account_state(&state.db, account_id, ip)
        .await
        .map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_tries_the_name_with_and_without_a_trailing_dot() {
        assert_eq!(
            name_variants("Example Alliance"),
            vec!["Example Alliance", "Example Alliance."]
        );
        assert_eq!(
            name_variants("Example Alliance."),
            vec!["Example Alliance.", "Example Alliance"]
        );
        assert_eq!(name_variants("."), vec!["."]);
        assert_eq!(escape_like(r"50%_a\b"), r"50\%\_a\\b");
    }

    #[test]
    fn slugs() {
        for ok in ["member", "blue-2", "a"] {
            assert!(validate_slug(ok).is_ok(), "{ok}");
        }
        for no in ["", "-x", "x-", "Member", "with space", "ü", &"a".repeat(41)] {
            assert!(validate_slug(no).is_err(), "{no}");
        }
    }

    #[test]
    fn a_grant_requires_holding_the_permission() {
        let account = crate::session::CurrentAccount {
            account_id: uuid::Uuid::nil(),
            state_id: None,
            is_superadmin: false,
            permissions: ["hr.audit.view".into()].into_iter().collect(),
            authenticated_at: chrono::Utc::now(),
            session_id: Uuid::nil(),
            mfa_at: None,
            mfa_method: None,
            local: false,
            recovery: false,
            guest: false,
        };
        assert!(must_hold(&account, &["hr.audit.view".into()]).is_ok());
        assert!(must_hold(&account, &["blacklist.manage".into()]).is_err());
        let holder = crate::session::CurrentAccount {
            permissions: [PERMISSION.into(), "hr.audit.view".into()].into(),
            ..account.clone()
        };
        assert!(must_hold(&holder, &[PERMISSION.into()]).is_err());
        let admin = crate::session::CurrentAccount {
            is_superadmin: true,
            permissions: Default::default(),
            ..account
        };
        assert!(must_hold(&admin, &["blacklist.manage".into()]).is_ok());
        assert!(must_hold(&admin, &[PERMISSION.into()]).is_ok());
    }

    fn allows<'a>(have: &'a [&'a str]) -> impl Fn(&str) -> bool + 'a {
        move |code| have.contains(&code)
    }

    #[test]
    fn grant_cannot_escalate() {
        let perms = vec!["ops.timers.manage".into()];
        let err =
            grant_allowed(false, allows(&["groups.members.manage"]), &perms, false).unwrap_err();
        assert!(err.contains("ops.timers.manage"), "{err}");
        assert!(grant_allowed(false, allows(&["ops.timers.manage"]), &perms, false).is_ok());
        assert!(grant_allowed(false, allows(&[]), &[], false).is_ok());
    }

    #[test]
    fn only_a_superadmin_touches_access_control_or_a_superadmin() {
        let access = vec![PERMISSION.into()];
        let err = grant_allowed(false, allows(&[PERMISSION]), &access, false).unwrap_err();
        assert!(err.contains("superadmin"), "{err}");
        assert!(grant_allowed(true, allows(&[]), &access, false).is_ok());

        let err = grant_allowed(false, allows(&["ops.timers.manage"]), &[], true).unwrap_err();
        assert!(err.contains("superadmin"), "{err}");
        assert!(grant_allowed(true, allows(&[]), &[], true).is_ok());
        let both = grant_allowed(false, allows(&[PERMISSION]), &access, true).unwrap_err();
        assert!(both.contains("superadmin's"), "{both}");
    }

    #[test]
    fn rules() {
        let r = |t: &str, id: i64, s: Option<f32>| RuleInput {
            entity_type: t.into(),
            entity_id: id,
            min_standing: s,
        };
        assert!(validate_rule(&r("corporation", 98000001, None)).is_ok());
        assert!(validate_rule(&r("standing_min", 99000001, Some(5.0))).is_ok());
        assert!(validate_rule(&r("standing_min", 99000001, None)).is_err());
        assert!(validate_rule(&r("standing_min", 99000001, Some(11.0))).is_err());
        assert!(validate_rule(&r("standing_min", 99000001, Some(f32::NAN))).is_err());
        assert!(validate_rule(&r("alliance", 99000001, Some(5.0))).is_err());
        assert!(validate_rule(&r("alliance", 0, None)).is_err());
        assert!(validate_rule(&r("character", 1, None)).is_err());
        assert_eq!(
            allowed_categories("standing_min"),
            &["corporation", "alliance"]
        );
    }

    #[test]
    fn discord_roles() {
        assert_eq!(parse_discord_role(None).unwrap(), None);
        assert_eq!(parse_discord_role(Some("  ")).unwrap(), None);
        assert_eq!(
            parse_discord_role(Some("1234567890123456789")).unwrap(),
            Some(1234567890123456789)
        );
        assert!(parse_discord_role(Some("abc")).is_err());
        assert!(parse_discord_role(Some("-5")).is_err());
    }
}
