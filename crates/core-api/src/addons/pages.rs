// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Add-on pages (`docs/design/addons.md`, slice 2).
//!
//! An add-on's `ui/` files are served under `/addon-ui/<slug>/` and shown inside Sovrel's
//! layout in an `iframe` with `sandbox="allow-scripts allow-forms"`. Every file also carries
//! the same sandbox in its Content-Security-Policy, so opening one directly still runs it in an
//! opaque origin: it can't read Sovrel's cookies, storage or pages, and it has no network
//! (`connect-src 'none'`). It talks to Sovrel only with `postMessage` through the bridge,
//! `/addon-ui/sovrel-addon.js`, and the page around it (web/src/pages/AddonPage.tsx) makes the
//! calls as the signed-in pilot, to that add-on's own API only.
//!
//! The files need no session: a sandboxed frame's own requests carry no cookies. They are the
//! add-on's code, not anyone's data; data comes through its API, which checks the session.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, OnceLock},
};
use uuid::Uuid;

use super::package::{self, Manifest};
use crate::{
    AppState,
    admin::{AdminError, db_error},
    session::CurrentAccount,
};

/// The bridge an add-on page loads with `<script src="/addon-ui/sovrel-addon.js">`.
const BRIDGE: &str = include_str!("sovrel-addon.js");

/// The policy on every add-on file. `sandbox` keeps it in an opaque origin even when opened
/// outside the frame; `frame-ancestors 'self'` lets only Sovrel frame it.
pub const UI_CSP: &str = "sandbox allow-scripts allow-forms; default-src 'none'; \
     script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; \
     connect-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors 'self'";

pub fn ui_router() -> Router<AppState> {
    Router::new()
        .route("/addon-ui/sovrel-addon.js", get(bridge))
        .route("/addon-ui/{slug}", get(ui_index))
        .route("/addon-ui/{slug}/", get(ui_index))
        .route("/addon-ui/{slug}/{*path}", get(ui_file))
}

pub fn api_router() -> Router<AppState> {
    Router::new().route("/addon-pages", get(addon_pages))
}

fn with_ui_headers(mut resp: Response, content_type: &str) -> Response {
    let h = resp.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, k, v: &str| {
        if let Ok(v) = HeaderValue::from_str(v) {
            h.insert(k, v);
        }
    };
    set(h, header::CONTENT_TYPE, content_type);
    set(h, header::CONTENT_SECURITY_POLICY, UI_CSP);
    set(h, header::X_FRAME_OPTIONS, "SAMEORIGIN");
    set(h, header::CACHE_CONTROL, "no-cache");
    set(h, header::REFERRER_POLICY, "no-referrer");
    // The sandboxed frame is an opaque origin, so its module scripts and fonts are
    // cross-origin requests. No credentials are involved.
    set(h, header::ACCESS_CONTROL_ALLOW_ORIGIN, "*");
    set(
        h,
        "cross-origin-resource-policy".parse().unwrap(),
        "cross-origin",
    );
    resp
}

async fn bridge() -> Response {
    with_ui_headers(BRIDGE.into_response(), "text/javascript; charset=utf-8")
}

type Files = Arc<BTreeMap<String, Vec<u8>>>;
type Cache = Mutex<HashMap<Uuid, (DateTime<Utc>, Files)>>;

/// Unpacked `ui/` files by add-on, until the add-on changes.
fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

async fn files(state: &AppState, slug: &str) -> Result<Option<Files>, sqlx::Error> {
    let row: Option<(Uuid, DateTime<Utc>)> =
        sqlx::query_as("SELECT id, updated_at FROM addons WHERE slug = $1 AND status = 'enabled'")
            .bind(slug)
            .fetch_optional(&state.db)
            .await?;
    let Some((id, updated)) = row else {
        return Ok(None);
    };
    if let Some((at, f)) = cache().lock().unwrap().get(&id)
        && *at == updated
    {
        return Ok(Some(f.clone()));
    }
    let bytes: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT package FROM addon_packages WHERE addon_id = $1 AND is_current")
            .bind(id)
            .fetch_optional(&state.db)
            .await?;
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let ui = match tokio::task::spawn_blocking(move || package::read(&bytes)).await {
        Ok(Ok(p)) => Arc::new(p.ui),
        _ => return Ok(None),
    };
    cache().lock().unwrap().insert(id, (updated, ui.clone()));
    Ok(Some(ui))
}

/// The file for a request path: the file itself, `<path>.html`, `<path>/index.html`, then
/// `index.html`, so a page can be one HTML file or a single-page app.
pub fn pick<'a>(files: &'a BTreeMap<String, Vec<u8>>, path: &str) -> Option<(&'a str, &'a [u8])> {
    let path = path.trim_matches('/');
    let mut tries = Vec::new();
    if !path.is_empty() {
        tries.push(path.to_string());
        tries.push(format!("{path}.html"));
        tries.push(format!("{path}/index.html"));
    }
    // Asset-looking paths (with an extension) don't fall back to the app's index.
    let is_asset = path
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'));
    if !is_asset {
        tries.push("index.html".into());
    }
    tries
        .into_iter()
        .find_map(|t| files.get_key_value(t.as_str()))
        .map(|(k, v)| (k.as_str(), v.as_slice()))
}

async fn serve(state: AppState, slug: String, path: String) -> Response {
    let not_found = || (StatusCode::NOT_FOUND, "Not found").into_response();
    let files = match files(&state, &slug).await {
        Ok(Some(f)) => f,
        Ok(None) => return not_found(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let Some((name, body)) = pick(&files, &path) else {
        return not_found();
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let content_type = if mime.type_() == "text" || mime.subtype() == "javascript" {
        format!("{mime}; charset=utf-8")
    } else {
        mime.to_string()
    };
    with_ui_headers(body.to_vec().into_response(), &content_type)
}

async fn ui_index(State(state): State<AppState>, Path(slug): Path<String>) -> Response {
    serve(state, slug, String::new()).await
}

async fn ui_file(
    State(state): State<AppState>,
    Path((slug, path)): Path<(String, String)>,
) -> Response {
    serve(state, slug, path).await
}

#[derive(Serialize)]
pub struct PageView {
    slug: String,
    addon: String,
    path: String,
    title: String,
    /// The menu section (`personal`, `operations`, `management`, `apps`, `admin`).
    section: String,
}

#[derive(Serialize)]
pub struct AddonPages {
    pages: Vec<PageView>,
    /// Per add-on: the pilot's own permissions in it, without the `addon.<slug>.` prefix.
    permissions: BTreeMap<String, Vec<String>>,
}

/// The menu's section for a page's `section`. Anything else goes under Apps.
pub fn section(s: Option<&str>) -> &'static str {
    match s.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("personal") => "personal",
        Some("operations") => "operations",
        Some("management") => "management",
        Some("admin") => "admin",
        _ => "apps",
    }
}

/// `GET /api/v1/addon-pages`: pages of add-ons that are on, which this pilot may open.
async fn addon_pages(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<AddonPages>, AdminError> {
    let rows: Vec<(String, String, serde_json::Value)> = sqlx::query_as(
        "SELECT slug, name, manifest FROM addons WHERE status = 'enabled' ORDER BY name",
    )
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let mut out = AddonPages {
        pages: Vec::new(),
        permissions: BTreeMap::new(),
    };
    for (slug, name, manifest) in rows {
        let Ok(m) = serde_json::from_value::<Manifest>(manifest) else {
            continue;
        };
        let holds = |code: &str| account.has_permission(&format!("addon.{slug}.{code}"));
        let mine: Vec<String> = m.permissions.keys().filter(|c| holds(c)).cloned().collect();
        for p in &m.pages {
            if p.permission.as_deref().is_some_and(|c| !holds(c)) {
                continue;
            }
            out.pages.push(PageView {
                slug: slug.clone(),
                addon: name.clone(),
                path: p.path.clone(),
                title: p.title.clone(),
                section: section(p.section.as_deref()).to_string(),
            });
        }
        out.permissions.insert(slug, mine);
    }
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_find_their_file() {
        let files: BTreeMap<String, Vec<u8>> = [
            ("index.html", "i"),
            ("feed.html", "f"),
            ("admin/index.html", "a"),
            ("js/app.js", "j"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
        .collect();
        let name = |p: &str| pick(&files, p).map(|(n, _)| n.to_string());
        assert_eq!(name("").as_deref(), Some("index.html"));
        assert_eq!(name("feed").as_deref(), Some("feed.html"));
        assert_eq!(name("admin").as_deref(), Some("admin/index.html"));
        assert_eq!(name("js/app.js").as_deref(), Some("js/app.js"));
        assert_eq!(name("some/route").as_deref(), Some("index.html"));
        assert_eq!(name("js/missing.js"), None);
    }

    #[test]
    fn sections_map_to_the_menu() {
        assert_eq!(section(Some("Operations")), "operations");
        assert_eq!(section(Some("intel")), "apps");
        assert_eq!(section(None), "apps");
    }

    #[test]
    fn the_policy_sandboxes_and_cuts_the_network() {
        assert!(UI_CSP.starts_with("sandbox allow-scripts allow-forms;"));
        assert!(UI_CSP.contains("connect-src 'none'"));
        assert!(!UI_CSP.contains("allow-same-origin"));
    }
}
