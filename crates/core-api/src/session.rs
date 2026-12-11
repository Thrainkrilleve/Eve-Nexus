// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use crate::AppState;
use axum::{
    extract::{FromRequestParts, OptionalFromRequestParts},
    http::{HeaderMap, StatusCode, header, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{Duration, Utc};
use rand::Rng;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{collections::HashSet, convert::Infallible, net::IpAddr};
use uuid::Uuid;

pub const SESSION_COOKIE_NAME: &str = "sovrel_session";
const SESSION_TTL_DAYS: i64 = 14;

/// Authenticated user context extracted into Axum handlers.
#[derive(Debug, Clone)]
pub struct CurrentAccount {
    pub account_id: Uuid,
    pub state_id: Option<Uuid>,
    pub is_superadmin: bool,
    pub permissions: HashSet<String>,
    /// When this session was created (the last EVE sign-in). OIDC `auth_time`.
    pub authenticated_at: chrono::DateTime<Utc>,
    /// The session row, for step-up (admin MFA).
    pub session_id: Uuid,
    /// When this session last proved a second factor, and which kind (`webauthn`, `totp`).
    pub mfa_at: Option<chrono::DateTime<Utc>>,
    pub mfa_method: Option<String>,
    /// The local install account (`local_admin.rs`), not an EVE account. Always a superadmin.
    pub local: bool,
    /// A local session opened with a recovery code: it can add a factor but not step up.
    pub recovery: bool,
    /// In the default State (Guest) or no State, and not a superadmin. Guests hold no
    /// permissions and reach only their own pages and recruitment: see [`guest_may`].
    pub guest: bool,
}

/// API paths (under `/api/v1`) a Guest may use: their own account and characters, sign-in
/// security, Discord and app links, and recruitment. Everything else (groups, the org feed,
/// timers, fleets, doctrines, SRP, buyback, admin) is closed to Guests, for opsec.
const GUEST_PATHS: &[&str] = &[
    "/me",
    "/universe/",
    "/accounts/",
    "/characters/",
    "/skills/",
    "/discord",
    "/services/apps",
    "/oauth/consent",
    "/oauth/logout",
    "/recruitment",
    "/applications",
    "/sign-in/disclosure",
    "/health",
    "/source",
    "/showcase",
];

/// Paths under [`GUEST_PATHS`] that are still closed to Guests. Add-on consents would tell a
/// Guest which add-ons the organisation runs.
const GUEST_CLOSED: &[&str] = &["/me/addon-consents"];

/// Whether `rest` is `p` or below it.
fn under(rest: &str, p: &str) -> bool {
    rest == p.trim_end_matches('/')
        || rest.starts_with(p) && (p.ends_with('/') || rest[p.len()..].starts_with('/'))
}

/// Whether a Guest may call `path` (the full request path). Paths outside `/api/v1` (sign-in,
/// OIDC, the web app) are decided by their own handlers.
pub fn guest_may(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/v1") else {
        return true;
    };
    if GUEST_CLOSED.iter().any(|p| under(rest, p)) {
        return false;
    }
    GUEST_PATHS.iter().any(|p| under(rest, p))
}

/// The 403 a Guest gets outside [`guest_may`].
pub const GUEST_REFUSAL: &str = "Not available to guests. Apply to join first.";

fn full_path(parts: &Parts) -> String {
    parts
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map(|u| u.path().to_string())
        .unwrap_or_else(|| parts.uri.path().to_string())
}

impl CurrentAccount {
    /// Checks if the account holds a scoped RBAC permission (Superadmins bypass all checks).
    pub fn has_permission(&self, code: &str) -> bool {
        self.is_superadmin || self.permissions.contains(code)
    }

    /// Ergonomic guard for use inside handlers: account.require("hr.audit.view")?;
    pub fn require(&self, code: &str) -> Result<(), (StatusCode, &'static str)> {
        if self.has_permission(code) {
            Ok(())
        } else {
            Err((StatusCode::FORBIDDEN, "Missing required permission"))
        }
    }
}

/// CSRF guard for cookie-authenticated, state-changing POSTs (consent, logout).
///
/// The session cookie is `SameSite=Lax`, which still allows top-level cross-site form POSTs in
/// some browsers. Browsers always send `Origin` on POST, so require it to equal PUBLIC_URL's
/// origin (falling back to `Referer` for older clients).
/// The port Sovrel listens on, set once at startup. Pages Sovrel serves on its own loopback
/// address count as same-origin too, so an admin on the server can still make changes while
/// PUBLIC_URL points at a tunnel or domain that isn't working yet. No other site can send that
/// Origin: the port is Sovrel's own.
static LOCAL_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

pub fn set_local_port(port: u16) {
    let _ = LOCAL_PORT.set(port);
}

fn is_own_loopback(origin: &str, port: Option<u16>) -> bool {
    let (Ok(u), Some(port)) = (url::Url::parse(origin), port) else {
        return false;
    };
    u.scheme() == "http"
        && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        && u.port_or_known_default() == Some(port)
}

pub fn require_same_origin(
    headers: &HeaderMap,
    public_origin: &str,
) -> Result<(), (StatusCode, String)> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get(header::REFERER)
                .and_then(|v| v.to_str().ok())
                .and_then(|r| url::Url::parse(r).ok())
                .map(|u| u.origin().ascii_serialization())
        });

    match origin {
        Some(o) if o == public_origin => Ok(()),
        Some(o) if is_own_loopback(&o, LOCAL_PORT.get().copied()) => Ok(()),
        _ => Err((
            StatusCode::FORBIDDEN,
            "Cross-origin request rejected".to_string(),
        )),
    }
}

/// Removal cookie for the session (path must match the cookie that was set).
pub fn removal_cookie() -> Cookie<'static> {
    Cookie::build(SESSION_COOKIE_NAME).path("/").build()
}

pub(crate) fn hash_token(raw_token: &str) -> Vec<u8> {
    Sha256::digest(raw_token.as_bytes()).to_vec()
}

/// Mints a new server-side session in Postgres and returns the HttpOnly cookie.
pub async fn create_session(
    db: &PgPool,
    account_id: Uuid,
    is_https: bool,
) -> Result<Cookie<'static>, sqlx::Error> {
    let mut raw_bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut raw_bytes);
    let raw_token = URL_SAFE_NO_PAD.encode(raw_bytes);
    let token_hash = hash_token(&raw_token);
    let expires_at = Utc::now() + Duration::days(SESSION_TTL_DAYS);

    // One statement: the session and the account's last sign-in time.
    sqlx::query(
        "WITH s AS (INSERT INTO sessions (account_id, token_hash, expires_at, authenticated_at)
                    VALUES ($1, $2, $3, NOW()) RETURNING account_id)
         UPDATE accounts SET last_login_at = NOW() WHERE id = (SELECT account_id FROM s)",
    )
    .bind(account_id)
    .bind(token_hash)
    .bind(expires_at)
    .execute(db)
    .await?;

    let cookie = Cookie::build((SESSION_COOKIE_NAME, raw_token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(is_https)
        .max_age(time::Duration::days(SESSION_TTL_DAYS))
        .build();

    Ok(cookie)
}

/// Deletes an active session on logout.
pub async fn revoke_session(db: &PgPool, raw_token: &str) -> Result<(), sqlx::Error> {
    let token_hash = hash_token(raw_token);
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
        .bind(token_hash)
        .execute(db)
        .await?;
    Ok(())
}

/// Records explicit opt-in consent for sensitive ESI audit scopes (mail, wallet, assets).
pub async fn record_scope_consent(
    db: &PgPool,
    account_id: Uuid,
    character_id: i64,
    scopes: &[String],
    policy_version: &str,
    client_ip: Option<IpAddr>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO scope_consents (account_id, character_id, consented_scopes, policy_version, client_ip)
         VALUES ($1, $2, $3, $4, $5::inet)",
    )
    .bind(account_id)
    .bind(character_id)
    .bind(scopes)
    .bind(policy_version)
    .bind(client_ip.map(|ip| ip.to_string()))
    .execute(db)
    .await?;
    Ok(())
}

async fn resolve_session(
    db: &PgPool,
    jar: &CookieJar,
    is_https: bool,
) -> Result<Option<CurrentAccount>, StatusCode> {
    // The local install account has its own cookie; it wins when both are present.
    if let Some(cookie) = jar.get(crate::local_admin::cookie_name(is_https))
        && let Some(local) = crate::local_admin::resolve(db, cookie.value()).await?
    {
        return Ok(Some(local));
    }
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Ok(None);
    };

    let token_hash = hash_token(cookie.value());

    #[derive(sqlx::FromRow)]
    struct SessionAccount {
        id: Uuid,
        state_id: Option<Uuid>,
        is_superadmin: bool,
        is_active: bool,
        blacklisted: bool,
        authenticated_at: chrono::DateTime<Utc>,
        session_id: Uuid,
        mfa_at: Option<chrono::DateTime<Utc>>,
        mfa_method: Option<String>,
        in_default_state: bool,
    }
    let account_row: Option<SessionAccount> = sqlx::query_as(
        "SELECT a.id, a.state_id, a.is_superadmin, a.is_active,
                a.blacklisted_at IS NOT NULL AS blacklisted, s.authenticated_at,
                s.id AS session_id, s.mfa_at, s.mfa_method,
                (a.state_id IS NULL OR COALESCE(st.is_default, TRUE)) AS in_default_state
         FROM sessions s
         JOIN accounts a ON a.id = s.account_id
         LEFT JOIN states st ON st.id = a.state_id
         WHERE s.token_hash = $1 AND s.kind = 'eve' AND s.expires_at > NOW()
           AND s.last_seen_at > NOW() - INTERVAL '12 hours'",
    )
    .bind(&token_hash)
    .fetch_optional(db)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    let Some(SessionAccount {
        id: account_id,
        state_id,
        is_superadmin,
        is_active,
        blacklisted,
        authenticated_at,
        session_id,
        mfa_at,
        mfa_method,
        in_default_state,
    }) = account_row
    else {
        return Ok(None);
    };

    // `is_active` is a separate disable flag. Blacklisting is `blacklisted_at`: a session
    // minted before the flag was checked, or one that survived a partial write, still stops.
    if !is_active || blacklisted {
        return Err(StatusCode::FORBIDDEN);
    }

    // Touch at most once a minute so a busy page does not write a row per request.
    // Failure here still serves the request: the idle check already passed.
    let _ = sqlx::query(
        "UPDATE sessions SET last_seen_at = NOW()
         WHERE token_hash = $1 AND last_seen_at < NOW() - INTERVAL '1 minute'",
    )
    .bind(&token_hash)
    .execute(db)
    .await;

    let guest = in_default_state && !is_superadmin;
    // Load effective RBAC permissions from both the active State and all joined Groups.
    // A Guest holds none, even from a group: opsec comes before a stray grant.
    let perms: Vec<(String,)> = sqlx::query_as(
        "SELECT permission_code FROM state_permissions WHERE state_id = $1
         UNION
         SELECT gp.permission_code
         FROM group_permissions gp
         JOIN group_memberships gm ON gm.group_id = gp.group_id
         WHERE gm.account_id = $2",
    )
    .bind(state_id)
    .bind(account_id)
    .fetch_all(db)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

    Ok(Some(CurrentAccount {
        account_id,
        state_id,
        is_superadmin,
        permissions: if guest {
            Default::default()
        } else {
            perms.into_iter().map(|(p,)| p).collect()
        },
        authenticated_at,
        session_id,
        mfa_at,
        mfa_method,
        local: false,
        recovery: false,
        guest,
    }))
}

/// Required auth extractor: rejects unauthenticated requests with 401 Unauthorized.
impl FromRequestParts<AppState> for CurrentAccount {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_request_parts(parts, state)
            .await
            .map_err(|_: Infallible| (StatusCode::INTERNAL_SERVER_ERROR, "Cookie error"))?;

        match resolve_session(&state.db, &jar, state.config.is_https()).await {
            Ok(Some(account)) if account.guest && !guest_may(&full_path(parts)) => {
                Err((StatusCode::FORBIDDEN, GUEST_REFUSAL))
            }
            Ok(Some(account)) => Ok(account),
            Ok(None) => Err((StatusCode::UNAUTHORIZED, "Authentication required")),
            Err(code) => Err((code, "Session validation failed")),
        }
    }
}

/// Optional auth extractor (Axum 0.8): enables Option<CurrentAccount> for routes like
/// /sso/login that link an Alt character when a pilot is already signed in.
impl OptionalFromRequestParts<AppState> for CurrentAccount {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Option<Self>, Self::Rejection> {
        let jar = CookieJar::from_request_parts(parts, state)
            .await
            .map_err(|_: Infallible| (StatusCode::INTERNAL_SERVER_ERROR, "Cookie error"))?;

        match resolve_session(&state.db, &jar, state.config.is_https()).await {
            Ok(Some(account)) if account.guest && !guest_may(&full_path(parts)) => {
                Err((StatusCode::FORBIDDEN, GUEST_REFUSAL))
            }
            Ok(account) => Ok(account),
            Err(code) => Err((code, "Session validation failed")),
        }
    }
}

#[derive(serde::Serialize)]
pub struct SessionView {
    id: Uuid,
    created_at: chrono::DateTime<Utc>,
    last_seen_at: chrono::DateTime<Utc>,
    authenticated_at: chrono::DateTime<Utc>,
    current: bool,
}

/// The signed-in pilot's sessions. The raw token and its hash are not included.
pub async fn list_mine(
    axum::extract::State(state): axum::extract::State<AppState>,
    account: CurrentAccount,
    jar: CookieJar,
) -> Result<axum::Json<Vec<SessionView>>, StatusCode> {
    let current = jar.get(SESSION_COOKIE_NAME).map(|c| hash_token(c.value()));
    #[derive(sqlx::FromRow)]
    struct StoredSession {
        id: Uuid,
        created_at: chrono::DateTime<Utc>,
        last_seen_at: chrono::DateTime<Utc>,
        authenticated_at: chrono::DateTime<Utc>,
        token_hash: Vec<u8>,
    }
    let rows: Vec<StoredSession> = sqlx::query_as(
        "SELECT id, created_at, last_seen_at, authenticated_at, token_hash
         FROM sessions
         WHERE account_id = $1 AND expires_at > NOW()
           AND last_seen_at > NOW() - INTERVAL '12 hours'
         ORDER BY last_seen_at DESC",
    )
    .bind(account.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let views = rows
        .into_iter()
        .map(|row| SessionView {
            current: current.as_ref().is_some_and(|c| c == &row.token_hash),
            id: row.id,
            created_at: row.created_at,
            last_seen_at: row.last_seen_at,
            authenticated_at: row.authenticated_at,
        })
        .collect();
    Ok(axum::Json(views))
}

/// Ends every session for this account except the one presenting this cookie.
pub async fn revoke_others(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: HeaderMap,
    account: CurrentAccount,
    jar: CookieJar,
) -> Result<StatusCode, (StatusCode, String)> {
    require_same_origin(&headers, &state.config.public_origin())?;
    let Some(cookie) = jar.get(SESSION_COOKIE_NAME) else {
        return Err((StatusCode::UNAUTHORIZED, "Sign in required".into()));
    };
    sqlx::query("DELETE FROM sessions WHERE account_id = $1 AND token_hash <> $2")
        .bind(account.account_id)
        .bind(hash_token(cookie.value()))
        .execute(&state.db)
        .await
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not sign out the other sessions".into(),
            )
        })?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::{hash_token, is_own_loopback};

    #[test]
    fn session_token_hash_matches_sha256_vector() {
        // Bytes stored in sessions.token_hash. Same digest sha2 0.10 wrote.
        assert_eq!(
            hex::encode(hash_token("svat_fixed-token-vector")),
            "fcae745cb22b61423b832f86cde28e6e31e371cf125247d923e62d6475d55390"
        );
    }

    #[test]
    fn own_loopback_origin_only() {
        assert!(is_own_loopback("http://localhost:8080", Some(8080)));
        assert!(is_own_loopback("http://127.0.0.1:8080", Some(8080)));
        assert!(is_own_loopback("http://[::1]:8080", Some(8080)));
        // Another port is another program.
        assert!(!is_own_loopback("http://localhost:3000", Some(8080)));
        // Not loopback, or not plain http on our port.
        assert!(!is_own_loopback("http://evil.example:8080", Some(8080)));
        assert!(!is_own_loopback("https://localhost:8080", Some(8080)));
        assert!(!is_own_loopback("http://localhost", Some(8080)));
        assert!(!is_own_loopback("null", Some(8080)));
        // Before startup sets the port, nothing extra is allowed.
        assert!(!is_own_loopback("http://localhost:8080", None));
    }
}

#[cfg(test)]
mod guest_tests {
    use super::guest_may;

    #[test]
    fn guests_reach_only_their_own_pages_and_recruitment() {
        for ok in [
            "/api/v1/me",
            "/api/v1/me/mfa/totp/start",
            "/api/v1/characters/123/categories",
            "/api/v1/accounts/9e1c/skills",
            "/api/v1/discord",
            "/api/v1/discord/unlink",
            "/api/v1/services/apps/abc/revoke",
            "/api/v1/oauth/consent",
            "/api/v1/recruitment",
            "/api/v1/recruitment/unit-1",
            "/api/v1/applications/mine",
            "/sso/login",
            "/oauth/authorize",
        ] {
            assert!(guest_may(ok), "{ok} should be open to guests");
        }
        for no in [
            "/api/v1/groups",
            "/api/v1/groups/1/join",
            "/api/v1/timers",
            "/api/v1/fleets",
            "/api/v1/doctrines",
            "/api/v1/srp",
            "/api/v1/buyback/quotes",
            "/api/v1/org/units/1/posts",
            "/api/v1/admin/users",
            "/api/v1/meta",
            "/api/v1/mexico",
            "/api/v1/discordx",
            "/api/v1/recruitmentx",
            "/api/v1/hr/applicants",
            "/api/v1/me/addon-consents",
            "/api/v1/me/addon-consents/zkill-feed",
        ] {
            assert!(!guest_may(no), "{no} should be closed to guests");
        }
    }
}
