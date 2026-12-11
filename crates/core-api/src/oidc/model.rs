// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Shared OIDC types: scopes, redirect rules, and the fail-closed access decision.

use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use url::Url;
use uuid::Uuid;

pub const CODE_TTL_SECS: i64 = 60;
pub const ACCESS_TTL_SECS: i64 = 600;
pub const ID_TOKEN_TTL_SECS: i64 = 600;
/// Retired signing keys stay in JWKS this long after the ID token lifetime, for clock skew.
pub const KEY_PUBLISH_SKEW_SECS: i32 = 60;
pub const REFRESH_TTL_DAYS: i64 = 30;
pub const TXN_TTL_MINUTES: i64 = 10;

pub const RESUME_COOKIE: &str = "sovrel_oidc_resume";

#[derive(Serialize)]
pub struct ScopeInfo {
    pub scope: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

pub const SCOPES: &[ScopeInfo] = &[
    ScopeInfo {
        scope: "openid",
        label: "Sign in",
        description: "Confirms your Sovrel account and your main character's name.",
    },
    ScopeInfo {
        scope: "profile",
        label: "Character",
        description: "Your main character, corporation and alliance.",
    },
    ScopeInfo {
        scope: "groups",
        label: "Groups and State",
        description: "Your Sovrel State and the groups you belong to.",
    },
    ScopeInfo {
        scope: "eve",
        label: "EVE identity",
        description: "The same character, corporation and alliance, in one block.",
    },
    ScopeInfo {
        scope: "characters",
        label: "Linked characters",
        description: "Every character on your account, including alts, with their corporations and alliances.",
    },
    ScopeInfo {
        scope: "offline_access",
        label: "Stay signed in",
        description: "The app can renew your sign-in until you revoke it on Connected Services.",
    },
];

pub fn scope_known(scope: &str) -> bool {
    SCOPES.iter().any(|s| s.scope == scope)
}

pub fn scope_label(scope: &str) -> (&'static str, &'static str) {
    SCOPES
        .iter()
        .find(|s| s.scope == scope)
        .map(|s| (s.label, s.description))
        .unwrap_or(("Scope", ""))
}

/// Catalogue order, dropping anything that is not a known scope.
pub fn canonical(scopes: &[String]) -> Vec<String> {
    SCOPES
        .iter()
        .filter(|s| scopes.iter().any(|have| have == s.scope))
        .map(|s| s.scope.to_string())
        .collect()
}

pub fn scope_list(scopes: &[String]) -> String {
    canonical(scopes).join(" ")
}

pub fn covers(granted: &[String], needed: &[String]) -> bool {
    needed.iter().all(|s| granted.iter().any(|g| g == s))
}

/// `openid` is required. Unknown scopes are rejected. Duplicates are collapsed.
pub fn parse_scopes(raw: &str) -> Result<Vec<String>, &'static str> {
    if raw.len() > 512 {
        return Err("scope is too long");
    }
    let mut out = Vec::new();
    for part in raw.split_whitespace() {
        if !scope_known(part) {
            return Err("unknown scope");
        }
        if !out.iter().any(|s: &String| s == part) {
            out.push(part.to_string());
        }
    }
    if !out.iter().any(|s| s == "openid") {
        return Err("openid is required");
    }
    Ok(canonical(&out))
}

/// Exact-match redirect URIs. `https` only, plus loopback `http` for development.
pub fn validate_redirect_uri(uri: &str) -> Result<(), &'static str> {
    if uri.len() > 500
        || uri.contains('*')
        || uri.contains('\\')
        || uri.chars().any(|c| c.is_control())
    {
        return Err("Redirect URI must be an absolute https URL, with no wildcards");
    }
    let Ok(u) = Url::parse(uri) else {
        return Err("Redirect URI must be an absolute URL");
    };
    if u.fragment().is_some() || !u.username().is_empty() || u.password().is_some() {
        return Err("Redirect URI must not contain a fragment or a username");
    }
    let host = u.host_str().unwrap_or("");
    let loopback = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]");
    match u.scheme() {
        "https" => Ok(()),
        "http" if loopback => Ok(()),
        "http" => Err("http is only allowed for localhost and 127.0.0.1"),
        _ => Err("Redirect URI must be https"),
    }
}

/// Where members open an app: the address the admin set, or else the site behind its first
/// redirect URI (`https://host/`).
pub fn opens_at(launch_url: Option<&str>, redirect_uris: &[String]) -> Option<String> {
    if let Some(u) = launch_url {
        return Some(u.to_string());
    }
    let u = Url::parse(redirect_uris.first()?).ok()?;
    match u.origin() {
        url::Origin::Tuple(..) => Some(format!("{}/", u.origin().ascii_serialization())),
        url::Origin::Opaque(_) => None,
    }
}

/// Fail closed. No rules: only superadmins. With rules: superadmin or a matching rule.
/// Inactive and blacklisted accounts are refused either way.
pub fn access_allowed(
    active: bool,
    blacklisted: bool,
    superadmin: bool,
    rule_count: i64,
    matches_rule: bool,
) -> bool {
    active && !blacklisted && (superadmin || (rule_count > 0 && matches_rule))
}

pub fn append_query(url: &str, pairs: &[(&str, &str)]) -> Option<String> {
    let mut u = Url::parse(url).ok()?;
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    Some(u.to_string())
}

pub fn error_redirect(redirect_uri: &str, error: &str, description: &str, state: &str) -> String {
    let mut pairs = vec![("error", error), ("error_description", description)];
    if !state.is_empty() {
        pairs.push(("state", state));
    }
    append_query(redirect_uri, &pairs).unwrap_or_else(|| redirect_uri.to_string())
}

#[derive(Debug)]
pub struct OAuthError {
    pub status: StatusCode,
    pub error: &'static str,
    pub description: &'static str,
    /// Userinfo uses a Bearer challenge. Token-endpoint client failures use Basic.
    pub bearer: bool,
}

impl OAuthError {
    pub const fn new(status: StatusCode, error: &'static str, description: &'static str) -> Self {
        Self {
            status,
            error,
            description,
            bearer: false,
        }
    }

    pub const fn invalid_request(description: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", description)
    }

    pub const fn invalid_grant(description: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_grant", description)
    }

    pub const fn invalid_client(description: &'static str) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "invalid_client", description)
    }

    pub const fn invalid_scope(description: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_scope", description)
    }

    /// RFC 6750: the token is valid but lacks the scope the request needs.
    pub const fn insufficient_scope(description: &'static str) -> Self {
        Self {
            bearer: true,
            ..Self::new(StatusCode::FORBIDDEN, "insufficient_scope", description)
        }
    }

    pub const fn invalid_token(description: &'static str) -> Self {
        Self {
            bearer: true,
            ..Self::new(StatusCode::UNAUTHORIZED, "invalid_token", description)
        }
    }

    pub const fn unauthorized_client() -> Self {
        Self::new(
            StatusCode::BAD_REQUEST,
            "unauthorized_client",
            "This client is disabled",
        )
    }

    pub const fn server() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "Something went wrong",
        )
    }

    pub const fn temporarily_unavailable() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "temporarily_unavailable",
            "Try again shortly",
        )
    }
}

impl IntoResponse for OAuthError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "error": self.error,
            "error_description": self.description,
        });
        let mut res = (self.status, Json(body)).into_response();
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        res.headers_mut()
            .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
        if self.status == StatusCode::SERVICE_UNAVAILABLE {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        }
        if self.bearer {
            // `error` is always one of the static codes above, so the value is valid.
            if let Ok(v) = HeaderValue::from_str(&format!("Bearer error=\"{}\"", self.error)) {
                res.headers_mut().insert(header::WWW_AUTHENTICATE, v);
            }
        } else if self.status == StatusCode::UNAUTHORIZED {
            res.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"sovrel\", error=\"invalid_client\""),
            );
        }
        res
    }
}

#[derive(Debug, sqlx::FromRow)]
pub struct ClientRow {
    pub id: Uuid,
    pub client_id: String,
    pub name: String,
    pub kind: String,
    pub secret_hash: Option<String>,
    pub redirect_uris: Vec<String>,
    pub allowed_scopes: Vec<String>,
    pub allow_refresh: bool,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    /// Scope categories the app may borrow ESI tokens for (`docs/design/esi-token-loan.md`).
    pub esi_categories: Vec<String>,
}

/// Full static statements. sqlx 0.9 only accepts `&'static str` unless the string is
/// wrapped in `AssertSqlSafe`, so these are not built with `format!`.
pub const SELECT_CLIENT_BY_PUBLIC_ID: &str = "SELECT id, client_id, name, kind, secret_hash, redirect_uris, allowed_scopes, allow_refresh, enabled, created_at, esi_categories FROM oidc_clients WHERE client_id = $1";
pub const SELECT_CLIENT_BY_ID: &str = "SELECT id, client_id, name, kind, secret_hash, redirect_uris, allowed_scopes, allow_refresh, enabled, created_at, esi_categories FROM oidc_clients WHERE id = $1";
pub const SELECT_CLIENTS: &str = "SELECT id, client_id, name, kind, secret_hash, redirect_uris, allowed_scopes, allow_refresh, enabled, created_at, esi_categories FROM oidc_clients ORDER BY name";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_open_at_their_address_or_their_site() {
        let r = vec!["https://wiki.example.com:8443/auth/callback?x=1".to_string()];
        assert_eq!(
            opens_at(None, &r).as_deref(),
            Some("https://wiki.example.com:8443/")
        );
        assert_eq!(
            opens_at(Some("https://wiki.example.com/start"), &r).as_deref(),
            Some("https://wiki.example.com/start")
        );
        assert_eq!(opens_at(None, &[]), None);
    }

    #[test]
    fn redirect_rules() {
        assert!(validate_redirect_uri("https://wiki.example.com/callback").is_ok());
        assert!(validate_redirect_uri("https://wiki.example.com/callback?a=1").is_ok());
        assert!(validate_redirect_uri("http://127.0.0.1:8080/callback").is_ok());
        assert!(validate_redirect_uri("http://localhost/callback").is_ok());
        assert!(validate_redirect_uri("http://[::1]:8080/callback").is_ok());
        assert!(validate_redirect_uri("http://wiki.example.com/callback").is_err());
        assert!(validate_redirect_uri("https://*.example.com/callback").is_err());
        assert!(validate_redirect_uri("https://user:secret@wiki.example.com/callback").is_err());
        assert!(validate_redirect_uri("https://wiki.example.com/callback#frag").is_err());
        assert!(validate_redirect_uri("javascript:alert(1)").is_err());
    }

    #[test]
    fn loopback_host_is_not_a_suffix() {
        assert!(validate_redirect_uri("http://localhost.example.com/callback").is_err());
        assert!(validate_redirect_uri("http://127.0.0.1.example.com/callback").is_err());
    }

    #[test]
    fn access_is_fail_closed() {
        assert!(!access_allowed(true, false, false, 0, false));
        assert!(access_allowed(true, false, true, 0, false));
        assert!(
            !access_allowed(true, true, true, 0, false),
            "blacklist wins"
        );
        assert!(
            !access_allowed(false, false, true, 3, true),
            "inactive wins"
        );
        assert!(access_allowed(true, false, false, 2, true));
        assert!(!access_allowed(true, false, false, 2, false));
        assert!(access_allowed(true, false, true, 2, false));
    }

    #[test]
    fn scopes_require_openid_and_drop_duplicates() {
        assert!(parse_scopes("profile").is_err());
        assert!(parse_scopes("openid nope").is_err());
        assert_eq!(
            parse_scopes("profile openid profile").unwrap(),
            vec!["openid".to_string(), "profile".to_string()]
        );
    }
}
