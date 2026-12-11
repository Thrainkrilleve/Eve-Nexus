// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Admin registry for OIDC clients. Permission `admin.oidc.manage` (superadmins bypass).

use std::net::IpAddr;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    AppState,
    admin::{self, AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};

use super::{
    crypto,
    model::{self, ClientRow, SCOPES, ScopeInfo},
};

pub const PERMISSION: &str = "admin.oidc.manage";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/oidc", get(overview))
        .route("/admin/oidc/clients", post(create))
        .route("/admin/oidc/clients/{id}", put(update).delete(remove))
        .route("/admin/oidc/clients/{id}/secret", post(rotate_secret))
        .route("/admin/oidc/keys/rotate", post(rotate_key))
}

pub(super) fn require_write(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))
}

#[derive(Serialize, sqlx::FromRow)]
struct Named {
    id: Uuid,
    slug: String,
    name: String,
}

#[derive(Serialize, sqlx::FromRow)]
struct KeyInfo {
    kid: String,
    created_at: DateTime<Utc>,
    active: bool,
    publish_until: Option<DateTime<Utc>>,
}

#[derive(Serialize)]
struct RuleOut {
    state_id: Option<Uuid>,
    group_id: Option<Uuid>,
}

#[derive(Serialize)]
pub(crate) struct ClientOut {
    pub id: Uuid,
    pub client_id: String,
    name: String,
    kind: String,
    redirect_uris: Vec<String>,
    allowed_scopes: Vec<String>,
    allow_refresh: bool,
    enabled: bool,
    created_at: DateTime<Utc>,
    esi_categories: Vec<String>,
    rules: Vec<RuleOut>,
    manifest_url: Option<String>,
    manifest_fetched_at: Option<DateTime<Utc>>,
    setup_uri: Option<String>,
    /// Where members open the app, as the admin set it. None: the default below.
    launch_url: Option<String>,
    /// Listed in members' Apps menu.
    in_menu: bool,
    /// Where the menu entry goes: `launch_url`, or the site behind the first redirect URI.
    opens_at: Option<String>,
}

#[derive(Serialize)]
struct Overview {
    clients: Vec<ClientOut>,
    states: Vec<Named>,
    groups: Vec<Named>,
    scopes: &'static [ScopeInfo],
    signing_keys: Vec<KeyInfo>,
    /// Scope categories an app may borrow ESI tokens for.
    esi_categories: Vec<crate::oidc::protocol::EsiCategoryView>,
    /// What a client with no rules does. The UI repeats this next to the rule picker.
    access_default: &'static str,
}

#[derive(Deserialize)]
pub struct RuleIn {
    #[serde(default)]
    pub state_id: Option<Uuid>,
    #[serde(default)]
    pub group_id: Option<Uuid>,
}

#[derive(Deserialize)]
pub(crate) struct ClientBody {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    pub redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    #[serde(default)]
    pub allow_refresh: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub rules: Vec<RuleIn>,
    /// Scope categories the app may borrow ESI tokens for. Confidential clients only.
    #[serde(default)]
    pub esi_categories: Vec<String>,
    /// Where the app's manifest was read from. Left out: unchanged.
    #[serde(default)]
    pub manifest_url: Option<String>,
    /// The app's setup page, from its manifest. Left out: unchanged; empty: removed.
    #[serde(default)]
    pub setup_uri: Option<String>,
    /// Where members open the app. Left out: unchanged; empty: the default (the site behind
    /// the first redirect URI).
    #[serde(default)]
    pub launch_url: Option<String>,
    /// Listed in members' Apps menu. Left out: unchanged (on for a new app).
    #[serde(default)]
    pub in_menu: Option<bool>,
}

fn yes() -> bool {
    true
}

#[derive(Serialize)]
pub(crate) struct Created {
    pub client: ClientOut,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// A one-time link that hands the id and secret to the app's setup page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup_url: Option<String>,
}

async fn overview(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Overview>, AdminError> {
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    let clients = list_clients(&state.db).await?;
    let states: Vec<Named> =
        sqlx::query_as("SELECT id, slug, name FROM states ORDER BY priority DESC, name")
            .fetch_all(&state.db)
            .await
            .map_err(db_error)?;
    let groups: Vec<Named> = sqlx::query_as("SELECT id, slug, name FROM groups ORDER BY name")
        .fetch_all(&state.db)
        .await
        .map_err(db_error)?;
    let signing_keys: Vec<KeyInfo> = sqlx::query_as(
        "SELECT kid, created_at, (retired_at IS NULL) AS active, publish_until
         FROM oidc_signing_keys
         WHERE retired_at IS NULL OR publish_until > NOW()
         ORDER BY created_at DESC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(Overview {
        clients,
        states,
        groups,
        scopes: SCOPES,
        signing_keys,
        esi_categories: crate::oidc::protocol::esi_category_views(
            &crate::scopes::CATEGORIES
                .iter()
                .map(|c| c.key.to_string())
                .collect::<Vec<_>>(),
        ),
        access_default: "A client with no State or group allows only superadmins.",
    }))
}

async fn list_clients(db: &sqlx::PgPool) -> Result<Vec<ClientOut>, AdminError> {
    let rows: Vec<ClientRow> = sqlx::query_as(model::SELECT_CLIENTS)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
    let rules: Vec<(Uuid, Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT client_id, state_id, group_id FROM oidc_client_rules")
            .fetch_all(db)
            .await
            .map_err(db_error)?;
    let mut out: Vec<ClientOut> = rows
        .into_iter()
        .map(|c| {
            let rules = rules
                .iter()
                .filter(|(id, _, _)| *id == c.id)
                .map(|(_, state_id, group_id)| RuleOut {
                    state_id: *state_id,
                    group_id: *group_id,
                })
                .collect();
            to_out(c, rules)
        })
        .collect();
    with_manifest(db, &mut out).await?;
    Ok(out)
}

fn to_out(c: ClientRow, rules: Vec<RuleOut>) -> ClientOut {
    ClientOut {
        id: c.id,
        client_id: c.client_id,
        name: c.name,
        kind: c.kind,
        redirect_uris: c.redirect_uris,
        allowed_scopes: c.allowed_scopes,
        allow_refresh: c.allow_refresh,
        enabled: c.enabled,
        created_at: c.created_at,
        esi_categories: c.esi_categories,
        rules,
        manifest_url: None,
        manifest_fetched_at: None,
        setup_uri: None,
        launch_url: None,
        in_menu: true,
        opens_at: None,
    }
}

type ManifestRow = (
    Uuid,
    Option<String>,
    Option<DateTime<Utc>>,
    Option<String>,
    Option<String>,
    bool,
);

/// Fills in where each client's manifest and setup page are.
async fn with_manifest(db: &sqlx::PgPool, clients: &mut [ClientOut]) -> Result<(), AdminError> {
    let rows: Vec<ManifestRow> = sqlx::query_as(
        "SELECT id, manifest_url, manifest_fetched_at, setup_uri, launch_url, in_menu
         FROM oidc_clients",
    )
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    for c in clients.iter_mut() {
        if let Some((_, url, at, setup, launch, in_menu)) = rows.iter().find(|r| r.0 == c.id) {
            c.manifest_url = url.clone();
            c.manifest_fetched_at = *at;
            c.setup_uri = setup.clone();
            c.launch_url = launch.clone();
            c.in_menu = *in_menu;
        }
        c.opens_at = model::opens_at(c.launch_url.as_deref(), &c.redirect_uris);
    }
    Ok(())
}

/// Stores the manifest address and setup page from the client form. A setup page must be on
/// the manifest's host.
async fn store_manifest(
    tx: &mut admin::Tx<'_>,
    id: Uuid,
    kind: &str,
    body: &ClientBody,
    created: bool,
) -> Result<(), AdminError> {
    if body.manifest_url.is_none() && body.setup_uri.is_none() {
        return Ok(());
    }
    let current: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT manifest_url, setup_uri FROM oidc_clients WHERE id = $1")
            .bind(id)
            .fetch_one(&mut **tx)
            .await
            .map_err(db_error)?;
    let manifest = match &body.manifest_url {
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => Some(crate::oidc::manifest::manifest_url(raw, true)?.to_string()),
        None => current.0,
    };
    let setup = match &body.setup_uri {
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => Some(raw.trim().to_string()),
        None => current.1,
    };
    if let Some(s) = &setup {
        if kind != "confidential" {
            return Err(bad(
                "Only a confidential app has a secret to hand to a setup page",
            ));
        }
        let Some(m) = &manifest else {
            return Err(bad("A setup page comes from the app's manifest"));
        };
        let m = url::Url::parse(m).map_err(|_| bad("Invalid manifest address"))?;
        crate::oidc::manifest::check_setup_uri(s, &m)
            .map_err(|e| bad(format!("Setup page: {e}")))?;
    }
    sqlx::query(
        "UPDATE oidc_clients SET manifest_url = $2, setup_uri = $3,
             manifest_fetched_at = CASE WHEN $4 AND $2 IS NOT NULL THEN NOW() ELSE manifest_fetched_at END
         WHERE id = $1",
    )
    .bind(id)
    .bind(&manifest)
    .bind(&setup)
    .bind(created)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

/// Stores where members open the app and whether it is in their menu.
async fn store_menu(tx: &mut admin::Tx<'_>, id: Uuid, body: &ClientBody) -> Result<(), AdminError> {
    let launch = match &body.launch_url {
        None => None,
        Some(raw) if raw.trim().is_empty() => Some(None),
        Some(raw) => {
            let raw = raw.trim();
            model::validate_redirect_uri(raw)
                .map_err(|_| bad("The app's address must be an https address"))?;
            Some(Some(raw.to_string()))
        }
    };
    sqlx::query(
        "UPDATE oidc_clients
         SET launch_url = CASE WHEN $2 THEN $3 ELSE launch_url END,
             in_menu = COALESCE($4, in_menu)
         WHERE id = $1",
    )
    .bind(id)
    .bind(launch.is_some())
    .bind(launch.flatten())
    .bind(body.in_menu)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

async fn create(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Json(body): Json<ClientBody>,
) -> Result<Json<Created>, AdminError> {
    require_write(&state, &account, &headers)?;
    let mut created = create_client(&state.db, account.account_id, ip, &body).await?;
    if let (Some(secret), Some(setup)) = (&created.client_secret, &created.client.setup_uri) {
        let mut tx = state.db.begin().await.map_err(db_error)?;
        let link = crate::oidc::manifest::setup_link(
            &state,
            &mut tx,
            created.client.id,
            account.account_id,
            ip,
            secret,
            setup,
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
        created.setup_url = Some(link);
    }
    Ok(Json(created))
}

pub(crate) async fn create_client(
    db: &sqlx::PgPool,
    actor: Uuid,
    ip: Option<IpAddr>,
    body: &ClientBody,
) -> Result<Created, AdminError> {
    let name = clean_name(&body.name)?;
    let kind = match body.kind.as_str() {
        "confidential" | "public" => body.kind.as_str(),
        _ => return Err(bad("Kind must be confidential or public")),
    };
    let redirects = validate_redirects(&body.redirect_uris)?;
    let scopes = validate_scopes(&body.allowed_scopes, body.allow_refresh)?;
    let esi = validate_esi_categories(&body.esi_categories, kind)?;
    let secret = (kind == "confidential").then(crypto::new_secret);
    let secret_hash = match &secret {
        Some(s) => Some(crypto::hash_secret_async(s.clone()).await.map_err(|()| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not store the client secret".into(),
            )
        })?),
        None => None,
    };
    let public_id = crypto::new_client_id();
    let mut tx = db.begin().await.map_err(db_error)?;
    let rules = validate_rules(&mut tx, &body.rules).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO oidc_clients
            (client_id, name, kind, secret_hash, redirect_uris, allowed_scopes, allow_refresh, enabled,
             created_by, esi_categories)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING id",
    )
    .bind(&public_id)
    .bind(&name)
    .bind(kind)
    .bind(&secret_hash)
    .bind(&redirects)
    .bind(&scopes)
    .bind(body.allow_refresh)
    .bind(body.enabled)
    .bind(actor)
    .bind(&esi)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    write_rules(&mut tx, id, &rules).await?;
    store_manifest(&mut tx, id, kind, body, true).await?;
    store_menu(&mut tx, id, body).await?;
    audit(
        &mut tx,
        actor,
        ip,
        "oidc.client_created",
        "oidc_client",
        id,
        json!({
            "client_id": public_id,
            "name": name,
            "kind": kind,
            "allow_refresh": body.allow_refresh,
            "scopes": scopes,
            "esi_categories": esi,
            "redirects": redirects,
            "rules": rules.len(),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    let client = load_one(db, id).await?;
    Ok(Created {
        client,
        client_secret: secret,
        setup_url: None,
    })
}

async fn update(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Json(body): Json<ClientBody>,
) -> Result<Json<ClientOut>, AdminError> {
    require_write(&state, &account, &headers)?;
    Ok(Json(
        update_client(&state.db, account.account_id, ip, id, &body).await?,
    ))
}

pub(crate) async fn update_client(
    db: &sqlx::PgPool,
    actor: Uuid,
    ip: Option<IpAddr>,
    id: Uuid,
    body: &ClientBody,
) -> Result<ClientOut, AdminError> {
    let name = clean_name(&body.name)?;
    let redirects = validate_redirects(&body.redirect_uris)?;
    let scopes = validate_scopes(&body.allowed_scopes, body.allow_refresh)?;
    let mut tx = db.begin().await.map_err(db_error)?;
    let exists: Option<(String, String)> =
        sqlx::query_as("SELECT client_id, kind FROM oidc_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some((public_id, kind)) = exists else {
        return Err(admin::not_found("Client"));
    };
    let esi = validate_esi_categories(&body.esi_categories, &kind)?;
    let rules = validate_rules(&mut tx, &body.rules).await?;
    sqlx::query(
        "UPDATE oidc_clients
         SET name = $2, redirect_uris = $3, allowed_scopes = $4, allow_refresh = $5,
             enabled = $6, esi_categories = $7, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&redirects)
    .bind(&scopes)
    .bind(body.allow_refresh)
    .bind(body.enabled)
    .bind(&esi)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("DELETE FROM oidc_client_rules WHERE client_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    write_rules(&mut tx, id, &rules).await?;
    store_manifest(&mut tx, id, &kind, body, false).await?;
    store_menu(&mut tx, id, body).await?;
    audit(
        &mut tx,
        actor,
        ip,
        "oidc.client_updated",
        "oidc_client",
        id,
        json!({
            "client_id": public_id,
            "name": name,
            "enabled": body.enabled,
            "allow_refresh": body.allow_refresh,
            "scopes": scopes,
            "redirects": redirects,
            "rules": rules.len(),
            "esi_categories": esi,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    load_one(db, id).await
}

async fn remove(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::Any,
        "oidc.client_delete",
    )
    .await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let row: Option<(String, String)> =
        sqlx::query_as("DELETE FROM oidc_clients WHERE id = $1 RETURNING client_id, name")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some((public_id, name)) = row else {
        return Err(admin::not_found("Client"));
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        "oidc.client_deleted",
        "oidc_client",
        id,
        json!({ "client_id": public_id, "name": name }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct SecretOut {
    client_secret: String,
    /// A one-time link that hands the new secret to the app's setup page.
    #[serde(skip_serializing_if = "Option::is_none")]
    setup_url: Option<String>,
}

#[derive(Deserialize, Default)]
struct RotateSecretBody {
    /// When true, existing refresh tokens keep working. The default revokes them.
    #[serde(default)]
    keep_refresh: bool,
}

async fn rotate_secret(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    body: Option<Json<RotateSecretBody>>,
) -> Result<Json<SecretOut>, AdminError> {
    require_write(&state, &account, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "oidc.secret_rotate",
    )
    .await?;
    let keep_refresh = body.map(|b| b.keep_refresh).unwrap_or(false);
    let secret = crypto::new_secret();
    let hash = crypto::hash_secret_async(secret.clone())
        .await
        .map_err(|()| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not store the client secret".into(),
            )
        })?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let found: Option<(String, Option<String>)> =
        sqlx::query_as("SELECT kind, setup_uri FROM oidc_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let setup_uri = found.as_ref().and_then(|f| f.1.clone());
    match found.as_ref().map(|f| f.0.as_str()) {
        Some("confidential") => {}
        Some("public") => return Err(bad("Public clients have no secret")),
        _ => return Err(admin::not_found("Client")),
    }
    sqlx::query("UPDATE oidc_clients SET secret_hash = $2, updated_at = NOW() WHERE id = $1")
        .bind(id)
        .bind(&hash)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    if !keep_refresh {
        sqlx::query(
            "UPDATE oidc_refresh_tokens SET revoked_at = COALESCE(revoked_at, NOW())
             WHERE client_id = $1 AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        sqlx::query(
            "UPDATE oidc_access_tokens SET revoked_at = COALESCE(revoked_at, NOW())
             WHERE client_id = $1 AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    audit(
        &mut tx,
        account.account_id,
        ip,
        "oidc.secret_rotated",
        "oidc_client",
        id,
        json!({ "refresh_revoked": !keep_refresh }),
    )
    .await?;
    let setup_url = match &setup_uri {
        Some(setup) => Some(
            crate::oidc::manifest::setup_link(
                &state,
                &mut tx,
                id,
                account.account_id,
                ip,
                &secret,
                setup,
            )
            .await?,
        ),
        None => None,
    };
    tx.commit().await.map_err(db_error)?;
    Ok(Json(SecretOut {
        client_secret: secret,
        setup_url,
    }))
}

async fn rotate_key(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> Result<Json<serde_json::Value>, AdminError> {
    require_write(&state, &account, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "oidc.key_rotate",
    )
    .await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let kid = crypto::rotate_tx(&mut tx, &state.vault)
        .await
        .map_err(|e| {
            tracing::error!(error = ?e, "OIDC signing key was not rotated");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not rotate the signing key".into(),
            )
        })?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "oidc.key_rotated",
        "oidc_signing_key",
        &kid,
        json!({ "kid": kid }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    crypto::forget_jwks_cache();
    Ok(Json(json!({ "kid": kid })))
}

async fn load_one(db: &sqlx::PgPool, id: Uuid) -> Result<ClientOut, AdminError> {
    let row: Option<ClientRow> = sqlx::query_as(model::SELECT_CLIENT_BY_ID)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(db_error)?;
    let Some(row) = row else {
        return Err(admin::not_found("Client"));
    };
    let rules: Vec<(Option<Uuid>, Option<Uuid>)> =
        sqlx::query_as("SELECT state_id, group_id FROM oidc_client_rules WHERE client_id = $1")
            .bind(id)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
    let mut out = [to_out(
        row,
        rules
            .into_iter()
            .map(|(state_id, group_id)| RuleOut { state_id, group_id })
            .collect(),
    )];
    with_manifest(db, &mut out).await?;
    let [one] = out;
    Ok(one)
}

fn clean_name(name: &str) -> Result<String, AdminError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(|c| c.is_control()) {
        return Err(bad("Name must be 1-80 characters"));
    }
    Ok(name.to_string())
}

fn validate_redirects(uris: &[String]) -> Result<Vec<String>, AdminError> {
    if uris.is_empty() || uris.len() > 10 {
        return Err(bad("Add between 1 and 10 redirect URIs"));
    }
    let mut out = Vec::new();
    for raw in uris {
        let uri = raw.trim();
        model::validate_redirect_uri(uri).map_err(bad)?;
        if !out.iter().any(|e: &String| e == uri) {
            out.push(uri.to_string());
        }
    }
    Ok(out)
}

/// Known category keys, in catalogue order. Only a confidential client can borrow tokens: the
/// loan is authenticated with the client secret.
fn validate_esi_categories(keys: &[String], kind: &str) -> Result<Vec<String>, AdminError> {
    if let Some(k) = keys.iter().find(|k| crate::scopes::category(k).is_none()) {
        return Err(bad(format!("Unknown scope category '{k}'")));
    }
    if !keys.is_empty() && kind != "confidential" {
        return Err(bad(
            "Only a confidential app (one with a secret) can borrow ESI tokens",
        ));
    }
    Ok(crate::scopes::CATEGORIES
        .iter()
        .filter(|c| keys.iter().any(|k| k == c.key))
        .map(|c| c.key.to_string())
        .collect())
}

fn validate_scopes(scopes: &[String], allow_refresh: bool) -> Result<Vec<String>, AdminError> {
    for s in scopes {
        if !model::scope_known(s) {
            return Err(bad(format!("Unknown scope '{s}'")));
        }
    }
    let canon = model::canonical(scopes);
    if !canon.iter().any(|s| s == "openid") {
        return Err(bad("openid is required"));
    }
    if canon.iter().any(|s| s == "offline_access") && !allow_refresh {
        return Err(bad(
            "Turn on refresh tokens to allow the offline_access scope",
        ));
    }
    Ok(canon)
}

async fn validate_rules(
    tx: &mut admin::Tx<'_>,
    rules: &[RuleIn],
) -> Result<Vec<RuleIn>, AdminError> {
    if rules.len() > 32 {
        return Err(bad("Too many access rules"));
    }
    let mut out = Vec::new();
    for r in rules {
        match (r.state_id, r.group_id) {
            (Some(state_id), None) => {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM states WHERE id = $1)")
                        .bind(state_id)
                        .fetch_one(&mut **tx)
                        .await
                        .map_err(db_error)?;
                if !exists {
                    return Err(bad("Unknown State"));
                }
                if !out.iter().any(|e: &RuleIn| e.state_id == Some(state_id)) {
                    out.push(RuleIn {
                        state_id: Some(state_id),
                        group_id: None,
                    });
                }
            }
            (None, Some(group_id)) => {
                let exists: bool =
                    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM groups WHERE id = $1)")
                        .bind(group_id)
                        .fetch_one(&mut **tx)
                        .await
                        .map_err(db_error)?;
                if !exists {
                    return Err(bad("Unknown group"));
                }
                if !out.iter().any(|e: &RuleIn| e.group_id == Some(group_id)) {
                    out.push(RuleIn {
                        state_id: None,
                        group_id: Some(group_id),
                    });
                }
            }
            _ => return Err(bad("Each rule names a State or a group")),
        }
    }
    Ok(out)
}

async fn write_rules(
    tx: &mut admin::Tx<'_>,
    client: Uuid,
    rules: &[RuleIn],
) -> Result<(), AdminError> {
    for r in rules {
        sqlx::query(
            "INSERT INTO oidc_client_rules (client_id, state_id, group_id) VALUES ($1, $2, $3)",
        )
        .bind(client)
        .bind(r.state_id)
        .bind(r.group_id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    Ok(())
}
