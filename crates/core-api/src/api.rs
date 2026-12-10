// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    AppState,
    client_ip::{ClientIp, PeerIp},
    session::CurrentAccount,
};
use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
};
use esi_engine::names::{EntityName, TypeName};
use serde::{Deserialize, Serialize};
use shared_models::TokenHealthSummary;
use std::collections::HashMap;
use uuid::Uuid;

type ApiError = (StatusCode, &'static str);

fn db_error(e: sqlx::Error) -> ApiError {
    tracing::error!(error = %e, "Database error");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
}

// ---------------------------------------------------------------------------
// GET /api/v1/health — public liveness probe (no configuration details)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct HealthResponse {
    status: &'static str,
    database: &'static str,
}

pub async fn health(State(state): State<AppState>) -> (StatusCode, Json<HealthResponse>) {
    let db_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.db)
        .await
        .is_ok();
    (
        if db_ok {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(HealthResponse {
            status: if db_ok { "ok" } else { "degraded" },
            database: if db_ok { "connected" } else { "unreachable" },
        }),
    )
}

// ---------------------------------------------------------------------------
// GET /api/v1/source — public pointer to this copy's source (AGPL section 13)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct SourceResponse {
    source_url: String,
    license: &'static str,
}

pub async fn source(State(state): State<AppState>) -> Json<SourceResponse> {
    Json(SourceResponse {
        source_url: state.config.source_url.clone(),
        license: "AGPL-3.0-only",
    })
}

// ---------------------------------------------------------------------------
// GET /api/v1/admin/health — edge diagnostics (admin.system.view)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct AdminHealthResponse {
    status: &'static str,
    database: &'static str,
    public_url: String,
    eve_sso_callback: String,
    /// CCP SDE release currently imported, if any.
    sde_release: Option<String>,
    /// AFFILIATION_INTERVAL_MINUTES, and the worst case before a corp change takes effect.
    affiliation_interval_minutes: u32,
    affiliation_worst_case_minutes: u32,
    edge_diagnostics: EdgeDiagnostics,
    /// This version and the latest release on GitHub (UPDATE_CHECK).
    update: crate::update_check::UpdateStatus,
    /// The last database backup, as the `backup` service reported it.
    backup: crate::backup_status::BackupStatus,
}

#[derive(Serialize)]
struct EdgeDiagnostics {
    peer_ip: Option<String>,
    resolved_client_ip: Option<String>,
    detected_proto: String,
    peer_is_trusted_proxy: bool,
    cloudflare_ray_present: bool,
    warnings: Vec<String>,
}

pub async fn admin_health(
    State(state): State<AppState>,
    account: CurrentAccount,
    PeerIp(peer): PeerIp,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<AdminHealthResponse>, (StatusCode, &'static str)> {
    account.require("admin.system.view")?;

    let db_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.db)
        .await
        .is_ok();

    let trusted_proto = peer.and_then(|p| state.proxy_trust.forwarded_proto(p, &headers));
    let detected_proto = trusted_proto.unwrap_or("http").to_string();
    let peer_is_trusted_proxy = trusted_proto.is_some() || (peer.is_some() && client_ip != peer);
    let cloudflare_ray_present = headers.contains_key("cf-ray");
    let mut warnings = Vec::new();

    if state.config.is_https() && detected_proto != "https" {
        warnings.push(
            "PUBLIC_URL uses HTTPS but no trusted proxy reported X-Forwarded-Proto: https. Check Cloudflare SSL mode (Full Strict), your reverse proxy headers, and that the proxy's address is in TRUSTED_PROXIES.".into(),
        );
    }
    if cloudflare_ray_present && !state.config.trust_cloudflare_ips {
        warnings.push("Cloudflare traffic detected (CF-Ray present) while TRUST_CLOUDFLARE_IPS=false; client IPs in audit logs will be the proxy's.".into());
    }
    if headers.contains_key("x-forwarded-for") && !peer_is_trusted_proxy {
        warnings.push("X-Forwarded-For was sent by an untrusted peer and ignored. If this is your proxy, add its address to TRUSTED_PROXIES.".into());
    }
    let sde_release: Option<String> =
        sqlx::query_scalar("SELECT release FROM sde_meta WHERE id = 1")
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    if sde_release.is_none() {
        warnings.push("The EVE static data (SDE) has not been imported yet; item, system and region names will show as IDs until it finishes. Check the server log for 'SDE import'.".into());
    }
    if state.config.eve_client_id.is_empty() {
        warnings.push("EVE_CLIENT_ID is not set; EVE SSO login will fail.".into());
    }
    if client_ip.is_none() || crate::client_ip::unresolved_client_ip_seen() {
        warnings.push(
            "A request had no client IP. Those requests share one rate-limit bucket. Check that Sovrel sees the TCP connection and that TRUSTED_PROXIES includes the proxy.".into(),
        );
    }

    let backup = crate::backup_status::load(&state.db).await;
    match backup.state {
        "failed" => warnings.push(format!(
            "The last database backup failed ({}). Check the backup service's log: docker compose logs backup.",
            backup.reason.as_deref().unwrap_or("no reason given")
        )),
        "stale" => warnings.push(
            "No good database backup in the last 36 hours. Check that the backup service is running: docker compose ps backup.".into(),
        ),
        _ => {}
    }

    Ok(Json(AdminHealthResponse {
        status: if db_ok { "ok" } else { "degraded" },
        database: if db_ok { "connected" } else { "unreachable" },
        public_url: state.config.public_url.clone(),
        eve_sso_callback: state.config.eve_sso_callback_url(),
        sde_release,
        affiliation_interval_minutes: state.config.affiliation_interval_mins,
        affiliation_worst_case_minutes: state.config.affiliation_worst_case_mins(),
        edge_diagnostics: EdgeDiagnostics {
            peer_ip: peer.map(|p| p.to_string()),
            resolved_client_ip: client_ip.map(|p| p.to_string()),
            detected_proto,
            peer_is_trusted_proxy,
            cloudflare_ray_present,
            warnings,
        },
        update: crate::update_check::status(state.config.update_check),
        backup,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/me — the signed-in pilot, their state, permissions, and characters
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct MeResponse {
    account_id: Uuid,
    is_superadmin: bool,
    /// In the default State (or none): only personal pages and recruitment.
    guest: bool,
    /// Modules turned off on Admin → Organisation: their pages are hidden.
    modules_off: Vec<&'static str>,
    state: Option<StateInfo>,
    permissions: Vec<String>,
    characters: Vec<CharacterInfo>,
    token_health: TokenHealthSummary,
    /// Policy version the consent screen must submit to POST /sso/consent.
    consent_policy_version: String,
    /// The local admin account (docs/design/admin-mfa.md): no characters, admin pages only.
    local: bool,
    /// Signed in with a recovery code: must add a passkey or authenticator before anything else.
    recovery: bool,
    /// The local account's username; `None` for EVE accounts.
    username: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct StateInfo {
    slug: String,
    name: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct CharacterInfo {
    character_id: i64,
    character_name: String,
    is_main: bool,
    corporation_id: i64,
    alliance_id: Option<i64>,
    faction_id: Option<i64>,
    #[sqlx(skip)]
    corporation_name: Option<String>,
    #[sqlx(skip)]
    alliance_name: Option<String>,
    #[sqlx(skip)]
    faction_name: Option<String>,
    /// valid | missing_scopes | revoked | owner_changed | null (no token)
    token_status: Option<String>,
    granted_scopes: Vec<String>,
    /// Identity-category scopes CCP has not granted. Not a token-status flag.
    missing_scopes: Vec<String>,
    /// What CCP granted (Sovrel uses `granted_scopes`: this minus restricted categories).
    ccp_scopes: Vec<String>,
    /// Scope categories the pilot switched off for this character.
    restricted_categories: Vec<String>,
    /// Categories the pilot declined to share for this character ("Not now").
    declined_categories: Vec<String>,
}

pub async fn me(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<MeResponse>, ApiError> {
    let state_info: Option<StateInfo> =
        sqlx::query_as("SELECT slug, name FROM states WHERE id = $1")
            .bind(account.state_id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;

    // Only the identity category is expected of every token; other categories are granted
    // per section (docs/design/scope-model.md), so their absence isn't "missing".
    let required = crate::scopes::identity_scopes();
    let mut characters: Vec<CharacterInfo> = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.is_main, c.corporation_id, c.alliance_id, c.faction_id,
                t.status::text AS token_status,
                COALESCE(t.granted_scopes, '{}') AS granted_scopes,
                CASE WHEN t.character_id IS NULL THEN '{}'::text[]
                     ELSE COALESCE(ARRAY(
                         SELECT x FROM unnest($2::text[]) AS x
                         WHERE NOT (x = ANY(COALESCE(t.ccp_scopes, '{}')))
                         ORDER BY x
                     ), '{}')
                END AS missing_scopes,
                COALESCE(t.ccp_scopes, '{}') AS ccp_scopes,
                ARRAY(SELECT r.category FROM scope_restrictions r
                      WHERE r.character_id = c.character_id ORDER BY r.category) AS restricted_categories,
                ARRAY(SELECT a.category FROM scope_answers a
                      WHERE a.character_id = c.character_id AND a.answer = 'declined'
                      ORDER BY a.category) AS declined_categories
         FROM characters c
         LEFT JOIN esi_tokens t ON t.character_id = c.character_id
         WHERE c.account_id = $1
         ORDER BY c.is_main DESC, c.character_name ASC",
    )
    .bind(account.account_id)
    .bind(&required)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;

    // Corporation 0 is the placeholder before the first affiliation sync; classify() skips it.
    let ids: Vec<i64> = characters
        .iter()
        .flat_map(|c| [Some(c.corporation_id), c.alliance_id, c.faction_id])
        .flatten()
        .collect();
    let names = state.names.resolve(&ids).await.map_err(db_error)?;
    let name_of = |id: Option<i64>| id.and_then(|id| names.get(&id)).map(|n| n.name.clone());
    for c in &mut characters {
        c.corporation_name = name_of(Some(c.corporation_id));
        c.alliance_name = name_of(c.alliance_id);
        c.faction_name = name_of(c.faction_id);
    }

    let total = characters.len() as i64;
    let valid = characters
        .iter()
        .filter(|c| c.token_status.as_deref() == Some("valid"))
        .count() as i64;

    let username: Option<String> = if account.local {
        sqlx::query_scalar("SELECT username FROM local_admins WHERE account_id = $1")
            .bind(account.account_id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?
    } else {
        None
    };

    let mut permissions: Vec<String> = account.permissions.iter().cloned().collect();
    // Not a real permission: tells the web app to show the leadership pages.
    if crate::leadership::leads_anything(&state.db, account.account_id)
        .await
        .map_err(db_error)?
    {
        permissions.push(crate::leadership::LEAD_MARKER.to_string());
    }
    // Not a real permission either: the account reviews applications for some corporation.
    if !account.local {
        let reviews = crate::recruitment::reviewer_units(&state.db, &account)
            .await
            .map_err(db_error)?;
        if reviews.is_none_or(|u| !u.is_empty()) {
            permissions.push(crate::recruitment::REVIEW_MARKER.to_string());
        }
    }
    // Managing accounts includes seeing them; the nav checks the view permission.
    if account.permissions.contains(crate::users::MANAGE) {
        permissions.push(crate::users::VIEW.to_string());
    }
    permissions.sort();
    permissions.dedup();

    Ok(Json(MeResponse {
        account_id: account.account_id,
        is_superadmin: account.is_superadmin,
        guest: account.guest,
        modules_off: crate::modules::off(&state.db)
            .await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Database error"))?,
        state: state_info,
        permissions,
        characters,
        token_health: TokenHealthSummary {
            total_characters: total,
            valid_tokens: valid,
            attention_needed: total - valid,
        },
        consent_policy_version: state.config.consent_policy_version.clone(),
        local: account.local,
        recovery: account.recovery,
        username,
    }))
}

// ---------------------------------------------------------------------------
// GET /api/v1/universe/names?ids=1,2,3 and /api/v1/universe/types?ids=34,587
// ---------------------------------------------------------------------------

/// Most IDs one request may ask about (matches ESI's /universe/names batch size).
const MAX_LOOKUP_IDS: usize = 1000;

#[derive(Deserialize)]
pub struct IdsQuery {
    ids: String,
}

fn parse_ids<T: std::str::FromStr>(raw: &str) -> Result<Vec<T>, ApiError> {
    let ids = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<T>().map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "ids must be comma-separated integers",
                )
            })
        })
        .collect::<Result<Vec<T>, _>>()?;
    if ids.len() > MAX_LOOKUP_IDS {
        return Err((StatusCode::BAD_REQUEST, "at most 1000 ids per request"));
    }
    Ok(ids)
}

/// Lookup requests one account may make per minute (names and types combined).
pub const LOOKUPS_PER_MINUTE: u32 = 60;

fn check_lookup_quota(state: &AppState, account: &CurrentAccount) -> Result<(), ApiError> {
    if state.lookup_throttle.allow(account.account_id) {
        Ok(())
    } else {
        Err((
            StatusCode::TOO_MANY_REQUESTS,
            "Too many lookups; try again in a minute",
        ))
    }
}

/// Names for characters, corporations, alliances, factions, NPC stations, solar systems,
/// constellations and regions. IDs that can't be named are left out of the response.
pub async fn universe_names(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(q): Query<IdsQuery>,
) -> Result<Json<HashMap<i64, EntityName>>, ApiError> {
    check_lookup_quota(&state, &account)?;
    let ids = parse_ids::<i64>(&q.ids)?;
    Ok(Json(state.names.resolve(&ids).await.map_err(db_error)?))
}

/// Inventory type names with group and category. Unknown type IDs are left out.
pub async fn universe_types(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(q): Query<IdsQuery>,
) -> Result<Json<HashMap<i32, TypeName>>, ApiError> {
    check_lookup_quota(&state, &account)?;
    let ids = parse_ids::<i32>(&q.ids)?;
    Ok(Json(
        state.names.resolve_types(&ids).await.map_err(db_error)?,
    ))
}

// ---------------------------------------------------------------------------
// GET /api/v1/showcase — public: ship renders for the sign-in screen
// ---------------------------------------------------------------------------

/// Hulls shown on the sign-in screen. Names, groups and render availability come from the SDE
/// and CCP's image server; only the selection lives here.
const SHOWCASE_TYPE_IDS: [i32; 12] = [
    23773, // Ragnarok
    11567, // Avatar
    671,   // Erebus
    3764,  // Leviathan
    19720, // Revelation
    19722, // Naglfar
    17738, // Machariel
    33472, // Nestor
    28659, // Paladin
    29990, // Loki
    35834, // Keepstar
    35833, // Fortizar
];

#[derive(Serialize)]
pub struct ShowcaseShip {
    type_id: i32,
    name: String,
    group_name: Option<String>,
}

/// Public (no sign-in needed): static SDE data only. Empty until the first SDE import.
pub async fn showcase(State(state): State<AppState>) -> Result<Json<Vec<ShowcaseShip>>, ApiError> {
    let types = state
        .names
        .resolve_types(&SHOWCASE_TYPE_IDS)
        .await
        .map_err(db_error)?;
    Ok(Json(
        SHOWCASE_TYPE_IDS
            .iter()
            .filter_map(|id| types.get(id))
            .map(|t| ShowcaseShip {
                type_id: t.type_id,
                name: t.name.clone(),
                group_name: t.group_name.clone(),
            })
            .collect(),
    ))
}

const ERASE_PHRASE: &str = "ERASE MY ACCOUNT";

#[derive(Serialize, sqlx::FromRow)]
struct ExportCharacter {
    character_id: i64,
    character_name: String,
    is_main: bool,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportConsent {
    character_id: i64,
    consented_scopes: Vec<String>,
    policy_version: String,
    consented_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportSession {
    id: Uuid,
    created_at: chrono::DateTime<chrono::Utc>,
    last_seen_at: chrono::DateTime<chrono::Utc>,
    authenticated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ExportAudit {
    action: String,
    created_at: chrono::DateTime<chrono::Utc>,
    target_type: String,
    target_id: String,
}

#[derive(Serialize)]
pub struct ExportBody {
    account_id: Uuid,
    characters: Vec<ExportCharacter>,
    consents: Vec<ExportConsent>,
    sessions: Vec<ExportSession>,
    audit: Vec<ExportAudit>,
}

/// The signed-in pilot's own record. Tokens and cookie hashes are not included.
pub async fn export_mine(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<ExportBody>, ApiError> {
    let db = &state.db;
    let characters = sqlx::query_as(
        "SELECT character_id, character_name, is_main FROM characters
         WHERE account_id = $1 ORDER BY is_main DESC, character_name",
    )
    .bind(account.account_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let consents = sqlx::query_as(
        "SELECT character_id, consented_scopes, policy_version, consented_at
         FROM scope_consents WHERE account_id = $1 ORDER BY consented_at DESC",
    )
    .bind(account.account_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let sessions = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, authenticated_at FROM sessions
         WHERE account_id = $1 ORDER BY last_seen_at DESC",
    )
    .bind(account.account_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let audit = sqlx::query_as(
        "SELECT action, created_at, target_type, target_id FROM audit_logs
         WHERE actor_account_id = $1 OR target_id = $1::text
         ORDER BY created_at DESC LIMIT 200",
    )
    .bind(account.account_id)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    Ok(Json(ExportBody {
        account_id: account.account_id,
        characters,
        consents,
        sessions,
        audit,
    }))
}

#[derive(Deserialize)]
pub struct EraseBody {
    confirm: String,
}

/// Requires a sign-in from the last 15 minutes, revokes ESI grants, strips names from the
/// audit metadata, and deletes the account. The audit rows stay.
pub async fn erase_mine(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    account: CurrentAccount,
    Json(body): Json<EraseBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    crate::session::require_same_origin(&headers, &state.config.public_origin())?;
    if body.confirm.trim() != ERASE_PHRASE {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("Type {ERASE_PHRASE} to delete this account"),
        ));
    }
    if chrono::Utc::now() - account.authenticated_at > chrono::Duration::minutes(15) {
        return Err((
            StatusCode::FORBIDDEN,
            "Sign in with EVE again, then erase the account within 15 minutes".into(),
        ));
    }
    crate::emergency::execute(
        &state,
        account.account_id,
        ip,
        Some(account.account_id),
        false,
        false,
        true,
    )
    .await
    .map_err(|(_, msg)| (StatusCode::BAD_GATEWAY, msg))?;
    sqlx::query(
        "UPDATE audit_logs
         SET metadata = metadata - 'character_name' - 'name' - 'main_name' - 'pilot'
         WHERE actor_account_id = $1 OR target_id = $1::text",
    )
    .bind(account.account_id)
    .execute(&state.db)
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not clear names from the audit log".into(),
        )
    })?;
    sqlx::query("DELETE FROM accounts WHERE id = $1")
        .bind(account.account_id)
        .execute(&state.db)
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not delete the account".into(),
            )
        })?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_id_lists() {
        assert_eq!(parse_ids::<i64>("1, 2,,3").unwrap(), vec![1, 2, 3]);
        assert!(parse_ids::<i64>("1,abc").is_err());
        assert!(parse_ids::<i32>("99999999999").is_err());
        let too_many = (0..1001)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_ids::<i64>(&too_many).is_err());
    }
}
