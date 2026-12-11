// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Apps describe themselves (`docs/design/scopes-follow-features.md`).
//!
//! - An app publishes `/.well-known/sovrel-app.json`. An admin enters the app's address; Sovrel
//!   reads the manifest and proposes a client. Nothing is created until the admin saves it
//!   through the ordinary client form, so every field goes through the same checks.
//! - A one-time setup link hands the new client id and secret to the app's `setup_uri`. The
//!   app redeems the code once at `POST /ext/v1/app-setup`.
//!
//! The manifest is fetched only for an admin, over https, from a public address (checked after
//! DNS and pinned for the request), with no redirects, at most 64 KB and 5 seconds.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use url::Url;
use uuid::Uuid;

use super::{crypto, model};
use crate::{
    AppState,
    admin::{self, AdminError, bad, db_error},
    client_ip::ClientIp,
    session::CurrentAccount,
    throttle,
};

pub const WELL_KNOWN: &str = "/.well-known/sovrel-app.json";
const MAX_BYTES: usize = 64 * 1024;
const SETUP_MINUTES: i64 = 15;

pub fn admin_router() -> Router<AppState> {
    Router::new()
        .route("/admin/oidc/manifest", post(read_new))
        .route("/admin/oidc/clients/{id}/manifest", post(read_again))
}

pub fn ext_router() -> Router<AppState> {
    Router::new().route("/ext/v1/app-setup", post(redeem))
}

/// What an app publishes. Unknown fields are ignored, so an app can carry more for later.
#[derive(Deserialize)]
struct Manifest {
    name: String,
    #[serde(default = "confidential")]
    client_type: String,
    redirect_uris: Vec<String>,
    #[serde(default)]
    scopes: Vec<String>,
    #[serde(default)]
    refresh_tokens: bool,
    #[serde(default)]
    esi_categories: Vec<String>,
    #[serde(default)]
    setup_uri: Option<String>,
    /// Where members open the app; the Apps menu links here.
    #[serde(default)]
    url: Option<String>,
}

fn confidential() -> String {
    "confidential".into()
}

/// A client the admin can save as it is, in the shape of the client form.
#[derive(Serialize, Debug)]
pub struct Proposal {
    manifest_url: String,
    name: String,
    kind: String,
    redirect_uris: Vec<String>,
    allowed_scopes: Vec<String>,
    allow_refresh: bool,
    esi_categories: Vec<String>,
    setup_uri: Option<String>,
    launch_url: Option<String>,
    /// What was dropped from the manifest, and why.
    notes: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    url: String,
}

async fn read_new(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Json(input): Json<ReadInput>,
) -> Result<Json<Proposal>, AdminError> {
    super::registry::require_write(&state, &account, &headers)?;
    let url = manifest_url(&input.url, dev(&state))?;
    let manifest = fetch(&state, &url).await?;
    Ok(Json(propose(&url, manifest)?))
}

/// Reads an existing app's manifest again. The answer is a proposal; the admin applies it with
/// the ordinary client form.
async fn read_again(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<Proposal>, AdminError> {
    super::registry::require_write(&state, &account, &headers)?;
    let stored: Option<Option<String>> =
        sqlx::query_scalar("SELECT manifest_url FROM oidc_clients WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    let Some(stored) = stored else {
        return Err(admin::not_found("Client"));
    };
    let Some(raw) = stored else {
        return Err(bad("This app was added by hand; it has no manifest"));
    };
    let url = manifest_url(&raw, dev(&state))?;
    let manifest = fetch(&state, &url).await?;
    sqlx::query("UPDATE oidc_clients SET manifest_fetched_at = NOW() WHERE id = $1")
        .bind(id)
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    Ok(Json(propose(&url, manifest)?))
}

/// A development install (`PUBLIC_URL` on localhost) may read manifests from localhost too.
pub fn dev(state: &AppState) -> bool {
    Url::parse(&state.config.public_url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_host))
        .unwrap_or(false)
}

pub fn is_loopback_host(h: &str) -> bool {
    matches!(h, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// The app's address, or the manifest's own. A bare address gets the well-known path.
pub fn manifest_url(raw: &str, dev: bool) -> Result<Url, AdminError> {
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let mut url = Url::parse(&with_scheme).map_err(|_| bad("That isn't a web address"))?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(bad("The address must not contain a username or a fragment"));
    }
    let local = url.host_str().is_some_and(is_loopback_host);
    match url.scheme() {
        "https" => {}
        "http" if dev && local => {}
        _ => return Err(bad("The app's address must start with https://")),
    }
    if url.path() == "/" || url.path().is_empty() {
        url.set_path(WELL_KNOWN);
    }
    url.set_query(None);
    Ok(url)
}

/// Whether Sovrel may connect to this address: not private, loopback, link-local or reserved.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 198 && (18..20).contains(&o[1]))
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8))
        }
    }
}

async fn fetch(state: &AppState, url: &Url) -> Result<Manifest, AdminError> {
    let body = fetch_public(
        state,
        url,
        Fetch {
            max_bytes: MAX_BYTES,
            timeout: Duration::from_secs(5),
            accept: "application/json",
            what: "manifest",
            missing_hint: "; is the app's manifest published there?",
        },
    )
    .await?;
    serde_json::from_slice(&body).map_err(|e| bad(format!("The manifest isn't valid: {e}")))
}

/// How [`fetch_public`] reads one address.
pub struct Fetch {
    pub max_bytes: usize,
    pub timeout: Duration,
    pub accept: &'static str,
    /// What is being read, for messages ("manifest", "package").
    pub what: &'static str,
    /// Added after "answered 404".
    pub missing_hint: &'static str,
}

/// Reads one address for an admin: a public address only (checked after DNS and pinned, so a
/// second lookup can't move it), no redirects, at most `max_bytes`. A development install
/// (`PUBLIC_URL` on localhost) may read localhost too.
pub async fn fetch_public(state: &AppState, url: &Url, f: Fetch) -> Result<Vec<u8>, AdminError> {
    let host = url
        .host_str()
        .ok_or_else(|| bad("The address has no host"))?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string();
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| bad(format!("Couldn't find {host}")))?
        .collect();
    let local_ok = dev(state) && is_loopback_host(&host);
    let Some(addr) = addrs.first().copied() else {
        return Err(bad(format!("Couldn't find {host}")));
    };
    if !local_ok && addrs.iter().any(|a| !public_ip(a.ip())) {
        return Err(bad(format!(
            "That address is on a private network; Sovrel only reads a {} from public addresses",
            f.what
        )));
    }
    let what = f.what;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(f.timeout)
        .resolve(&host, addr)
        .user_agent(concat!("Sovrel/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| bad(format!("Couldn't read the {what}")))?;
    let mut resp = client
        .get(url.clone())
        .header("Accept", f.accept)
        .send()
        .await
        .map_err(|_| bad(format!("Couldn't reach {host}")))?;
    if !resp.status().is_success() {
        return Err(bad(format!(
            "{url} answered {}{}",
            resp.status().as_u16(),
            f.missing_hint
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|_| bad(format!("Couldn't read the {what}")))?
    {
        body.extend_from_slice(&chunk);
        if body.len() > f.max_bytes {
            return Err(bad(format!(
                "The {what} is larger than {} KB",
                f.max_bytes / 1024
            )));
        }
    }
    Ok(body)
}

fn propose(url: &Url, m: Manifest) -> Result<Proposal, AdminError> {
    let mut notes = Vec::new();
    let name: String = m.name.trim().chars().take(80).collect();
    if name.is_empty() {
        return Err(bad("The manifest has no name"));
    }
    let kind = match m.client_type.as_str() {
        "confidential" | "public" => m.client_type.clone(),
        other => return Err(bad(format!("Unknown client_type '{other}'"))),
    };
    if m.redirect_uris.is_empty() || m.redirect_uris.len() > 10 {
        return Err(bad("The manifest must list 1 to 10 redirect_uris"));
    }
    for r in &m.redirect_uris {
        model::validate_redirect_uri(r).map_err(|e| bad(format!("{r}: {e}")))?;
    }
    let mut scopes: Vec<String> = Vec::new();
    for s in &m.scopes {
        if !model::scope_known(s) {
            notes.push(format!("Scope '{s}' isn't one Sovrel offers; left out."));
        } else if s == "offline_access" && !m.refresh_tokens {
            notes.push("offline_access needs refresh_tokens; left out.".into());
        } else {
            scopes.push(s.clone());
        }
    }
    if !scopes.iter().any(|s| s == "openid") {
        scopes.push("openid".into());
    }
    let mut cats = Vec::new();
    for c in &m.esi_categories {
        if crate::scopes::category(c).is_none() {
            notes.push(format!("EVE category '{c}' is unknown; left out."));
        } else if kind != "confidential" {
            notes.push(format!(
                "'{c}' left out: only a confidential app can borrow EVE access."
            ));
        } else {
            cats.push(c.clone());
        }
    }
    let setup_uri = match m.setup_uri {
        Some(s) => match check_setup_uri(&s, url) {
            Ok(()) if kind == "confidential" => Some(s),
            Ok(()) => {
                notes.push("setup_uri left out: a public app has no secret to hand over.".into());
                None
            }
            Err(e) => {
                notes.push(format!("setup_uri left out: {e}"));
                None
            }
        },
        None => None,
    };
    let launch_url = match m.url {
        Some(u) => match model::validate_redirect_uri(u.trim()) {
            Ok(()) => Some(u.trim().to_string()),
            Err(_) => {
                notes.push("url left out: it must be an https address.".into());
                None
            }
        },
        None => None,
    };
    Ok(Proposal {
        launch_url,
        manifest_url: url.to_string(),
        name,
        kind,
        redirect_uris: m.redirect_uris,
        allowed_scopes: model::canonical(&scopes),
        allow_refresh: m.refresh_tokens,
        esi_categories: cats,
        setup_uri,
        notes,
    })
}

/// A setup page must be on the same host as the manifest, over https (or localhost http in
/// development, which `validate_redirect_uri` already allows).
pub fn check_setup_uri(setup: &str, manifest: &Url) -> Result<(), &'static str> {
    model::validate_redirect_uri(setup).map_err(|_| "it must be an https address")?;
    let u = Url::parse(setup).map_err(|_| "it isn't a web address")?;
    if u.host_str() != manifest.host_str() {
        return Err("it must be on the same host as the manifest");
    }
    Ok(())
}

/// Creates a one-time setup link for a client whose secret is `secret`, replacing any earlier
/// unused one. The secret is sealed with the vault until the app redeems the code.
pub async fn setup_link(
    state: &AppState,
    tx: &mut admin::Tx<'_>,
    client: Uuid,
    actor: Uuid,
    ip: Option<IpAddr>,
    secret: &str,
    setup_uri: &str,
) -> Result<String, AdminError> {
    let code = format!("svsu_{}", crypto::random_url_safe(32));
    let sealed = state.vault.encrypt(secret, &aad(client)).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Couldn't seal the secret".into(),
        )
    })?;
    sqlx::query("DELETE FROM oidc_setup_codes WHERE client_id = $1 AND used_at IS NULL")
        .bind(client)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO oidc_setup_codes
            (code_hash, client_id, created_by, expires_at, key_version, secret_ciphertext, secret_nonce)
         VALUES ($1, $2, $3, NOW() + make_interval(mins => $4), $5, $6, $7)",
    )
    .bind(crypto::sha256(&code))
    .bind(client)
    .bind(actor)
    .bind(SETUP_MINUTES as i32)
    .bind(sealed.key_version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    admin::audit(
        tx,
        actor,
        ip,
        "oidc.setup_code_created",
        "oidc_client",
        client,
        json!({ "expires_in_minutes": SETUP_MINUTES }),
    )
    .await?;
    let mut url = Url::parse(setup_uri).map_err(|_| bad("The app's setup address is invalid"))?;
    url.query_pairs_mut()
        .append_pair("issuer", state.config.public_url.trim_end_matches('/'))
        .append_pair("code", &code);
    Ok(url.to_string())
}

fn aad(client: Uuid) -> Vec<u8> {
    format!("oidc-setup:{client}").into_bytes()
}

#[derive(Deserialize)]
struct RedeemInput {
    code: String,
}

fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    (
        status,
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

/// `POST /ext/v1/app-setup` `{"code": "svsu_…"}` → the client id and secret, once.
async fn redeem(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    body: Result<Json<RedeemInput>, JsonRejection>,
) -> Response {
    if !state.oidc_token_ip_throttle.allow(throttle::bucket_ip(ip)) {
        return throttle::too_many();
    }
    let Ok(Json(input)) = body else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Send {\"code\": \"…\"} as JSON",
        );
    };
    match redeem_code(&state, ip, input.code.trim()).await {
        Ok(Some(out)) => {
            ([(axum::http::header::CACHE_CONTROL, "no-store")], Json(out)).into_response()
        }
        Ok(None) => oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_grant",
            "The setup code is unknown, used or expired. Make a new setup link in Sovrel.",
        ),
        Err(()) => oauth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "server_error",
            "Try again",
        ),
    }
}

#[derive(Serialize)]
struct Redeemed {
    client_id: String,
    client_secret: String,
    issuer: String,
}

async fn redeem_code(
    state: &AppState,
    ip: Option<IpAddr>,
    code: &str,
) -> Result<Option<Redeemed>, ()> {
    if !code.starts_with("svsu_") || code.len() > 100 {
        return Ok(None);
    }
    let mut tx = state.db.begin().await.map_err(|_| ())?;
    // Expired codes give up their sealed secret whenever anyone redeems.
    sqlx::query(
        "UPDATE oidc_setup_codes SET secret_ciphertext = NULL, secret_nonce = NULL
         WHERE expires_at < NOW() AND secret_ciphertext IS NOT NULL",
    )
    .execute(&mut *tx)
    .await
    .map_err(|_| ())?;
    type Row = (Uuid, Option<Uuid>, i16, Vec<u8>, Vec<u8>);
    let row: Option<Row> = sqlx::query_as(
        "WITH hit AS (
             SELECT code_hash, client_id, created_by, key_version, secret_ciphertext, secret_nonce
             FROM oidc_setup_codes
             WHERE code_hash = $1 AND used_at IS NULL AND expires_at > NOW()
               AND secret_ciphertext IS NOT NULL
             FOR UPDATE
         ), used AS (
             UPDATE oidc_setup_codes s
             SET used_at = NOW(), secret_ciphertext = NULL, secret_nonce = NULL
             FROM hit WHERE s.code_hash = hit.code_hash
         )
         SELECT client_id, created_by, key_version, secret_ciphertext, secret_nonce FROM hit",
    )
    .bind(crypto::sha256(code))
    .fetch_optional(&mut *tx)
    .await
    .map_err(|_| ())?;
    let Some((client, created_by, version, ciphertext, nonce)) = row else {
        tx.commit().await.map_err(|_| ())?;
        return Ok(None);
    };
    let secret = state
        .vault
        .decrypt(version, &ciphertext, &nonce, &aad(client))
        .map_err(|_| ())?;
    let public_id: String = sqlx::query_scalar("SELECT client_id FROM oidc_clients WHERE id = $1")
        .bind(client)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| ())?;
    sqlx::query(
        "INSERT INTO audit_logs (actor_account_id, action, target_type, target_id, metadata, client_ip)
         VALUES ($1, 'oidc.setup_code_used', 'oidc_client', $2, '{}'::jsonb, $3::inet)",
    )
    .bind(created_by)
    .bind(client.to_string())
    .bind(ip.map(|i| i.to_string()))
    .execute(&mut *tx)
    .await
    .map_err(|_| ())?;
    tx.commit().await.map_err(|_| ())?;
    Ok(Some(Redeemed {
        client_id: public_id,
        client_secret: secret.to_string(),
        issuer: state.config.public_url.trim_end_matches('/').to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_get_the_well_known_path() {
        assert_eq!(
            manifest_url("wormies.example.com", false).unwrap().as_str(),
            "https://wormies.example.com/.well-known/sovrel-app.json"
        );
        assert_eq!(
            manifest_url("https://a.example/app.json?x=1", false)
                .unwrap()
                .as_str(),
            "https://a.example/app.json"
        );
        assert!(manifest_url("http://a.example", false).is_err());
        assert!(manifest_url("http://localhost:3000", false).is_err());
        assert!(manifest_url("http://localhost:3000", true).is_ok());
        assert!(manifest_url("https://u:p@a.example", false).is_err());
    }

    #[test]
    fn private_addresses_are_refused() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(!public_ip(bad.parse().unwrap()), "{bad}");
        }
        for ok in ["1.1.1.1", "104.16.0.1", "2606:4700::1111"] {
            assert!(public_ip(ok.parse().unwrap()), "{ok}");
        }
    }

    fn manifest(v: serde_json::Value) -> Manifest {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_manifest_becomes_a_checked_proposal() {
        let url = manifest_url("wormies.example.com", false).unwrap();
        let p = propose(
            &url,
            manifest(json!({
                "name": "Wormies",
                "redirect_uris": ["https://wormies.example.com/cb"],
                "scopes": ["profile", "nonsense", "offline_access"],
                "esi_categories": ["location", "bogus"],
                "setup_uri": "https://wormies.example.com/setup",
                "url": "https://wormies.example.com/app",
                "extra": true
            })),
        )
        .unwrap();
        assert_eq!(p.kind, "confidential");
        assert!(p.allowed_scopes.contains(&"openid".to_string()));
        assert!(!p.allowed_scopes.contains(&"nonsense".to_string()));
        assert!(!p.allowed_scopes.contains(&"offline_access".to_string()));
        assert_eq!(p.esi_categories, vec!["location"]);
        assert_eq!(
            p.setup_uri.as_deref(),
            Some("https://wormies.example.com/setup")
        );
        assert_eq!(
            p.launch_url.as_deref(),
            Some("https://wormies.example.com/app")
        );
        assert_eq!(p.notes.len(), 3);

        let other_host = propose(
            &url,
            manifest(json!({
                "name": "X", "client_type": "public",
                "redirect_uris": ["https://wormies.example.com/cb"],
                "esi_categories": ["location"],
                "setup_uri": "https://evil.example/setup",
                "url": "http://wormies.example.com/"
            })),
        )
        .unwrap();
        assert!(other_host.setup_uri.is_none());
        assert!(other_host.launch_url.is_none());
        assert!(other_host.esi_categories.is_empty());

        assert!(
            propose(
                &url,
                manifest(json!({"name": "X", "redirect_uris": ["http://x.example/cb"]}))
            )
            .is_err()
        );
    }
}
