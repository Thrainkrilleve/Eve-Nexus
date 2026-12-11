// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Custom menus (`docs/design/custom-menu.md`).
//!
//! An admin sets the org's default layout; each pilot may keep their own on top of it. A layout
//! only arranges the menu: the web app still drops every page the pilot may not open, and the
//! server still checks every request, so hiding or moving an entry never changes access.
//!
//! Entries are page paths (`/ops/fleets`) or apps (`app:<client_id>`). Sections are short ids
//! (`personal`, `apps`, ...). Unknown ids are kept and ignored by the web app, so a layout saved
//! before a page existed, or after one was removed, still loads.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::get,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const CONFIG_KEY: &str = "org.menu_layout";

const MAX_SECTIONS: usize = 20;
const MAX_ENTRIES: usize = 300;
const MAX_KEY: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Sections top to bottom, each with its entries in order.
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Entries left out of the menu (still reachable from the command palette and links).
    #[serde(default)]
    pub hidden: Vec<String>,
    /// Entries pinned to Favourites, at the top.
    #[serde(default)]
    pub favourites: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub id: String,
    #[serde(default)]
    pub items: Vec<String>,
}

fn entry_ok(key: &str) -> bool {
    if key.is_empty() || key.len() > MAX_KEY {
        return false;
    }
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.');
    if let Some(app) = key.strip_prefix("app:") {
        !app.is_empty() && app.chars().all(allowed) && !app.contains('/')
    } else {
        key.starts_with('/') && key.chars().all(allowed)
    }
}

fn section_ok(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.chars().all(|c| c.is_ascii_lowercase() || c == '-')
}

/// Checks a layout's shape and size. Entries may appear once across all sections.
pub fn check(layout: &Layout) -> Result<(), String> {
    if layout.sections.len() > MAX_SECTIONS {
        return Err(format!("At most {MAX_SECTIONS} sections"));
    }
    let total = layout.sections.iter().map(|s| s.items.len()).sum::<usize>()
        + layout.hidden.len()
        + layout.favourites.len();
    if total > MAX_ENTRIES {
        return Err(format!("At most {MAX_ENTRIES} entries"));
    }
    let mut ids = HashSet::new();
    let mut placed = HashSet::new();
    for s in &layout.sections {
        if !section_ok(&s.id) {
            return Err(format!("'{}' isn't a section", s.id));
        }
        if !ids.insert(s.id.as_str()) {
            return Err(format!("Section '{}' is listed twice", s.id));
        }
        for item in &s.items {
            if !entry_ok(item) {
                return Err(format!("'{item}' isn't a menu entry"));
            }
            if !placed.insert(item.as_str()) {
                return Err(format!("'{item}' is in the menu twice"));
            }
        }
    }
    for list in [&layout.hidden, &layout.favourites] {
        let mut seen = HashSet::new();
        for item in list {
            if !entry_ok(item) {
                return Err(format!("'{item}' isn't a menu entry"));
            }
            if !seen.insert(item.as_str()) {
                return Err(format!("'{item}' is listed twice"));
            }
        }
    }
    Ok(())
}

fn parse(value: Option<serde_json::Value>) -> Option<Layout> {
    value.and_then(|v| serde_json::from_value(v).ok())
}

async fn org_default(db: &sqlx::PgPool) -> Result<Option<Layout>, sqlx::Error> {
    let v: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .fetch_optional(db)
            .await?;
    Ok(parse(v))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me/menu", get(mine).put(save_mine).delete(reset_mine))
        .route(
            "/admin/org/menu",
            get(admin_get).put(admin_put).delete(admin_reset),
        )
}

#[derive(Serialize)]
struct MenuLayouts {
    /// The org's default, set by an admin. None: Sovrel's built-in menu.
    default: Option<Layout>,
    /// The pilot's own. None: they use the default.
    mine: Option<Layout>,
}

async fn mine(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<MenuLayouts>, AdminError> {
    let default = org_default(&state.db).await.map_err(db_error)?;
    let own: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT layout FROM account_menu_layouts WHERE account_id = $1")
            .bind(account.account_id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    Ok(Json(MenuLayouts {
        default,
        mine: parse(own),
    }))
}

async fn save_mine(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Json(layout): Json<Layout>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    check(&layout).map_err(bad)?;
    sqlx::query(
        "INSERT INTO account_menu_layouts (account_id, layout, updated_at) VALUES ($1, $2, NOW())
         ON CONFLICT (account_id) DO UPDATE SET layout = EXCLUDED.layout, updated_at = NOW()",
    )
    .bind(account.account_id)
    .bind(serde_json::json!(layout))
    .execute(&state.db)
    .await
    .map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn reset_mine(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    sqlx::query("DELETE FROM account_menu_layouts WHERE account_id = $1")
        .bind(account.account_id)
        .execute(&state.db)
        .await
        .map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

fn require_admin(account: &CurrentAccount) -> Result<(), AdminError> {
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))
}

async fn admin_get(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Option<Layout>>, AdminError> {
    require_admin(&account)?;
    Ok(Json(org_default(&state.db).await.map_err(db_error)?))
}

async fn admin_put(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(layout): Json<Layout>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require_admin(&account)?;
    check(&layout).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query(
        "INSERT INTO system_config (key, value, updated_at) VALUES ($1, $2, NOW())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(CONFIG_KEY)
    .bind(serde_json::json!(layout))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.menu_changed",
        "config",
        CONFIG_KEY,
        serde_json::json!(layout),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_reset(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    require_admin(&account)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM system_config WHERE key = $1")
        .bind(CONFIG_KEY)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "org.menu_changed",
        "config",
        CONFIG_KEY,
        serde_json::json!({ "reset": true }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(sections: &[(&str, &[&str])]) -> Layout {
        Layout {
            sections: sections
                .iter()
                .map(|(id, items)| Section {
                    id: id.to_string(),
                    items: items.iter().map(|s| s.to_string()).collect(),
                })
                .collect(),
            ..Layout::default()
        }
    }

    #[test]
    fn a_sensible_layout_passes() {
        let mut l = layout(&[
            ("apps", &["app:wormies-1", "/ops/fleets"]),
            ("personal", &["/", "/characters"]),
        ]);
        l.hidden = vec!["/srp".into()];
        l.favourites = vec!["/ops/fleets".into(), "app:wormies-1".into()];
        assert_eq!(check(&l), Ok(()));
    }

    #[test]
    fn bad_layouts_are_refused() {
        assert!(check(&layout(&[("personal", &["/a"]), ("personal", &[])])).is_err());
        assert!(check(&layout(&[("personal", &["/a"]), ("admin", &["/a"])])).is_err());
        assert!(check(&layout(&[("Personal", &[])])).is_err());
        assert!(check(&layout(&[("personal", &["https://evil.example"])])).is_err());
        assert!(check(&layout(&[("personal", &["javascript:alert(1)"])])).is_err());
        assert!(check(&layout(&[("personal", &["app:x/y"])])).is_err());
        assert!(check(&layout(&[("personal", &["/a b"])])).is_err());
        let many: Vec<String> = (0..301).map(|i| format!("/p{i}")).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(check(&layout(&[("personal", &refs)])).is_err());
    }

    #[test]
    fn unknown_fields_are_refused() {
        assert!(
            serde_json::from_value::<Layout>(serde_json::json!({"sections": [], "x": 1})).is_err()
        );
    }
}
