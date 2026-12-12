// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

mod aa_import;
mod account;
mod account_activity;
mod addons;
mod admin;
mod affiliation;
mod api;
mod audit;
mod backup_status;
mod buyback;
mod client_ip;
mod config;
mod contacts;
mod corp_wallet;
mod discord;
mod doctrines;
mod emergency;
mod fitsim;
mod fleets;
mod groups;
mod home;
mod hr_snapshot;
mod it;
mod jobs;
mod leadership;
mod local_admin;
mod local_admin_cli;
mod menu_layout;
mod mfa;
mod modules;
mod oidc;
mod org;
mod pilot;
mod rbac;
mod recruitment;
mod reporter;
mod routes;
mod scopes;
mod session;
mod smart_groups;
mod srp;
mod sso;
mod state_engine;
mod structures;
mod telemetry;
mod throttle;
mod timers;
mod tokens;
mod tunnel;
mod update_check;
mod users;
mod vault;

/// Database tests that delete rows across all characters (retention and scope purges) hold
/// this lock, and so do tests whose rows such a purge would remove. Closing the returned
/// connection releases it.
#[cfg(test)]
pub async fn exclusive_db_test(url: &str) -> sqlx::PgConnection {
    use sqlx::Connection;
    let mut conn = sqlx::PgConnection::connect(url)
        .await
        .expect("connect DATABASE_URL");
    sqlx::query("SELECT pg_advisory_lock(7240019)")
        .execute(&mut conn)
        .await
        .expect("take the test lock");
    conn
}

use axum::{
    Router,
    extract::FromRef,
    http::{HeaderName, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_extra::extract::cookie::Key;
use client_ip::ProxyTrust;
use config::AppConfig;
use esi_engine::{
    client::EsiClient, dogma_file::DogmaFileUpdater, names::NameResolver,
    rate_limit::RateLimitTracker, sde::SdeUpdater,
};
use rust_embed::Embed;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use throttle::{AccountThrottle, OptionalIpThrottle, Throttle};
use tower_http::{
    compression::CompressionLayer, set_header::SetResponseHeaderLayer, trace::TraceLayer,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use vault::TokenVault;

/// Embeds the compiled React/Vite SPA directly inside the Rust binary.
/// Build web/ (npm run build) before compiling in release mode.
#[derive(Embed)]
#[folder = "../../web/dist/"]
#[prefix = ""]
struct SpaAssets;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<AppConfig>,
    pub vault: Arc<TokenVault>,
    pub http: reqwest::Client,
    pub proxy_trust: Arc<ProxyTrust>,
    pub jwks: Arc<sso::JwksCache>,
    /// ID -> name lookups (SDE for static data, cached ESI for characters/corps/alliances/stations).
    pub names: NameResolver,
    /// ESI error-budget / rate-limit state shared by every ESI caller in this process.
    pub esi_limiter: RateLimitTracker,
    /// Authenticated ESI GETs (ETag cache, X-Pages), on the shared limiter.
    pub esi: EsiClient,
    /// Per-account allowance for the /universe lookup endpoints.
    pub lookup_throttle: Arc<AccountThrottle>,
    /// ESI access tokens by character, until shortly before they expire.
    pub token_cache: Arc<tokens::TokenCache>,
    /// Per-client-IP allowance for `/sso/*` and `/discord/*`. `None` is the unknown-IP bucket.
    pub sign_in_throttle: Arc<OptionalIpThrottle>,
    /// `/oauth/authorize`, separate from the EVE sign-in budget.
    pub oidc_authorize_throttle: Arc<OptionalIpThrottle>,
    /// `/oauth/token` and `/oauth/revoke`, keyed by client id and IP.
    pub oidc_token_throttle: Arc<Throttle<throttle::OidcTokenKey>>,
    /// Same endpoints, per IP, so a new client id on every request still hits a limit.
    pub oidc_token_ip_throttle: Arc<OptionalIpThrottle>,
    /// `/oauth/jwks`.
    pub oidc_jwks_throttle: Arc<OptionalIpThrottle>,
    /// `/oauth/userinfo` and end-session. Cheap, public, and not a place to loop.
    pub oidc_userinfo_throttle: Arc<OptionalIpThrottle>,
    /// ESI access tokens lent to apps (`docs/design/esi-token-loan.md`), per app and character.
    pub esi_loan_cache: Arc<oidc::LoanCache>,
    /// ESI mail-body reads, per viewer. The text is fetched from CCP on every view.
    pub mail_read_throttle: Arc<AccountThrottle>,
    /// Encrypts + authenticates short-lived cookies (SSO PKCE state).
    pub cookie_key: Key,
    /// Emergency maintenance. Set by the kill switch; the gate reads it on each request.
    pub maintenance: Arc<AtomicBool>,
}

impl FromRef<AppState> for Key {
    fn from_ref(state: &AppState) -> Self {
        state.cookie_key.clone()
    }
}

/// Connects the API pool. When `DATABASE_MIGRATE_URL` is set, migrations run as that role
/// (the schema owner) and the API then connects as `DATABASE_URL`, which should not own the
/// tables. Without it, one role does both, which is how a single-database install works.
async fn connect_database(config: &AppConfig) -> Result<PgPool, sqlx::Error> {
    if let Some(owner_url) = &config.database_migrate_url {
        let owner = PgPoolOptions::new()
            .max_connections(2)
            .connect(owner_url)
            .await?;
        sqlx::migrate!("../../migrations").run(&owner).await?;
        owner.close().await;
        PgPoolOptions::new()
            .max_connections(20)
            .connect(&config.database_url)
            .await
    } else {
        let db = PgPoolOptions::new()
            .max_connections(20)
            .connect(&config.database_url)
            .await?;
        sqlx::migrate!("../../migrations").run(&db).await?;
        Ok(db)
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--health") {
        std::process::exit(container_health());
    }
    if std::env::args().nth(1).as_deref() == Some("addon") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        // The author kit's commands, for building on a Sovrel host.
        std::process::exit(sovrel_addon::cli::run(&args));
    }
    if std::env::args().nth(1).as_deref() == Some("admin") {
        let args: Vec<String> = std::env::args().skip(2).collect();
        std::process::exit(tokio::runtime::Runtime::new()?.block_on(local_admin_cli::run(&args)));
    }
    if std::env::args().nth(1).as_deref() == Some("mfa-reset") {
        // Character names can hold spaces; quoting is optional.
        let name = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
        std::process::exit(tokio::runtime::Runtime::new()?.block_on(mfa_reset(name)));
    }
    // Load .env before the async runtime starts. A host file would otherwise leave the
    // tunnel token in this process for the lifetime of the runtime's threads.
    let dotenv_path = dotenvy::dotenv().ok();
    // SAFETY: no other thread exists yet. `remove_var` is unsafe because it races with
    // concurrent reads of the process environment; the runtime has not been created.
    unsafe { std::env::remove_var("CLOUDFLARE_TUNNEL_TOKEN") }
    tokio::runtime::Runtime::new()?.block_on(async_main(dotenv_path))
}

async fn async_main(
    dotenv_path: Option<std::path::PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "core_api=debug,esi_engine=info,tower_http=info,sqlx=warn".into()
            }),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Fail at boot, not on the first login, if the JWT crypto backend is misconfigured.
    if jsonwebtoken::crypto::CryptoProvider::try_get_default().is_none() {
        return Err(
            "jsonwebtoken has no crypto backend; enable exactly one of rust_crypto / aws_lc_rs"
                .into(),
        );
    }

    if let Some(path) = &dotenv_path {
        tracing::info!(path = %path.display(), "Loaded environment from .env");
    }

    let config = Arc::new(AppConfig::from_env()?);
    tracing::info!(
        client_id = %config.eve_client_id,
        "EVE SSO configured"
    );
    let vault = Arc::new(TokenVault::from_env_str(&config.vault_master_keys)?);
    let cookie_key = Key::from(&vault.derive_subkey("cookie-private")[..]);
    let proxy_trust = Arc::new(ProxyTrust::new(
        &config.trusted_proxies,
        config.trust_cloudflare_ips,
        &config.cf_header_peers,
    )?);

    let user_agent = format!(
        "Sovrel/{} (+{})",
        env!("CARGO_PKG_VERSION"),
        config.public_url
    );
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(&user_agent)
        .build()?;
    // SDE tables are tens of megabytes: no total deadline (a slow link must still finish), but
    // give up on a connection that stalls.
    let sde_http = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .user_agent(&user_agent)
        .build()?;

    let db = connect_database(&config).await?;
    tracing::info!("PostgreSQL connected and migrations verified");
    emergency::interrupt_running(&db).await;
    let maintenance = Arc::new(AtomicBool::new(emergency::read_maintenance(&db).await?));
    if maintenance.load(Ordering::Relaxed) {
        tracing::warn!(
            "Maintenance mode is on. Only sign-in, health, and the emergency actions are served."
        );
    }

    proxy_trust.spawn_cloudflare_refresh(http.clone());
    spawn_session_cleanup(db.clone());
    spawn_sde_sync(sde_http, db.clone());

    let esi_limiter = RateLimitTracker::default();
    let state = AppState {
        names: NameResolver::new(http.clone(), db.clone(), esi_limiter.clone()),
        esi: EsiClient::new(db.clone(), &user_agent, None)?.with_limiter(esi_limiter.clone()),
        esi_limiter,
        lookup_throttle: Arc::new(AccountThrottle::new(api::LOOKUPS_PER_MINUTE)),
        sign_in_throttle: Arc::new(OptionalIpThrottle::new(throttle::SIGN_IN_PER_MINUTE)),
        oidc_authorize_throttle: Arc::new(OptionalIpThrottle::new(
            config.oidc_authorize_per_minute,
        )),
        oidc_token_throttle: Arc::new(Throttle::new(config.oidc_token_per_minute)),
        oidc_token_ip_throttle: Arc::new(OptionalIpThrottle::new(config.oidc_token_ip_per_minute)),
        oidc_jwks_throttle: Arc::new(OptionalIpThrottle::new(config.oidc_jwks_per_minute)),
        oidc_userinfo_throttle: Arc::new(OptionalIpThrottle::new(60)),
        mail_read_throttle: Arc::new(AccountThrottle::new(10)),
        esi_loan_cache: Arc::new(oidc::LoanCache::default()),
        token_cache: Arc::default(),
        db,
        config: Arc::clone(&config),
        vault,
        http,
        proxy_trust,
        jwks: Arc::new(sso::JwksCache::new()),
        cookie_key,
        maintenance,
    };
    jobs::spawn(state.clone());
    telemetry::spawn(state.clone());
    update_check::spawn(&state);
    tunnel::start(&state).await;
    if let Err(e) = oidc::reseal_signing_keys(&state.db, &state.vault).await {
        tracing::error!(error = ?e, "OIDC signing keys were not re-sealed");
    }

    let api_routes = Router::new()
        .route("/health", get(api::health))
        .route("/source", get(api::source))
        .route("/admin/health", get(api::admin_health))
        .route("/me", get(api::me))
        .route("/me/sessions", get(session::list_mine))
        .route("/me/sessions/revoke-others", post(session::revoke_others))
        .route("/me/export", get(api::export_mine))
        .route("/me/erase", post(api::erase_mine))
        .route("/universe/names", get(api::universe_names))
        .route("/universe/types", get(api::universe_types))
        .route("/showcase", get(api::showcase))
        .merge(admin::router())
        .merge(groups::router())
        .merge(smart_groups::router())
        .merge(scopes::router())
        .merge(modules::router())
        .merge(menu_layout::router())
        .merge(addons::router())
        .merge(org::router())
        .merge(home::router())
        .merge(pilot::router())
        .merge(leadership::router())
        .merge(users::router())
        .merge(account::router())
        .merge(account_activity::router())
        .merge(hr_snapshot::router())
        .merge(recruitment::router())
        .merge(aa_import::router())
        .merge(corp_wallet::router())
        .merge(structures::router())
        .merge(timers::router())
        .merge(fleets::router())
        .merge(doctrines::router())
        .merge(srp::router())
        .merge(buyback::router())
        .merge(audit::router())
        .merge(reporter::api::router())
        .merge(tunnel::router())
        .merge(emergency::router())
        .merge(it::router())
        .merge(mfa::router())
        .merge(local_admin::router())
        .merge(telemetry::router())
        .merge(discord::api_router())
        .merge(oidc::api_router());

    let sign_in_limit =
        axum::middleware::from_fn_with_state(state.clone(), throttle::limit_sign_in);
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(oidc::discovery))
        .route(
            "/.well-known/oauth-authorization-server",
            get(oidc::discovery),
        )
        .merge(oidc::public_router())
        .merge(oidc::read_router())
        .merge(oidc::limited_router())
        .merge(addons::pages::ui_router())
        .nest("/api/v1", api_routes)
        .nest("/sso", sso::router().layer(sign_in_limit.clone()))
        .nest("/discord", discord::oauth_router().layer(sign_in_limit))
        .fallback(serve_spa);
    // Modules turned off on Admin → Organisation answer 404.
    let app = app.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        modules::gate,
    ));
    // The maintenance gate sits inside the security headers, so a 503 still carries them.
    let app = app.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        emergency::gate,
    ));
    // Counts 5xx responses for the opt-in telemetry report (a number, nothing else).
    let app = app.layer(axum::middleware::from_fn(telemetry::count_server_errors));
    let app = with_security_headers(app, config.is_https(), config.hsts_include_subdomains)
        .layer(CompressionLayer::new())
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &axum::http::Request<_>| {
                tracing::info_span!(
                    "http-request",
                    method = %req.method(),
                    uri = %redacted_uri(req.uri()),
                )
            }),
        )
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&config.bind_addr).await?;
    session::set_local_port(listener.local_addr()?.port());
    tracing::info!(
        bind = %config.bind_addr,
        public_url = %config.public_url,
        "Sovrel core-api listening"
    );

    // ConnectInfo exposes the TCP peer so client_ip can apply TRUSTED_PROXIES.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Deletes expired sessions hourly so the table doesn't grow without bound.
fn spawn_session_cleanup(db: PgPool) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            let _ = sqlx::query(
                "DELETE FROM character_snapshots cs
                 USING characters c
                 WHERE cs.character_id = c.character_id AND c.is_main
                   AND c.updated_at < NOW() - INTERVAL '90 days'
                   AND NOT EXISTS (
                     SELECT 1 FROM org_units u
                     WHERE (u.kind = 'corporation' AND u.eve_id = c.corporation_id)
                        OR (u.kind = 'alliance' AND c.alliance_id IS NOT NULL AND u.eve_id = c.alliance_id)
                   )",
            )
            .execute(&db)
            .await;
            match sqlx::query("DELETE FROM sessions WHERE expires_at < NOW() OR last_seen_at < NOW() - INTERVAL '12 hours'")
                .execute(&db)
                .await
            {
                Ok(r) if r.rows_affected() > 0 => {
                    tracing::debug!(removed = r.rows_affected(), "Expired sessions removed")
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "Session cleanup failed"),
            }
            if let Err(e) = addons::purge(&db).await {
                tracing::warn!(error = %e, "Add-on cleanup failed");
            }
            if let Err(e) = oidc::purge_expired(&db).await {
                tracing::warn!(error = %e, "OIDC cleanup failed");
            }
        }
    });
}

/// Browser hardening headers on every response.
///
/// `frame-ancestors 'none'` / `X-Frame-Options: DENY` stop other sites from framing Sovrel
/// (clickjacking the consent and sign-out forms). `form-action` allows this origin, EVE's
/// authorize host, and Discord's. The disclosure form and the Discord link form post here;
/// the browser then follows the redirect. Chrome applies `form-action` to every hop of that
/// submission, so a host missing from the list makes the button appear to do nothing.
fn with_security_headers<S: Clone + Send + Sync + 'static>(
    router: Router<S>,
    is_https: bool,
    include_subdomains: bool,
) -> Router<S> {
    let set = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
    };
    let router = router
        .layer(set(
            header::CONTENT_SECURITY_POLICY,
            // script-src is 'self' only: the embedded UI loads its script from this origin.
            // style-src allows inline styles because the pages set widths and CSS variables
            // in attributes. Images come from this origin and CCP's image server.
            // form-action stays an allowlist: the disclosure form (same origin), then the
            // redirect to EVE's login, and the redirect from POST /discord/link to Discord.
            // script-src and connect-src stay 'self'. Discord is a navigation target only.
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' https://images.evetech.net data:; connect-src 'self'; font-src 'self'; form-action 'self' https://login.eveonline.com https://discord.com; frame-ancestors 'none'; base-uri 'self'; object-src 'none'",
        ))
        .layer(set(header::X_FRAME_OPTIONS, "DENY"))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(
            header::REFERRER_POLICY,
            "strict-origin-when-cross-origin",
        ));
    if is_https {
        let value = if include_subdomains {
            "max-age=31536000; includeSubDomains"
        } else {
            "max-age=31536000"
        };
        router.layer(set(header::STRICT_TRANSPORT_SECURITY, value))
    } else {
        router
    }
}

/// Drops the query string on paths that carry an authorization code or OIDC request.
fn redacted_uri(uri: &axum::http::Uri) -> String {
    let path = uri.path();
    if matches!(
        path,
        "/sso/callback" | "/discord/callback" | "/oauth/authorize"
    ) {
        path.to_string()
    } else {
        uri.to_string()
    }
}

/// Docker healthcheck. The image has no shell utilities, so the binary asks itself.
/// `core-api mfa-reset <main character name>`: see [`mfa::reset`]. Needs only `DATABASE_URL`.
async fn mfa_reset(name: String) -> i32 {
    dotenvy::dotenv().ok();
    if name.trim().is_empty() {
        eprintln!("usage: core-api mfa-reset <main character name>");
        return 2;
    }
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("DATABASE_URL is not set");
        return 2;
    };
    let db = match sqlx::PgPool::connect(&url).await {
        Ok(db) => db,
        Err(e) => {
            eprintln!("can't reach the database: {e}");
            return 1;
        }
    };
    match mfa::reset(&db, name.trim()).await {
        Ok(msg) => {
            println!("{msg}");
            0
        }
        Err(msg) => {
            eprintln!("{msg}");
            1
        }
    }
}

fn container_health() -> i32 {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;
    let port = std::env::var("BIND_ADDR")
        .ok()
        .and_then(|s| s.rsplit_once(':').and_then(|(_, p)| p.parse().ok()))
        .unwrap_or(8080);
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
        return 1;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let req = "GET /api/v1/health HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
    if stream.write_all(req.as_bytes()).is_err() {
        return 1;
    }
    let mut buf = String::new();
    if stream.read_to_string(&mut buf).is_err() {
        return 1;
    }
    if buf
        .lines()
        .next()
        .is_some_and(|line| line.contains(" 200 "))
    {
        0
    } else {
        1
    }
}

/// After a successful (or no-op) check, look for a new SDE release this often.
const SDE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 3600);
/// After a failed import, retry this soon: names show as raw IDs until an import succeeds.
const SDE_RETRY_AFTER_FAILURE: Duration = Duration::from_secs(15 * 60);

/// Imports CCP's SDE at boot and checks for a new release every 6 hours. Type, system, region
/// and faction names come from these tables, so a fresh install shows raw IDs until the first
/// import finishes (a minute or two). The fit simulator's data file (`sde.dat` from
/// EVEShip.fit) is checked in the same loop; a failure of either retries sooner.
fn spawn_sde_sync(http: reqwest::Client, db: PgPool) {
    tokio::spawn(async move {
        let dogma = DogmaFileUpdater::new(http.clone(), db.clone());
        let updater = SdeUpdater::new(http, db);
        loop {
            it::sde_started();
            let result = updater.sync_if_outdated().await;
            it::sde_finished(
                result
                    .as_ref()
                    .map(|imported| *imported)
                    .map_err(|e| e.to_string()),
            );
            let mut wait = match result {
                Ok(_) => SDE_CHECK_INTERVAL,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        retry_in_mins = SDE_RETRY_AFTER_FAILURE.as_secs() / 60,
                        "SDE sync failed"
                    );
                    SDE_RETRY_AFTER_FAILURE
                }
            };
            if let Err(e) = dogma.sync_if_outdated().await {
                tracing::warn!(
                    error = %e,
                    retry_in_mins = SDE_RETRY_AFTER_FAILURE.as_secs() / 60,
                    "Fit simulator data sync failed"
                );
                wait = SDE_RETRY_AFTER_FAILURE;
            }
            // The IT page can ask for a check sooner.
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = it::sde_wake().notified() => {}
            }
        }
    });
}

async fn serve_spa(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');

    // Never fall back to index.html for unknown API/auth routes
    if path.starts_with("api/")
        || path.starts_with("sso/")
        || path.starts_with("oauth2/")
        || path == "ext"
        || path.starts_with("ext/")
    {
        return (StatusCode::NOT_FOUND, "Endpoint not found").into_response();
    }

    let requested = if path.is_empty() { "index.html" } else { path };

    // Hashed build assets either exist or are a hard 404. Falling back to index.html here
    // would serve HTML under a JS/CSS URL with a year-long immutable cache header.
    let is_build_asset = requested.starts_with("assets/");

    let (served_path, content) = match SpaAssets::get(requested) {
        Some(c) => (requested, c),
        None if is_build_asset => {
            return (StatusCode::NOT_FOUND, "Asset not found").into_response();
        }
        None => match SpaAssets::get("index.html") {
            Some(c) => ("index.html", c),
            None => {
                return (
                    StatusCode::OK,
                    "Sovrel Core API is running. Build web/dist to serve the embedded Tactical Industrial UI.",
                )
                    .into_response();
            }
        },
    };

    // MIME type and caching are derived from the file actually served, not the URL requested.
    let mime = mime_guess::from_path(served_path).first_or_octet_stream();
    let cache_control = if served_path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime.as_ref()),
            (header::CACHE_CONTROL, cache_control),
        ],
        content.data,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};

    fn hdr(res: &Response, name: header::HeaderName) -> String {
        res.headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    }

    /// These tests need `web/dist` built (npm run build) so real assets are embedded.
    fn first_built_asset() -> Option<String> {
        SpaAssets::iter()
            .find(|p| p.starts_with("assets/") && p.ends_with(".js"))
            .map(|p| p.to_string())
    }

    #[tokio::test]
    async fn missing_hashed_asset_is_404_not_cached_html() {
        let res = serve_spa("/assets/index-doesnotexist.js".parse().unwrap()).await;
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert!(!hdr(&res, CACHE_CONTROL).contains("immutable"));
    }

    #[tokio::test]
    async fn client_route_falls_back_to_index_as_html() {
        let Some(_) = first_built_asset() else { return };
        for path in ["/ops/timers", "/characters", "/"] {
            let res = serve_spa(path.parse().unwrap()).await;
            assert_eq!(res.status(), StatusCode::OK, "{path}");
            assert!(hdr(&res, CONTENT_TYPE).starts_with("text/html"), "{path}");
            assert_eq!(hdr(&res, CACHE_CONTROL), "no-cache", "{path}");
        }
    }

    #[tokio::test]
    async fn real_asset_is_immutable_with_correct_type() {
        let Some(asset) = first_built_asset() else {
            return;
        };
        let res = serve_spa(format!("/{asset}").parse().unwrap()).await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(hdr(&res, CONTENT_TYPE).contains("javascript"));
        assert!(hdr(&res, CACHE_CONTROL).contains("immutable"));
    }

    async fn headers_of(is_https: bool) -> axum::http::HeaderMap {
        use tower::ServiceExt;
        let app = with_security_headers(
            Router::new().route("/", get(|| async { "ok" })),
            is_https,
            false,
        );
        app.oneshot(axum::http::Request::new(axum::body::Body::empty()))
            .await
            .unwrap()
            .headers()
            .clone()
    }

    #[tokio::test]
    async fn security_headers_block_framing() {
        let h = headers_of(false).await;
        assert_eq!(h[header::X_FRAME_OPTIONS], "DENY");
        let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        // Chrome checks form-action against the redirect that follows a form POST.
        // POST /discord/link answers with a redirect to https://discord.com/oauth2/authorize,
        // and POST /sso/start answers with a redirect to EVE. Both hosts have to be named.
        // The rest of the policy stays closed: Discord is not a script or connect source.
        let form_action = csp
            .split(';')
            .map(str::trim)
            .find(|d| d.starts_with("form-action"))
            .unwrap();
        assert_eq!(
            form_action,
            "form-action 'self' https://login.eveonline.com https://discord.com"
        );
        assert!(csp.contains("frame-ancestors 'none'"));
        assert!(csp.contains("script-src 'self'"));
        assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
        for directive in csp.split(';').map(str::trim) {
            if directive.starts_with("script-src")
                || directive.starts_with("connect-src")
                || directive.starts_with("default-src")
            {
                assert!(
                    !directive.contains("discord.com"),
                    "Discord must not be a script or connect source: {directive}"
                );
            }
        }
        assert_eq!(h[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(!h.contains_key(header::STRICT_TRANSPORT_SECURITY));
        let hsts = headers_of(true).await;
        assert_eq!(hsts[header::STRICT_TRANSPORT_SECURITY], "max-age=31536000");
        let with_sub =
            with_security_headers(Router::new().route("/", get(|| async { "ok" })), true, true);
        use tower::ServiceExt;
        let sub = with_sub
            .oneshot(axum::http::Request::new(axum::body::Body::empty()))
            .await
            .unwrap();
        assert_eq!(
            sub.headers()[header::STRICT_TRANSPORT_SECURITY],
            "max-age=31536000; includeSubDomains"
        );
    }

    #[test]
    fn callback_logs_drop_the_query_string() {
        assert_eq!(
            redacted_uri(&"/sso/callback?code=secret&state=s".parse().unwrap()),
            "/sso/callback"
        );
        assert_eq!(
            redacted_uri(&"/oauth/authorize?nonce=n".parse().unwrap()),
            "/oauth/authorize"
        );
        assert_eq!(
            redacted_uri(&"/api/v1/me?x=1".parse().unwrap()),
            "/api/v1/me?x=1"
        );
    }

    #[tokio::test]
    async fn api_paths_never_fall_back() {
        for path in ["/api/v1/nope", "/ext", "/ext/v1/users"] {
            let res = serve_spa(path.parse().unwrap()).await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
        }
    }
}
