// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Add-ons installed inside Sovrel (`docs/design/addons.md`), slice 1: installing and the
//! add-on's own API and storage.
//!
//! Installing is two steps. **Inspect** stages an uploaded (or fetched) package for 30 minutes
//! and returns what it asks for in plain words, its signature and any problem. **Install**
//! takes the staged package, needs `admin.addons.manage` and a passkey step-up, and is audited.
//!
//! Requests to `/api/v1/addons/<slug>/...` are checked by Sovrel first (session, Guest
//! lockdown, the add-on on) and then handed to its `handle-request` with the caller.

pub mod net;
pub mod org;
pub mod package;
pub mod pages;
pub mod runtime;
pub mod schedule;

use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{any, get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use std::time::Duration;
use url::Url;
use uuid::Uuid;

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    oidc::manifest::{self, Fetch},
    session::{self, CurrentAccount},
};
use package::{Capability, Manifest, Signed};

pub const PERMISSION: &str = "admin.addons.manage";
const MAX_REQUEST: usize = 1024 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
/// Days an uninstalled add-on's data is kept.
const KEEP_DAYS: i32 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/addons", get(list))
        .route(
            "/admin/addons/inspect",
            post(inspect_upload).layer(DefaultBodyLimit::max(package::MAX_PACKAGE)),
        )
        .route("/admin/addons/inspect-url", post(inspect_url))
        .route("/admin/addons/install", post(install))
        .route("/admin/addons/{slug}", axum::routing::delete(uninstall))
        .route("/admin/addons/{slug}/status", put(set_status))
        .route("/admin/addons/{slug}/logs", get(logs))
        .route(
            "/admin/addons/{slug}/jobs/{name}/run",
            post(schedule::run_now),
        )
        .route("/admin/addons/{slug}/discord", put(org::set_webhook))
        .route("/me/addon-consents", get(org::my_consents))
        .route(
            "/me/addon-consents/{slug}",
            put(org::agree).delete(org::withdraw),
        )
        .merge(pages::api_router())
        .route(
            "/addons/{slug}",
            any(call).layer(DefaultBodyLimit::max(MAX_REQUEST)),
        )
        .route(
            "/addons/{slug}/",
            any(call).layer(DefaultBodyLimit::max(MAX_REQUEST)),
        )
        .route(
            "/addons/{slug}/{*rest}",
            any(call).layer(DefaultBodyLimit::max(MAX_REQUEST)),
        )
}

fn require(account: &CurrentAccount) -> Result<(), AdminError> {
    account
        .require(PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))
}

#[derive(Serialize)]
struct AddonView {
    id: Uuid,
    slug: String,
    name: String,
    version: String,
    description: Option<String>,
    author: Option<String>,
    homepage: Option<String>,
    status: String,
    fingerprint: Option<String>,
    capabilities: Vec<Capability>,
    used_bytes: i64,
    quota_bytes: i64,
    jobs: Vec<schedule::JobView>,
    /// It posts to Discord, and whether an admin set its channel.
    discord: bool,
    discord_set: bool,
    installed_at: chrono::DateTime<chrono::Utc>,
    updated_at: chrono::DateTime<chrono::Utc>,
    uninstalled_at: Option<chrono::DateTime<chrono::Utc>>,
}

type AddonRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<Vec<u8>>,
    String,
    serde_json::Value,
    chrono::DateTime<chrono::Utc>,
    chrono::DateTime<chrono::Utc>,
    Option<chrono::DateTime<chrono::Utc>>,
    i64,
    bool,
);

async fn list(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<AddonView>>, AdminError> {
    require(&account)?;
    let rows: Vec<AddonRow> = sqlx::query_as(
        "SELECT a.id, a.slug, a.name, a.version, a.author, a.homepage, a.signing_key, a.status,
                a.manifest, a.installed_at, a.updated_at, a.uninstalled_at,
                COALESCE((SELECT SUM(octet_length(k.key) + octet_length(k.value))
                          FROM addon_kv k WHERE k.addon_id = a.id), 0)::BIGINT,
                EXISTS (SELECT 1 FROM addon_discord d WHERE d.addon_id = a.id)
         FROM addons a ORDER BY a.status = 'uninstalled', a.name",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut jobs = schedule::views(&state.db).await.map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .filter_map(|r| {
                let m: Manifest = serde_json::from_value(r.8).ok()?;
                Some(AddonView {
                    id: r.0,
                    slug: r.1,
                    name: r.2,
                    version: r.3,
                    description: m.description.clone(),
                    author: r.4,
                    homepage: r.5,
                    fingerprint: r.6.as_deref().map(package::fingerprint),
                    status: r.7,
                    capabilities: package::capabilities(&m),
                    used_bytes: r.12,
                    discord: m.sovrel.discord,
                    discord_set: r.13,
                    jobs: jobs.extract_if(.., |j| j.addon_id == r.0).collect(),
                    quota_bytes: i64::from(m.storage.quota_mb) * 1024 * 1024,
                    installed_at: r.9,
                    updated_at: r.10,
                    uninstalled_at: r.11,
                })
            })
            .collect(),
    ))
}

#[derive(Serialize)]
struct Problem {
    text: String,
    /// Install is refused while this stands.
    blocking: bool,
}

#[derive(Serialize)]
struct Review {
    upload_id: Uuid,
    slug: String,
    name: String,
    version: String,
    description: Option<String>,
    author: Option<String>,
    homepage: Option<String>,
    /// `valid`, `unsigned` or `invalid`.
    signature: &'static str,
    fingerprint: Option<String>,
    /// `new` (first install), `same`, `changed` (needs accepting) or `unsigned`.
    key: &'static str,
    /// The installed version when this is an update.
    installed_version: Option<String>,
    /// Files under `ui/` (for pages).
    ui_files: usize,
    capabilities: Vec<Capability>,
    /// For an update: what it asks for that the installed version didn't, and what it drops.
    added: Vec<String>,
    removed: Vec<String>,
    problems: Vec<Problem>,
    /// The compiled code, kept by an install so the first call doesn't compile it again.
    #[serde(skip)]
    compiled: Option<runtime::AddonPre<runtime::Ctx>>,
}

#[derive(sqlx::FromRow)]
struct Installed {
    id: Uuid,
    version: String,
    signing_key: Option<Vec<u8>>,
    status: String,
    manifest: serde_json::Value,
}

async fn installed(db: &PgPool, slug: &str) -> Result<Option<Installed>, AdminError> {
    sqlx::query_as("SELECT id, version, signing_key, status, manifest FROM addons WHERE slug = $1")
        .bind(slug)
        .fetch_optional(db)
        .await
        .map_err(db_error)
}

/// Checks a package and compiles its code (which proves it is a Sovrel add-on).
async fn review(state: &AppState, upload_id: Uuid, bytes: Vec<u8>) -> Result<Review, AdminError> {
    let pkg = tokio::task::spawn_blocking(move || {
        let pkg = package::read(&bytes)?;
        let compiled = match runtime::compile(&pkg.wasm) {
            Ok(pre) if !pkg.manifest.jobs.is_empty() && !runtime::runs_jobs(&pre) => Err(
                "addon.toml lists jobs, but addon.wasm can't run them: build it for the \
                 addon-with-jobs world, which exports run-job"
                    .to_string(),
            ),
            other => other,
        };
        Ok::<_, String>((pkg, compiled))
    })
    .await
    .map_err(|_| bad("Couldn't check the package"))?
    .map_err(bad)?;
    let (pkg, compiled) = pkg;
    let (compiled, compile_error) = match compiled {
        Ok(pre) => (Some(pre), None),
        Err(e) => (None, Some(e)),
    };
    let m = &pkg.manifest;
    let mut problems = Vec::new();
    if let Some(e) = compile_error {
        problems.push(Problem {
            text: e,
            blocking: true,
        });
    }
    let (signature, key_bytes) = match &pkg.signed {
        Signed::Valid(k) => ("valid", Some(k.as_bytes().to_vec())),
        Signed::Unsigned => {
            problems.push(Problem {
                text: "The package isn't signed: nothing proves who made it or that it wasn't \
                       changed. Install it only if you trust where it came from."
                    .into(),
                blocking: false,
            });
            ("unsigned", None)
        }
        Signed::Invalid(why) => {
            problems.push(Problem {
                text: why.clone(),
                blocking: true,
            });
            ("invalid", None)
        }
    };
    if let Some(req) = &m.sovrel_version {
        let ours = semver::Version::parse(env!("CARGO_PKG_VERSION")).ok();
        let fits = semver::VersionReq::parse(req)
            .ok()
            .zip(ours)
            .is_some_and(|(r, v)| r.matches(&v));
        if !fits {
            problems.push(Problem {
                text: format!(
                    "It was built for Sovrel {req}; this is Sovrel {}. It may not work.",
                    env!("CARGO_PKG_VERSION")
                ),
                blocking: false,
            });
        }
    }
    let capabilities = package::capabilities(m);
    let existing = installed(&state.db, &m.slug).await?;
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    let mut key = match &key_bytes {
        Some(_) => "new",
        None => "unsigned",
    };
    let mut installed_version = None;
    if let Some(ex) = &existing {
        if ex.status != "uninstalled" {
            installed_version = Some(ex.version.clone());
            if let Ok(old) = serde_json::from_value::<Manifest>(ex.manifest.clone()) {
                let before: Vec<String> = package::capabilities(&old)
                    .into_iter()
                    .map(|c| c.text)
                    .collect();
                let after: Vec<String> = capabilities.iter().map(|c| c.text.clone()).collect();
                added = after
                    .iter()
                    .filter(|c| !before.contains(c))
                    .cloned()
                    .collect();
                removed = before.into_iter().filter(|c| !after.contains(c)).collect();
            }
        }
        if let (Some(old), Some(new)) = (&ex.signing_key, &key_bytes) {
            key = if old == new { "same" } else { "changed" };
        }
        if key == "changed" {
            problems.push(Problem {
                text: format!(
                    "This package is signed by a different key than the installed one \
                     (was {}, now {}). Accept the new key only if the author told you they \
                     changed it.",
                    package::fingerprint(ex.signing_key.as_deref().unwrap_or_default()),
                    package::fingerprint(key_bytes.as_deref().unwrap_or_default())
                ),
                blocking: false,
            });
        }
        if ex.signing_key.is_some() && key_bytes.is_none() && signature == "unsigned" {
            problems.push(Problem {
                text: "The installed version was signed; this one isn't.".into(),
                blocking: false,
            });
        }
        if ex.status != "uninstalled"
            && let (Ok(old), Ok(new)) = (
                semver::Version::parse(&ex.version),
                semver::Version::parse(&m.version),
            )
            && new <= old
        {
            problems.push(Problem {
                text: format!(
                    "Version {} is not newer than the installed {}.",
                    m.version, ex.version
                ),
                blocking: false,
            });
        }
    }
    Ok(Review {
        upload_id,
        slug: m.slug.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        description: m.description.clone(),
        author: m.author.clone(),
        homepage: m.homepage.clone(),
        signature,
        fingerprint: key_bytes.as_deref().map(package::fingerprint),
        key,
        installed_version,
        ui_files: pkg.ui.len(),
        capabilities,
        added,
        removed,
        problems,
        compiled,
    })
}

async fn stage(
    state: &AppState,
    account: &CurrentAccount,
    bytes: Vec<u8>,
    source: Option<&Url>,
) -> Result<Json<Review>, AdminError> {
    sqlx::query("DELETE FROM addon_uploads WHERE expires_at < NOW() OR created_by = $1")
        .bind(account.account_id)
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    // Checked before staging, so a broken package never lands in the table.
    let mut review = review(state, Uuid::nil(), bytes.clone()).await?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO addon_uploads (package, source_url, created_by, expires_at)
         VALUES ($1, $2, $3, NOW() + INTERVAL '30 minutes') RETURNING id",
    )
    .bind(bytes)
    .bind(source.map(Url::as_str))
    .bind(account.account_id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    review.upload_id = id;
    Ok(Json(review))
}

async fn inspect_upload(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Review>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    if body.is_empty() {
        return Err(bad("Choose a .sovrel-addon file"));
    }
    stage(&state, &account, body.to_vec(), None).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UrlInput {
    url: String,
}

/// An https address (or http on localhost for a development install).
fn package_url(raw: &str, dev: bool) -> Result<Url, AdminError> {
    let url = Url::parse(raw.trim()).map_err(|_| bad("That isn't a web address"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("The address must not contain a username"));
    }
    let local = url.host_str().is_some_and(manifest::is_loopback_host);
    match url.scheme() {
        "https" => Ok(url),
        "http" if dev && local => Ok(url),
        _ => Err(bad("The package's address must start with https://")),
    }
}

async fn inspect_url(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Json(input): Json<UrlInput>,
) -> Result<Json<Review>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    let url = package_url(&input.url, manifest::dev(&state))?;
    let bytes = manifest::fetch_public(
        &state,
        &url,
        Fetch {
            max_bytes: package::MAX_PACKAGE,
            timeout: Duration::from_secs(30),
            accept: "application/zip, application/octet-stream",
            what: "package",
            missing_hint: "",
        },
    )
    .await?;
    stage(&state, &account, bytes, Some(&url)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallInput {
    upload_id: Uuid,
    #[serde(default)]
    trust_unsigned: bool,
    #[serde(default)]
    accept_new_key: bool,
}

async fn install(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<InstallInput>,
) -> Result<Json<AddonView>, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    let staged: Option<(Vec<u8>, Option<String>)> = sqlx::query_as(
        "SELECT package, source_url FROM addon_uploads
         WHERE id = $1 AND created_by = $2 AND expires_at > NOW()",
    )
    .bind(input.upload_id)
    .bind(account.account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((bytes, source)) = staged else {
        return Err(bad("That upload has expired; choose the package again"));
    };
    let mut review = review(&state, input.upload_id, bytes.clone()).await?;
    if let Some(p) = review.problems.iter().find(|p| p.blocking) {
        return Err(bad(p.text.clone()));
    }
    if review.signature == "unsigned" && !input.trust_unsigned {
        return Err(bad(
            "The package isn't signed. Tick \"I trust this package without a signature\" to \
             install it anyway.",
        ));
    }
    if review.key == "changed" && !input.accept_new_key {
        return Err(bad(
            "The package is signed by a new key. Accept the new key to install it.",
        ));
    }
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::WebAuthn,
        "addon.installed",
    )
    .await?;

    let pkg = package::read(&bytes).map_err(bad)?;
    let m = pkg.manifest;
    let key = match pkg.signed {
        Signed::Valid(k) => Some(k.as_bytes().to_vec()),
        _ => None,
    };
    let manifest_json = serde_json::to_value(&m).map_err(|_| bad("Couldn't save the manifest"))?;
    let approved = serde_json::to_value(package::capabilities(&m))
        .map_err(|_| bad("Couldn't save the manifest"))?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<(Uuid, String, String)> =
        sqlx::query_as("SELECT id, version, status FROM addons WHERE slug = $1 FOR UPDATE")
            .bind(&m.slug)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO addons (slug, name, version, author, homepage, signing_key, status,
                             manifest, approved, installed_by)
         VALUES ($1, $2, $3, $4, $5, $6, 'enabled', $7, $8, $9)
         ON CONFLICT (slug) DO UPDATE SET
             name = EXCLUDED.name, version = EXCLUDED.version, author = EXCLUDED.author,
             homepage = EXCLUDED.homepage, signing_key = EXCLUDED.signing_key,
             manifest = EXCLUDED.manifest, approved = EXCLUDED.approved,
             status = CASE WHEN addons.status = 'uninstalled' THEN 'enabled' ELSE addons.status END,
             installed_by = CASE WHEN addons.status = 'uninstalled'
                                 THEN EXCLUDED.installed_by ELSE addons.installed_by END,
             installed_at = CASE WHEN addons.status = 'uninstalled'
                                 THEN NOW() ELSE addons.installed_at END,
             uninstalled_at = NULL, updated_at = NOW()
         RETURNING id",
    )
    .bind(&m.slug)
    .bind(&m.name)
    .bind(&m.version)
    .bind(&m.author)
    .bind(&m.homepage)
    .bind(&key)
    .bind(&manifest_json)
    .bind(&approved)
    .bind(account.account_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;

    // Only the current package runs, so the code it replaces is dropped from memory below.
    let replaced: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT sha256 FROM addon_packages WHERE addon_id = $1 AND is_current AND sha256 <> $2",
    )
    .bind(id)
    .bind(&pkg.wasm_sha256[..])
    .fetch_all(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("UPDATE addon_packages SET is_current = FALSE WHERE addon_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO addon_packages (addon_id, version, package, wasm, sha256, is_current)
         VALUES ($1, $2, $3, $4, $5, TRUE)
         ON CONFLICT (addon_id, sha256) DO UPDATE SET
             version = EXCLUDED.version, package = EXCLUDED.package, is_current = TRUE,
             uploaded_at = NOW()",
    )
    .bind(id)
    .bind(&m.version)
    .bind(&bytes)
    .bind(&pkg.wasm)
    .bind(&pkg.wasm_sha256[..])
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    // Keep the current package and the newest one before it.
    sqlx::query(
        "DELETE FROM addon_packages WHERE addon_id = $1 AND NOT is_current AND sha256 NOT IN (
             SELECT sha256 FROM addon_packages WHERE addon_id = $1 AND NOT is_current
             ORDER BY uploaded_at DESC LIMIT 1)",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sync_permissions(&mut tx, &m).await?;
    schedule::sync(&mut tx, id, &m).await.map_err(db_error)?;
    sqlx::query("DELETE FROM addon_uploads WHERE id = $1")
        .bind(input.upload_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

    let updating = before.as_ref().is_some_and(|b| b.2 != "uninstalled");
    audit(
        &mut tx,
        account.account_id,
        ip,
        if updating {
            "addon.updated"
        } else {
            "addon.installed"
        },
        "addon",
        id,
        json!({
            "slug": m.slug,
            "version": m.version,
            "previous_version": before.filter(|_| updating).map(|b| b.1),
            "fingerprint": key.as_deref().map(package::fingerprint),
            "unsigned": key.is_none(),
            "new_key": review.key == "changed",
            "source_url": source,
            "capabilities": review.capabilities.iter().map(|c| &c.text).collect::<Vec<_>>(),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    for sha in replaced {
        if let Ok(sha) = <[u8; 32]>::try_from(sha) {
            runtime::forget(&sha);
        }
    }
    if let Some(pre) = review.compiled.take() {
        runtime::keep(pkg.wasm_sha256, pre);
    }

    let list = list(State(state), account).await?.0;
    list.into_iter()
        .find(|a| a.id == id)
        .map(Json)
        .ok_or_else(|| not_found("Add-on"))
}

/// Makes `addon.<slug>.<code>` match the manifest: adds new codes, updates descriptions,
/// removes codes it no longer declares (with every grant of them).
async fn sync_permissions(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    m: &Manifest,
) -> Result<(), AdminError> {
    let prefix = format!("addon.{}.", m.slug);
    let codes: Vec<String> = m
        .permissions
        .keys()
        .map(|c| format!("{prefix}{c}"))
        .collect();
    let descriptions: Vec<String> = m
        .permissions
        .values()
        .map(|d| format!("{}: {d}", m.name))
        .collect();
    sqlx::query("DELETE FROM permissions WHERE starts_with(code, $1) AND NOT code = ANY($2)")
        .bind(&prefix)
        .bind(&codes)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO permissions (code, description)
         SELECT * FROM UNNEST($1::TEXT[], $2::TEXT[])
         ON CONFLICT (code) DO UPDATE SET description = EXCLUDED.description",
    )
    .bind(&codes)
    .bind(&descriptions)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusInput {
    enabled: bool,
}

async fn set_status(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(input): Json<StatusInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    let action = if input.enabled {
        "addon.enabled"
    } else {
        "addon.disabled"
    };
    crate::mfa::require_step_up(&state, &account, crate::mfa::Level::Any, action).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "UPDATE addons SET status = $2, updated_at = NOW()
         WHERE slug = $1 AND status <> 'uninstalled' AND status <> $2 RETURNING id",
    )
    .bind(&slug)
    .bind(if input.enabled { "enabled" } else { "disabled" })
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if let Some(id) = id {
        audit(
            &mut tx,
            account.account_id,
            ip,
            action,
            "addon",
            id,
            json!({ "slug": slug }),
        )
        .await?;
    } else if installed(&state.db, &slug)
        .await?
        .is_none_or(|a| a.status == "uninstalled")
    {
        return Err(not_found("Add-on"));
    }
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct UninstallQuery {
    #[serde(default)]
    delete_data: bool,
}

async fn uninstall(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Query(q): Query<UninstallQuery>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require(&account)?;
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::Any,
        "addon.uninstalled",
    )
    .await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let found: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, status FROM addons WHERE slug = $1 FOR UPDATE")
            .bind(&slug)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some((id, status)) = found else {
        return Err(not_found("Add-on"));
    };
    if status == "uninstalled" && !q.delete_data {
        return Err(not_found("Add-on"));
    }
    let shas: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT sha256 FROM addon_packages WHERE addon_id = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db_error)?;
    sqlx::query("DELETE FROM permissions WHERE starts_with(code, $1)")
        .bind(format!("addon.{slug}."))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    if q.delete_data {
        sqlx::query("DELETE FROM addons WHERE id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    } else {
        sqlx::query("DELETE FROM addon_packages WHERE addon_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query(
            "UPDATE addons SET status = 'uninstalled', uninstalled_at = NOW(), updated_at = NOW()
             WHERE id = $1",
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
        "addon.uninstalled",
        "addon",
        id,
        json!({ "slug": slug, "data_deleted": q.delete_data }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    for sha in shas {
        if let Ok(sha) = <[u8; 32]>::try_from(sha) {
            runtime::forget(&sha);
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
struct LogLine {
    at: chrono::DateTime<chrono::Utc>,
    level: String,
    line: String,
}

async fn logs(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(slug): Path<String>,
) -> Result<Json<Vec<LogLine>>, AdminError> {
    require(&account)?;
    let found = installed(&state.db, &slug)
        .await?
        .ok_or_else(|| not_found("Add-on"))?;
    let rows = sqlx::query_as(
        "SELECT at, level, line FROM addon_logs WHERE addon_id = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(found.id)
    .bind(runtime::LOG_KEEP)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

/// Deletes add-ons uninstalled more than 30 days ago (with their data) and expired uploads.
pub async fn purge(db: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM addons WHERE status = 'uninstalled'
         AND uninstalled_at < NOW() - make_interval(days => $1)",
    )
    .bind(KEEP_DAYS)
    .execute(db)
    .await?;
    sqlx::query("DELETE FROM addon_uploads WHERE expires_at < NOW()")
        .execute(db)
        .await?;
    Ok(())
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

/// `/api/v1/addons/<slug>/...`: the add-on's own API.
async fn call(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Path(params): Path<Vec<(String, String)>>,
    request: Request,
) -> Response {
    let slug = params
        .iter()
        .find(|(k, _)| k == "slug")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let rest = params
        .iter()
        .find(|(k, _)| k == "rest")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let method = request.method().clone();
    if !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS)
        && let Err((s, m)) = session::require_same_origin(&headers, &state.config.public_origin())
    {
        return (s, m).into_response();
    }
    let target: Option<(Uuid, serde_json::Value, Vec<u8>)> = match sqlx::query_as(
        "SELECT a.id, a.manifest, p.sha256 FROM addons a
         JOIN addon_packages p ON p.addon_id = a.id AND p.is_current
         WHERE a.slug = $1 AND a.status = 'enabled'",
    )
    .bind(&slug)
    .fetch_optional(&state.db)
    .await
    {
        Ok(t) => t,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error"),
    };
    let Some((id, manifest, sha)) = target else {
        return json_error(StatusCode::NOT_FOUND, "No such add-on, or it is turned off");
    };
    let (Ok(m), Ok(sha)) = (
        serde_json::from_value::<Manifest>(manifest),
        <[u8; 32]>::try_from(sha),
    ) else {
        return json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The add-on's record is damaged",
        );
    };
    let query = request.uri().query().unwrap_or_default().to_string();
    let body = match to_bytes(request.into_body(), MAX_REQUEST).await {
        Ok(b) => b.to_vec(),
        Err(_) => return json_error(StatusCode::PAYLOAD_TOO_LARGE, "The request is over 1 MB"),
    };
    let caller = match caller(&state.db, &account, &slug).await {
        Ok(c) => c,
        Err(_) => return json_error(StatusCode::INTERNAL_SERVER_ERROR, "Database error"),
    };
    let target = runtime::Target {
        id,
        slug: slug.clone(),
        name: m.name.clone(),
        reads: m.sovrel.clone(),
        wasm_sha256: sha,
        quota_mb: m.storage.quota_mb,
        hosts: m.network.hosts.clone(),
    };
    let req = runtime::Request {
        method: method.as_str().to_string(),
        path: format!("/{rest}"),
        query,
        body,
    };
    match runtime::handle(&state, &target, caller, req).await {
        Ok(resp) => {
            if resp.body.len() > MAX_RESPONSE {
                return json_error(StatusCode::BAD_GATEWAY, "The add-on's answer is over 1 MB");
            }
            let status = StatusCode::from_u16(resp.status)
                .ok()
                .filter(|s| !s.is_informational())
                .unwrap_or(StatusCode::BAD_GATEWAY);
            (
                status,
                [
                    (header::CONTENT_TYPE, "application/json"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                resp.body,
            )
                .into_response()
        }
        Err(runtime::CallError::Busy) => json_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "The add-on is busy; try again in a moment",
        ),
        Err(runtime::CallError::TimedOut) => {
            json_error(StatusCode::GATEWAY_TIMEOUT, "The add-on took too long")
        }
        Err(runtime::CallError::Failed(_)) => json_error(
            StatusCode::BAD_GATEWAY,
            "The add-on failed; its log on Admin → Add-ons says why",
        ),
    }
}

async fn caller(
    db: &PgPool,
    account: &CurrentAccount,
    slug: &str,
) -> Result<runtime::Caller, sqlx::Error> {
    let main: Option<(i64, String)> = sqlx::query_as(
        "SELECT character_id, character_name FROM characters
         WHERE account_id = $1 AND is_main LIMIT 1",
    )
    .bind(account.account_id)
    .fetch_optional(db)
    .await?;
    let state: Option<String> = match account.state_id {
        Some(s) => {
            sqlx::query_scalar("SELECT slug FROM states WHERE id = $1")
                .bind(s)
                .fetch_optional(db)
                .await?
        }
        None => None,
    };
    let prefix = format!("addon.{slug}.");
    let mut permissions: Vec<String> = if account.is_superadmin {
        sqlx::query_scalar("SELECT code FROM permissions WHERE starts_with(code, $1)")
            .bind(&prefix)
            .fetch_all(db)
            .await?
    } else {
        account
            .permissions
            .iter()
            .filter(|p| p.starts_with(&prefix))
            .cloned()
            .collect()
    };
    for p in &mut permissions {
        p.drain(..prefix.len());
    }
    permissions.sort();
    Ok(runtime::Caller {
        account_id: account.account_id.to_string(),
        main_character_id: main.as_ref().map(|m| m.0),
        main_character_name: main.map(|m| m.1),
        state,
        permissions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_addresses_must_be_https() {
        assert!(package_url("https://example.com/a.sovrel-addon", false).is_ok());
        assert!(package_url("http://example.com/a.sovrel-addon", false).is_err());
        assert!(package_url("http://localhost:9000/a", false).is_err());
        assert!(package_url("http://localhost:9000/a", true).is_ok());
        assert!(package_url("https://u:p@example.com/a", false).is_err());
    }
}
