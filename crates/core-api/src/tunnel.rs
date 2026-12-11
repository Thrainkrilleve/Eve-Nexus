// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Built-in Cloudflare Tunnel (Admin → Tunnel, superadmins only).
//!
//! Sovrel puts itself on the internet without open ports and without a tunnel set up by hand:
//!
//! 1. **Setup.** A superadmin gives a Cloudflare API token and a hostname. Sovrel finds the zone,
//!    creates a remotely managed tunnel, routes the hostname to its own listener, points the
//!    DNS record at the tunnel and fetches the connector token. The API token is sealed with the
//!    vault key and stored in `tunnel_config`, so later changes and removal can reuse it; it is
//!    re-sealed with the newest key at startup and replaced whenever a new one is pasted. The
//!    connector token is shown once and not stored.
//! 2. **Connector.** `cloudflared` runs in its own container, as its own user, with only the
//!    connector token. Sovrel does not start it and does not keep that token in this process.
//!    `CLOUDFLARE_TUNNEL_TOKEN` is that container's setting. `TUNNEL_CONNECTOR=external` tells
//!    this process the connector is separate, so Admin → Tunnel stays read-only.
//!
//! Cloudflare's tunnel protocol only exists in `cloudflared`. The compose service runs it and
//! sends traffic to `http://sovrel:8080` (or `TUNNEL_ORIGIN`). A tunnel created on Admin → Tunnel
//! is given that origin, and the connector token is shown once so it can be put in
//! `CLOUDFLARE_TUNNEL_TOKEN`.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
    vault::TokenVault,
};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::net::SocketAddr;
use zeroize::Zeroizing;

pub const CLOUDFLARE_API: &str = "https://api.cloudflare.com/client/v4";
const AAD_API: &[u8] = b"tunnel:api_token";
#[cfg_attr(not(test), allow(dead_code))]
const AAD_CONNECTOR: &[u8] = b"tunnel:connector_token";
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/tunnel", get(status).delete(remove))
        .route("/admin/tunnel/setup", post(setup))
        .route("/admin/tunnel/restart", post(restart))
        .route("/admin/tunnel/enabled", put(set_enabled))
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

/// A DNS hostname Sovrel can be served on: lowercase labels of letters, digits and dashes, at
/// least two labels, no wildcard.
pub fn clean_hostname(raw: &str) -> Result<String, String> {
    let h = raw
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let labels: Vec<&str> = h.split('.').collect();
    let ok = h.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            (1..=63).contains(&l.len())
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        });
    if ok {
        Ok(h)
    } else {
        Err("Enter a hostname such as sovrel.example.com".into())
    }
}

/// Candidate zone names for a hostname, longest first: `a.b.example.com` → `a.b.example.com`,
/// `b.example.com`, `example.com`.
pub fn zone_candidates(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').collect();
    (0..labels.len().saturating_sub(1))
        .map(|i| labels[i..].join("."))
        .collect()
}

/// Where cloudflared should send traffic: Sovrel's own listener, on loopback unless it is bound
/// to one specific address.
pub fn origin_for(bind_addr: &str) -> String {
    match bind_addr.parse::<SocketAddr>() {
        Ok(a) if a.ip().is_unspecified() || a.ip().is_loopback() => {
            if a.is_ipv6() && a.ip().is_loopback() {
                format!("http://[::1]:{}", a.port())
            } else {
                format!("http://127.0.0.1:{}", a.port())
            }
        }
        Ok(a) => format!("http://{a}"),
        Err(_) => "http://127.0.0.1:8080".into(),
    }
}

pub fn tunnel_target(tunnel_id: &str) -> String {
    format!("{tunnel_id}.cfargotunnel.com")
}

/// Where the connector should send traffic. `TUNNEL_ORIGIN` wins (compose sets
/// `http://sovrel:8080`); otherwise the bind address, which is loopback when Sovrel listens
/// on every interface.
pub fn service_origin(config: &crate::config::AppConfig) -> String {
    config
        .tunnel_origin
        .clone()
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
        .unwrap_or_else(|| origin_for(&config.bind_addr))
}

// ---------------------------------------------------------------------------
// Cloudflare API client
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum CfError {
    /// The hostname already has a DNS record that doesn't point at this tunnel.
    DnsTaken {
        record_type: String,
        content: String,
    },
    Api(String),
}

impl CfError {
    fn into_admin(self) -> AdminError {
        match self {
            CfError::DnsTaken {
                record_type,
                content,
            } => (
                StatusCode::CONFLICT,
                format!(
                    "That hostname already has a {record_type} record pointing to {content}. Replace it to use the hostname for Sovrel."
                ),
            ),
            CfError::Api(m) => (StatusCode::BAD_GATEWAY, m),
        }
    }
}

#[derive(Deserialize)]
struct Envelope<T> {
    success: bool,
    #[serde(default)]
    errors: Vec<CfMessage>,
    result: Option<T>,
}

#[derive(Deserialize)]
struct CfMessage {
    code: i64,
    message: String,
}

pub struct Cloudflare<'a> {
    pub http: &'a reqwest::Client,
    pub base: &'a str,
    pub token: &'a str,
}

impl Cloudflare<'_> {
    async fn call<T: DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, CfError> {
        let mut req = self
            .http
            .request(method, format!("{}{}", self.base, path))
            .bearer_auth(self.token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req
            .send()
            .await
            .map_err(|e| CfError::Api(format!("Couldn't reach Cloudflare: {e}")))?;
        let status = res.status();
        let env: Envelope<T> = res.json().await.map_err(|_| {
            CfError::Api(format!("Cloudflare answered {status} with no usable body"))
        })?;
        if env.success
            && let Some(r) = env.result
        {
            return Ok(r);
        }
        let msg = env
            .errors
            .iter()
            .map(|e| format!("{} ({})", e.message, e.code))
            .collect::<Vec<_>>()
            .join("; ");
        Err(CfError::Api(match status.as_u16() {
            401 | 403 => format!(
                "Cloudflare refused the token: {msg}. It needs Account › Cloudflare Tunnel: Edit, Zone › DNS: Edit and Zone › Zone: Read."
            ),
            _ => format!(
                "Cloudflare: {}",
                if msg.is_empty() {
                    status.to_string()
                } else {
                    msg
                }
            ),
        }))
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, CfError> {
        self.call(reqwest::Method::GET, path, None).await
    }
}

#[derive(Deserialize)]
struct Zone {
    id: String,
    name: String,
    account: ZoneAccount,
}
#[derive(Deserialize)]
struct ZoneAccount {
    id: String,
}
#[derive(Deserialize)]
struct TunnelInfo {
    id: String,
    name: String,
    #[serde(default)]
    deleted_at: Option<String>,
}
#[derive(Deserialize)]
struct DnsRecord {
    id: String,
    #[serde(rename = "type")]
    record_type: String,
    content: String,
}

/// What a successful setup leaves behind.
pub struct Provisioned {
    pub account_id: String,
    pub zone_id: String,
    pub zone_name: String,
    pub tunnel_id: String,
    pub tunnel_name: String,
    pub dns_record_id: String,
    pub connector_token: Zeroizing<String>,
}

/// Creates (or reuses) the tunnel, routes `hostname` to `origin`, points DNS at it and returns
/// the connector token. Checks the DNS record before creating anything, so a refused hostname
/// leaves no tunnel behind. `reuse` is the tunnel from an earlier setup, if any.
pub async fn provision(
    cf: &Cloudflare<'_>,
    hostname: &str,
    origin: &str,
    replace_dns: bool,
    reuse: Option<(&str, &str)>,
) -> Result<Provisioned, CfError> {
    // 1. The zone holding the hostname.
    let mut zone = None;
    for cand in zone_candidates(hostname) {
        let found: Vec<Zone> = cf.get(&format!("/zones?name={cand}")).await?;
        if let Some(z) = found.into_iter().next() {
            zone = Some(z);
            break;
        }
    }
    let Some(zone) = zone else {
        return Err(CfError::Api(format!(
            "None of this token's zones contain {hostname}. Add the domain to Cloudflare, or give the token access to it."
        )));
    };
    let account = zone.account.id.clone();

    // 2. Reuse the earlier tunnel if it is in this account and still exists.
    let mut tunnel: Option<TunnelInfo> = None;
    if let Some((acc, id)) = reuse
        && acc == account
        && let Ok(t) = cf
            .get::<TunnelInfo>(&format!("/accounts/{account}/cfd_tunnel/{id}"))
            .await
        && t.deleted_at.is_none()
    {
        tunnel = Some(t);
    }

    // 3. DNS: refuse to take over someone else's record unless asked.
    let existing: Vec<DnsRecord> = cf
        .get(&format!("/zones/{}/dns_records?name={hostname}", zone.id))
        .await?;
    let ours = |r: &DnsRecord| {
        tunnel
            .as_ref()
            .is_some_and(|t| r.record_type == "CNAME" && r.content == tunnel_target(&t.id))
    };
    if let Some(r) = existing.first()
        && !ours(r)
        && !replace_dns
    {
        return Err(CfError::DnsTaken {
            record_type: r.record_type.clone(),
            content: r.content.clone(),
        });
    }

    // 4. The tunnel.
    let tunnel = match tunnel {
        Some(t) => t,
        None => {
            let name = format!("sovrel-{}", hostname.replace('.', "-"));
            let created: Result<TunnelInfo, CfError> = cf
                .call(
                    reqwest::Method::POST,
                    &format!("/accounts/{account}/cfd_tunnel"),
                    Some(json!({ "name": name, "config_src": "cloudflare" })),
                )
                .await;
            match created {
                Ok(t) => t,
                // A tunnel of that name exists (an earlier setup on another install): reuse it.
                Err(e) => {
                    let found: Vec<TunnelInfo> = cf
                        .get(&format!(
                            "/accounts/{account}/cfd_tunnel?name={name}&is_deleted=false"
                        ))
                        .await?;
                    found.into_iter().next().ok_or(e)?
                }
            }
        }
    };

    // 5. Route the hostname to Sovrel; everything else gets 404.
    let _: Value = cf
        .call(
            reqwest::Method::PUT,
            &format!(
                "/accounts/{account}/cfd_tunnel/{}/configurations",
                tunnel.id
            ),
            Some(json!({ "config": { "ingress": [
                { "hostname": hostname, "service": origin },
                { "service": "http_status:404" }
            ]}})),
        )
        .await?;

    // 6. DNS record, proxied, pointing at the tunnel.
    let record = json!({
        "type": "CNAME",
        "name": hostname,
        "content": tunnel_target(&tunnel.id),
        "proxied": true,
        "comment": "Sovrel tunnel",
    });
    let dns: DnsRecord = match existing.first() {
        Some(r) => {
            cf.call(
                reqwest::Method::PUT,
                &format!("/zones/{}/dns_records/{}", zone.id, r.id),
                Some(record),
            )
            .await?
        }
        None => {
            cf.call(
                reqwest::Method::POST,
                &format!("/zones/{}/dns_records", zone.id),
                Some(record),
            )
            .await?
        }
    };

    // 7. The connector token cloudflared runs with.
    let token: String = cf
        .get(&format!(
            "/accounts/{account}/cfd_tunnel/{}/token",
            tunnel.id
        ))
        .await?;

    Ok(Provisioned {
        account_id: account,
        zone_id: zone.id,
        zone_name: zone.name,
        tunnel_id: tunnel.id,
        tunnel_name: tunnel.name,
        dns_record_id: dns.id,
        connector_token: Zeroizing::new(token),
    })
}

/// Removes the DNS record (only if it still points at this tunnel) and deletes the tunnel.
/// Returns what couldn't be removed, in words.
pub async fn deprovision(cf: &Cloudflare<'_>, row: &StoredConfig) -> Vec<String> {
    let mut problems = Vec::new();
    match cf
        .get::<Vec<DnsRecord>>(&format!(
            "/zones/{}/dns_records?name={}",
            row.zone_id, row.hostname
        ))
        .await
    {
        Ok(records) => {
            for r in records
                .iter()
                .filter(|r| r.content == tunnel_target(&row.tunnel_id))
            {
                if let Err(CfError::Api(m)) = cf
                    .call::<Value>(
                        reqwest::Method::DELETE,
                        &format!("/zones/{}/dns_records/{}", row.zone_id, r.id),
                        None,
                    )
                    .await
                {
                    problems.push(format!("DNS record: {m}"));
                }
            }
        }
        Err(CfError::Api(m)) => problems.push(format!("DNS record: {m}")),
        Err(_) => {}
    }
    if let Err(CfError::Api(m)) = cf
        .call::<Value>(
            reqwest::Method::DELETE,
            &format!(
                "/accounts/{}/cfd_tunnel/{}?cascade=true",
                row.account_id, row.tunnel_id
            ),
            None,
        )
        .await
    {
        problems.push(format!("Tunnel: {m}"));
    }
    problems
}

// The connector is a separate container. Sovrel does not start cloudflared.
// See docker-compose.yml (service `cloudflared`) and the migration note in
// docs/wiki/Installation.md.

#[derive(Serialize, Clone)]
pub struct ConnectorStatus {
    /// external: a separate cloudflared service is the connector. off: nothing is set up.
    pub state: &'static str,
    pub connections: u32,
    pub since: Option<DateTime<Utc>>,
    pub restarts: u32,
    pub last_error: Option<String>,
    pub binary: Option<String>,
    pub version: Option<String>,
    pub log: Vec<String>,
}

impl ConnectorStatus {
    fn external(detail: Option<String>) -> Self {
        Self {
            state: "external",
            connections: 0,
            since: None,
            restarts: 0,
            last_error: detail,
            binary: None,
            version: None,
            log: Vec::new(),
        }
    }

    fn off() -> Self {
        Self {
            state: "off",
            connections: 0,
            since: None,
            restarts: 0,
            last_error: None,
            binary: None,
            version: None,
            log: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Stored configuration
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow)]
pub struct StoredConfig {
    pub hostname: String,
    pub account_id: String,
    pub zone_id: String,
    pub zone_name: String,
    pub tunnel_id: String,
    pub tunnel_name: String,
    key_version: i16,
    api_token: Option<Vec<u8>>,
    api_token_nonce: Option<Vec<u8>>,
    #[cfg_attr(not(test), allow(dead_code))]
    connector_token: Option<Vec<u8>>,
    #[allow(dead_code)]
    connector_token_nonce: Option<Vec<u8>>,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
}

impl StoredConfig {
    /// The stored Cloudflare API token, unsealed. `None` when there is none, or when it was
    /// sealed with a vault key that is no longer listed.
    fn stored_api_token(&self, vault: &TokenVault) -> Option<Zeroizing<String>> {
        let (ct, nonce) = (self.api_token.as_ref()?, self.api_token_nonce.as_ref()?);
        vault.decrypt(self.key_version, ct, nonce, AAD_API).ok()
    }
}

/// The token for one request: a pasted token wins (and replaces the stored one), empty falls
/// back to the stored token.
fn pick_api_token(
    pasted: &str,
    stored: impl FnOnce() -> Option<Zeroizing<String>>,
) -> Option<Zeroizing<String>> {
    match pasted.trim() {
        "" => stored(),
        t => Some(Zeroizing::new(t.to_string())),
    }
}

async fn load(db: &sqlx::PgPool) -> Result<Option<StoredConfig>, sqlx::Error> {
    sqlx::query_as(
        "SELECT hostname, account_id, zone_id, zone_name, tunnel_id, tunnel_name, key_version,
                api_token, api_token_nonce, connector_token, connector_token_nonce, enabled, created_at
         FROM tunnel_config",
    )
    .fetch_optional(db)
    .await
}

/// At startup: move the stored API token onto the active vault key. The connector itself
/// is not started here.
pub async fn start(state: &AppState) {
    if state.config.tunnel_external {
        tracing::info!(
            origin = %service_origin(&state.config),
            "Cloudflare connector is a separate service"
        );
    }
    match load(&state.db).await {
        Ok(Some(row)) => {
            // Connector tokens are not stored. The API token moves to the newest key.
            if row.api_token.is_some() && row.key_version != state.vault.active_version() {
                reseal(&state.db, &state.vault, &row).await;
            }
        }
        Ok(None) => {}
        Err(e) => tracing::error!(error = %e, "Could not read the tunnel setup"),
    }
}

/// After a vault key rotation, move the stored API token to the new key, so the old key can be
/// dropped without losing it (ESI tokens move over on their daily refresh).
async fn reseal(db: &sqlx::PgPool, vault: &TokenVault, row: &StoredConfig) -> bool {
    // The connector token is never kept; one left by an older version is dropped here.
    let Some(api) = row.stored_api_token(vault) else {
        let result = sqlx::query(
            "UPDATE tunnel_config SET connector_token = NULL, connector_token_nonce = NULL, updated_at = NOW()",
        )
        .execute(db)
        .await;
        return result.is_ok();
    };
    let Ok(api) = vault.encrypt(&api, AAD_API) else {
        tracing::error!("Could not re-seal the Cloudflare API token with the new vault key");
        return false;
    };
    let result = sqlx::query(
        "UPDATE tunnel_config SET key_version = $1, api_token = $2, api_token_nonce = $3,
                connector_token = NULL, connector_token_nonce = NULL, updated_at = NOW()",
    )
    .bind(api.key_version)
    .bind(&api.ciphertext)
    .bind(&api.nonce)
    .execute(db)
    .await;
    match result {
        Ok(_) => {
            tracing::info!(
                from = row.key_version,
                to = api.key_version,
                "Cloudflare API token re-sealed with the new vault key"
            );
            true
        }
        Err(e) => {
            tracing::error!(error = %e, "Could not save the re-sealed Cloudflare API token");
            false
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP API
// ---------------------------------------------------------------------------

fn require_superadmin(account: &CurrentAccount) -> Result<(), AdminError> {
    if account.is_superadmin {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "Only a superadmin can manage the tunnel".into(),
        ))
    }
}

fn require_write(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require_superadmin(account)
}

fn env_managed(state: &AppState) -> Result<(), AdminError> {
    if state.config.tunnel_external {
        Err(bad(
            "This tunnel comes from CLOUDFLARE_TUNNEL_TOKEN. Remove that setting to manage the tunnel here.",
        ))
    } else {
        Ok(())
    }
}

#[derive(Serialize)]
struct SetupView {
    hostname: String,
    zone_name: String,
    tunnel_id: String,
    tunnel_name: String,
    enabled: bool,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct StatusView {
    /// none | api (set up here) | env (CLOUDFLARE_TUNNEL_TOKEN)
    mode: &'static str,
    setup: Option<SetupView>,
    connector: ConnectorStatus,
    public_url: String,
    /// PUBLIC_URL should be https://<hostname> once the tunnel is the way in.
    public_url_matches: Option<bool>,
    origin: String,
    /// A Cloudflare API token is stored and can be unsealed with the listed vault keys, so
    /// changing or removing the tunnel doesn't need it pasted again. Never the token itself.
    api_token_stored: bool,
}

async fn status(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<StatusView>, AdminError> {
    require_superadmin(&account)?;
    let row = load(&state.db).await.map_err(db_error)?;
    let mode = if state.config.tunnel_external {
        "env"
    } else if row.is_some() {
        "api"
    } else {
        "none"
    };
    let public_url_matches = row.as_ref().filter(|_| mode == "api").map(|r| {
        state.config.public_url.trim_end_matches('/') == format!("https://{}", r.hostname)
    });
    let api_token_stored = row
        .as_ref()
        .is_some_and(|r| r.stored_api_token(&state.vault).is_some());
    Ok(Json(StatusView {
        mode,
        setup: row.map(|r| SetupView {
            hostname: r.hostname,
            zone_name: r.zone_name,
            tunnel_id: r.tunnel_id,
            tunnel_name: r.tunnel_name,
            enabled: r.enabled,
            created_at: r.created_at,
        }),
        connector: if mode == "none" {
            ConnectorStatus::off()
        } else {
            ConnectorStatus::external(None)
        },
        public_url: state.config.public_url.clone(),
        public_url_matches,
        origin: service_origin(&state.config),
        api_token_stored,
    }))
}

#[derive(Deserialize)]
struct SetupInput {
    /// Empty to reuse the stored token (changing only the hostname).
    #[serde(default)]
    api_token: String,
    hostname: String,
    #[serde(default)]
    replace_dns: bool,
}

async fn setup(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<SetupInput>,
) -> Result<Json<SetupOut>, AdminError> {
    require_write(&state, &account, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "tunnel.setup",
    )
    .await?;
    env_managed(&state)?;
    let hostname = clean_hostname(&input.hostname).map_err(bad)?;
    let previous = load(&state.db).await.map_err(db_error)?;
    // A pasted token replaces the stored one; empty reuses it.
    let replaced_token = !input.api_token.trim().is_empty();
    let api_token = pick_api_token(&input.api_token, || {
        previous
            .as_ref()
            .and_then(|p| p.stored_api_token(&state.vault))
    })
    .ok_or_else(|| bad("Paste a Cloudflare API token"))?;
    let sealed = state
        .vault
        .encrypt(&api_token, AAD_API)
        .map_err(|_| bad("Could not seal the Cloudflare API token with the vault key"))?;

    let cf = Cloudflare {
        http: &state.http,
        base: CLOUDFLARE_API,
        token: &api_token,
    };
    let reuse = previous
        .as_ref()
        .map(|p| (p.account_id.as_str(), p.tunnel_id.as_str()));
    let p = provision(
        &cf,
        &hostname,
        &service_origin(&state.config),
        input.replace_dns,
        reuse,
    )
    .await
    .map_err(CfError::into_admin)?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO tunnel_config (id, hostname, account_id, zone_id, zone_name, tunnel_id, tunnel_name,
                                    dns_record_id, key_version, api_token, api_token_nonce,
                                    connector_token, connector_token_nonce, enabled, created_by)
         VALUES (TRUE, $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NULL, NULL, TRUE, $11)
         ON CONFLICT (id) DO UPDATE SET
            hostname = EXCLUDED.hostname, account_id = EXCLUDED.account_id, zone_id = EXCLUDED.zone_id,
            zone_name = EXCLUDED.zone_name, tunnel_id = EXCLUDED.tunnel_id, tunnel_name = EXCLUDED.tunnel_name,
            dns_record_id = EXCLUDED.dns_record_id, key_version = EXCLUDED.key_version,
            api_token = EXCLUDED.api_token, api_token_nonce = EXCLUDED.api_token_nonce,
            connector_token = NULL, connector_token_nonce = NULL,
            enabled = TRUE, updated_at = NOW()",
    )
    .bind(&hostname)
    .bind(&p.account_id)
    .bind(&p.zone_id)
    .bind(&p.zone_name)
    .bind(&p.tunnel_id)
    .bind(&p.tunnel_name)
    .bind(&p.dns_record_id)
    .bind(sealed.key_version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.nonce)
    .bind(account.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "tunnel.configured",
        "config",
        "tunnel",
        json!({
            "hostname": hostname,
            "tunnel_id": p.tunnel_id,
            "zone": p.zone_name,
            "replaced_dns": input.replace_dns,
            "api_token_replaced": replaced_token,
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    // Shown once, so the operator can put it in CLOUDFLARE_TUNNEL_TOKEN. The audit row
    // above does not contain it.
    Ok(Json(SetupOut {
        origin: service_origin(&state.config),
        connector_token: p.connector_token.to_string(),
    }))
}

#[derive(Serialize)]
struct SetupOut {
    origin: String,
    connector_token: String,
}

async fn restart(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    Err(bad(
        "cloudflared runs in its own container. Restart it with: docker compose restart cloudflared",
    ))
}

#[derive(Deserialize)]
struct EnabledInput {
    #[allow(dead_code)]
    enabled: bool,
}

async fn set_enabled(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Json(_input): Json<EnabledInput>,
) -> Result<StatusCode, AdminError> {
    require_write(&state, &account, &headers)?;
    Err(bad(
        "The connector is a separate container. Stop it with: docker compose stop cloudflared",
    ))
}

#[derive(Serialize)]
struct Removed {
    /// What couldn't be cleaned up at Cloudflare; the local setup is gone either way.
    problems: Vec<String>,
}

#[derive(Deserialize)]
struct RemoveInput {
    /// Empty to use the stored token.
    #[serde(default)]
    api_token: String,
}

async fn remove(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<RemoveInput>,
) -> Result<Json<Removed>, AdminError> {
    require_write(&state, &account, &headers)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "tunnel.remove",
    )
    .await?;
    env_managed(&state)?;
    let Some(row) = load(&state.db).await.map_err(db_error)? else {
        return Err(bad("There is no tunnel to remove"));
    };
    let api_token = pick_api_token(&input.api_token, || row.stored_api_token(&state.vault))
        .ok_or_else(|| {
            bad("No Cloudflare API token is stored (or the vault key it was sealed with is gone). Paste one to remove the tunnel.")
        })?;
    // The connector is another container. Cloudflare may refuse to delete a tunnel that
    // still has a live connection; that refusal is reported below.
    let problems = {
        let cf = Cloudflare {
            http: &state.http,
            base: CLOUDFLARE_API,
            token: &api_token,
        };
        deprovision(&cf, &row).await
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM tunnel_config")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "tunnel.removed",
        "config",
        "tunnel",
        json!({ "hostname": row.hostname, "tunnel_id": row.tunnel_id, "problems": problems }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(Removed { problems }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::Path as AxPath, routing::get as axget};
    use std::sync::{Arc, Mutex as StdMutex};

    #[test]
    fn hostnames() {
        assert_eq!(
            clean_hostname(" https://Sovrel.Example.com/ ").unwrap(),
            "sovrel.example.com"
        );
        assert!(clean_hostname("localhost").is_err());
        assert!(clean_hostname("*.example.com").is_err());
        assert!(clean_hostname("-a.example.com").is_err());
        assert!(clean_hostname("a..example.com").is_err());
    }

    #[test]
    fn a_pasted_token_wins_and_empty_uses_the_stored_one() {
        let stored = || Some(Zeroizing::new("stored".to_string()));
        assert_eq!(pick_api_token(" new ", stored).unwrap().as_str(), "new");
        assert_eq!(pick_api_token("  ", stored).unwrap().as_str(), "stored");
        assert!(pick_api_token("", || None).is_none());
    }

    #[test]
    fn zones_longest_first() {
        assert_eq!(
            zone_candidates("a.b.example.com"),
            vec!["a.b.example.com", "b.example.com", "example.com"]
        );
        assert_eq!(zone_candidates("example.com"), vec!["example.com"]);
    }

    #[test]
    fn origins() {
        assert_eq!(origin_for("0.0.0.0:8080"), "http://127.0.0.1:8080");
        assert_eq!(origin_for("127.0.0.1:9000"), "http://127.0.0.1:9000");
        assert_eq!(origin_for("[::1]:8080"), "http://[::1]:8080");
        assert_eq!(origin_for("10.0.0.5:8080"), "http://10.0.0.5:8080");
    }

    /// A pretend Cloudflare API: one zone, records and tunnels kept in memory.
    #[derive(Default)]
    struct Fake {
        dns: Vec<(String, String, String, String)>, // id, type, name, content
        tunnels: Vec<String>,
        ingress: Option<Value>,
        calls: Vec<String>,
    }

    fn ok(v: Value) -> Json<Value> {
        Json(json!({ "success": true, "errors": [], "result": v }))
    }

    async fn fake_api(existing: Option<(&str, &str)>) -> (String, Arc<StdMutex<Fake>>) {
        let fake = Arc::new(StdMutex::new(Fake::default()));
        if let Some((t, c)) = existing {
            fake.lock().unwrap().dns.push((
                "rec-old".into(),
                t.into(),
                "sovrel.example.com".into(),
                c.into(),
            ));
        }
        let f = Arc::clone(&fake);
        let app = Router::new()
            .route(
                "/zones",
                axget(|axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                    if q.get("name").map(String::as_str) == Some("example.com") {
                        ok(json!([{ "id": "zone1", "name": "example.com", "account": { "id": "acc1" } }]))
                    } else {
                        ok(json!([]))
                    }
                }),
            )
            .route(
                "/zones/zone1/dns_records",
                axget({
                    let f = Arc::clone(&f);
                    move || {
                        let f = Arc::clone(&f);
                        async move {
                            let recs: Vec<Value> = f.lock().unwrap().dns.iter()
                                .map(|(id, t, n, c)| json!({ "id": id, "type": t, "name": n, "content": c }))
                                .collect();
                            ok(json!(recs))
                        }
                    }
                })
                .post({
                    let f = Arc::clone(&f);
                    move |Json(b): Json<Value>| {
                        let f = Arc::clone(&f);
                        async move {
                            let mut g = f.lock().unwrap();
                            g.calls.push("dns.create".into());
                            let rec = ("rec-new".to_string(), "CNAME".to_string(), b["name"].as_str().unwrap().to_string(), b["content"].as_str().unwrap().to_string());
                            g.dns.push(rec);
                            ok(json!({ "id": "rec-new", "type": "CNAME", "content": b["content"] }))
                        }
                    }
                }),
            )
            .route(
                "/zones/zone1/dns_records/{id}",
                axum::routing::put({
                    let f = Arc::clone(&f);
                    move |AxPath(id): AxPath<String>, Json(b): Json<Value>| {
                        let f = Arc::clone(&f);
                        async move {
                            let mut g = f.lock().unwrap();
                            g.calls.push(format!("dns.replace {id}"));
                            for r in g.dns.iter_mut().filter(|r| r.0 == id) {
                                r.1 = "CNAME".into();
                                r.3 = b["content"].as_str().unwrap().into();
                            }
                            ok(json!({ "id": id, "type": "CNAME", "content": b["content"] }))
                        }
                    }
                }),
            )
            .route(
                "/accounts/acc1/cfd_tunnel",
                axum::routing::post({
                    let f = Arc::clone(&f);
                    move |Json(b): Json<Value>| {
                        let f = Arc::clone(&f);
                        async move {
                            let mut g = f.lock().unwrap();
                            g.calls.push("tunnel.create".into());
                            g.tunnels.push("tun1".into());
                            assert_eq!(b["config_src"], "cloudflare");
                            ok(json!({ "id": "tun1", "name": b["name"] }))
                        }
                    }
                }),
            )
            .route(
                "/accounts/acc1/cfd_tunnel/tun1/configurations",
                axum::routing::put({
                    let f = Arc::clone(&f);
                    move |Json(b): Json<Value>| {
                        let f = Arc::clone(&f);
                        async move {
                            f.lock().unwrap().ingress = Some(b["config"]["ingress"].clone());
                            ok(json!({}))
                        }
                    }
                }),
            )
            .route(
                "/accounts/acc1/cfd_tunnel/tun1/token",
                axget(|| async { ok(json!("connector-token")) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}"), fake)
    }

    #[tokio::test]
    async fn provision_creates_tunnel_route_and_dns() {
        let (base, fake) = fake_api(None).await;
        let http = reqwest::Client::new();
        let cf = Cloudflare {
            http: &http,
            base: &base,
            token: "t",
        };
        let p = provision(
            &cf,
            "sovrel.example.com",
            "http://127.0.0.1:8080",
            false,
            None,
        )
        .await
        .unwrap();
        assert_eq!(p.tunnel_id, "tun1");
        assert_eq!(p.zone_name, "example.com");
        assert_eq!(p.connector_token.as_str(), "connector-token");
        let g = fake.lock().unwrap();
        assert_eq!(g.calls, vec!["tunnel.create", "dns.create"]);
        assert_eq!(g.dns[0].3, "tun1.cfargotunnel.com");
        let ingress = g.ingress.as_ref().unwrap();
        assert_eq!(ingress[0]["hostname"], "sovrel.example.com");
        assert_eq!(ingress[0]["service"], "http://127.0.0.1:8080");
        assert_eq!(ingress[1]["service"], "http_status:404");
    }

    #[tokio::test]
    async fn provision_refuses_a_taken_hostname_before_creating_anything() {
        let (base, fake) = fake_api(Some(("CNAME", "other.cfargotunnel.com"))).await;
        let http = reqwest::Client::new();
        let cf = Cloudflare {
            http: &http,
            base: &base,
            token: "t",
        };
        let err = provision(
            &cf,
            "sovrel.example.com",
            "http://127.0.0.1:8080",
            false,
            None,
        )
        .await
        .err()
        .unwrap();
        assert!(matches!(err, CfError::DnsTaken { .. }));
        assert!(
            fake.lock().unwrap().calls.is_empty(),
            "nothing may be created"
        );

        // Asked to replace: the old record is rewritten, not duplicated.
        let p = provision(
            &cf,
            "sovrel.example.com",
            "http://127.0.0.1:8080",
            true,
            None,
        )
        .await
        .unwrap();
        let g = fake.lock().unwrap();
        assert_eq!(g.calls, vec!["tunnel.create", "dns.replace rec-old"]);
        assert_eq!(g.dns.len(), 1);
        assert_eq!(g.dns[0].3, "tun1.cfargotunnel.com");
        assert_eq!(p.dns_record_id, "rec-old");
    }

    #[tokio::test]
    async fn unknown_domain_is_explained() {
        let (base, _) = fake_api(None).await;
        let http = reqwest::Client::new();
        let cf = Cloudflare {
            http: &http,
            base: &base,
            token: "t",
        };
        match provision(
            &cf,
            "sovrel.other.org",
            "http://127.0.0.1:8080",
            false,
            None,
        )
        .await
        {
            Err(CfError::Api(m)) => assert!(m.contains("sovrel.other.org"), "{m}"),
            _ => panic!("expected an error"),
        }
    }

    #[tokio::test]
    async fn tokens_move_to_the_newest_vault_key() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let db = sqlx::PgPool::connect(&url).await.unwrap();
        sqlx::migrate!("../../migrations").run(&db).await.unwrap();
        let k1 = format!("1:{}", "11".repeat(32));
        let old = TokenVault::from_env_str(&k1).unwrap();
        let new = TokenVault::from_env_str(&format!("{k1},2:{}", "22".repeat(32))).unwrap();
        let api = old.encrypt("api-secret", AAD_API).unwrap();
        let conn = old.encrypt("conn-secret", AAD_CONNECTOR).unwrap();
        sqlx::query("DELETE FROM tunnel_config")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO tunnel_config (hostname, account_id, zone_id, zone_name, tunnel_id, tunnel_name,
                 key_version, api_token, api_token_nonce, connector_token, connector_token_nonce)
             VALUES ('n.example.com', 'a', 'z', 'example.com', 't', 'sovrel-n', $1, $2, $3, $4, $5)",
        )
        .bind(api.key_version)
        .bind(&api.ciphertext)
        .bind(&api.nonce)
        .bind(&conn.ciphertext)
        .bind(&conn.nonce)
        .execute(&db)
        .await
        .unwrap();

        let row = load(&db).await.unwrap().unwrap();
        assert_eq!(row.key_version, 1);
        assert!(reseal(&db, &new, &row).await);
        let row = load(&db).await.unwrap().unwrap();
        assert_eq!(row.key_version, 2);
        assert_eq!(row.stored_api_token(&new).unwrap().as_str(), "api-secret");
        // The connector token is dropped, not moved to the new key.
        assert!(row.connector_token.is_none());
        assert!(row.stored_api_token(&old).is_none());
        sqlx::query("DELETE FROM tunnel_config")
            .execute(&db)
            .await
            .unwrap();
    }
}
