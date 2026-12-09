// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use crate::{
    AppState,
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    state_engine,
    vault::esi_token_aad,
};
use axum::{
    Form, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Redirect,
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, PrivateCookieJar, SameSite};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{
    Algorithm, DecodingKey, Validation, decode, decode_header,
    jwk::{Jwk, JwkSet},
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fmt::Display,
    net::IpAddr,
    time::{Duration, Instant},
};
use tokio::sync::RwLock;
use url::Url;
use uuid::Uuid;

const EVE_AUTHORIZE_URL: &str = "https://login.eveonline.com/v2/oauth/authorize";
const EVE_TOKEN_URL: &str = "https://login.eveonline.com/v2/oauth/token";
const EVE_JWKS_URL: &str = "https://login.eveonline.com/oauth/jwks";
/// RFC 7009. Revoking a refresh token ends that character's grant for this application.
pub(crate) const EVE_REVOKE_URL: &str = "https://login.eveonline.com/v2/oauth/revoke";
const EVE_AUDIENCE: &str = "EVE Online";
const PKCE_COOKIE_NAME: &str = "sovrel_sso_pkce";

const JWKS_TTL: Duration = Duration::from_secs(3600);
/// Minimum gap between forced JWKS refetches triggered by an unknown `kid`.
const JWKS_MISS_COOLDOWN: Duration = Duration::from_secs(60);

type ApiError = (StatusCode, String);

/// Logs the real error server-side and returns only a generic message to the browser.
fn fail<E: Display>(status: StatusCode, public_msg: &'static str) -> impl FnOnce(E) -> ApiError {
    move |e| {
        tracing::error!(error = %e, status = status.as_u16(), "{public_msg}");
        (status, public_msg.to_string())
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/login", get(start_login))
        .route("/start", post(start_with_disclosure))
        .route("/callback", get(handle_callback))
        .route("/logout", post(logout))
}

#[derive(Deserialize)]
pub struct LoginQuery {
    /// Optional space-separated scopes; defaults to public SSO if omitted.
    /// Sensitive scopes are rejected here; use POST /sso/start.
    pub scope: Option<String>,
    /// `link=1`: add the character to the signed-in account (alt linking / re-auth).
    /// Without it, signing in while signed in switches to the character's own account.
    pub link: Option<String>,
}

fn is_truthy(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "yes"))
}

#[derive(Deserialize)]
pub struct StartForm {
    /// Policy version shown on the disclosure screen; must match CONSENT_POLICY_VERSION.
    pub policy_version: String,
    /// `1`: add the character to the signed-in account.
    pub link: Option<String>,
    /// Corporation page whose wallet this character should read (`corp_wallet`). Asks for the
    /// corporation wallet scope too; needs a signed-in leader of that page.
    pub corp_wallet: Option<Uuid>,
    /// Corporation page whose structures this character should read (`structures`). Asks for
    /// the structure and notification scopes too; needs a signed-in leader of that page.
    #[serde(default)]
    pub corp_structures: Option<Uuid>,
    /// `1`: an HR application. Asks for every category. Ordinary sign-in does not set this.
    #[serde(default)]
    pub hr: Option<String>,
    /// A grant: the categories to add for `character`, one of the signed-in account's
    /// characters. Comma-separated (`skills,wallet`): one EVE sign-in asks for all of them.
    #[serde(default)]
    pub grant: Option<String>,
    #[serde(default)]
    pub character: Option<i64>,
}

/// The character and categories a grant is for, carried through CCP in the PKCE cookie.
#[derive(Serialize, Deserialize)]
struct GrantTarget {
    character_id: i64,
    #[serde(default)]
    categories: Vec<String>,
    /// A cookie written before grants could carry several categories (it lives ten minutes).
    #[serde(default, skip_serializing)]
    category: Option<String>,
}

impl GrantTarget {
    /// Every category of the grant.
    fn keys(&self) -> Vec<&str> {
        self.categories
            .iter()
            .chain(self.category.iter())
            .map(String::as_str)
            .collect()
    }
}

/// Where the callback sends the pilot after a grant: every category granted, or which ones CCP
/// left out (and which it did grant, if any).
fn grant_redirect(character_id: i64, keys: &[&str], effective_scopes: &[String]) -> String {
    let (granted, missing): (Vec<&str>, Vec<&str>) = keys
        .iter()
        .partition(|k| crate::scopes::category_granted(k, effective_scopes));
    if missing.is_empty() {
        return format!(
            "/characters?granted={}&character={character_id}",
            granted.join(",")
        );
    }
    let mut to = format!(
        "/characters?grant_error=not_granted&character={character_id}&category={}",
        missing.join(",")
    );
    if !granted.is_empty() {
        to.push_str("&granted=");
        to.push_str(&granted.join(","));
    }
    to
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    /// Set by CCP when the pilot cancels or SSO fails.
    pub error: Option<String>,
}

/// Contents of the encrypted, tamper-proof PKCE cookie.
#[derive(Serialize, Deserialize)]
struct PkceStatePayload {
    state: String,
    code_verifier: String,
    /// The account that started an alt-link flow. Only honoured if the same account is still
    /// signed in at callback time.
    link_to_account_id: Option<Uuid>,
    consent_policy_version: Option<String>,
    /// Set by "Connect corp wallet": the corporation page to connect at callback time.
    #[serde(default)]
    corp_wallet_unit: Option<Uuid>,
    /// Set by "Connect structures": the corporation page to connect at callback time.
    #[serde(default)]
    corp_structures_unit: Option<Uuid>,
    /// Set by a grant: the token must come back for this character.
    #[serde(default)]
    grant: Option<GrantTarget>,
}

#[derive(Deserialize)]
pub(crate) struct EveTokenResponse {
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    #[allow(dead_code)]
    expires_in: i64,
}

/// CCP returns some claims as a single string or as an array.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub(crate) fn into_vec(self) -> Vec<String> {
        match self {
            OneOrMany::One(s) => vec![s],
            OneOrMany::Many(v) => v,
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct EveJwtClaims {
    /// Format: "CHARACTER:EVE:<character_id>"
    pub(crate) sub: String,
    pub(crate) name: String,
    /// CharacterOwnerHash — changes if the character is transferred between accounts
    pub(crate) owner: String,
    pub(crate) scp: Option<OneOrMany>,
    aud: OneOrMany,
    /// Expiry, Unix seconds (checked by `verify_eve_jwt`).
    pub(crate) exp: i64,
}

impl EveJwtClaims {
    /// The character ID from `sub` ("CHARACTER:EVE:<id>").
    pub(crate) fn character_id(&self) -> Option<i64> {
        self.sub
            .strip_prefix("CHARACTER:EVE:")
            .and_then(|id| id.parse().ok())
    }
}

/// In-memory cache of CCP's signing keys (1h TTL, refetched early on an unknown `kid`).
pub struct JwksCache {
    inner: RwLock<Option<(Instant, JwkSet)>>,
}

impl JwksCache {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(None),
        }
    }

    async fn key(&self, http: &reqwest::Client, kid: &str) -> Result<Jwk, ApiError> {
        {
            let guard = self.inner.read().await;
            if let Some((fetched, set)) = guard.as_ref() {
                let fresh = fetched.elapsed() < JWKS_TTL;
                if let Some(jwk) = set.find(kid).filter(|_| fresh) {
                    return Ok(jwk.clone());
                }
                // Known-unknown kid and we refetched recently: don't hammer CCP.
                if fresh && fetched.elapsed() < JWKS_MISS_COOLDOWN {
                    return Err((
                        StatusCode::UNAUTHORIZED,
                        "Unknown EVE SSO signing key".into(),
                    ));
                }
            }
        }

        let mut guard = self.inner.write().await;
        // Another request may have refreshed while we waited for the lock.
        if let Some((fetched, set)) = guard.as_ref()
            && fetched.elapsed() < JWKS_MISS_COOLDOWN
            && let Some(jwk) = set.find(kid)
        {
            return Ok(jwk.clone());
        }

        let set: JwkSet = http
            .get(EVE_JWKS_URL)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(fail(StatusCode::BAD_GATEWAY, "Could not reach EVE SSO"))?
            .json()
            .await
            .map_err(fail(
                StatusCode::BAD_GATEWAY,
                "EVE SSO returned invalid signing keys",
            ))?;

        let found = set.find(kid).cloned();
        *guard = Some((Instant::now(), set));
        found.ok_or((
            StatusCode::UNAUTHORIZED,
            "Unknown EVE SSO signing key".into(),
        ))
    }
}

fn random_url_safe(bytes_len: usize) -> String {
    let mut buf = vec![0u8; bytes_len];
    rand::rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

/// A scope is sensitive unless a non-sensitive category lists it. Unknown scopes are sensitive.
/// Location and notifications are sensitive categories, so they need the disclosure screen.
pub(crate) fn is_sensitive_scope(scope: &str) -> bool {
    // Sensitive when no non-sensitive category lists it. Unknown scopes are sensitive.
    !crate::scopes::CATEGORIES
        .iter()
        .any(|c| !c.sensitive && c.scopes.contains(&scope))
}

/// GET /sso/login may ask only for publicData. Every other scope goes through the disclosure.
pub(crate) fn login_scope_is_public_only(scope: &str) -> bool {
    scope.split_whitespace().all(|s| s == "publicData")
}

fn pkce_removal_cookie() -> Cookie<'static> {
    // Path must match the cookie that was set, or the browser keeps it.
    Cookie::build(PKCE_COOKIE_NAME).path("/sso").build()
}

/// GET /sso/login — public login or alt-link with non-sensitive scopes.
async fn start_login(
    State(state): State<AppState>,
    jar: PrivateCookieJar,
    Query(params): Query<LoginQuery>,
) -> Result<(PrivateCookieJar, Redirect), ApiError> {
    let scope = params.scope.unwrap_or_default();
    if !login_scope_is_public_only(&scope) {
        return Err((
            StatusCode::BAD_REQUEST,
            "Sign-in from this address only accepts publicData. Open Sovrel and use the disclosure screen.".into(),
        ));
    }
    if is_truthy(params.link.as_deref()) {
        return Err((
            StatusCode::METHOD_NOT_ALLOWED,
            "Adding a character starts from the sign-in form, not this address".into(),
        ));
    }
    begin_sso(&state, None, jar, &scope, None, CorpUnits::default(), None)
}

/// POST /sso/start — submitted by the disclosure screen. A sign-in asks CCP for the identity
/// category. `grant` + `character` adds the chosen categories for one of the account's
/// characters, all in one EVE sign-in.
/// `hr=1` is the HR application and asks for every category that isn't off.
async fn start_with_disclosure(
    State(state): State<AppState>,
    headers: HeaderMap,
    current_user: Option<CurrentAccount>,
    jar: PrivateCookieJar,
    Form(form): Form<StartForm>,
) -> Result<(PrivateCookieJar, Redirect), ApiError> {
    // The local admin account has no characters, so on EVE paths it counts as signed out.
    let current_user = current_user.filter(|a| !a.local);
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if form.policy_version != state.config.consent_policy_version {
        return Err((
            StatusCode::CONFLICT,
            "What Sovrel asks for has changed; please review it again and continue".into(),
        ));
    }
    let start_failed = || fail(StatusCode::INTERNAL_SERVER_ERROR, "Could not start sign-in");
    if let Some(key) = form.grant.as_deref() {
        return start_grant(&state, current_user.as_ref(), jar, &form, key).await;
    }
    // `hr=1` is honored only when this browser just loaded the HR disclosure, which is
    // what set the cookie. A forged field on the ordinary form does not widen the request.
    let hr_apply = is_truthy(form.hr.as_deref()) && hr_apply_cookie_ok(&state.vault, &headers);
    let mut scopes = crate::scopes::sign_in_scopes(&state.db, hr_apply)
        .await
        .map_err(start_failed())?;
    // Connecting a corporation wallet or structures always adds the character to the
    // signed-in account.
    let connecting = form.corp_wallet.is_some() || form.corp_structures.is_some();
    if form.corp_wallet.is_some() && form.corp_structures.is_some() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Connect the wallet and the structures one at a time".into(),
        ));
    }
    if connecting && current_user.is_none() {
        return Err((
            StatusCode::UNAUTHORIZED,
            "Sign in to Sovrel first, then connect the corporation".into(),
        ));
    }
    let link_to = current_user
        .as_ref()
        .filter(|_| connecting || is_truthy(form.link.as_deref()))
        .map(|u| u.account_id);
    // Keep asking for the corporation wallet scope while one of the account's characters reads
    // a corporation wallet, so signing in again doesn't take it away.
    let keeps_wallet = match &current_user {
        Some(u) if form.corp_wallet.is_none() => {
            crate::corp_wallet::account_has_source(&state.db, u.account_id)
                .await
                .map_err(start_failed())?
        }
        _ => false,
    };
    if form.corp_wallet.is_some() || keeps_wallet {
        scopes.push(crate::corp_wallet::SCOPE.to_string());
    }
    // The same for structures: the feature brings its scopes.
    let keeps_structures = match &current_user {
        Some(u) if form.corp_structures.is_none() => {
            crate::structures::account_has_source(&state.db, u.account_id)
                .await
                .map_err(start_failed())?
        }
        _ => false,
    };
    if form.corp_structures.is_some() || keeps_structures {
        scopes.extend(crate::structures::SCOPES.iter().map(|s| s.to_string()));
    }
    scopes.sort();
    scopes.dedup();
    begin_sso(
        &state,
        link_to,
        jar,
        &scopes.join(" "),
        Some(form.policy_version),
        CorpUnits {
            wallet: form.corp_wallet,
            structures: form.corp_structures,
        },
        None,
    )
}

/// A grant: asks CCP for the scopes the character may use now plus every chosen category's,
/// and remembers which character must come back.
async fn start_grant(
    state: &AppState,
    current_user: Option<&CurrentAccount>,
    jar: PrivateCookieJar,
    form: &StartForm,
    raw_keys: &str,
) -> Result<(PrivateCookieJar, Redirect), ApiError> {
    let start_failed = || fail(StatusCode::INTERNAL_SERVER_ERROR, "Could not start sign-in");
    let Some(user) = current_user else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "Sign in to Sovrel first, then share this".into(),
        ));
    };
    if form.corp_wallet.is_some() || form.corp_structures.is_some() || is_truthy(form.hr.as_deref())
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "A grant can't be combined with another sign-in".into(),
        ));
    }
    let Some(character_id) = form.character else {
        return Err((StatusCode::BAD_REQUEST, "Choose a character".into()));
    };
    let choice = crate::scopes::scope_choice(&state.db)
        .await
        .map_err(start_failed())?;
    let Some(keys) = crate::scopes::grant_keys(&choice, raw_keys) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "That category can't be shared here".into(),
        ));
    };
    // The scopes Sovrel may use now, from a working token only.
    let usable_now: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT CASE WHEN t.status IN ('valid', 'missing_scopes') THEN t.granted_scopes
                     ELSE '{}'::text[] END
         FROM characters c LEFT JOIN esi_tokens t USING (character_id)
         WHERE c.character_id = $1 AND c.account_id = $2",
    )
    .bind(character_id)
    .bind(user.account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(start_failed())?
    .map(|s: Option<Vec<String>>| s.unwrap_or_default());
    let Some(usable_now) = usable_now else {
        return Err((
            StatusCode::BAD_REQUEST,
            "That character isn't on your account".into(),
        ));
    };
    let scopes = crate::scopes::grant_scope_list(&usable_now, &keys);
    begin_sso(
        state,
        Some(user.account_id),
        jar,
        &scopes.join(" "),
        Some(form.policy_version.clone()),
        CorpUnits::default(),
        Some(GrantTarget {
            character_id,
            categories: keys.iter().map(|k| k.to_string()).collect(),
            category: None,
        }),
    )
}

/// CCP's authorize URL. `scope` is the space-separated list sign-in will ask for.
pub(crate) fn eve_authorize_url(
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    code_challenge: &str,
    state: &str,
) -> String {
    let mut url = Url::parse(EVE_AUTHORIZE_URL).expect("EVE authorize URL is a constant");
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("client_id", client_id)
        .append_pair("scope", scope)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", state);
    url.to_string()
}

const HR_COOKIE: &str = "sovrel_hr_apply";

/// Short-lived proof that this browser loaded the HR disclosure, which lists every category.
/// `secure` follows `PUBLIC_URL`, the same rule as the session and PKCE cookies.
pub(crate) fn hr_apply_cookie(vault: &crate::vault::TokenVault, secure: bool) -> String {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + 600;
    let mac = hr_apply_mac(vault, exp);
    let mut header =
        format!("{HR_COOKIE}={exp}.{mac}; HttpOnly; Max-Age=600; Path=/; SameSite=Lax");
    if secure {
        header.push_str("; Secure");
    }
    header
}

pub(crate) fn hr_apply_cookie_ok(vault: &crate::vault::TokenVault, headers: &HeaderMap) -> bool {
    let Some(raw) = headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(value) = raw.split(';').map(str::trim).find_map(|part| {
        part.strip_prefix(HR_COOKIE)
            .and_then(|rest| rest.strip_prefix('='))
    }) else {
        return false;
    };
    let Some((exp, mac)) = value.split_once('.') else {
        return false;
    };
    let Ok(exp) = exp.parse::<i64>() else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    mac == hr_apply_mac(vault, exp) && exp > now
}

fn pkce_s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn hr_apply_mac(vault: &crate::vault::TokenVault, exp: i64) -> String {
    let key = vault.derive_subkey("hr-apply");
    hex::encode(Sha256::digest(format!(
        "hr-apply:{exp}:{}",
        hex::encode(&key[..32])
    )))
}

/// The corporation page a sign-in connects, if any (at most one of the two).
#[derive(Default)]
struct CorpUnits {
    wallet: Option<Uuid>,
    structures: Option<Uuid>,
}

fn begin_sso(
    state: &AppState,
    link_to_account_id: Option<Uuid>,
    jar: PrivateCookieJar,
    scope: &str,
    consent_policy_version: Option<String>,
    corp: CorpUnits,
    grant: Option<GrantTarget>,
) -> Result<(PrivateCookieJar, Redirect), ApiError> {
    let csrf_state = random_url_safe(24);
    let code_verifier = random_url_safe(48);
    let code_challenge = pkce_s256(&code_verifier);

    let scope = scope.split_whitespace().collect::<Vec<_>>().join(" ");

    let payload = serde_json::to_string(&PkceStatePayload {
        state: csrf_state.clone(),
        code_verifier,
        link_to_account_id,
        consent_policy_version,
        corp_wallet_unit: corp.wallet,
        corp_structures_unit: corp.structures,
        grant,
    })
    .map_err(fail(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not start sign-in",
    ))?;

    let cookie = Cookie::build((PKCE_COOKIE_NAME, payload))
        .path("/sso")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.config.is_https())
        .max_age(time::Duration::minutes(10))
        .build();

    let auth_url = eve_authorize_url(
        &state.config.eve_client_id,
        &state.config.eve_sso_callback_url(),
        &scope,
        &code_challenge,
        &csrf_state,
    );

    // 303 so a POST from the consent form becomes a GET to CCP.
    Ok((jar.add(cookie), Redirect::to(auth_url.as_str())))
}

async fn handle_callback(
    State(state): State<AppState>,
    ClientIp(client_ip): ClientIp,
    current_user: Option<CurrentAccount>,
    pkce_jar: PrivateCookieJar,
    session_jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> Result<(PrivateCookieJar, CookieJar, Redirect), ApiError> {
    let current_user = current_user.filter(|a| !a.local);
    if let Some(err) = query.error {
        tracing::info!(error = %err, "EVE SSO returned an error (pilot cancelled or SSO failed)");
        let cancelled = if pkce_jar.get(crate::oidc::RESUME_COOKIE).is_some() {
            "/?sso_error=cancelled&oidc=1"
        } else {
            "/?sso_error=cancelled"
        };
        return Ok((
            pkce_jar.remove(pkce_removal_cookie()),
            session_jar,
            Redirect::to(cancelled),
        ));
    }
    let (Some(code), Some(returned_state)) = (query.code, query.state) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "Missing code or state from EVE SSO".into(),
        ));
    };

    // 1. Recover PKCE state from the encrypted cookie (tampered cookies fail to decrypt).
    let pkce: PkceStatePayload = pkce_jar
        .get(PKCE_COOKIE_NAME)
        .ok_or((
            StatusCode::BAD_REQUEST,
            "Sign-in session expired; please try again".into(),
        ))
        .and_then(|c| {
            serde_json::from_str(c.value()).map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "Sign-in session invalid; please try again".to_string(),
                )
            })
        })?;
    let pkce_jar = pkce_jar.remove(pkce_removal_cookie());

    if pkce.state != returned_state {
        return Err((
            StatusCode::FORBIDDEN,
            "SSO state mismatch (CSRF check failed)".into(),
        ));
    }

    // Alt-linking: only link into the account that is *still* signed in and started the flow.
    let link_to_account_id = match (pkce.link_to_account_id, &current_user) {
        (Some(started_as), Some(now)) if started_as == now.account_id => Some(started_as),
        (Some(_), _) => {
            return Err((
                StatusCode::FORBIDDEN,
                "You were signed out during alt linking; please sign in and try again".into(),
            ));
        }
        (None, _) => None,
    };

    // 2. Exchange authorization code + PKCE verifier.
    let token_res = token_exchange_request(
        &state.http,
        &state.config.eve_client_id,
        state.config.eve_client_secret.as_deref(),
        &state.config.eve_sso_callback_url(),
        &code,
        &pkce.code_verifier,
    )
    .send()
    .await
    .map_err(fail(StatusCode::BAD_GATEWAY, "Could not reach EVE SSO"))?;

    if !token_res.status().is_success() {
        let status = token_res.status();
        tracing::warn!(status = %status, "EVE SSO token exchange failed");
        return Err((
            StatusCode::UNAUTHORIZED,
            "EVE SSO rejected the sign-in".into(),
        ));
    }

    let tokens: EveTokenResponse = token_res.json().await.map_err(fail(
        StatusCode::BAD_GATEWAY,
        "EVE SSO returned an invalid token response",
    ))?;

    // 3. Validate the RS256 JWT against CCP's (cached) JWKS.
    let claims = verify_eve_jwt(&state, &tokens.access_token).await?;
    let character_id: i64 = claims.character_id().ok_or((
        StatusCode::UNAUTHORIZED,
        "Unexpected EVE JWT subject format".into(),
    ))?;

    // Maintenance: refuse before any token or session is written. The refresh token from
    // this exchange is dropped with the error.
    crate::emergency::reject_maintenance_sign_in(&state, character_id).await?;

    let granted_scopes = claims.scp.map(OneOrMany::into_vec).unwrap_or_default();

    // A grant must come back for the character it was started for. Anything else is dropped
    // before it is stored: this flow never links or replaces another character.
    if let Some(grant) = &pkce.grant
        && grant.character_id != character_id
    {
        return Ok((
            pkce_jar,
            session_jar,
            Redirect::to(&format!(
                "/characters?grant_error=wrong_character&character={}&category={}",
                grant.character_id,
                grant.keys().join(",")
            )),
        ));
    }

    // A plain sign-in asks only for the identity category. If this character already has a
    // token CCP still honours with more scopes, keep that one instead of narrowing the grant.
    let keep_stored =
        keep_wider_stored_token(&state, character_id, &claims.owner, &granted_scopes).await;
    // What CCP grants for this character after this sign-in, whichever token is kept.
    let effective_scopes = keep_stored
        .clone()
        .unwrap_or_else(|| granted_scopes.clone());

    if let Some(grant) = &pkce.grant {
        // Granting a category switches it back on and answers the request, for every
        // category the pilot chose.
        let mut tx = state.db.begin().await.map_err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save character",
        ))?;
        for key in grant.keys() {
            sqlx::query("DELETE FROM scope_restrictions WHERE character_id = $1 AND category = $2")
                .bind(character_id)
                .bind(key)
                .execute(&mut *tx)
                .await
                .map_err(fail(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not save character",
                ))?;
            if crate::scopes::category_granted(key, &effective_scopes) {
                crate::scopes::clear_answer(&mut *tx, character_id, key)
                    .await
                    .map_err(fail(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Could not save character",
                    ))?;
            }
        }
        tx.commit().await.map_err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save character",
        ))?;
    }

    // 4. Upsert account, character (alt-linking + owner-hash transfer check), and token.
    let upsert = upsert_character_and_token(
        &state,
        character_id,
        &claims.name,
        &claims.owner,
        &tokens.refresh_token,
        &granted_scopes,
        keep_stored.as_deref(),
        link_to_account_id,
        client_ip,
    )
    .await?;
    let account_id = upsert.account_id;

    // 5. Pull public corp/alliance/faction so the state engine has real affiliation data.
    if let Err(e) = crate::affiliation::refresh_one(&state, character_id).await {
        tracing::warn!(character_id, error = %e, "Affiliation lookup failed; queued for retry");
        enqueue_affiliation_sync(&state, character_id).await;
    }

    // 6. Record explicit opt-in consent (sensitive scopes only, as actually granted).
    if let Some(ref policy_ver) = pkce.consent_policy_version {
        // Everything the disclosure screen listed and CCP granted.
        let consented: Vec<String> = granted_scopes
            .iter()
            .filter(|s| is_sensitive_scope(s))
            .cloned()
            .collect();
        if !consented.is_empty() {
            session::record_scope_consent(
                &state.db,
                account_id,
                character_id,
                &consented,
                policy_ver,
                client_ip,
            )
            .await
            .map_err(fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not record consent",
            ))?;
        }
    }

    // 7. Re-evaluate states: this account, and the previous owner's account after a transfer.
    state_engine::evaluate_account_state(&state.db, account_id, client_ip)
        .await
        .map_err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not evaluate account state",
        ))?;
    if let Some(prev) = upsert.previous_account_id.filter(|p| *p != account_id) {
        state_engine::evaluate_account_state(&state.db, prev, client_ip)
            .await
            .map_err(fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not evaluate account state",
            ))?;
    }

    // 8. Rotate the session: revoke any existing one, mint a fresh one.
    if let Some(old) = session_jar.get(session::SESSION_COOKIE_NAME) {
        let _ = session::revoke_session(&state.db, old.value()).await;
    }
    let session_cookie = session::create_session(&state.db, account_id, state.config.is_https())
        .await
        .map_err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not create session",
        ))?;

    // 9. "Connect corp wallet": make this character the corporation's wallet source.
    let (pkce_jar, to) = match pkce.corp_wallet_unit {
        None if pkce.corp_structures_unit.is_some() => {
            let unit = pkce.corp_structures_unit.expect("checked above");
            let outcome = crate::structures::connect(
                &state,
                account_id,
                unit,
                character_id,
                &granted_scopes,
                client_ip,
            )
            .await;
            let to = match outcome {
                Ok(()) => format!("/ops/structures?unit={unit}&connected=1"),
                Err(code) => format!("/ops/structures?unit={unit}&structures_error={code}"),
            };
            (pkce_jar, to)
        }
        Some(unit) => {
            let outcome = crate::corp_wallet::connect(
                &state,
                account_id,
                unit,
                character_id,
                &granted_scopes,
                client_ip,
            )
            .await;
            let to = match outcome {
                Ok(()) => format!("/leadership/wallets?unit={unit}&connected=1"),
                Err(code) => format!("/leadership/wallets?unit={unit}&wallet_error={code}"),
            };
            (pkce_jar, to)
        }
        None if pkce.grant.is_some() => {
            let grant = pkce.grant.as_ref().expect("checked above");
            let to = grant_redirect(character_id, &grant.keys(), &effective_scopes);
            (pkce_jar, to)
        }
        None => match pkce_jar
            .get(crate::oidc::RESUME_COOKIE)
            .map(|c| c.value().to_string())
        {
            Some(txn) if Uuid::parse_str(&txn).is_ok() => (
                pkce_jar.remove(crate::oidc::resume_removal_cookie()),
                format!("/oauth/consent?txn={txn}"),
            ),
            _ => (pkce_jar, "/".to_string()),
        },
    };

    Ok((pkce_jar, session_jar.add(session_cookie), Redirect::to(&to)))
}

/// Builds the authorization-code exchange.
///
/// CCP accepts client credentials exactly once: confidential (web) apps send
/// `client_id:secret` as HTTP Basic auth and must NOT repeat `client_id` in the body;
/// public apps (no secret) send `client_id` in the body and rely on PKCE alone.
fn token_exchange_request(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: Option<&str>,
    callback_url: &str,
    code: &str,
    code_verifier: &str,
) -> reqwest::RequestBuilder {
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", code_verifier),
        ("redirect_uri", callback_url),
    ];
    with_client_auth(
        http.post(EVE_TOKEN_URL),
        client_id,
        client_secret,
        &mut form,
    )
}

/// The same refresh, asking CCP for an access token with only `scope` (space-separated): a
/// subset of what the refresh token allows. Used to lend apps a narrower token.
pub(crate) fn token_refresh_request_scoped(
    http: &reqwest::Client,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
    scope: Option<&str>,
) -> reqwest::RequestBuilder {
    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    if let Some(scope) = scope {
        form.push(("scope", scope));
    }
    with_client_auth(
        http.post(EVE_TOKEN_URL),
        client_id,
        client_secret,
        &mut form,
    )
}

/// RFC 7009 revocation. The same client-authentication rule as the token endpoint.
/// Revoking any refresh token ends the character's whole grant for this application.
pub(crate) fn token_revoke_request<'a>(
    http: &'a reqwest::Client,
    url: &'a str,
    client_id: &'a str,
    client_secret: Option<&'a str>,
    refresh_token: &'a str,
) -> reqwest::RequestBuilder {
    let mut form = vec![
        ("token", refresh_token),
        ("token_type_hint", "refresh_token"),
    ];
    with_client_auth(http.post(url), client_id, client_secret, &mut form)
}

fn with_client_auth<'a>(
    req: reqwest::RequestBuilder,
    client_id: &'a str,
    client_secret: Option<&str>,
    form: &mut Vec<(&'a str, &'a str)>,
) -> reqwest::RequestBuilder {
    match client_secret {
        Some(secret) => req.basic_auth(client_id, Some(secret)).form(form),
        None => {
            form.push(("client_id", client_id));
            req.form(form)
        }
    }
}

/// POST /sso/logout
async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), ApiError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    if let Some(c) = jar.get(session::SESSION_COOKIE_NAME) {
        session::revoke_session(&state.db, c.value())
            .await
            .map_err(fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not sign out",
            ))?;
    }
    Ok((jar.remove(session::removal_cookie()), Redirect::to("/")))
}

pub(crate) async fn verify_eve_jwt(
    state: &AppState,
    access_token: &str,
) -> Result<EveJwtClaims, ApiError> {
    let header = decode_header(access_token).map_err(|_| {
        (
            StatusCode::UNAUTHORIZED,
            "Invalid EVE SSO token".to_string(),
        )
    })?;
    let kid = header.kid.ok_or((
        StatusCode::UNAUTHORIZED,
        "EVE SSO token missing key id".to_string(),
    ))?;

    let jwk = state.jwks.key(&state.http, &kid).await?;
    let decoding_key = DecodingKey::from_jwk(&jwk).map_err(fail(
        StatusCode::BAD_GATEWAY,
        "EVE SSO returned an unusable signing key",
    ))?;

    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[EVE_AUDIENCE]);
    validation.set_issuer(&["login.eveonline.com", "https://login.eveonline.com"]);

    let claims = decode::<EveJwtClaims>(access_token, &decoding_key, &validation)
        .map_err(fail(
            StatusCode::UNAUTHORIZED,
            "EVE SSO token verification failed",
        ))?
        .claims;

    // jsonwebtoken accepts any one matching audience; CCP tokens must carry both our client_id
    // and "EVE Online" (per CCP's SSO docs), so check our client_id explicitly.
    let aud = match &claims.aud {
        OneOrMany::One(s) => std::slice::from_ref(s),
        OneOrMany::Many(v) => v.as_slice(),
    };
    if !aud.iter().any(|a| a == &state.config.eve_client_id) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "EVE SSO token was issued to a different application".into(),
        ));
    }

    Ok(claims)
}

async fn enqueue_affiliation_sync(state: &AppState, character_id: i64) {
    let res = sqlx::query(
        "INSERT INTO background_jobs (queue, priority, payload)
         VALUES ($1, 'critical', $2)",
    )
    .bind(crate::jobs::AFFILIATION_QUEUE)
    .bind(serde_json::json!({ "character_id": character_id }))
    .execute(&state.db)
    .await;
    if let Err(e) = res {
        tracing::error!(character_id, error = %e, "Could not enqueue affiliation sync");
    }
}

struct UpsertOutcome {
    account_id: Uuid,
    /// Set when the character moved away from another account (owner-hash change).
    previous_account_id: Option<Uuid>,
}

#[allow(clippy::too_many_arguments)]
async fn upsert_character_and_token(
    state: &AppState,
    character_id: i64,
    character_name: &str,
    owner_hash: &str,
    refresh_token: &str,
    granted_scopes: &[String],
    keep_stored: Option<&[String]>,
    link_to_account_id: Option<Uuid>,
    client_ip: Option<IpAddr>,
) -> Result<UpsertOutcome, ApiError> {
    let db_err = || {
        fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save character",
        )
    };

    let mut tx = state.db.begin().await.map_err(db_err())?;

    // Serialize concurrent sign-ins of the same character. `FOR UPDATE` below can't lock a row
    // that doesn't exist yet, so two first sign-ins would both INSERT and one would fail.
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(character_id)
        .execute(&mut *tx)
        .await
        .map_err(db_err())?;

    // Blacklisted characters, and characters of blacklisted accounts, can't sign in or be added.
    if crate::reporter::blacklist::character_blocked(&mut tx, character_id, owner_hash)
        .await
        .map_err(db_err())?
    {
        sqlx::query(
            "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
             VALUES ('sso.blocked_blacklisted', 'character', $1, '{}'::jsonb, $2::inet)",
        )
        .bind(character_id.to_string())
        .bind(client_ip.map(|i| i.to_string()))
        .execute(&mut *tx)
        .await
        .map_err(db_err())?;
        tx.commit().await.map_err(db_err())?;
        return Err((
            StatusCode::FORBIDDEN,
            "This character can't sign in to Sovrel. Contact your leadership.".into(),
        ));
    }

    let existing: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT account_id, owner_hash FROM characters WHERE character_id = $1 FOR UPDATE",
    )
    .bind(character_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err())?;

    let mut previous_account_id = None;

    let account_id = match existing {
        Some((acc_id, stored_hash)) if stored_hash == owner_hash => {
            if let Some(target_acc) = link_to_account_id
                && target_acc != acc_id
            {
                return Err((
                    StatusCode::CONFLICT,
                    "Character is already linked to another account".into(),
                ));
            }
            sqlx::query("UPDATE characters SET character_name = $1, updated_at = NOW() WHERE character_id = $2")
                .bind(character_name)
                .bind(character_id)
                .execute(&mut *tx)
                .await
                .map_err(db_err())?;
            acc_id
        }
        Some((old_acc_id, _)) => {
            // Character transferred to a new EVE account — log security event & isolate.
            previous_account_id = Some(old_acc_id);
            sqlx::query(
                "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
                 VALUES ('character.owner_changed', 'character', $1, $2, $3::inet)",
            )
            .bind(character_id.to_string())
            .bind(serde_json::json!({ "previous_account_id": old_acc_id }))
            .bind(client_ip.map(|ip| ip.to_string()))
            .execute(&mut *tx)
            .await
            .map_err(db_err())?;

            let (target_acc, is_main) = match link_to_account_id {
                Some(acc) => (acc, false),
                None => (create_account(&mut tx).await.map_err(db_err())?, true),
            };

            sqlx::query(
                "UPDATE characters
                 SET account_id = $1, character_name = $2, owner_hash = $3, is_main = $4, updated_at = NOW()
                 WHERE character_id = $5",
            )
            .bind(target_acc)
            .bind(character_name)
            .bind(owner_hash)
            .bind(is_main)
            .bind(character_id)
            .execute(&mut *tx)
            .await
            .map_err(db_err())?;

            // The old account may have just lost its Main.
            state_engine::ensure_main(&mut tx, old_acc_id)
                .await
                .map_err(db_err())?;

            target_acc
        }
        None => {
            let (target_acc, is_main) = match link_to_account_id {
                Some(acc) => (acc, false),
                None => (create_account(&mut tx).await.map_err(db_err())?, true),
            };

            // corporation_id 0 is a placeholder until refresh_affiliation() fills it in.
            sqlx::query(
                "INSERT INTO characters (character_id, account_id, character_name, owner_hash, is_main, corporation_id)
                 VALUES ($1, $2, $3, $4, $5, 0)",
            )
            .bind(character_id)
            .bind(target_acc)
            .bind(character_name)
            .bind(owner_hash)
            .bind(is_main)
            .execute(&mut *tx)
            .await
            .map_err(db_err())?;

            target_acc
        }
    };

    // The token being replaced is not revoked at CCP: revoking any refresh token ends the
    // character's whole grant for this application, which would kill the new token too.

    // Keep the stored token: it was just refreshed and still carries more than this grant.
    // Only its scope lists are brought up to date.
    if let Some(live) = keep_stored {
        let restricted = crate::scopes::restricted_categories(&mut *tx, character_id)
            .await
            .map_err(db_err())?;
        let usable_scopes = crate::scopes::usable(live, &restricted);
        sqlx::query(
            "UPDATE esi_tokens SET ccp_scopes = $2, granted_scopes = $3, updated_at = NOW()
             WHERE character_id = $1",
        )
        .bind(character_id)
        .bind(live)
        .bind(&usable_scopes)
        .execute(&mut *tx)
        .await
        .map_err(db_err())?;
        tx.commit().await.map_err(db_err())?;
        state.token_cache.forget(character_id);
        return Ok(UpsertOutcome {
            account_id,
            previous_account_id,
        });
    }

    // Always encrypt and overwrite refresh_token (handles CCP refresh token rotation).
    let encrypted = state
        .vault
        .encrypt(refresh_token, &esi_token_aad(character_id))
        .map_err(fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not save character",
        ))?;

    let unique_scopes: Vec<String> = granted_scopes
        .iter()
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    // Categories the pilot switched off stay off, whatever CCP granted this time.
    let restricted = crate::scopes::restricted_categories(&mut *tx, character_id)
        .await
        .map_err(db_err())?;
    let usable_scopes = crate::scopes::usable(&unique_scopes, &restricted);

    sqlx::query(
        "INSERT INTO esi_tokens (character_id, key_version, encrypted_refresh_token, nonce, granted_scopes, ccp_scopes, status, last_refreshed_at)
         VALUES ($1, $2, $3, $4, $5, $6, 'valid', NOW())
         ON CONFLICT (character_id) DO UPDATE SET
             key_version = EXCLUDED.key_version,
             encrypted_refresh_token = EXCLUDED.encrypted_refresh_token,
             nonce = EXCLUDED.nonce,
             granted_scopes = EXCLUDED.granted_scopes,
             ccp_scopes = EXCLUDED.ccp_scopes,
             status = 'valid',
             last_error = NULL,
             last_refreshed_at = NOW(),
             updated_at = NOW()",
    )
    .bind(character_id)
    .bind(encrypted.key_version)
    .bind(encrypted.ciphertext)
    .bind(encrypted.nonce)
    .bind(&usable_scopes)
    .bind(&unique_scopes)
    .execute(&mut *tx)
    .await
    .map_err(db_err())?;

    tx.commit().await.map_err(db_err())?;

    // The cached access token may carry scopes the new grant doesn't.
    state.token_cache.forget(character_id);

    Ok(UpsertOutcome {
        account_id,
        previous_account_id,
    })
}

/// The stored token's live scopes, when it should be kept instead of the token from this
/// sign-in: same owner, a working token, and CCP still grants it everything this sign-in got
/// plus more. Refreshing it here also proves CCP still honours it. Anything else (or any error)
/// stores the new token.
async fn keep_wider_stored_token(
    state: &AppState,
    character_id: i64,
    owner_hash: &str,
    new_scopes: &[String],
) -> Option<Vec<String>> {
    let stored: Option<(Vec<String>, String)> = sqlx::query_as(
        "SELECT t.ccp_scopes, c.owner_hash FROM esi_tokens t JOIN characters c USING (character_id)
         WHERE t.character_id = $1 AND t.status IN ('valid', 'missing_scopes')",
    )
    .bind(character_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let (stored_scopes, stored_owner) = stored?;
    if stored_owner != owner_hash || !is_strict_superset(&stored_scopes, new_scopes) {
        return None;
    }
    let live = crate::tokens::refresh_live_scopes(state, character_id)
        .await
        .ok()?;
    is_strict_superset(&live, new_scopes).then_some(live)
}

/// Whether `wider` holds every scope in `narrower` and at least one more.
fn is_strict_superset(wider: &[String], narrower: &[String]) -> bool {
    narrower.iter().all(|s| wider.contains(s)) && wider.iter().any(|s| !narrower.contains(s))
}

async fn create_account(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<Uuid, sqlx::Error> {
    let (id,): (Uuid,) = sqlx::query_as("INSERT INTO accounts DEFAULT VALUES RETURNING id")
        .fetch_one(&mut **tx)
        .await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wider_stored_grant_is_a_strict_superset() {
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let identity = v(&["publicData", "esi-characters.read_corporation_roles.v1"]);
        let wider = v(&[
            "publicData",
            "esi-characters.read_corporation_roles.v1",
            "esi-mail.read_mail.v1",
        ]);
        assert!(is_strict_superset(&wider, &identity));
        assert!(!is_strict_superset(&identity, &identity));
        assert!(!is_strict_superset(&identity, &wider));
        // A grant that added something the stored token lacks is never "narrower".
        let other = v(&["publicData", "esi-wallet.read_character_wallet.v1"]);
        assert!(!is_strict_superset(&wider, &other));
    }

    #[test]
    fn a_grant_cookie_carries_every_category() {
        let target = GrantTarget {
            character_id: 7,
            categories: vec!["skills".into(), "wallet".into()],
            category: None,
        };
        let json = serde_json::to_string(&target).unwrap();
        let back: GrantTarget = serde_json::from_str(&json).unwrap();
        assert_eq!(back.keys(), vec!["skills", "wallet"]);
        // A cookie from before multi-category grants still reads.
        let old: GrantTarget =
            serde_json::from_str(r#"{"character_id":7,"category":"mail"}"#).unwrap();
        assert_eq!(old.keys(), vec!["mail"]);
    }

    #[test]
    fn grant_callback_reports_each_category() {
        let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let all = v(&[
            "publicData",
            "esi-wallet.read_character_wallet.v1",
            "esi-mail.read_mail.v1",
        ]);
        assert_eq!(
            grant_redirect(9, &["wallet", "mail"], &all),
            "/characters?granted=wallet,mail&character=9"
        );
        let partial = v(&["publicData", "esi-wallet.read_character_wallet.v1"]);
        assert_eq!(
            grant_redirect(9, &["wallet", "mail"], &partial),
            "/characters?grant_error=not_granted&character=9&category=mail&granted=wallet"
        );
        assert_eq!(
            grant_redirect(9, &["mail"], &partial),
            "/characters?grant_error=not_granted&character=9&category=mail"
        );
    }

    #[test]
    fn eve_sso_pkce_s256_matches_rfc7636() {
        // RFC 7636 appendix B. EVE's code_challenge is this digest, base64url.
        assert_eq!(
            pkce_s256("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn hr_apply_mac_matches_sha256_vector() {
        // Keyed cookie MAC: SHA-256 over the vault subkey, not an HMAC crate.
        // The hex must stay the value already issued cookies compare against.
        let vault = crate::vault::TokenVault::from_env_str(
            "1:0000000000000000000000000000000000000000000000000000000000000001",
        )
        .unwrap();
        assert_eq!(
            hr_apply_mac(&vault, 1_700_000_000),
            "f32811e36923b1e60551f402ec2bad8c35e1a01f8e6757689f2e7cc91c53dd79"
        );
    }

    #[test]
    fn hr_apply_cookie_is_bound_to_the_vault_and_expires() {
        let vault = crate::vault::TokenVault::from_env_str(
            "1:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )
        .unwrap();
        let header = hr_apply_cookie(&vault, false);
        assert!(!header.contains("Secure"));
        let secure = hr_apply_cookie(&vault, true);
        assert!(secure.contains("; Secure"));
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            header.split(';').next().unwrap().parse().unwrap(),
        );
        assert!(hr_apply_cookie_ok(&vault, &headers));
        let other = crate::vault::TokenVault::from_env_str(
            "1:fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
        )
        .unwrap();
        assert!(!hr_apply_cookie_ok(&other, &headers));
        assert!(!hr_apply_cookie_ok(&vault, &HeaderMap::new()));
    }

    #[test]
    fn link_flag_parsing() {
        assert!(is_truthy(Some("1")) && is_truthy(Some("true")));
        assert!(!is_truthy(None) && !is_truthy(Some("0")) && !is_truthy(Some("")));
    }

    #[test]
    fn sensitive_scope_detection() {
        assert!(is_sensitive_scope("esi-mail.read_mail.v1"));
        assert!(is_sensitive_scope("esi-wallet.read_character_wallet.v1"));
        assert!(is_sensitive_scope("esi-location.read_location.v1"));
        assert!(is_sensitive_scope("esi-characters.read_notifications.v1"));
        assert!(is_sensitive_scope("esi-markets.read_character_orders.v1"));
        assert!(is_sensitive_scope("esi-mail.send_mail.v1"));
        assert!(!is_sensitive_scope("esi-skills.read_skills.v1"));
        assert!(!is_sensitive_scope("publicData"));
        assert!(login_scope_is_public_only(""));
        assert!(login_scope_is_public_only("publicData"));
        assert!(login_scope_is_public_only("publicData publicData"));
        assert!(!login_scope_is_public_only(
            "publicData esi-skills.read_skills.v1"
        ));
    }

    fn exchange_parts(secret: Option<&str>) -> (String, Option<String>) {
        let req = token_exchange_request(
            &reqwest::Client::new(),
            "cid",
            secret,
            "http://x/sso/callback",
            "code1",
            "ver1",
        )
        .build()
        .unwrap();
        let body = String::from_utf8(req.body().unwrap().as_bytes().unwrap().to_vec()).unwrap();
        let auth = req
            .headers()
            .get("authorization")
            .map(|v| v.to_str().unwrap().to_string());
        (body, auth)
    }

    #[test]
    fn token_exchange_sends_client_credentials_exactly_once() {
        // Confidential app: Basic auth only, no client_id in the body (CCP rejects both).
        let (body, auth) = exchange_parts(Some("s3cret"));
        assert!(auth.is_some_and(|a| a.starts_with("Basic ")));
        assert!(!body.contains("client_id"), "{body}");
        assert!(body.contains("code_verifier=ver1") && body.contains("code=code1"));

        // Public app: client_id in the body, no Authorization header.
        let (body, auth) = exchange_parts(None);
        assert!(auth.is_none());
        assert!(body.contains("client_id=cid"), "{body}");
    }

    #[test]
    fn refresh_request_uses_same_client_auth_rule() {
        let build = |secret| {
            token_refresh_request_scoped(&reqwest::Client::new(), "cid", secret, "rt1", None)
                .build()
                .unwrap()
        };
        let confidential = build(Some("s3cret"));
        let body =
            String::from_utf8(confidential.body().unwrap().as_bytes().unwrap().to_vec()).unwrap();
        assert!(confidential.headers().contains_key("authorization"));
        assert!(body.contains("grant_type=refresh_token") && body.contains("refresh_token=rt1"));
        assert!(!body.contains("client_id"), "{body}");

        let public = build(None);
        let body = String::from_utf8(public.body().unwrap().as_bytes().unwrap().to_vec()).unwrap();
        assert!(!public.headers().contains_key("authorization"));
        assert!(body.contains("client_id=cid"), "{body}");
        assert!(!body.contains("scope"), "{body}");
    }

    #[test]
    fn narrowed_refresh_asks_for_the_scopes() {
        let req = token_refresh_request_scoped(
            &reqwest::Client::new(),
            "cid",
            Some("s3cret"),
            "rt1",
            Some("esi-location.read_location.v1 esi-location.read_online.v1"),
        )
        .build()
        .unwrap();
        let body = String::from_utf8(req.body().unwrap().as_bytes().unwrap().to_vec()).unwrap();
        assert!(
            body.contains("scope=esi-location.read_location.v1+esi-location.read_online.v1"),
            "{body}"
        );
    }

    #[test]
    fn subject_parses_character_id() {
        let claims = |sub: &str| EveJwtClaims {
            sub: sub.into(),
            name: String::new(),
            owner: String::new(),
            scp: None,
            aud: OneOrMany::One(String::new()),
            exp: 0,
        };
        assert_eq!(
            claims("CHARACTER:EVE:2112625428").character_id(),
            Some(2112625428)
        );
        assert_eq!(claims("CORPORATION:EVE:1").character_id(), None);
    }

    #[test]
    fn audience_claim_accepts_string_or_array() {
        let one: OneOrMany = serde_json::from_str(r#""EVE Online""#).unwrap();
        let many: OneOrMany = serde_json::from_str(r#"["abc123","EVE Online"]"#).unwrap();
        assert_eq!(one.into_vec(), vec!["EVE Online"]);
        assert_eq!(many.into_vec(), vec!["abc123", "EVE Online"]);
    }
}
