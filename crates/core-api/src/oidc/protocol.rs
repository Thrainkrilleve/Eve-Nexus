// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Authorization code + PKCE, tokens, userinfo, revocation, and logout.

use std::net::IpAddr;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{admin::AdminError, vault::TokenVault};

use super::{
    crypto::{self, ActiveSigner},
    model::*,
};

type Tx<'a> = Transaction<'a, Postgres>;

/// A refresh token presented again this soon after it was rotated is treated as a retry,
/// not as theft. Outside this window, reuse revokes the family.
const REFRESH_GRACE_SECS: i64 = 30;

/// Used authorization codes stay this long after they expire so a late replay is still
/// recognized as reuse instead of an unknown code.
const CODE_RETENTION_DAYS: i32 = 1;

pub struct AuthorizeInput {
    pub response_type: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub state: String,
    pub nonce: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub prompt: String,
    pub response_mode: String,
    /// Empty when the client did not send max_age.
    pub max_age: String,
}

/// The signed-in pilot and when this session was created (EVE sign-in).
pub struct PilotSession {
    pub account_id: Uuid,
    pub authenticated_at: chrono::DateTime<Utc>,
}

pub enum AuthorizeOutput {
    Redirect(String),
    /// Pilot must sign in with EVE first. The cookie carries this id.
    Login(Uuid),
    /// Already signed in, but prompt=login or max_age requires a new EVE sign-in.
    Reauthenticate(Uuid),
    Reject(StatusCode, &'static str),
}

struct PromptFlags {
    none: bool,
    login: bool,
    consent: bool,
}

struct Ready {
    client: ClientRow,
    scopes: Vec<String>,
    prompt: PromptFlags,
}

fn db_status(e: sqlx::Error) -> AdminError {
    tracing::error!(error = %e, "OIDC database error");
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal error".into())
}

fn db_oauth(e: sqlx::Error) -> OAuthError {
    tracing::error!(error = %e, "OIDC database error");
    OAuthError::server()
}

fn reject(status: StatusCode, msg: &'static str) -> AuthorizeOutput {
    AuthorizeOutput::Reject(status, msg)
}

fn redirect_err(input: &AuthorizeInput, error: &str, description: &str) -> AuthorizeOutput {
    AuthorizeOutput::Redirect(error_redirect(
        &input.redirect_uri,
        error,
        description,
        &input.state,
    ))
}

fn reject_oversized(input: &AuthorizeInput) -> Option<AuthorizeOutput> {
    let too_big = input.client_id.is_empty()
        || input.client_id.len() > 200
        || input.redirect_uri.len() > 500
        || input.scope.len() > 512
        || input.state.len() > 512
        || input.nonce.len() > 256
        || input.code_challenge.len() > 128
        || input.prompt.len() > 64
        || input.response_mode.len() > 32;
    let controls =
        input.state.chars().any(|c| c.is_control()) || input.nonce.chars().any(|c| c.is_control());
    // An ID token is issued for every successful code flow. RFC 9700 requires a nonce so the
    // token cannot be replayed into a different request.
    let missing_nonce = input.nonce.is_empty();
    if too_big || controls || missing_nonce {
        Some(reject(
            StatusCode::BAD_REQUEST,
            "Sign-in request is not valid",
        ))
    } else {
        None
    }
}

fn parse_prompt(raw: &str) -> Result<PromptFlags, ()> {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.is_empty() {
        return Ok(PromptFlags {
            none: false,
            login: false,
            consent: false,
        });
    }
    if parts.contains(&"none") && parts.len() > 1 {
        return Err(());
    }
    let known = |p: &&str| matches!(*p, "none" | "login" | "consent" | "select_account");
    if parts.iter().any(|p| !known(p)) {
        return Err(());
    }
    Ok(PromptFlags {
        none: parts.contains(&"none"),
        login: parts.contains(&"login") || parts.contains(&"select_account"),
        consent: parts.contains(&"consent"),
    })
}

fn parse_max_age(raw: &str) -> Result<Option<i64>, ()> {
    if raw.is_empty() {
        return Ok(None);
    }
    let n: i64 = raw.parse().map_err(|_| ())?;
    if n < 0 { Err(()) } else { Ok(Some(n)) }
}

fn auth_is_fresh(at: chrono::DateTime<Utc>, max_age: Option<i64>) -> bool {
    match max_age {
        None => true,
        Some(seconds) => at + Duration::seconds(seconds) >= Utc::now(),
    }
}

/// Checks that are safe to send back to a registered redirect URI.
fn screen(client: &ClientRow, input: &AuthorizeInput) -> Result<Ready, AuthorizeOutput> {
    if !input.response_mode.is_empty() && input.response_mode != "query" {
        return Err(redirect_err(
            input,
            "invalid_request",
            "response_mode must be query",
        ));
    }
    if input.response_type != "code" {
        return Err(redirect_err(
            input,
            "unsupported_response_type",
            "Only the authorization code flow is supported",
        ));
    }
    if !client.enabled {
        return Err(redirect_err(
            input,
            "unauthorized_client",
            "This client is disabled",
        ));
    }
    if input.code_challenge_method != "S256" || !crypto::valid_challenge(&input.code_challenge) {
        return Err(redirect_err(
            input,
            "invalid_request",
            "PKCE S256 is required",
        ));
    }
    let scopes = match parse_scopes(&input.scope) {
        Ok(s) => s,
        Err(msg) => return Err(redirect_err(input, "invalid_scope", msg)),
    };
    if scopes
        .iter()
        .any(|s| !client.allowed_scopes.iter().any(|a| a == s))
    {
        return Err(redirect_err(
            input,
            "invalid_scope",
            "scope is not allowed for this client",
        ));
    }
    if scopes.iter().any(|s| s == "offline_access") && !client.allow_refresh {
        return Err(redirect_err(
            input,
            "invalid_scope",
            "This client does not issue refresh tokens",
        ));
    }
    let prompt = match parse_prompt(&input.prompt) {
        Ok(p) => p,
        Err(()) => {
            return Err(redirect_err(
                input,
                "invalid_request",
                "prompt is not supported",
            ));
        }
    };
    if parse_max_age(&input.max_age).is_err() {
        return Err(redirect_err(
            input,
            "invalid_request",
            "max_age must be a non-negative number of seconds",
        ));
    }
    Ok(Ready {
        client: client_clone(client),
        scopes,
        prompt,
    })
}

fn client_clone(c: &ClientRow) -> ClientRow {
    ClientRow {
        id: c.id,
        client_id: c.client_id.clone(),
        name: c.name.clone(),
        kind: c.kind.clone(),
        secret_hash: None,
        redirect_uris: c.redirect_uris.clone(),
        allowed_scopes: c.allowed_scopes.clone(),
        allow_refresh: c.allow_refresh,
        enabled: c.enabled,
        created_at: c.created_at,
        esi_categories: c.esi_categories.clone(),
    }
}

pub async fn authorize(
    db: &PgPool,
    session: Option<PilotSession>,
    input: &AuthorizeInput,
    ip: Option<IpAddr>,
) -> AuthorizeOutput {
    if let Some(out) = reject_oversized(input) {
        return out;
    }
    let client = match load_client(db, &input.client_id).await {
        Ok(Some(c)) => c,
        Ok(None) => return reject(StatusCode::BAD_REQUEST, "Unknown client"),
        Err(e) => {
            tracing::error!(error = %e, "OIDC client lookup failed");
            return reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong");
        }
    };
    if validate_redirect_uri(&input.redirect_uri).is_err()
        || !client
            .redirect_uris
            .iter()
            .any(|u| u == &input.redirect_uri)
    {
        return reject(
            StatusCode::BAD_REQUEST,
            "redirect_uri is not registered for this client",
        );
    }
    let ready = match screen(&client, input) {
        Ok(r) => r,
        Err(out) => {
            if !client.enabled {
                let _ = deny(db, None, ip, &client.id, "client_disabled").await;
            }
            return out;
        }
    };

    let max_age = match parse_max_age(&input.max_age) {
        Ok(v) => v,
        Err(()) => {
            return redirect_err(
                input,
                "invalid_request",
                "max_age must be a non-negative number of seconds",
            );
        }
    };
    let fresh = session
        .as_ref()
        .is_some_and(|s| auth_is_fresh(s.authenticated_at, max_age));
    let must_reauth = ready.prompt.login || (session.is_some() && !fresh);
    // A new login is required when there is no session, or the one we have is not fresh
    // enough. min_auth_time is "this request", so consent rejects a session from before it.
    let login_required = session.is_none() || must_reauth;
    let freshness = TxnFreshness {
        login_required,
        max_age_secs: max_age,
        min_auth_time: login_required.then(Utc::now),
    };
    let Some(session) = session else {
        if ready.prompt.none {
            return redirect_err(input, "login_required", "Sign in to Sovrel first");
        }
        return match save_txn(db, &ready, input, None, &freshness).await {
            Ok(id) => AuthorizeOutput::Login(id),
            Err(e) => {
                tracing::error!(error = %e, "OIDC transaction was not stored");
                reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong")
            }
        };
    };
    if must_reauth {
        if ready.prompt.none {
            return redirect_err(input, "login_required", "Sign in to Sovrel again");
        }
        return match save_txn(db, &ready, input, Some(session.account_id), &freshness).await {
            Ok(id) => AuthorizeOutput::Reauthenticate(id),
            Err(e) => {
                tracing::error!(error = %e, "OIDC transaction was not stored");
                reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong")
            }
        };
    }
    let account_id = session.account_id;
    let auth_time = session.authenticated_at;

    let allowed = match account_may(db, ready.client.id, account_id).await {
        Ok(v) => v,
        Err(e) => {
            tracing::error!(error = %e, "OIDC access check failed");
            return reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong");
        }
    };
    if !allowed {
        let _ = deny(db, Some(account_id), ip, &ready.client.id, "access_denied").await;
        return redirect_err(
            input,
            "access_denied",
            "You are not allowed to use this app",
        );
    }

    let granted = match grant_scopes(db, account_id, ready.client.id).await {
        Ok(g) => g,
        Err(e) => {
            tracing::error!(error = %e, "OIDC grant lookup failed");
            return reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong");
        }
    };
    let esi_agreed = match grant_esi(db, account_id, ready.client.id).await {
        Ok(g) => g,
        Err(e) => {
            tracing::error!(error = %e, "OIDC grant lookup failed");
            return reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong");
        }
    };
    let needs_consent = ready.prompt.consent
        || !granted.as_ref().is_some_and(|g| covers(g, &ready.scopes))
        || esi_needs_consent(&ready.client, esi_agreed.as_deref());
    if ready.prompt.none && needs_consent {
        return redirect_err(input, "consent_required", "Consent is required");
    }
    if needs_consent {
        return match save_txn(db, &ready, input, Some(account_id), &freshness).await {
            Ok(id) => AuthorizeOutput::Redirect(format!("/oauth/consent?txn={id}")),
            Err(e) => {
                tracing::error!(error = %e, "OIDC transaction was not stored");
                reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong")
            }
        };
    }
    match issue_code_redirect(db, &ready, input, account_id, auth_time).await {
        Ok(url) => AuthorizeOutput::Redirect(url),
        Err(e) => {
            tracing::error!(error = %e, "OIDC code was not issued");
            reject(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong")
        }
    }
}

struct TxnFreshness {
    login_required: bool,
    max_age_secs: Option<i64>,
    min_auth_time: Option<chrono::DateTime<Utc>>,
}

async fn save_txn(
    db: &PgPool,
    ready: &Ready,
    input: &AuthorizeInput,
    account_id: Option<Uuid>,
    freshness: &TxnFreshness,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    let expires = Utc::now() + Duration::minutes(TXN_TTL_MINUTES);
    sqlx::query(
        "INSERT INTO oidc_transactions
            (id, client_id, account_id, redirect_uri, scopes, state, nonce, code_challenge, prompt_consent, expires_at, login_required, max_age_secs, min_auth_time)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(ready.client.id)
    .bind(account_id)
    .bind(&input.redirect_uri)
    .bind(&ready.scopes)
    .bind(&input.state)
    .bind(&input.nonce)
    .bind(&input.code_challenge)
    .bind(ready.prompt.consent)
    .bind(expires)
    .bind(freshness.login_required)
    .bind(freshness.max_age_secs)
    .bind(freshness.min_auth_time)
    .execute(db)
    .await?;
    Ok(id)
}

async fn issue_code_redirect(
    db: &PgPool,
    ready: &Ready,
    input: &AuthorizeInput,
    account_id: Uuid,
    auth_time: chrono::DateTime<Utc>,
) -> Result<String, sqlx::Error> {
    let code = insert_code(
        db,
        NewCode {
            client_id: ready.client.id,
            account_id,
            redirect_uri: &input.redirect_uri,
            scopes: &ready.scopes,
            nonce: &input.nonce,
            challenge: &input.code_challenge,
            auth_time,
        },
    )
    .await?;
    let mut pairs = vec![("code", code.as_str())];
    if !input.state.is_empty() {
        pairs.push(("state", input.state.as_str()));
    }
    Ok(append_query(&input.redirect_uri, &pairs).unwrap_or(input.redirect_uri.clone()))
}

struct NewCode<'a> {
    client_id: Uuid,
    account_id: Uuid,
    redirect_uri: &'a str,
    scopes: &'a [String],
    nonce: &'a str,
    challenge: &'a str,
    auth_time: chrono::DateTime<Utc>,
}

async fn insert_code(db: &PgPool, code: NewCode<'_>) -> Result<String, sqlx::Error> {
    let raw = crypto::new_code();
    sqlx::query(
        "INSERT INTO oidc_auth_codes
            (code_hash, client_id, account_id, redirect_uri, scopes, nonce, code_challenge, expires_at, auth_time)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(crypto::sha256(&raw))
    .bind(code.client_id)
    .bind(code.account_id)
    .bind(code.redirect_uri)
    .bind(code.scopes)
    .bind(code.nonce)
    .bind(code.challenge)
    .bind(Utc::now() + Duration::seconds(CODE_TTL_SECS))
    .bind(code.auth_time)
    .execute(db)
    .await?;
    Ok(raw)
}

#[derive(sqlx::FromRow)]
struct TxnRow {
    id: Uuid,
    client_id: Uuid,
    #[allow(dead_code)]
    account_id: Option<Uuid>,
    redirect_uri: String,
    scopes: Vec<String>,
    state: String,
    nonce: String,
    code_challenge: String,
    prompt_consent: bool,
    #[allow(dead_code)]
    expires_at: chrono::DateTime<Utc>,
    login_required: bool,
    max_age_secs: Option<i64>,
    min_auth_time: Option<chrono::DateTime<Utc>>,
}

async fn load_txn(db: &PgPool, id: Uuid) -> Result<Option<TxnRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT id, client_id, account_id, redirect_uri, scopes, state, nonce, code_challenge,
                prompt_consent, expires_at, login_required, max_age_secs, min_auth_time
         FROM oidc_transactions WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

#[derive(Serialize)]
pub struct ScopeView {
    pub scope: String,
    pub label: &'static str,
    pub description: &'static str,
}

#[derive(Serialize)]
pub struct ConsentView {
    pub client_name: String,
    pub redirect_host: String,
    pub scopes: Vec<ScopeView>,
    /// ESI categories the app may borrow tokens for, once the pilot agrees.
    pub esi_categories: Vec<EsiCategoryView>,
    pub needs_consent: bool,
}

#[derive(Serialize)]
pub struct EsiCategoryView {
    pub key: String,
    pub label: &'static str,
    pub description: &'static str,
}

/// Labels for an app's ESI categories, in catalogue order. Unknown keys are left out.
pub fn esi_category_views(keys: &[String]) -> Vec<EsiCategoryView> {
    crate::scopes::CATEGORIES
        .iter()
        .filter(|c| keys.iter().any(|k| k == c.key))
        .map(|c| EsiCategoryView {
            key: c.key.to_string(),
            label: c.label,
            description: c.description,
        })
        .collect()
}

/// The app now declares an ESI category the pilot hasn't agreed to lend it.
pub fn esi_needs_consent(client: &ClientRow, agreed: Option<&[String]>) -> bool {
    !client.esi_categories.is_empty() && !agreed.is_some_and(|a| covers(a, &client.esi_categories))
}

pub async fn consent_view(
    db: &PgPool,
    account_id: Uuid,
    txn_id: Uuid,
) -> Result<ConsentView, AdminError> {
    let txn = open_txn(db, account_id, txn_id).await?;
    let client = load_client_by_id(db, txn.client_id)
        .await
        .map_err(db_status)?
        .ok_or_else(not_found)?;
    let granted = grant_scopes(db, account_id, client.id)
        .await
        .map_err(db_status)?;
    let esi_agreed = grant_esi(db, account_id, client.id)
        .await
        .map_err(db_status)?;
    let needs_consent = txn.prompt_consent
        || !granted.as_ref().is_some_and(|g| covers(g, &txn.scopes))
        || esi_needs_consent(&client, esi_agreed.as_deref());
    let host = UrlHost::of(&txn.redirect_uri);
    let esi_categories = esi_category_views(&client.esi_categories);
    Ok(ConsentView {
        client_name: client.name,
        redirect_host: host,
        scopes: txn
            .scopes
            .iter()
            .map(|s| {
                let (label, description) = scope_label(s);
                ScopeView {
                    scope: s.clone(),
                    label,
                    description,
                }
            })
            .collect(),
        esi_categories,
        needs_consent,
    })
}

struct UrlHost;
impl UrlHost {
    fn of(uri: &str) -> String {
        url::Url::parse(uri)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_else(|| "the app".into())
    }
}

pub async fn consent_submit(
    db: &PgPool,
    account_id: Uuid,
    txn_id: Uuid,
    approve: bool,
    ip: Option<IpAddr>,
    auth_time: chrono::DateTime<Utc>,
) -> Result<String, AdminError> {
    let txn = open_txn(db, account_id, txn_id).await?;
    let client = load_client_by_id(db, txn.client_id)
        .await
        .map_err(db_status)?
        .ok_or_else(not_found)?;
    // Re-read what the admin allows now. A redirect that was removed must not be followed.
    let redirect_ok = client.redirect_uris.iter().any(|u| u == &txn.redirect_uri);
    let scopes_ok = txn
        .scopes
        .iter()
        .all(|s| client.allowed_scopes.iter().any(|a| a == s));
    if !redirect_ok {
        let _ = delete_txn(db, txn.id).await;
        return Err((
            StatusCode::BAD_REQUEST,
            "This app's redirect URL has changed. Start again from the app.".into(),
        ));
    }
    if !client.enabled {
        let _ = deny(db, Some(account_id), ip, &client.id, "client_disabled").await;
        let _ = delete_txn(db, txn.id).await;
        return Ok(error_redirect(
            &txn.redirect_uri,
            "unauthorized_client",
            "This client is disabled",
            &txn.state,
        ));
    }
    if !scopes_ok {
        let _ = delete_txn(db, txn.id).await;
        return Ok(error_redirect(
            &txn.redirect_uri,
            "invalid_scope",
            "This app is no longer allowed those scopes",
            &txn.state,
        ));
    }
    if !session_meets_freshness(&txn, auth_time) {
        let _ = delete_txn(db, txn.id).await;
        return Ok(error_redirect(
            &txn.redirect_uri,
            "login_required",
            "Sign in to Sovrel again",
            &txn.state,
        ));
    }
    if !account_may(db, client.id, account_id)
        .await
        .map_err(db_status)?
    {
        let _ = deny(db, Some(account_id), ip, &client.id, "access_denied").await;
        let _ = delete_txn(db, txn.id).await;
        return Ok(error_redirect(
            &txn.redirect_uri,
            "access_denied",
            "You are not allowed to use this app",
            &txn.state,
        ));
    }
    if !approve {
        let _ = delete_txn(db, txn.id).await;
        let _ = audit(
            db,
            Some(account_id),
            ip,
            "oidc.consent_denied",
            &client.id.to_string(),
            json!({ "client_id": client.client_id }),
        )
        .await;
        return Ok(error_redirect(
            &txn.redirect_uri,
            "access_denied",
            "Sign-in was cancelled",
            &txn.state,
        ));
    }
    let mut tx = db.begin().await.map_err(db_status)?;
    sqlx::query(
        "INSERT INTO oidc_grants (account_id, client_id, scopes, esi_categories)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account_id, client_id) DO UPDATE
         SET scopes = (
                SELECT COALESCE(ARRAY_AGG(DISTINCT s ORDER BY s), '{}')
                FROM unnest(oidc_grants.scopes || EXCLUDED.scopes) AS s
             ),
             esi_categories = EXCLUDED.esi_categories,
             granted_at = NOW()",
    )
    .bind(account_id)
    .bind(client.id)
    .bind(&txn.scopes)
    .bind(&client.esi_categories)
    .execute(&mut *tx)
    .await
    .map_err(db_status)?;
    audit(
        &mut *tx,
        Some(account_id),
        ip,
        "oidc.consent_granted",
        &client.id.to_string(),
        json!({
            "client_id": client.client_id,
            "scopes": txn.scopes,
            "esi_categories": client.esi_categories,
        }),
    )
    .await
    .map_err(db_status)?;
    sqlx::query("DELETE FROM oidc_transactions WHERE id = $1")
        .bind(txn.id)
        .execute(&mut *tx)
        .await
        .map_err(db_status)?;
    tx.commit().await.map_err(db_status)?;
    let code = insert_code(
        db,
        NewCode {
            client_id: client.id,
            account_id,
            redirect_uri: &txn.redirect_uri,
            scopes: &txn.scopes,
            nonce: &txn.nonce,
            challenge: &txn.code_challenge,
            auth_time,
        },
    )
    .await
    .map_err(db_status)?;
    let mut pairs = vec![("code", code.as_str())];
    if !txn.state.is_empty() {
        pairs.push(("state", txn.state.as_str()));
    }
    Ok(append_query(&txn.redirect_uri, &pairs).unwrap_or(txn.redirect_uri))
}

async fn open_txn(db: &PgPool, account_id: Uuid, txn_id: Uuid) -> Result<TxnRow, AdminError> {
    // First viewer binds the request. A second account cannot approve it.
    let bound = sqlx::query(
        "UPDATE oidc_transactions SET account_id = $2
         WHERE id = $1 AND expires_at > NOW() AND (account_id IS NULL OR account_id = $2)",
    )
    .bind(txn_id)
    .bind(account_id)
    .execute(db)
    .await
    .map_err(db_status)?;
    if bound.rows_affected() == 0 {
        return Err(not_found());
    }
    load_txn(db, txn_id)
        .await
        .map_err(db_status)?
        .ok_or_else(not_found)
}

/// `prompt=login` and a failed `max_age` are stored on the transaction and checked again
/// here, against the session that is approving. `max_age` of 0 means "a new login for this
/// request": the zero-second window would also reject the login that just happened, so that
/// case is the `min_auth_time` floor alone.
fn session_meets_freshness(txn: &TxnRow, auth_time: chrono::DateTime<Utc>) -> bool {
    if txn.login_required {
        let floor = txn.min_auth_time.unwrap_or(auth_time);
        if auth_time < floor {
            return false;
        }
    }
    if let Some(seconds) = txn.max_age_secs.filter(|s| *s > 0) {
        return auth_is_fresh(auth_time, Some(seconds));
    }
    true
}

fn not_found() -> AdminError {
    (StatusCode::NOT_FOUND, "Sign-in request not found".into())
}

async fn delete_txn(db: &PgPool, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM oidc_transactions WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub id_token: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

#[derive(Default)]
pub struct TokenInput {
    pub grant_type: String,
    pub code: String,
    pub redirect_uri: String,
    pub code_verifier: String,
    pub refresh_token: String,
    pub client_id: String,
    pub client_secret: String,
    pub scope: String,
}

pub fn parse_form(body: &[u8]) -> TokenInput {
    let mut form = TokenInput::default();
    for (k, v) in url::form_urlencoded::parse(body) {
        match k.as_ref() {
            "grant_type" => form.grant_type = v.into_owned(),
            "code" => form.code = v.into_owned(),
            "redirect_uri" => form.redirect_uri = v.into_owned(),
            "code_verifier" => form.code_verifier = v.into_owned(),
            "refresh_token" => form.refresh_token = v.into_owned(),
            "client_id" => form.client_id = v.into_owned(),
            "client_secret" => form.client_secret = v.into_owned(),
            "scope" => form.scope = v.into_owned(),
            _ => {}
        }
    }
    form
}

pub fn apply_basic(header: Option<&str>, form: &mut TokenInput) -> Result<(), OAuthError> {
    let Some(header) = header else {
        return Ok(());
    };
    let Some(rest) = scheme_value(header, "basic") else {
        return Err(OAuthError::invalid_client(
            "Client authentication is not valid",
        ));
    };
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, rest.trim())
        .or_else(|_| {
            base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD_NO_PAD,
                rest.trim(),
            )
        })
        .map_err(|_| OAuthError::invalid_client("Client authentication is not valid"))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| OAuthError::invalid_client("Client authentication is not valid"))?;
    let (id, secret) = text.split_once(':').ok_or(OAuthError::invalid_client(
        "Client authentication is not valid",
    ))?;
    let id = pct_decode(id)?;
    let secret = pct_decode(secret)?;
    if !form.client_id.is_empty() && form.client_id != id {
        return Err(OAuthError::invalid_client(
            "Client authentication does not match",
        ));
    }
    if !form.client_secret.is_empty() && form.client_secret != secret {
        return Err(OAuthError::invalid_client(
            "Client authentication does not match",
        ));
    }
    form.client_id = id;
    form.client_secret = secret;
    Ok(())
}

/// `Basic` / `Bearer` matched without case sensitivity. The rest is the credential.
pub fn scheme_value<'a>(header: &'a str, scheme: &str) -> Option<&'a str> {
    let (got, rest) = header.split_once(|c: char| c.is_whitespace())?;
    got.eq_ignore_ascii_case(scheme).then_some(rest.trim())
}

fn pct_decode(s: &str) -> Result<String, OAuthError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let h = hex_val(bytes[i + 1]).ok_or(OAuthError::invalid_client(
                    "Client authentication is not valid",
                ))?;
                let l = hex_val(bytes[i + 2]).ok_or(OAuthError::invalid_client(
                    "Client authentication is not valid",
                ))?;
                out.push((h << 4) | l);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out)
        .map_err(|_| OAuthError::invalid_client("Client authentication is not valid"))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn argon2_ok(result: Result<bool, ()>) -> Result<bool, OAuthError> {
    result.map_err(|()| OAuthError::temporarily_unavailable())
}

pub async fn issue_token(
    db: &PgPool,
    vault: &TokenVault,
    issuer: &str,
    input: &TokenInput,
    ip: Option<IpAddr>,
) -> Result<TokenResponse, OAuthError> {
    if input.client_id.len() > 200 || input.client_secret.len() > 256 {
        return Err(OAuthError::invalid_client(
            "Client authentication is not valid",
        ));
    }
    match input.grant_type.as_str() {
        "authorization_code" => exchange_code(db, vault, issuer, input, ip).await,
        "refresh_token" => exchange_refresh(db, vault, issuer, input, ip).await,
        "" => Err(OAuthError::invalid_request("grant_type is required")),
        _ => Err(OAuthError::new(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "Only authorization_code and refresh_token are supported",
        )),
    }
}

pub(super) async fn authenticate(
    db: &PgPool,
    client_id: &str,
    secret: &str,
    ip: Option<IpAddr>,
) -> Result<ClientRow, OAuthError> {
    if client_id.is_empty() {
        return Err(OAuthError::invalid_client(
            "Client authentication is required",
        ));
    }
    let Some(client) = load_client(db, client_id).await.map_err(db_oauth)? else {
        // Same Argon2 work as a real secret, so a missing client is not faster.
        argon2_ok(crypto::check_secret(secret.to_string(), None).await)?;
        let _ = deny(db, None, ip, &Uuid::nil(), "invalid_client").await;
        return Err(OAuthError::invalid_client("Client authentication failed"));
    };
    let ok = match client.kind.as_str() {
        "public" if secret.is_empty() => true,
        "confidential" if !secret.is_empty() => {
            argon2_ok(crypto::check_secret(secret.to_string(), client.secret_hash.clone()).await)?
        }
        "public" => {
            argon2_ok(crypto::check_secret(secret.to_string(), None).await)?;
            false
        }
        _ => false,
    };
    if ok {
        Ok(client)
    } else {
        let _ = deny(db, None, ip, &client.id, "invalid_client").await;
        Err(OAuthError::invalid_client("Client authentication failed"))
    }
}

#[derive(sqlx::FromRow)]
struct CodeRow {
    client_id: Uuid,
    account_id: Uuid,
    redirect_uri: String,
    scopes: Vec<String>,
    nonce: String,
    code_challenge: String,
    expires_at: chrono::DateTime<Utc>,
    used_at: Option<chrono::DateTime<Utc>>,
    family_id: Option<Uuid>,
    auth_time: chrono::DateTime<Utc>,
}

async fn exchange_code(
    db: &PgPool,
    vault: &TokenVault,
    issuer: &str,
    input: &TokenInput,
    ip: Option<IpAddr>,
) -> Result<TokenResponse, OAuthError> {
    if input.code.len() > 512 || input.code_verifier.len() > 200 || input.redirect_uri.len() > 500 {
        return Err(OAuthError::invalid_grant("Authorization code is not valid"));
    }
    let client = authenticate(db, &input.client_id, &input.client_secret, ip).await?;
    if !client.enabled {
        let _ = deny(db, None, ip, &client.id, "client_disabled").await;
        return Err(OAuthError::unauthorized_client());
    }
    let signer = crypto::ensure_signer(db, vault).await.map_err(|e| {
        tracing::error!(error = ?e, "OIDC signing key is unavailable");
        OAuthError::server()
    })?;
    let hash = crypto::sha256(&input.code);
    let mut tx = db.begin().await.map_err(db_oauth)?;
    let row: Option<CodeRow> = sqlx::query_as(
        "SELECT client_id, account_id, redirect_uri, scopes, nonce, code_challenge, expires_at, used_at, family_id, auth_time
         FROM oidc_auth_codes WHERE code_hash = $1 FOR UPDATE",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_oauth)?;
    let Some(row) = row else {
        let _ = tx.rollback().await;
        let _ = deny(db, None, ip, &client.id, "invalid_code").await;
        return Err(OAuthError::invalid_grant("Authorization code is not valid"));
    };
    if row.client_id != client.id {
        let _ = tx.rollback().await;
        let _ = deny(
            db,
            Some(row.account_id),
            ip,
            &client.id,
            "code_client_mismatch",
        )
        .await;
        return Err(OAuthError::invalid_grant("Authorization code is not valid"));
    }
    if row.used_at.is_some() {
        if let Some(family) = row.family_id {
            revoke_family(&mut tx, family).await.map_err(db_oauth)?;
        }
        deny_tx(&mut tx, Some(row.account_id), ip, &client.id, "code_reused")
            .await
            .map_err(db_oauth)?;
        tx.commit().await.map_err(db_oauth)?;
        return Err(OAuthError::invalid_grant(
            "Authorization code was already used",
        ));
    }
    if row.expires_at <= Utc::now() {
        return burn_code(
            tx,
            &hash,
            ip,
            &client.id,
            row.account_id,
            "expired",
            "Authorization code has expired",
        )
        .await;
    }
    if row.redirect_uri != input.redirect_uri {
        return burn_code(
            tx,
            &hash,
            ip,
            &client.id,
            row.account_id,
            "redirect_mismatch",
            "redirect_uri does not match",
        )
        .await;
    }
    let challenge = crypto::s256_challenge(&input.code_verifier);
    if !crypto::valid_verifier(&input.code_verifier)
        || !crypto::ct_eq(&challenge, &row.code_challenge)
    {
        return burn_code(
            tx,
            &hash,
            ip,
            &client.id,
            row.account_id,
            "bad_verifier",
            "PKCE verification failed",
        )
        .await;
    }
    // Same connection as this transaction. A pool checkout here would take a second
    // connection while this one is held and can stall the pool.
    if !scopes_still_allowed(&client, &row.scopes)
        || !grant_scopes(&mut *tx, row.account_id, client.id)
            .await
            .map_err(db_oauth)?
            .as_ref()
            .is_some_and(|g| covers(g, &row.scopes))
    {
        return burn_code(
            tx,
            &hash,
            ip,
            &client.id,
            row.account_id,
            "consent_missing",
            "Consent is no longer valid",
        )
        .await;
    }
    if !account_may(&mut *tx, client.id, row.account_id)
        .await
        .map_err(db_oauth)?
    {
        return burn_code(
            tx,
            &hash,
            ip,
            &client.id,
            row.account_id,
            "access_denied",
            "Access is no longer allowed",
        )
        .await;
    }
    let family = Uuid::new_v4();
    let nonce = if row.nonce.is_empty() {
        None
    } else {
        Some(row.nonce.as_str())
    };
    let tokens = mint(
        &mut tx,
        MintReq {
            signer: &signer,
            issuer,
            client: &client,
            account: row.account_id,
            scopes: &row.scopes,
            nonce,
            family,
            auth_time: row.auth_time,
        },
    )
    .await?;
    sqlx::query("UPDATE oidc_auth_codes SET used_at = NOW(), family_id = $2 WHERE code_hash = $1")
        .bind(&hash)
        .bind(family)
        .execute(&mut *tx)
        .await
        .map_err(db_oauth)?;
    tx.commit().await.map_err(db_oauth)?;
    Ok(tokens)
}

async fn burn_code(
    mut tx: Tx<'_>,
    hash: &[u8],
    ip: Option<IpAddr>,
    client_id: &Uuid,
    account_id: Uuid,
    reason: &'static str,
    description: &'static str,
) -> Result<TokenResponse, OAuthError> {
    sqlx::query("UPDATE oidc_auth_codes SET used_at = NOW() WHERE code_hash = $1")
        .bind(hash)
        .execute(&mut *tx)
        .await
        .map_err(db_oauth)?;
    deny_tx(&mut tx, Some(account_id), ip, client_id, reason)
        .await
        .map_err(db_oauth)?;
    tx.commit().await.map_err(db_oauth)?;
    Err(OAuthError::invalid_grant(description))
}

#[derive(sqlx::FromRow)]
struct RefreshRow {
    id: Uuid,
    family_id: Uuid,
    client_id: Uuid,
    account_id: Uuid,
    scopes: Vec<String>,
    expires_at: chrono::DateTime<Utc>,
    rotated_at: Option<chrono::DateTime<Utc>>,
    revoked_at: Option<chrono::DateTime<Utc>>,
    grace_used_at: Option<chrono::DateTime<Utc>>,
    auth_time: chrono::DateTime<Utc>,
}

async fn exchange_refresh(
    db: &PgPool,
    vault: &TokenVault,
    issuer: &str,
    input: &TokenInput,
    ip: Option<IpAddr>,
) -> Result<TokenResponse, OAuthError> {
    if input.refresh_token.len() > 512 {
        return Err(OAuthError::invalid_grant("Refresh token is not valid"));
    }
    let client = authenticate(db, &input.client_id, &input.client_secret, ip).await?;
    let signer = crypto::ensure_signer(db, vault).await.map_err(|e| {
        tracing::error!(error = ?e, "OIDC signing key is unavailable");
        OAuthError::server()
    })?;
    let hash = crypto::sha256(&input.refresh_token);
    let mut tx = db.begin().await.map_err(db_oauth)?;
    let row: Option<RefreshRow> = sqlx::query_as(
        "SELECT id, family_id, client_id, account_id, scopes, expires_at, rotated_at, revoked_at, grace_used_at, auth_time
         FROM oidc_refresh_tokens WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_oauth)?;
    let Some(row) = row else {
        let _ = tx.rollback().await;
        let _ = deny(db, None, ip, &client.id, "invalid_refresh").await;
        return Err(OAuthError::invalid_grant("Refresh token is not valid"));
    };
    if row.client_id != client.id {
        let _ = tx.rollback().await;
        let _ = deny(
            db,
            Some(row.account_id),
            ip,
            &client.id,
            "refresh_client_mismatch",
        )
        .await;
        return Err(OAuthError::invalid_grant("Refresh token is not valid"));
    }
    if row.expires_at <= Utc::now() {
        // Expired before any grace retry. A rotated token past its lifetime cannot mint.
        let _ = tx.rollback().await;
        let _ = deny(db, Some(row.account_id), ip, &client.id, "expired").await;
        return Err(OAuthError::invalid_grant("Refresh token has expired"));
    }
    if row.rotated_at.is_some() || row.revoked_at.is_some() {
        // One retry of the token just rotated, inside the grace window, gets a fresh pair
        // and does not kill the family. A second retry, or reuse after the window, does.
        let in_grace = row.revoked_at.is_none()
            && row.grace_used_at.is_none()
            && row
                .rotated_at
                .is_some_and(|at| Utc::now() - at < Duration::seconds(REFRESH_GRACE_SECS));
        if in_grace {
            // Same access check as a normal refresh, on this connection.
            let allowed = grant_scopes(&mut *tx, row.account_id, client.id)
                .await
                .map_err(db_oauth)?;
            let still_ok = client.enabled
                && allowed.as_ref().is_some_and(|g| covers(g, &row.scopes))
                && account_may(&mut *tx, client.id, row.account_id)
                    .await
                    .map_err(db_oauth)?;
            if !still_ok {
                let reason = if !client.enabled {
                    "client_disabled"
                } else {
                    "access_denied"
                };
                revoke_family(&mut tx, row.family_id)
                    .await
                    .map_err(db_oauth)?;
                deny_tx(&mut tx, Some(row.account_id), ip, &client.id, reason)
                    .await
                    .map_err(db_oauth)?;
                tx.commit().await.map_err(db_oauth)?;
                return Err(if client.enabled {
                    OAuthError::invalid_grant("Access is no longer allowed")
                } else {
                    OAuthError::unauthorized_client()
                });
            }
            sqlx::query("UPDATE oidc_refresh_tokens SET grace_used_at = NOW() WHERE id = $1")
                .bind(row.id)
                .execute(&mut *tx)
                .await
                .map_err(db_oauth)?;
            let tokens = mint(
                &mut tx,
                MintReq {
                    signer: &signer,
                    issuer,
                    client: &client,
                    account: row.account_id,
                    scopes: &row.scopes,
                    nonce: None,
                    family: row.family_id,
                    auth_time: row.auth_time,
                },
            )
            .await?;
            tx.commit().await.map_err(db_oauth)?;
            return Ok(tokens);
        }
        revoke_family(&mut tx, row.family_id)
            .await
            .map_err(db_oauth)?;
        deny_tx(
            &mut tx,
            Some(row.account_id),
            ip,
            &client.id,
            "refresh_reused",
        )
        .await
        .map_err(db_oauth)?;
        tx.commit().await.map_err(db_oauth)?;
        return Err(OAuthError::invalid_grant("Refresh token was already used"));
    }
    let narrowed = match narrow_scopes(&client, &row.scopes, &input.scope) {
        Ok(s) => s,
        Err(e) => {
            // A bad scope request does not revoke the family. The token is still good.
            let _ = tx.rollback().await;
            let _ = deny(db, Some(row.account_id), ip, &client.id, "invalid_scope").await;
            return Err(e);
        }
    };
    // Same connection as this transaction (see the code exchange).
    let allowed = grant_scopes(&mut *tx, row.account_id, client.id)
        .await
        .map_err(db_oauth)?;
    let still_ok = client.enabled
        && allowed.as_ref().is_some_and(|g| covers(g, &narrowed))
        && account_may(&mut *tx, client.id, row.account_id)
            .await
            .map_err(db_oauth)?;
    if !still_ok {
        let reason = if !client.enabled {
            "client_disabled"
        } else {
            "access_denied"
        };
        revoke_family(&mut tx, row.family_id)
            .await
            .map_err(db_oauth)?;
        deny_tx(&mut tx, Some(row.account_id), ip, &client.id, reason)
            .await
            .map_err(db_oauth)?;
        tx.commit().await.map_err(db_oauth)?;
        return Err(if client.enabled {
            OAuthError::invalid_grant("Access is no longer allowed")
        } else {
            OAuthError::unauthorized_client()
        });
    }
    sqlx::query("UPDATE oidc_refresh_tokens SET rotated_at = NOW() WHERE id = $1")
        .bind(row.id)
        .execute(&mut *tx)
        .await
        .map_err(db_oauth)?;
    let tokens = mint(
        &mut tx,
        MintReq {
            signer: &signer,
            issuer,
            client: &client,
            account: row.account_id,
            scopes: &narrowed,
            nonce: None,
            family: row.family_id,
            auth_time: row.auth_time,
        },
    )
    .await?;
    tx.commit().await.map_err(db_oauth)?;
    Ok(tokens)
}

fn narrow_scopes(
    client: &ClientRow,
    stored: &[String],
    requested: &str,
) -> Result<Vec<String>, OAuthError> {
    let base: Vec<String> = canonical(stored)
        .into_iter()
        .filter(|s| client.allowed_scopes.iter().any(|a| a == s))
        .collect();
    if !base.iter().any(|s| s == "openid") {
        return Err(OAuthError::invalid_grant("Access is no longer allowed"));
    }
    if requested.is_empty() {
        return Ok(base);
    }
    let asked = parse_scopes(requested).map_err(OAuthError::invalid_scope)?;
    if !covers(&base, &asked) {
        return Err(OAuthError::invalid_scope(
            "scope is wider than the original grant",
        ));
    }
    Ok(asked)
}

fn scopes_still_allowed(client: &ClientRow, scopes: &[String]) -> bool {
    scopes
        .iter()
        .all(|s| client.allowed_scopes.iter().any(|a| a == s))
}

struct Identity {
    account: Uuid,
    name: Option<String>,
    character_id: Option<i64>,
    corporation_id: Option<i64>,
    corporation_name: Option<String>,
    alliance_id: Option<i64>,
    alliance_name: Option<String>,
    groups: Vec<String>,
    state: Option<String>,
}

async fn load_identity(tx: &mut Tx<'_>, account: Uuid) -> Result<Identity, sqlx::Error> {
    let row: Option<IdentityRow> = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.corporation_id, c.alliance_id,
                corp.name AS corporation_name, ally.name AS alliance_name, s.slug AS state_slug
         FROM accounts a
         LEFT JOIN characters c ON c.account_id = a.id AND c.is_main
         LEFT JOIN eve_entity_names corp ON corp.id = c.corporation_id AND corp.category = 'corporation'
         LEFT JOIN eve_entity_names ally ON ally.id = c.alliance_id AND ally.category = 'alliance'
         LEFT JOIN states s ON s.id = a.state_id
         WHERE a.id = $1",
    )
    .bind(account)
    .fetch_optional(&mut **tx)
    .await?;
    let groups: Vec<String> = sqlx::query_scalar(
        "SELECT g.slug FROM groups g
         JOIN group_memberships m ON m.group_id = g.id
         WHERE m.account_id = $1
         ORDER BY g.slug",
    )
    .bind(account)
    .fetch_all(&mut **tx)
    .await?;
    let row = row.unwrap_or(IdentityRow {
        character_id: None,
        character_name: None,
        corporation_id: None,
        alliance_id: None,
        corporation_name: None,
        alliance_name: None,
        state_slug: None,
    });
    Ok(Identity {
        account,
        name: row.character_name,
        character_id: row.character_id,
        corporation_id: row.corporation_id,
        corporation_name: row.corporation_name,
        alliance_id: row.alliance_id,
        alliance_name: row.alliance_name,
        groups,
        state: row.state_slug,
    })
}

#[derive(Default, sqlx::FromRow)]
struct IdentityRow {
    character_id: Option<i64>,
    character_name: Option<String>,
    corporation_id: Option<i64>,
    alliance_id: Option<i64>,
    corporation_name: Option<String>,
    alliance_name: Option<String>,
    state_slug: Option<String>,
}

fn insert_some(map: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(v) = value {
        map.insert(key.to_string(), v.into());
    }
}

fn claim_set(id: &Identity, scopes: &[String]) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("sub".into(), json!(id.account.to_string()));
    // Tokens are only issued, and userinfo only answers, while the app's access rules
    // (State, groups, blacklist) let the pilot in. Apps that want a gate claim can read this.
    m.insert("app_access".into(), json!(true));
    if scopes.iter().any(|s| s == "profile") {
        insert_some(&mut m, "name", id.name.clone());
        insert_some(&mut m, "preferred_username", id.name.clone());
        insert_some(&mut m, "eve_character_id", id.character_id);
        // The same main character under the names Alliance Auth's plugins use.
        insert_some(&mut m, "character_id", id.character_id);
        insert_some(&mut m, "character_name", id.name.clone());
        insert_some(&mut m, "corporation_id", id.corporation_id);
        insert_some(&mut m, "corporation_name", id.corporation_name.clone());
        insert_some(&mut m, "alliance_id", id.alliance_id);
        insert_some(&mut m, "alliance_name", id.alliance_name.clone());
    }
    if scopes.iter().any(|s| s == "groups") {
        m.insert("groups".into(), json!(id.groups));
        insert_some(&mut m, "state", id.state.clone());
    }
    if scopes.iter().any(|s| s == "eve") {
        let mut eve = Map::new();
        insert_some(&mut eve, "character_id", id.character_id);
        insert_some(&mut eve, "character_name", id.name.clone());
        insert_some(&mut eve, "corporation_id", id.corporation_id);
        insert_some(&mut eve, "corporation_name", id.corporation_name.clone());
        insert_some(&mut eve, "alliance_id", id.alliance_id);
        insert_some(&mut eve, "alliance_name", id.alliance_name.clone());
        m.insert("eve".into(), Value::Object(eve));
    }
    m
}

struct MintReq<'a> {
    signer: &'a ActiveSigner,
    issuer: &'a str,
    client: &'a ClientRow,
    account: Uuid,
    scopes: &'a [String],
    nonce: Option<&'a str>,
    family: Uuid,
    auth_time: chrono::DateTime<Utc>,
}

async fn mint(tx: &mut Tx<'_>, req: MintReq<'_>) -> Result<TokenResponse, OAuthError> {
    let MintReq {
        signer,
        issuer,
        client,
        account,
        scopes,
        nonce,
        family,
        auth_time,
    } = req;
    let identity = load_identity(tx, account).await.map_err(db_oauth)?;
    let access = crypto::new_access_token();
    let refresh = if client.allow_refresh && scopes.iter().any(|s| s == "offline_access") {
        Some(crypto::new_refresh_token())
    } else {
        None
    };
    let now = Utc::now().timestamp();
    let mut claims = claim_set(&identity, scopes);
    claims.insert("iss".into(), json!(issuer));
    claims.insert("aud".into(), json!(client.client_id));
    claims.insert("iat".into(), json!(now));
    claims.insert("exp".into(), json!(now + ID_TOKEN_TTL_SECS));
    claims.insert("at_hash".into(), json!(crypto::at_hash(&access)));
    claims.insert("auth_time".into(), json!(auth_time.timestamp()));
    claims.insert("jti".into(), json!(Uuid::new_v4().to_string()));
    claims.insert("azp".into(), json!(client.client_id));
    if let Some(nonce) = nonce {
        claims.insert("nonce".into(), json!(nonce));
    }
    let id_token = crypto::sign_jwt(signer, &Value::Object(claims)).map_err(|e| {
        tracing::error!(error = %e, "OIDC ID token was not signed");
        OAuthError::server()
    })?;
    let access_exp = Utc::now() + Duration::seconds(ACCESS_TTL_SECS);
    sqlx::query(
        "INSERT INTO oidc_access_tokens (token_hash, client_id, account_id, scopes, family_id, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(crypto::sha256(&access))
    .bind(client.id)
    .bind(account)
    .bind(scopes)
    .bind(family)
    .bind(access_exp)
    .execute(&mut **tx)
    .await
    .map_err(db_oauth)?;
    if let Some(raw) = &refresh {
        sqlx::query(
            "INSERT INTO oidc_refresh_tokens
                (family_id, token_hash, client_id, account_id, scopes, expires_at, auth_time)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(family)
        .bind(crypto::sha256(raw))
        .bind(client.id)
        .bind(account)
        .bind(scopes)
        .bind(Utc::now() + Duration::days(REFRESH_TTL_DAYS))
        .bind(auth_time)
        .execute(&mut **tx)
        .await
        .map_err(db_oauth)?;
    }
    Ok(TokenResponse {
        access_token: access,
        token_type: "Bearer",
        expires_in: ACCESS_TTL_SECS,
        id_token,
        scope: scope_list(scopes),
        refresh_token: refresh,
    })
}

#[derive(sqlx::FromRow)]
struct AccessRow {
    client_id: Uuid,
    account_id: Uuid,
    scopes: Vec<String>,
    expires_at: chrono::DateTime<Utc>,
    revoked_at: Option<chrono::DateTime<Utc>>,
}

pub async fn userinfo(db: &PgPool, raw: &str) -> Result<Map<String, Value>, OAuthError> {
    let grant = check_access_token(db, raw).await?;
    let mut tx = db.begin().await.map_err(db_oauth)?;
    let identity = load_identity(&mut tx, grant.account_id)
        .await
        .map_err(db_oauth)?;
    tx.commit().await.map_err(db_oauth)?;
    let mut claims = claim_set(&identity, &grant.scopes);
    if grant.scopes.iter().any(|s| s == "characters") {
        let characters = super::read_api::load_characters(db, grant.account_id, false)
            .await
            .map_err(db_oauth)?;
        claims.insert("characters".into(), characters_claim(&characters));
    }
    Ok(claims)
}

/// Every character on the account, flat, in the shape Alliance Auth's plugins use.
fn characters_claim(characters: &[super::read_api::Character]) -> Value {
    Value::Array(
        characters
            .iter()
            .map(|c| {
                let mut o = Map::new();
                o.insert("character_id".into(), json!(c.character_id));
                o.insert("character_name".into(), json!(c.name));
                o.insert("is_main".into(), json!(c.is_main));
                if let Some(corp) = &c.corporation {
                    o.insert("corporation_id".into(), json!(corp.id));
                    insert_some(&mut o, "corporation_name", corp.name.clone());
                }
                if let Some(ally) = &c.alliance {
                    o.insert("alliance_id".into(), json!(ally.id));
                    insert_some(&mut o, "alliance_name", ally.name.clone());
                }
                Value::Object(o)
            })
            .collect(),
    )
}

/// What a valid access token allows: whose data, and which scopes.
#[derive(Debug, Clone)]
pub struct AccessGrant {
    pub account_id: Uuid,
    pub scopes: Vec<String>,
}

/// Checks a raw bearer access token the same way on every use: it exists, isn't revoked or
/// expired, the client is enabled and still allows the scopes, the pilot's consent still
/// covers them, and the account may still use the client (State, group, blacklist). A token
/// that fails the later checks is revoked on the spot.
pub async fn check_access_token(db: &PgPool, raw: &str) -> Result<AccessGrant, OAuthError> {
    if raw.is_empty() || raw.len() > 512 || raw.chars().any(|c| c.is_whitespace()) {
        return Err(OAuthError::invalid_token("Access token is not valid"));
    }
    let hash = crypto::sha256(raw);
    let row: Option<AccessRow> = sqlx::query_as(
        "SELECT client_id, account_id, scopes, expires_at, revoked_at
         FROM oidc_access_tokens WHERE token_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(db)
    .await
    .map_err(db_oauth)?;
    let Some(row) = row else {
        return Err(OAuthError::invalid_token("Access token is not valid"));
    };
    if row.revoked_at.is_some() || row.expires_at <= Utc::now() {
        return Err(OAuthError::invalid_token("Access token is not valid"));
    }
    let client = load_client_by_id(db, row.client_id)
        .await
        .map_err(db_oauth)?;
    let ok = client
        .as_ref()
        .is_some_and(|c| c.enabled && scopes_still_allowed(c, &row.scopes))
        && grant_scopes(db, row.account_id, row.client_id)
            .await
            .map_err(db_oauth)?
            .as_ref()
            .is_some_and(|g| covers(g, &row.scopes))
        && account_may(db, row.client_id, row.account_id)
            .await
            .map_err(db_oauth)?;
    if !ok {
        sqlx::query("UPDATE oidc_access_tokens SET revoked_at = NOW() WHERE token_hash = $1")
            .bind(&hash)
            .execute(db)
            .await
            .map_err(db_oauth)?;
        let _ = deny(
            db,
            Some(row.account_id),
            None,
            &row.client_id,
            "access_denied",
        )
        .await;
        return Err(OAuthError::invalid_token("Access token is not valid"));
    }
    Ok(AccessGrant {
        account_id: row.account_id,
        scopes: row.scopes,
    })
}

/// `token` is the raw token. `hint` is `access_token` or `refresh_token` (anything else tries access first).
pub async fn revoke_token(
    db: &PgPool,
    client_id: &str,
    secret: &str,
    token: &str,
    hint: &str,
    ip: Option<IpAddr>,
) -> Result<(), OAuthError> {
    if token.is_empty() || token.len() > 512 {
        return Ok(());
    }
    let client = authenticate(db, client_id, secret, ip).await?;
    let hash = crypto::sha256(token);
    let refresh_first = hint == "refresh_token";
    if refresh_first {
        if try_revoke_refresh(db, &client, &hash, ip).await? {
            return Ok(());
        }
        let _ = try_revoke_access(db, &client, &hash, ip).await?;
    } else {
        if try_revoke_access(db, &client, &hash, ip).await? {
            return Ok(());
        }
        let _ = try_revoke_refresh(db, &client, &hash, ip).await?;
    }
    Ok(())
}

async fn try_revoke_access(
    db: &PgPool,
    client: &ClientRow,
    hash: &[u8],
    ip: Option<IpAddr>,
) -> Result<bool, OAuthError> {
    let found: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT client_id, account_id FROM oidc_access_tokens WHERE token_hash = $1",
    )
    .bind(hash)
    .fetch_optional(db)
    .await
    .map_err(db_oauth)?;
    let Some((owner, account)) = found else {
        return Ok(false);
    };
    if owner != client.id {
        let _ = deny(db, Some(account), ip, &client.id, "revoke_client_mismatch").await;
        return Ok(true);
    }
    sqlx::query(
        "UPDATE oidc_access_tokens SET revoked_at = COALESCE(revoked_at, NOW())
         WHERE token_hash = $1 AND client_id = $2",
    )
    .bind(hash)
    .bind(client.id)
    .execute(db)
    .await
    .map_err(db_oauth)?;
    let _ = audit(
        db,
        Some(account),
        ip,
        "oidc.token_revoked",
        &client.id.to_string(),
        json!({ "client_id": client.client_id, "kind": "access_token" }),
    )
    .await;
    Ok(true)
}

async fn try_revoke_refresh(
    db: &PgPool,
    client: &ClientRow,
    hash: &[u8],
    ip: Option<IpAddr>,
) -> Result<bool, OAuthError> {
    let row: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT family_id, client_id, account_id FROM oidc_refresh_tokens WHERE token_hash = $1",
    )
    .bind(hash)
    .fetch_optional(db)
    .await
    .map_err(db_oauth)?;
    let Some((family, owner, account)) = row else {
        return Ok(false);
    };
    if owner != client.id {
        let _ = deny(db, Some(account), ip, &client.id, "revoke_client_mismatch").await;
        return Ok(true);
    }
    let mut tx = db.begin().await.map_err(db_oauth)?;
    revoke_family(&mut tx, family).await.map_err(db_oauth)?;
    audit(
        &mut *tx,
        Some(account),
        ip,
        "oidc.token_revoked",
        &client.id.to_string(),
        json!({ "client_id": client.client_id, "kind": "refresh_token" }),
    )
    .await
    .map_err(db_oauth)?;
    tx.commit().await.map_err(db_oauth)?;
    Ok(true)
}

pub async fn revoke_grants_for_account(
    db: &PgPool,
    account_id: Uuid,
    client_internal: Uuid,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let families: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT DISTINCT family_id FROM oidc_refresh_tokens
         WHERE account_id = $1 AND client_id = $2 AND revoked_at IS NULL",
    )
    .bind(account_id)
    .bind(client_internal)
    .fetch_all(&mut *tx)
    .await?;
    for (family,) in families {
        revoke_family(&mut tx, family).await?;
    }
    sqlx::query(
        "UPDATE oidc_access_tokens SET revoked_at = NOW()
         WHERE account_id = $1 AND client_id = $2 AND revoked_at IS NULL",
    )
    .bind(account_id)
    .bind(client_internal)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM oidc_grants WHERE account_id = $1 AND client_id = $2")
        .bind(account_id)
        .bind(client_internal)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

async fn revoke_family(tx: &mut Tx<'_>, family: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE oidc_refresh_tokens SET revoked_at = COALESCE(revoked_at, NOW()) WHERE family_id = $1",
    )
    .bind(family)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE oidc_access_tokens SET revoked_at = COALESCE(revoked_at, NOW()) WHERE family_id = $1",
    )
    .bind(family)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// One statement, so the caller can pass either the pool or the open transaction's connection.
/// Passing the pool while a transaction is held would check out a second connection.
pub(super) async fn account_may<'e, E>(
    exec: E,
    client_id: Uuid,
    account_id: Uuid,
) -> Result<bool, sqlx::Error>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let row: Option<(bool, bool, bool, i64, bool)> = sqlx::query_as(
        "SELECT a.is_active,
                a.blacklisted_at IS NOT NULL,
                a.is_superadmin,
                (SELECT COUNT(*) FROM oidc_client_rules WHERE client_id = $2),
                EXISTS (
                    SELECT 1 FROM oidc_client_rules r
                    WHERE r.client_id = $2
                      AND (
                        (a.state_id IS NOT NULL AND r.state_id = a.state_id)
                        OR r.group_id IN (
                            SELECT group_id FROM group_memberships WHERE account_id = a.id
                        )
                      )
                )
         FROM accounts a
         WHERE a.id = $1",
    )
    .bind(account_id)
    .bind(client_id)
    .fetch_optional(exec)
    .await?;
    let Some((active, blacklisted, superadmin, rule_count, matches)) = row else {
        return Ok(false);
    };
    Ok(access_allowed(
        active,
        blacklisted,
        superadmin,
        rule_count,
        matches,
    ))
}

async fn grant_scopes<'e, E>(
    exec: E,
    account: Uuid,
    client: Uuid,
) -> Result<Option<Vec<String>>, sqlx::Error>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_scalar("SELECT scopes FROM oidc_grants WHERE account_id = $1 AND client_id = $2")
        .bind(account)
        .bind(client)
        .fetch_optional(exec)
        .await
}

/// ESI categories the pilot agreed to lend the app; `None` without a grant.
pub(super) async fn grant_esi<'e, E>(
    exec: E,
    account: Uuid,
    client: Uuid,
) -> Result<Option<Vec<String>>, sqlx::Error>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_scalar(
        "SELECT esi_categories FROM oidc_grants WHERE account_id = $1 AND client_id = $2",
    )
    .bind(account)
    .bind(client)
    .fetch_optional(exec)
    .await
}

async fn load_client(db: &PgPool, client_id: &str) -> Result<Option<ClientRow>, sqlx::Error> {
    sqlx::query_as(SELECT_CLIENT_BY_PUBLIC_ID)
        .bind(client_id)
        .fetch_optional(db)
        .await
}

async fn load_client_by_id(db: &PgPool, id: Uuid) -> Result<Option<ClientRow>, sqlx::Error> {
    sqlx::query_as(SELECT_CLIENT_BY_ID)
        .bind(id)
        .fetch_optional(db)
        .await
}

/// Unauthenticated misses (unknown client, bad code, bad refresh) are sampled: one audit row
/// per client, IP, and reason each minute. The append-only log cannot be updated, so later
/// hits in the window are counted in memory and the next window's row reports how many were
/// skipped. Authenticated and admin events are written in full.
const SAMPLE_CAP: usize = 4096;

#[derive(Clone, PartialEq, Eq, Hash)]
struct SampleKey {
    client: String,
    ip: Option<IpAddr>,
    reason: &'static str,
}

struct SampleBucket {
    start: std::time::Instant,
    suppressed: u32,
}

struct Sampler {
    rows: std::sync::Mutex<std::collections::HashMap<SampleKey, SampleBucket>>,
}

impl Sampler {
    fn new() -> Self {
        Self {
            rows: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// `Some(n)` means write an audit row that reports `n` earlier hits were not stored.
    /// `None` means this hit is inside a window already recorded, or the map is full and
    /// this is a new key: dropping it keeps the log from growing with the attack.
    fn observe(&self, key: SampleKey, now: std::time::Instant, cap: usize) -> Option<u32> {
        use std::sync::PoisonError;
        use std::time::Duration as StdDuration;
        let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bucket) = rows.get_mut(&key) {
            if now.duration_since(bucket.start) < StdDuration::from_secs(60) {
                bucket.suppressed = bucket.suppressed.saturating_add(1);
                return None;
            }
            let skipped = bucket.suppressed;
            *bucket = SampleBucket {
                start: now,
                suppressed: 0,
            };
            return Some(skipped);
        }
        if rows.len() >= cap {
            rows.retain(|_, bucket| now.duration_since(bucket.start) < StdDuration::from_secs(60));
        }
        if rows.len() >= cap {
            return None;
        }
        rows.insert(
            key,
            SampleBucket {
                start: now,
                suppressed: 0,
            },
        );
        Some(0)
    }
}

fn sample_unauthenticated(client: &str, ip: Option<IpAddr>, reason: &'static str) -> Option<u32> {
    static SAMPLES: std::sync::OnceLock<Sampler> = std::sync::OnceLock::new();
    SAMPLES.get_or_init(Sampler::new).observe(
        SampleKey {
            client: client.to_string(),
            ip: crate::throttle::bucket_ip(ip),
            reason,
        },
        std::time::Instant::now(),
        SAMPLE_CAP,
    )
}

async fn deny(
    db: &PgPool,
    actor: Option<Uuid>,
    ip: Option<IpAddr>,
    client: &Uuid,
    reason: &'static str,
) -> Result<(), sqlx::Error> {
    let target = if client.is_nil() {
        "unknown".to_string()
    } else {
        client.to_string()
    };
    let sampled = matches!(
        reason,
        "invalid_client" | "invalid_code" | "invalid_refresh"
    );
    let suppressed = if sampled {
        match sample_unauthenticated(&target, ip, reason) {
            Some(n) => n,
            None => return Ok(()),
        }
    } else {
        0
    };
    audit(
        db,
        actor,
        ip,
        "oidc.token_denied",
        &target,
        json!({ "reason": reason, "suppressed_before": suppressed }),
    )
    .await
}

async fn deny_tx(
    tx: &mut Tx<'_>,
    actor: Option<Uuid>,
    ip: Option<IpAddr>,
    client: &Uuid,
    reason: &str,
) -> Result<(), sqlx::Error> {
    audit(
        &mut **tx,
        actor,
        ip,
        "oidc.token_denied",
        &client.to_string(),
        json!({ "reason": reason }),
    )
    .await
}

async fn audit<'e, E>(
    exec: E,
    actor: Option<Uuid>,
    ip: Option<IpAddr>,
    action: &str,
    target: &str,
    metadata: Value,
) -> Result<(), sqlx::Error>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, $2, 'oidc_client', $3, $4, $5::inet)",
    )
    .bind(actor)
    .bind(action)
    .bind(target)
    .bind(metadata)
    .bind(ip.map(|i| i.to_string()))
    .execute(exec)
    .await?;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
pub struct ConnectedApp {
    pub client_id: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub granted_at: chrono::DateTime<Utc>,
    /// ESI categories the app may borrow: what the pilot agreed to and the app still declares.
    pub esi_categories: Vec<String>,
    /// ESI tokens lent to the app in the last 30 days, and for which characters.
    pub loans_30d: i64,
    pub last_lent_at: Option<chrono::DateTime<Utc>>,
    pub borrowed_characters: Vec<String>,
}

pub async fn list_grants(db: &PgPool, account: Uuid) -> Result<Vec<ConnectedApp>, sqlx::Error> {
    sqlx::query_as(
        "SELECT c.client_id, c.name, g.scopes, g.granted_at,
                ARRAY(SELECT unnest(g.esi_categories) INTERSECT SELECT unnest(c.esi_categories)
                      ORDER BY 1) AS esi_categories,
                (SELECT COUNT(*) FROM esi_token_loans l
                 WHERE l.client_id = g.client_id AND l.account_id = g.account_id
                   AND l.lent_at > NOW() - INTERVAL '30 days') AS loans_30d,
                (SELECT MAX(l.lent_at) FROM esi_token_loans l
                 WHERE l.client_id = g.client_id AND l.account_id = g.account_id) AS last_lent_at,
                ARRAY(SELECT DISTINCT ch.character_name FROM esi_token_loans l
                      JOIN characters ch ON ch.character_id = l.character_id
                      WHERE l.client_id = g.client_id AND l.account_id = g.account_id
                        AND l.lent_at > NOW() - INTERVAL '30 days'
                      ORDER BY 1) AS borrowed_characters
         FROM oidc_grants g
         JOIN oidc_clients c ON c.id = g.client_id
         WHERE g.account_id = $1
         ORDER BY g.granted_at DESC",
    )
    .bind(account)
    .fetch_all(db)
    .await
}

pub async fn find_client_id(db: &PgPool, public_id: &str) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar("SELECT id FROM oidc_clients WHERE client_id = $1")
        .bind(public_id)
        .fetch_optional(db)
        .await
}

#[derive(Serialize)]
pub struct LogoutView {
    pub client_name: Option<String>,
    pub redirect_host: Option<String>,
}

pub async fn logout_view(db: &PgPool, txn: Uuid, account: Uuid) -> Result<LogoutView, AdminError> {
    let row = load_logout(db, txn)
        .await
        .map_err(db_status)?
        .ok_or_else(not_found)?;
    if row.expires_at <= Utc::now() {
        return Err(not_found());
    }
    if let Some(expected) = row.account_id
        && expected != account
    {
        return Err((
            StatusCode::CONFLICT,
            "This sign-out request is for a different account".into(),
        ));
    }
    let name = match row.client_id {
        Some(id) => load_client_by_id(db, id)
            .await
            .map_err(db_status)?
            .map(|c| c.name),
        None => None,
    };
    Ok(LogoutView {
        client_name: name,
        redirect_host: row.post_logout_redirect_uri.as_deref().map(UrlHost::of),
    })
}

pub async fn logout_confirm(db: &PgPool, txn: Uuid, account: Uuid) -> Result<String, AdminError> {
    let row = load_logout(db, txn)
        .await
        .map_err(db_status)?
        .ok_or_else(not_found)?;
    if row.expires_at <= Utc::now() {
        return Err(not_found());
    }
    if let Some(expected) = row.account_id
        && expected != account
    {
        return Err((
            StatusCode::CONFLICT,
            "This sign-out request is for a different account".into(),
        ));
    }
    sqlx::query("DELETE FROM oidc_logout_requests WHERE id = $1")
        .bind(txn)
        .execute(db)
        .await
        .map_err(db_status)?;
    Ok(finish_redirect(&row))
}

#[derive(sqlx::FromRow)]
struct LogoutRow {
    client_id: Option<Uuid>,
    account_id: Option<Uuid>,
    post_logout_redirect_uri: Option<String>,
    state: String,
    expires_at: chrono::DateTime<Utc>,
}

async fn load_logout(db: &PgPool, id: Uuid) -> Result<Option<LogoutRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT client_id, account_id, post_logout_redirect_uri, state, expires_at
         FROM oidc_logout_requests WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
}

fn finish_redirect(row: &LogoutRow) -> String {
    let Some(uri) = row.post_logout_redirect_uri.as_deref() else {
        return "/".into();
    };
    if row.state.is_empty() {
        uri.to_string()
    } else {
        append_query(uri, &[("state", row.state.as_str())]).unwrap_or_else(|| uri.to_string())
    }
}

pub struct EndSessionInput {
    pub id_token_hint: String,
    pub client_id: String,
    pub post_logout_redirect_uri: String,
    pub state: String,
}

pub async fn begin_logout(
    db: &PgPool,
    issuer: &str,
    input: &EndSessionInput,
    session_account: Option<Uuid>,
) -> Result<EndSessionOutcome, AdminError> {
    if input.id_token_hint.len() > 8192
        || input.post_logout_redirect_uri.len() > 500
        || input.state.len() > 512
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Sign-out request is not valid".into(),
        ));
    }
    let parsed = if input.id_token_hint.is_empty() {
        None
    } else {
        match verify_hint(db, issuer, &input.id_token_hint).await {
            Some(Ok(hint)) => Some(hint),
            _ => {
                return Err((StatusCode::BAD_REQUEST, "id_token_hint is not valid".into()));
            }
        }
    };
    let (client, account_sub, redirect) = match parsed {
        Some(hint) => {
            if !input.client_id.is_empty() && input.client_id != hint.client_id {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "client_id does not match the token".into(),
                ));
            }
            let redirect = if input.post_logout_redirect_uri.is_empty() {
                None
            } else if hint
                .redirects
                .iter()
                .any(|u| u == &input.post_logout_redirect_uri)
            {
                Some(input.post_logout_redirect_uri.clone())
            } else {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "post_logout_redirect_uri is not registered".into(),
                ));
            };
            (Some(hint.internal_id), hint.account, redirect)
        }
        None => (None, None, None),
    };
    let target = finish_redirect(&LogoutRow {
        client_id: client,
        account_id: account_sub,
        post_logout_redirect_uri: redirect.clone(),
        state: input.state.clone(),
        expires_at: Utc::now(),
    });
    let Some(session_account) = session_account else {
        return Ok(EndSessionOutcome::Redirect(target));
    };
    if let Some(expected) = account_sub
        && expected != session_account
    {
        return Err((
            StatusCode::CONFLICT,
            "This sign-out request is for a different account".into(),
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO oidc_logout_requests (id, client_id, account_id, post_logout_redirect_uri, state, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(client)
    .bind(session_account)
    .bind(&redirect)
    .bind(&input.state)
    .bind(Utc::now() + Duration::minutes(TXN_TTL_MINUTES))
    .execute(db)
    .await
    .map_err(db_status)?;
    Ok(EndSessionOutcome::Confirm(id))
}

pub enum EndSessionOutcome {
    Redirect(String),
    Confirm(Uuid),
}

struct Hint {
    internal_id: Uuid,
    client_id: String,
    account: Option<Uuid>,
    redirects: Vec<String>,
}

async fn verify_hint(db: &PgPool, issuer: &str, token: &str) -> Option<Result<Hint, ()>> {
    let header = jsonwebtoken::decode_header(token).ok()?;
    let kid = header.kid?;
    let jwk_val: serde_json::Value = crypto::public_jwk_by_kid(db, &kid).await.ok().flatten()?;
    let jwk: jsonwebtoken::jwk::Jwk = serde_json::from_value(jwk_val).ok()?;
    let key = jsonwebtoken::DecodingKey::from_jwk(&jwk).ok()?;
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::ES256);
    validation.validate_exp = false;
    validation.validate_aud = false;
    validation.set_issuer(&[issuer]);
    let data = jsonwebtoken::decode::<HintClaims>(token, &key, &validation).ok()?;
    let client = load_client(db, &data.claims.aud).await.ok().flatten()?;
    let account = Uuid::parse_str(&data.claims.sub).ok();
    Some(Ok(Hint {
        internal_id: client.id,
        client_id: client.client_id,
        account,
        redirects: client.redirect_uris,
    }))
}

#[derive(serde::Deserialize)]
struct HintClaims {
    sub: String,
    aud: String,
}

pub async fn purge_expired(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM oidc_transactions WHERE expires_at < NOW()")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM oidc_logout_requests WHERE expires_at < NOW()")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM oidc_auth_codes WHERE expires_at < NOW() - make_interval(days => $1)")
        .bind(CODE_RETENTION_DAYS)
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM oidc_access_tokens WHERE expires_at < NOW() - INTERVAL '1 day'")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM oidc_refresh_tokens WHERE expires_at < NOW() - INTERVAL '1 day'")
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM esi_token_loans WHERE lent_at < NOW() - INTERVAL '90 days'")
        .execute(db)
        .await?;
    sqlx::query(
        "DELETE FROM oidc_signing_keys
         WHERE retired_at IS NOT NULL AND publish_until < NOW() - INTERVAL '1 day'",
    )
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_scheme_is_case_insensitive() {
        let mut form = TokenInput::default();
        let raw = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            "svc_demo:svs_secret",
        );
        apply_basic(Some(&format!("bAsIc {raw}")), &mut form).unwrap();
        assert_eq!(form.client_id, "svc_demo");
        assert_eq!(scheme_value("Bearer svat_x", "bearer"), Some("svat_x"));
        assert_eq!(scheme_value("BEARER svat_x", "bearer"), Some("svat_x"));
    }

    #[test]
    fn basic_auth_decodes_and_rejects_a_mismatch() {
        let raw = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            "svc_demo:svs_secret",
        );
        let header = format!("Basic {raw}");
        let mut form = TokenInput::default();
        apply_basic(Some(&header), &mut form).unwrap();
        assert_eq!(form.client_id, "svc_demo");
        assert_eq!(form.client_secret, "svs_secret");
        form.client_secret = "other".into();
        assert!(apply_basic(Some(&header), &mut form).is_err());
    }

    #[test]
    fn form_parses_the_code_grant() {
        let body = b"grant_type=authorization_code&code=svcd_abc&code_verifier=ver&redirect_uri=https%3A%2F%2Fwiki.example.com%2Fcb";
        let form = parse_form(body);
        assert_eq!(form.grant_type, "authorization_code");
        assert_eq!(form.code, "svcd_abc");
        assert_eq!(form.redirect_uri, "https://wiki.example.com/cb");
    }

    #[test]
    fn sampler_caps_new_keys_and_groups_ipv6() {
        let sampler = Sampler::new();
        let t0 = std::time::Instant::now();
        let key = |n: u8| SampleKey {
            client: format!("c{n}"),
            ip: Some(format!("198.51.100.{n}").parse().unwrap()),
            reason: "invalid_client",
        };
        for n in 0..3 {
            assert_eq!(sampler.observe(key(n), t0, 3), Some(0));
        }
        assert_eq!(
            sampler.observe(key(9), t0, 3),
            None,
            "a new key past the cap is dropped"
        );
        assert_eq!(
            sampler.observe(key(0), t0, 3),
            None,
            "a stored key is counted, not written again"
        );

        let a: IpAddr = "2001:db8:9:9::1".parse().unwrap();
        let b: IpAddr = "2001:db8:9:9::2".parse().unwrap();
        let first = SampleKey {
            client: "same".into(),
            ip: crate::throttle::bucket_ip(Some(a)),
            reason: "invalid_refresh",
        };
        let second = SampleKey {
            client: "same".into(),
            ip: crate::throttle::bucket_ip(Some(b)),
            reason: "invalid_refresh",
        };
        assert_eq!(sampler.observe(first, t0, 10), Some(0));
        assert_eq!(sampler.observe(second, t0, 10), None);
    }

    #[test]
    fn authorize_without_a_nonce_is_rejected() {
        let input = AuthorizeInput {
            response_type: "code".into(),
            client_id: "svc_example".into(),
            redirect_uri: "https://app.example/callback".into(),
            scope: "openid".into(),
            state: "state".into(),
            nonce: String::new(),
            code_challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            code_challenge_method: "S256".into(),
            prompt: String::new(),
            response_mode: String::new(),
            max_age: String::new(),
        };
        assert!(reject_oversized(&input).is_some());
    }
}
