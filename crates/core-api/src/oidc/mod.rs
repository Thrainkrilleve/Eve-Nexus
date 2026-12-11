// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Cut-down OpenID Provider. See `docs/design/oidc-provider.md`.

mod crypto;
pub(crate) mod esi_loan;
pub(crate) mod manifest;
pub use crypto::reseal_signing_keys;
pub use esi_loan::LoanCache;
mod model;
mod protocol;
pub(crate) mod read_api;
mod registry;

#[cfg(test)]
mod pg_tests;

use std::net::IpAddr;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Redirect, Response},
    routing::{any, get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, PrivateCookieJar, SameSite};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::{
    AppState,
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    throttle,
};

pub use model::RESUME_COOKIE;
use protocol::{AuthorizeInput, EndSessionInput, EndSessionOutcome, TokenInput};

pub use protocol::purge_expired;

pub fn api_router() -> Router<AppState> {
    Router::new()
        .merge(registry::router())
        .merge(manifest::admin_router())
        .route("/oauth/consent", get(consent_get).post(consent_post))
        .route("/oauth/logout", get(logout_get).post(logout_post))
        .route("/services/apps", get(apps))
        .route("/apps", get(menu_apps))
        .route("/services/apps/{client_id}/revoke", post(revoke_app))
}

pub fn public_router() -> Router<AppState> {
    Router::new()
        .route("/oauth/jwks", get(jwks))
        .route("/oauth/userinfo", get(userinfo).post(userinfo))
        .route("/oauth/end_session", get(end_session))
        .layer(axum::middleware::from_fn(cors_headers))
}

/// The bearer read API for outside apps (`docs/design/read-api.md`).
pub fn read_router() -> Router<AppState> {
    Router::new()
        .route("/ext/v1/me", get(read_api::me))
        .route("/ext/v1/me/groups", get(read_api::my_groups))
        .route("/ext/v1/me/characters", get(read_api::my_characters))
        .route(
            "/ext/v1/esi-token",
            post(esi_loan::lend).layer(axum::extract::DefaultBodyLimit::max(4 * 1024)),
        )
        // Anything else under /ext is a JSON 404, never the web app's index.html with a 200:
        // an add-on probing for an endpoint must not mistake the SPA for an answer.
        .route("/ext", any(read_api_not_found))
        .route("/ext/", any(read_api_not_found))
        .route("/ext/{*rest}", any(read_api_not_found))
        .layer(axum::middleware::from_fn(cors_headers))
}

async fn read_api_not_found() -> Response {
    model::OAuthError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        "No such read API endpoint",
    )
    .into_response()
}

pub fn limited_router() -> Router<AppState> {
    Router::new()
        .route("/oauth/authorize", get(authorize))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
        .layer(axum::middleware::from_fn(cors_headers))
        .merge(manifest::ext_router())
}

pub async fn discovery(State(state): State<AppState>) -> Response {
    let issuer = state.config.public_url.clone();
    cached_json(discovery_document(&issuer), "public, max-age=300")
}

fn discovery_document(issuer: &str) -> serde_json::Value {
    let url = |path: &str| format!("{issuer}{path}");
    json!({
        "issuer": issuer,
        "authorization_endpoint": url("/oauth/authorize"),
        "token_endpoint": url("/oauth/token"),
        "userinfo_endpoint": url("/oauth/userinfo"),
        "jwks_uri": url("/oauth/jwks"),
        "revocation_endpoint": url("/oauth/revoke"),
        "end_session_endpoint": url("/oauth/end_session"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "scopes_supported": ["openid", "profile", "groups", "eve", "characters", "offline_access"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post", "none"],
        "revocation_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post", "none"],
        "code_challenge_methods_supported": ["S256"],
        "claims_supported": [
            "sub", "name", "preferred_username", "iss", "aud", "exp", "iat", "nonce",
            "auth_time", "at_hash", "jti", "azp",
            "eve_character_id", "corporation_id", "corporation_name", "alliance_id", "alliance_name",
            "groups", "state", "eve", "character_id", "character_name", "characters", "app_access"
        ],
        "request_parameter_supported": false,
        "request_uri_parameter_supported": false,
        "claims_parameter_supported": false,
    })
}

fn cached_json(body: serde_json::Value, cache: &'static str) -> Response {
    let mut res = Json(body).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    res.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    res
}

async fn cors_headers(req: Request, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        return (
            StatusCode::NO_CONTENT,
            [
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::ACCESS_CONTROL_ALLOW_METHODS, "GET, POST, OPTIONS"),
                (
                    header::ACCESS_CONTROL_ALLOW_HEADERS,
                    "Authorization, Content-Type, Accept",
                ),
                (header::ACCESS_CONTROL_MAX_AGE, "600"),
            ],
        )
            .into_response();
    }
    let mut res = next.run(req).await;
    res.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    res
}

fn embedded(headers: &HeaderMap) -> bool {
    headers
        .get("sec-fetch-dest")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.eq_ignore_ascii_case("iframe")
                || v.eq_ignore_ascii_case("frame")
                || v.eq_ignore_ascii_case("embed")
        })
}

#[derive(Deserialize)]
struct AuthQuery {
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    response_mode: String,
    #[serde(default)]
    max_age: String,
}

async fn authorize(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: PrivateCookieJar,
    account: Option<CurrentAccount>,
    ClientIp(ip): ClientIp,
    Query(q): Query<AuthQuery>,
) -> Response {
    // Outside apps sign pilots in; the local admin account is not a pilot.
    let account = account.filter(|a| !a.local);
    if !state.oidc_authorize_throttle.allow(throttle::bucket_ip(ip)) {
        return throttle::too_many();
    }
    if embedded(&headers) {
        return (
            StatusCode::FORBIDDEN,
            "Sign-in has to open in the browser, not inside another app.",
        )
            .into_response();
    }
    let input = AuthorizeInput {
        response_type: q.response_type,
        client_id: q.client_id,
        redirect_uri: q.redirect_uri,
        scope: q.scope,
        state: q.state,
        nonce: q.nonce,
        code_challenge: q.code_challenge,
        code_challenge_method: q.code_challenge_method,
        prompt: q.prompt,
        response_mode: q.response_mode,
        max_age: q.max_age,
    };
    let session = account.map(|a| protocol::PilotSession {
        account_id: a.account_id,
        authenticated_at: a.authenticated_at,
    });
    match protocol::authorize(&state.db, session, &input, ip).await {
        protocol::AuthorizeOutput::Redirect(url) => redirect_nostore(&url),
        protocol::AuthorizeOutput::Login(txn) => {
            resume_redirect(jar, txn, state.config.is_https(), "/?oidc=1")
        }
        protocol::AuthorizeOutput::Reauthenticate(txn) => {
            resume_redirect(jar, txn, state.config.is_https(), "/sso/login")
        }
        protocol::AuthorizeOutput::Reject(code, msg) => (code, msg).into_response(),
    }
}

fn resume_redirect(jar: PrivateCookieJar, txn: Uuid, is_https: bool, to: &'static str) -> Response {
    let cookie = Cookie::build((RESUME_COOKIE, txn.to_string()))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(is_https)
        .max_age(time::Duration::minutes(10))
        .build();
    (jar.add(cookie), redirect_nostore(to)).into_response()
}

fn redirect_nostore(url: &str) -> Response {
    no_store(Redirect::to(url).into_response())
}

fn no_store(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res.headers_mut()
        .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    res
}

async fn token(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Bytes,
) -> Response {
    if body.len() > 16 * 1024 {
        return model::OAuthError::invalid_request("Request body is too large").into_response();
    }
    let mut form = protocol::parse_form(&body);
    if let Err(e) = protocol::apply_basic(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &mut form,
    ) {
        return e.into_response();
    }
    if !throttle::allow_oidc_token(
        &state.oidc_token_ip_throttle,
        &state.oidc_token_throttle,
        &form.client_id,
        ip,
    ) {
        return throttle::too_many();
    }
    match protocol::issue_token(&state.db, &state.vault, &state.config.public_url, &form, ip).await
    {
        Ok(tokens) => no_store(Json(tokens).into_response()),
        Err(e) => e.into_response(),
    }
}

async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Bytes,
) -> Response {
    if body.len() > 16 * 1024 {
        return model::OAuthError::invalid_request("Request body is too large").into_response();
    }
    let mut creds = TokenInput::default();
    let mut token = String::new();
    let mut hint = String::new();
    for (k, v) in url::form_urlencoded::parse(&body) {
        match k.as_ref() {
            "token" => token = v.into_owned(),
            "token_type_hint" => hint = v.into_owned(),
            "client_id" => creds.client_id = v.into_owned(),
            "client_secret" => creds.client_secret = v.into_owned(),
            _ => {}
        }
    }
    if let Err(e) = protocol::apply_basic(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &mut creds,
    ) {
        return e.into_response();
    }
    if !throttle::allow_oidc_token(
        &state.oidc_token_ip_throttle,
        &state.oidc_token_throttle,
        &creds.client_id,
        ip,
    ) {
        return throttle::too_many();
    }
    match protocol::revoke_token(
        &state.db,
        &creds.client_id,
        &creds.client_secret,
        &token,
        &hint,
        ip,
    )
    .await
    {
        Ok(()) => no_store(StatusCode::OK.into_response()),
        Err(e) => e.into_response(),
    }
}

async fn jwks(State(state): State<AppState>, ClientIp(ip): ClientIp) -> Response {
    if !state.oidc_jwks_throttle.allow(throttle::bucket_ip(ip)) {
        return throttle::too_many();
    }
    match crypto::jwks(&state.db, &state.vault).await {
        Ok(body) => cached_json(body, "public, max-age=60"),
        Err(e) => {
            tracing::error!(error = ?e, "OIDC JWKS is unavailable");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn userinfo(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !state
        .oidc_userinfo_throttle
        .allow(crate::throttle::bucket_ip(ip))
    {
        return crate::throttle::too_many();
    }
    if q.contains_key("access_token") {
        return model::OAuthError::invalid_request(
            "Send the access token in the Authorization header",
        )
        .into_response();
    }
    let Some(raw) = bearer(&headers) else {
        return model::OAuthError::invalid_token("Access token is required").into_response();
    };
    match protocol::userinfo(&state.db, &raw).await {
        Ok(claims) => no_store(Json(claims).into_response()),
        Err(e) => e.into_response(),
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = protocol::scheme_value(v, "bearer")?;
    if token.is_empty() || token.chars().any(|c| c.is_whitespace()) {
        None
    } else {
        Some(token.to_string())
    }
}

#[derive(Deserialize)]
struct EndQuery {
    #[serde(default)]
    id_token_hint: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    post_logout_redirect_uri: String,
    #[serde(default)]
    state: String,
}

async fn end_session(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    account: Option<CurrentAccount>,
    Query(q): Query<EndQuery>,
) -> Response {
    if !state
        .oidc_userinfo_throttle
        .allow(crate::throttle::bucket_ip(ip))
    {
        return crate::throttle::too_many();
    }
    let input = EndSessionInput {
        id_token_hint: q.id_token_hint,
        client_id: q.client_id,
        post_logout_redirect_uri: q.post_logout_redirect_uri,
        state: q.state,
    };
    match protocol::begin_logout(
        &state.db,
        &state.config.public_url,
        &input,
        account.map(|a| a.account_id),
    )
    .await
    {
        Ok(EndSessionOutcome::Redirect(url)) => Redirect::to(&url).into_response(),
        Ok(EndSessionOutcome::Confirm(id)) => {
            Redirect::to(&format!("/oauth/logout?txn={id}")).into_response()
        }
        Err((code, msg)) => (code, msg).into_response(),
    }
}

#[derive(Deserialize)]
struct TxnQuery {
    txn: Uuid,
}

#[derive(Deserialize)]
struct ConsentBody {
    txn: Uuid,
    approve: bool,
}

async fn consent_get(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(q): Query<TxnQuery>,
) -> Result<Json<protocol::ConsentView>, (StatusCode, String)> {
    protocol::consent_view(&state.db, account.account_id, q.txn)
        .await
        .map(Json)
}

async fn consent_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    Json(body): Json<ConsentBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let redirect = protocol::consent_submit(
        &state.db,
        account.account_id,
        body.txn,
        body.approve,
        ip,
        account.authenticated_at,
    )
    .await?;
    Ok(Json(json!({ "redirect": redirect })))
}

async fn logout_get(
    State(state): State<AppState>,
    account: CurrentAccount,
    Query(q): Query<TxnQuery>,
) -> Result<Json<protocol::LogoutView>, (StatusCode, String)> {
    protocol::logout_view(&state.db, q.txn, account.account_id)
        .await
        .map(Json)
}

async fn logout_post(
    State(state): State<AppState>,
    headers: HeaderMap,
    account: CurrentAccount,
    jar: CookieJar,
    Json(body): Json<TxnQuery>,
) -> Result<(CookieJar, Json<serde_json::Value>), (StatusCode, String)> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let redirect = protocol::logout_confirm(&state.db, body.txn, account.account_id).await?;
    if let Some(c) = jar.get(session::SESSION_COOKIE_NAME) {
        let _ = session::revoke_session(&state.db, c.value()).await;
    }
    Ok((
        jar.remove(session::removal_cookie()),
        Json(json!({ "redirect": redirect })),
    ))
}

async fn apps(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<protocol::ConnectedApp>>, (StatusCode, String)> {
    protocol::list_grants(&state.db, account.account_id)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::error!(error = %e, "OIDC grants were not listed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
        })
}

#[derive(sqlx::FromRow)]
struct MenuAppRow {
    client_id: String,
    name: String,
    launch_url: Option<String>,
    redirect_uris: Vec<String>,
}

#[derive(Serialize)]
struct MenuApp {
    client_id: String,
    name: String,
    url: String,
}

/// The pilot's Apps menu: apps that are on, listed in the menu, and whose access rules let the
/// pilot sign in (the same rule as `protocol::account_may`). Guests never reach this path.
async fn menu_apps(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<MenuApp>>, (StatusCode, String)> {
    let rows: Vec<MenuAppRow> = sqlx::query_as(
        "SELECT c.client_id, c.name, c.launch_url, c.redirect_uris
         FROM oidc_clients c
         JOIN accounts a ON a.id = $1
         WHERE c.enabled AND c.in_menu
           AND a.is_active AND a.blacklisted_at IS NULL
           AND (
             a.is_superadmin
             OR EXISTS (
               SELECT 1 FROM oidc_client_rules r
               WHERE r.client_id = c.id
                 AND (
                   (a.state_id IS NOT NULL AND r.state_id = a.state_id)
                   OR r.group_id IN (SELECT group_id FROM group_memberships WHERE account_id = a.id)
                 )
             )
           )
         ORDER BY lower(c.name)",
    )
    .bind(account.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "Menu apps were not listed");
        (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
    })?;
    Ok(Json(
        rows.into_iter()
            .filter_map(|r| {
                let url = model::opens_at(r.launch_url.as_deref(), &r.redirect_uris)?;
                Some(MenuApp {
                    client_id: r.client_id,
                    name: r.name,
                    url,
                })
            })
            .collect(),
    ))
}

async fn revoke_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(client_id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if client_id.len() > 200 {
        return Err((StatusCode::NOT_FOUND, "App not found".into()));
    }
    let Some(id) = protocol::find_client_id(&state.db, &client_id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "OIDC client lookup failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
        })?
    else {
        return Err((StatusCode::NOT_FOUND, "App not found".into()));
    };
    let had: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM oidc_grants WHERE account_id = $1 AND client_id = $2")
            .bind(account.account_id)
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "OIDC grant lookup failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
            })?;
    if had.is_none() {
        return Err((StatusCode::NOT_FOUND, "App not found".into()));
    }
    protocol::revoke_grants_for_account(&state.db, account.account_id, id)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "OIDC grant was not revoked");
            (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
        })?;
    let _ = sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, 'oidc.consent_revoked', 'oidc_client', $2, $3, $4::inet)",
    )
    .bind(account.account_id)
    .bind(id.to_string())
    .bind(json!({ "client_id": client_id }))
    .bind(ip.map(|i: IpAddr| i.to_string()))
    .execute(&state.db)
    .await;
    Ok(StatusCode::NO_CONTENT)
}

pub fn resume_removal_cookie() -> Cookie<'static> {
    Cookie::build(RESUME_COOKIE).path("/").build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_lists_the_code_flow_only() {
        let doc = discovery_document("https://auth.example.com");
        assert_eq!(doc["issuer"], "https://auth.example.com");
        assert_eq!(
            doc["authorization_endpoint"],
            "https://auth.example.com/oauth/authorize"
        );
        assert_eq!(doc["jwks_uri"], "https://auth.example.com/oauth/jwks");
        assert_eq!(doc["id_token_signing_alg_values_supported"][0], "ES256");
        assert_eq!(doc["code_challenge_methods_supported"][0], "S256");
        assert_eq!(doc["response_types_supported"][0], "code");
        assert!(
            doc["grant_types_supported"]
                .as_array()
                .unwrap()
                .iter()
                .all(|g| g == "authorization_code" || g == "refresh_token")
        );
    }
}
