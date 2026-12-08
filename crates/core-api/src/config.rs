// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use std::{env, fmt};

pub const DEFAULT_TRUSTED_PROXIES: &str = "127.0.0.1/32,::1/128";

/// Repository linked from the web UI when `SOURCE_URL` is unset (AGPL section 13).
pub const DEFAULT_SOURCE_URL: &str = "https://github.com/Thrainkrilleve/Sovrel";

/// Default and limits for AFFILIATION_INTERVAL_MINUTES. CCP caches affiliation for an hour, so
/// checking more often only returns the same answer.
pub const AFFILIATION_INTERVAL_DEFAULT: u32 = 60;
const AFFILIATION_INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 60..=1440;

/// Runtime configuration. `Debug` is implemented by hand so secrets (vault keys, client secret,
/// database password) can never end up in logs.
#[derive(Clone)]
pub struct AppConfig {
    pub bind_addr: String,
    pub public_url: String,
    /// Repository offered to people using this network service (AGPL section 13).
    pub source_url: String,
    pub database_url: String,
    /// When set, migrations run as this role (the schema owner). `database_url` is then the
    /// non-owner role the API uses, which cannot change the schema or disable audit triggers.
    pub database_migrate_url: Option<String>,
    pub eve_client_id: String,
    /// Optional. When set, the SSO token exchange authenticates with HTTP Basic
    /// (client_id:secret) in addition to PKCE. Required to refresh tokens for apps CCP
    /// registered as confidential (web) clients.
    pub eve_client_secret: Option<String>,
    pub vault_master_keys: String,
    pub trust_cloudflare_ips: bool,
    pub trusted_proxies: Vec<String>,
    /// Peers that may set `CF-Connecting-IP`, besides Cloudflare's own ranges and loopback.
    pub cf_header_peers: Vec<String>,
    /// `Strict-Transport-Security` includes `includeSubDomains` only when the operator says
    /// every name under the parent is HTTPS.
    pub hsts_include_subdomains: bool,
    /// Version of the sensitive-scope consent policy currently shown to pilots.
    /// Consent submitted for any other version is rejected.
    pub consent_policy_version: String,
    /// Discord sync; `None` (feature off) unless all four DISCORD_* settings are present.
    pub discord: Option<DiscordConfig>,
    /// Each character's corporation / alliance is re-checked this often (minutes).
    pub affiliation_interval_mins: u32,
    /// TUNNEL_CONNECTOR=external: a separate cloudflared service holds CLOUDFLARE_TUNNEL_TOKEN.
    /// The API does not receive that token. Admin → Tunnel is read-only while this is set.
    pub tunnel_external: bool,
    /// Where the connector sends traffic. Compose sets `http://sovrel:8080`. Unset uses the
    /// bind address, which is what a cloudflared on the same machine would use.
    pub tunnel_origin: Option<String>,
    /// `/oauth/authorize` requests per minute per client IP.
    pub oidc_authorize_per_minute: u32,
    /// `/oauth/token` and `/oauth/revoke` requests per minute per client id and IP.
    pub oidc_token_per_minute: u32,
    /// Same endpoints, per client IP, so rotating client ids cannot skip the limit.
    pub oidc_token_ip_per_minute: u32,
    /// `/oauth/jwks` requests per minute per client IP.
    pub oidc_jwks_per_minute: u32,
    /// Where ESI refresh tokens are revoked. Defaults to CCP. Tests point it at a local server.
    pub eve_revoke_url: String,
    /// Where the opt-in daily telemetry report goes. `None`: telemetry can't be turned on
    /// (TELEMETRY_URL=off, or no receiver configured). See `telemetry.rs`.
    pub telemetry_url: Option<String>,
    /// Look up the latest Sovrel release once a day (UPDATE_CHECK, on by default). See
    /// `update_check.rs`.
    pub update_check: bool,
}

#[derive(Clone)]
pub struct DiscordConfig {
    /// The Discord application's ID (OAuth2 client ID; also the bot's user ID).
    pub client_id: String,
    pub client_secret: String,
    pub bot_token: String,
    pub guild_id: u64,
    /// Set each linked member's server nickname to their main character's name.
    pub set_nicknames: bool,
    /// Discord REST origin, no trailing slash. Production always uses [`DISCORD_API_BASE`].
    /// This is not an environment setting: reading a host from the environment would send
    /// the bot token wherever that host pointed.
    pub api_base: String,
}

/// Discord's public REST API. The browser authorize URL is separate (`discord.com/oauth2/authorize`).
pub const DISCORD_API_BASE: &str = "https://discord.com/api/v10";

impl DiscordConfig {
    /// `path` starts with `/`, for example `/oauth2/token`.
    pub fn api(&self, path: &str) -> String {
        debug_assert!(path.starts_with('/'));
        format!("{}{path}", self.api_base.trim_end_matches('/'))
    }

    fn from_env() -> Result<Option<Self>, String> {
        let get = |k: &str| {
            env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let keys = [
            "DISCORD_CLIENT_ID",
            "DISCORD_CLIENT_SECRET",
            "DISCORD_BOT_TOKEN",
            "DISCORD_GUILD_ID",
        ];
        let values: Vec<Option<String>> = keys.iter().map(|k| get(k)).collect();
        if values.iter().all(Option::is_none) {
            return Ok(None);
        }
        let missing: Vec<&str> = keys
            .iter()
            .zip(&values)
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| *k)
            .collect();
        if !missing.is_empty() {
            tracing::warn!(
                missing = ?missing,
                "Discord sync is off: set all four DISCORD_* settings to turn it on"
            );
            return Ok(None);
        }
        let [client_id, client_secret, bot_token, guild] =
            <[Option<String>; 4]>::try_from(values).expect("four keys");
        let guild_id = guild
            .unwrap()
            .parse::<u64>()
            .map_err(|_| "DISCORD_GUILD_ID must be the server's numeric ID".to_string())?;
        Ok(Some(Self {
            client_id: client_id.unwrap(),
            client_secret: client_secret.unwrap(),
            bot_token: bot_token.unwrap(),
            guild_id,
            set_nicknames: get("DISCORD_SET_NICKNAMES")
                .map(|v| !v.eq_ignore_ascii_case("false"))
                .unwrap_or(true),
            api_base: DISCORD_API_BASE.to_string(),
        }))
    }
}

fn per_minute(name: &str, default: u32) -> Result<u32, String> {
    match env::var(name) {
        Ok(v) if !v.trim().is_empty() => {
            let n: u32 = v
                .trim()
                .parse()
                .map_err(|_| format!("{name} must be a whole number"))?;
            if !(1..=10_000).contains(&n) {
                return Err(format!("{name} must be between 1 and 10000"));
            }
            Ok(n)
        }
        _ => Ok(default),
    }
}

impl AppConfig {
    pub fn from_env() -> Result<Self, String> {
        let public_url = env::var("PUBLIC_URL")
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
            .to_string();
        if public_url.is_empty() {
            return Err(
                "PUBLIC_URL is required: the exact address pilots use, for example \
                 https://auth.example.com (http://localhost:8080 for local testing)"
                    .into(),
            );
        }

        let database_url = env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL environment variable is required".to_string())?;
        let dev_single_role = env::var("SOVREL_DEV_SINGLE_ROLE")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let database_migrate_url = env::var("DATABASE_MIGRATE_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if database_migrate_url.is_none() && !dev_single_role {
            return Err(
                "DATABASE_MIGRATE_URL is required so the API is not the schema owner. \
                 Set SOVREL_DEV_SINGLE_ROLE=true only for a single-role development database."
                    .into(),
            );
        }

        let eve_client_id = env::var("EVE_CLIENT_ID")
            .unwrap_or_default()
            .trim()
            .to_string();
        let eve_client_secret = env::var("EVE_CLIENT_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if eve_client_secret.is_none() {
            return Err(
                "EVE_CLIENT_SECRET is required: the Secret Key of your EVE application \
                 (developers.eveonline.com)"
                    .into(),
            );
        }

        let vault_master_keys = env::var("VAULT_MASTER_KEYS")
            .map_err(|_| "VAULT_MASTER_KEYS environment variable is required".to_string())?;

        // A binary started with no .env must not listen on every interface. Compose sets
        // BIND_ADDR=0.0.0.0:8080 inside the container so the published loopback port works.
        let bind_addr = env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_string());

        let trust_cloudflare_ips = env::var("TRUST_CLOUDFLARE_IPS")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        // Default to loopback only: trusting whole private ranges would let any host on the
        // LAN or Docker network forge X-Forwarded-For into audit and consent logs.
        let trusted_proxies_raw = env::var("TRUSTED_PROXIES").ok();
        if trusted_proxies_raw.is_none() {
            tracing::warn!(
                "TRUSTED_PROXIES is not set; only proxies on this machine (127.0.0.1, ::1) are trusted. \
                 Set it to your proxy or tunnel address if one runs elsewhere (e.g. in Docker). \
                 Requests whose client IP cannot be resolved share one rate-limit bucket."
            );
        }
        let trusted_proxies = trusted_proxies_raw
            .unwrap_or_else(|| DEFAULT_TRUSTED_PROXIES.to_string())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let cf_header_peers = env::var("CF_HEADER_PEERS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let hsts_include_subdomains = env::var("HSTS_INCLUDE_SUBDOMAINS")
            .map(|v| v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let consent_policy_version = env::var("CONSENT_POLICY_VERSION")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "3".to_string());

        if eve_client_id.is_empty() {
            tracing::warn!(
                "EVE_CLIENT_ID is not set; EVE SSO login will fail until it is configured"
            );
        }

        let discord = DiscordConfig::from_env()?;

        let affiliation_interval_mins = match env::var("AFFILIATION_INTERVAL_MINUTES") {
            Ok(v) if !v.trim().is_empty() => {
                let n: u32 = v.trim().parse().map_err(|_| {
                    "AFFILIATION_INTERVAL_MINUTES must be a whole number of minutes".to_string()
                })?;
                if !AFFILIATION_INTERVAL_RANGE.contains(&n) {
                    return Err(format!(
                        "AFFILIATION_INTERVAL_MINUTES must be between {} and {}",
                        AFFILIATION_INTERVAL_RANGE.start(),
                        AFFILIATION_INTERVAL_RANGE.end()
                    ));
                }
                n
            }
            _ => AFFILIATION_INTERVAL_DEFAULT,
        };

        let non_empty = |k: &str| {
            env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let tunnel_external =
            non_empty("TUNNEL_CONNECTOR").is_some_and(|v| v.eq_ignore_ascii_case("external"));
        let tunnel_origin = non_empty("TUNNEL_ORIGIN");
        let oidc_authorize_per_minute = per_minute(
            "OIDC_AUTHORIZE_PER_MINUTE",
            crate::throttle::OIDC_AUTHORIZE_PER_MINUTE_DEFAULT,
        )?;
        let oidc_token_per_minute = per_minute(
            "OIDC_TOKEN_PER_MINUTE",
            crate::throttle::OIDC_TOKEN_PER_MINUTE_DEFAULT,
        )?;
        let oidc_token_ip_per_minute = per_minute(
            "OIDC_TOKEN_IP_PER_MINUTE",
            crate::throttle::OIDC_TOKEN_IP_PER_MINUTE_DEFAULT,
        )?;
        let oidc_jwks_per_minute = per_minute(
            "OIDC_JWKS_PER_MINUTE",
            crate::throttle::OIDC_JWKS_PER_MINUTE_DEFAULT,
        )?;
        let eve_revoke_url =
            non_empty("EVE_REVOKE_URL").unwrap_or_else(|| crate::sso::EVE_REVOKE_URL.to_string());
        if !(eve_revoke_url.starts_with("https://")
            || eve_revoke_url.starts_with("http://127.0.0.1")
            || eve_revoke_url.starts_with("http://localhost"))
        {
            return Err(
                "EVE_REVOKE_URL must be https, or http on localhost for a test server".into(),
            );
        }

        let source_raw = env::var("SOURCE_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let source_url = resolve_source_url(source_raw.as_deref());
        if source_raw
            .as_deref()
            .is_some_and(|raw| raw.trim_end_matches('/') != source_url)
        {
            tracing::warn!(
                "SOURCE_URL is not a plain http(s) URL without credentials; using the default repository"
            );
        }

        let telemetry_url = parse_telemetry_url(env::var("TELEMETRY_URL").ok().as_deref())?;
        let update_check = parse_update_check(env::var("UPDATE_CHECK").ok().as_deref())?;

        Ok(Self {
            tunnel_external,
            tunnel_origin,
            bind_addr,
            public_url,
            source_url,
            database_url,
            database_migrate_url,
            eve_client_id,
            eve_client_secret,
            vault_master_keys,
            trust_cloudflare_ips,
            trusted_proxies,
            cf_header_peers,
            hsts_include_subdomains,
            consent_policy_version,
            discord,
            affiliation_interval_mins,
            oidc_authorize_per_minute,
            oidc_token_per_minute,
            oidc_token_ip_per_minute,
            oidc_jwks_per_minute,
            eve_revoke_url,
            telemetry_url,
            update_check,
        })
    }

    pub fn is_https(&self) -> bool {
        self.public_url.starts_with("https://")
    }

    /// Origin (scheme://host[:port]) of PUBLIC_URL, for CSRF checks on state-changing POSTs.
    pub fn public_origin(&self) -> String {
        url::Url::parse(&self.public_url)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_else(|_| self.public_url.clone())
    }

    pub fn eve_sso_callback_url(&self) -> String {
        format!("{}/sso/callback", self.public_url)
    }

    pub fn discord_callback_url(&self) -> String {
        format!("{}/discord/callback", self.public_url)
    }

    /// Worst case, in minutes, before a corporation or alliance change reaches Sovrel: CCP's
    /// hour of caching, plus the re-check interval, plus the 5-minute scheduler tick.
    pub fn affiliation_worst_case_mins(&self) -> u32 {
        60 + self.affiliation_interval_mins + 5
    }
}

/// `SOURCE_URL` when it is an http(s) URL with no userinfo, otherwise the default repository.
/// A trailing slash is removed. Credentials are rejected so the value is safe to put in a link.
pub fn resolve_source_url(raw: Option<&str>) -> String {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return DEFAULT_SOURCE_URL.to_string();
    };
    let trimmed = raw.trim_end_matches('/');
    if is_plain_http_url(trimmed) {
        trimmed.to_string()
    } else {
        DEFAULT_SOURCE_URL.to_string()
    }
}

fn is_plain_http_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    (url.scheme() == "https" || url.scheme() == "http")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}

impl fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_db = url::Url::parse(&self.database_url)
            .map(|mut u| {
                if u.password().is_some() {
                    let _ = u.set_password(Some("REDACTED"));
                }
                u.to_string()
            })
            .unwrap_or_else(|_| "REDACTED".into());
        f.debug_struct("AppConfig")
            .field("bind_addr", &self.bind_addr)
            .field("public_url", &self.public_url)
            .field("source_url", &self.source_url)
            .field("database_url", &redacted_db)
            .field(
                "database_migrate_url",
                &self.database_migrate_url.as_ref().map(|_| "REDACTED"),
            )
            .field("eve_client_id", &self.eve_client_id)
            .field(
                "eve_client_secret",
                &self.eve_client_secret.as_ref().map(|_| "REDACTED"),
            )
            .field("vault_master_keys", &"REDACTED")
            .field("trust_cloudflare_ips", &self.trust_cloudflare_ips)
            .field("trusted_proxies", &self.trusted_proxies)
            .field("cf_header_peers", &self.cf_header_peers)
            .field("hsts_include_subdomains", &self.hsts_include_subdomains)
            .field("affiliation_interval_mins", &self.affiliation_interval_mins)
            .field("consent_policy_version", &self.consent_policy_version)
            .field("tunnel_external", &self.tunnel_external)
            .field("tunnel_origin", &self.tunnel_origin)
            .field("oidc_authorize_per_minute", &self.oidc_authorize_per_minute)
            .field("oidc_token_per_minute", &self.oidc_token_per_minute)
            .field("oidc_token_ip_per_minute", &self.oidc_token_ip_per_minute)
            .field("oidc_jwks_per_minute", &self.oidc_jwks_per_minute)
            .field("eve_revoke_url", &self.eve_revoke_url)
            .field("telemetry_url", &self.telemetry_url)
            .field("update_check", &self.update_check)
            .field(
                "discord",
                &self.discord.as_ref().map(|d| {
                    format!(
                        "client_id={} guild_id={} api_base={} client_secret=REDACTED bot_token=REDACTED",
                        d.client_id, d.guild_id, d.api_base
                    )
                }),
            )
            .finish()
    }
}

/// Reads TELEMETRY_URL. Unset or empty: the project's receiver, if one is built in.
/// `off`: telemetry disabled for this install. Anything else must be a plain `https://` URL
/// without credentials, or startup fails.
pub fn parse_telemetry_url(raw: Option<&str>) -> Result<Option<String>, String> {
    let raw = raw.map(str::trim).unwrap_or_default();
    if raw.is_empty() {
        return Ok(crate::telemetry::DEFAULT_RECEIVER.map(str::to_string));
    }
    if raw.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let bad = || "TELEMETRY_URL must be an https:// URL without credentials, or 'off'".to_string();
    let url = url::Url::parse(raw).map_err(|_| bad())?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(bad());
    }
    Ok(Some(url.to_string()))
}

/// Reads UPDATE_CHECK. Unset, empty or `on`: check for new releases. `off`: don't.
pub fn parse_update_check(raw: Option<&str>) -> Result<bool, String> {
    let raw = raw.map(str::trim).unwrap_or_default();
    if raw.is_empty() || raw.eq_ignore_ascii_case("on") {
        Ok(true)
    } else if raw.eq_ignore_ascii_case("off") {
        Ok(false)
    } else {
        Err("UPDATE_CHECK must be 'on' or 'off'".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_rules() {
        assert_eq!(parse_update_check(None), Ok(true));
        assert_eq!(parse_update_check(Some(" ")), Ok(true));
        assert_eq!(parse_update_check(Some("ON")), Ok(true));
        assert_eq!(parse_update_check(Some(" off ")), Ok(false));
        assert!(parse_update_check(Some("false")).is_err());
    }

    #[test]
    fn telemetry_url_rules() {
        assert_eq!(
            parse_telemetry_url(None),
            Ok(crate::telemetry::DEFAULT_RECEIVER.map(str::to_string))
        );
        assert_eq!(parse_telemetry_url(Some(" OFF ")), Ok(None));
        assert_eq!(
            parse_telemetry_url(Some("https://receiver.example/v1/report")),
            Ok(Some("https://receiver.example/v1/report".into()))
        );
        assert!(parse_telemetry_url(Some("http://receiver.example/v1/report")).is_err());
        assert!(parse_telemetry_url(Some("https://user:pw@receiver.example/")).is_err());
        assert!(parse_telemetry_url(Some("not a url")).is_err());
    }

    #[test]
    fn debug_output_redacts_secrets() {
        let cfg = AppConfig {
            bind_addr: "127.0.0.1:8080".into(),
            public_url: "http://localhost:8080".into(),
            source_url: DEFAULT_SOURCE_URL.into(),
            database_url: "postgres://sovrel:hunter2@db:5432/sovrel".into(),
            database_migrate_url: None,
            eve_client_id: "public-id".into(),
            eve_client_secret: Some("top-secret-value".into()),
            vault_master_keys: "1:deadbeef".into(),
            trust_cloudflare_ips: false,
            trusted_proxies: vec![],
            cf_header_peers: vec![],
            hsts_include_subdomains: false,
            consent_policy_version: "1".into(),
            discord: Some(DiscordConfig {
                client_id: "1234".into(),
                client_secret: "discord-secret-value".into(),
                bot_token: "bot-token-value".into(),
                guild_id: 42,
                set_nicknames: true,
                api_base: DISCORD_API_BASE.into(),
            }),
            affiliation_interval_mins: AFFILIATION_INTERVAL_DEFAULT,
            tunnel_external: false,
            tunnel_origin: None,
            oidc_authorize_per_minute: 30,
            oidc_token_per_minute: 120,
            oidc_token_ip_per_minute: 60,
            oidc_jwks_per_minute: 60,
            eve_revoke_url: crate::sso::EVE_REVOKE_URL.into(),
            telemetry_url: None,
            update_check: false,
        };
        let out = format!("{cfg:?}");
        assert!(
            !out.contains("hunter2")
                && !out.contains("top-secret-value")
                && !out.contains("deadbeef")
                && !out.contains("discord-secret-value")
                && !out.contains("bot-token-value"),
            "{out}"
        );
        assert!(out.contains("public-id"));
    }

    #[test]
    fn source_url_uses_the_default_unless_given_a_plain_http_url() {
        assert_eq!(resolve_source_url(None), DEFAULT_SOURCE_URL);
        assert_eq!(resolve_source_url(Some("  ")), DEFAULT_SOURCE_URL);
        assert_eq!(
            resolve_source_url(Some("https://example.com/fork/")),
            "https://example.com/fork"
        );
        assert_eq!(
            resolve_source_url(Some("javascript:alert(1)")),
            DEFAULT_SOURCE_URL
        );
        assert_eq!(
            resolve_source_url(Some("https://user:pw@example.com/repo")),
            DEFAULT_SOURCE_URL
        );
    }

    #[test]
    fn discord_api_joins_the_base_and_path() {
        let cfg = DiscordConfig {
            client_id: "placeholder-app".into(),
            client_secret: "placeholder-secret".into(),
            bot_token: "placeholder-bot".into(),
            guild_id: 4242,
            set_nicknames: false,
            api_base: "http://discord.test/".into(),
        };
        assert_eq!(cfg.api("/oauth2/token"), "http://discord.test/oauth2/token");
        assert_eq!(cfg.api("/users/@me"), "http://discord.test/users/@me");
    }
}
