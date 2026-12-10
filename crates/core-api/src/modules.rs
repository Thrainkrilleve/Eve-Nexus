// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Module switches (`docs/design/scopes-follow-features.md`).
//!
//! Each operations module can be turned off on Admin → Organisation. Off hides its pages and
//! refuses its API with 404; its data stays. A module that is on makes the scope categories it
//! needs Requested, unless an admin set their level by hand (see `scopes::scope_choice`).
//!
//! Stored in `system_config` under [`CONFIG_KEY`] as a map of module → on. A missing module is
//! on, so an install that never saved anything has every module on.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error},
    client_ip::ClientIp,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::BTreeMap;

pub const CONFIG_KEY: &str = "org.modules";

pub struct Module {
    pub key: &'static str,
    pub label: &'static str,
    /// Scope categories (`scopes::CATEGORIES` keys) the module needs from pilots.
    pub categories: &'static [&'static str],
}

pub const MODULES: &[Module] = &[
    Module {
        key: "structures",
        label: "Structures and timers",
        categories: &[],
    },
    Module {
        key: "fleets",
        label: "Fleets and PAPs",
        categories: &["fleets"],
    },
    Module {
        key: "doctrines",
        label: "Doctrines",
        categories: &["fittings"],
    },
    Module {
        key: "srp",
        label: "SRP",
        categories: &[],
    },
    Module {
        key: "buyback",
        label: "Buyback",
        categories: &["contracts"],
    },
];

pub fn module(key: &str) -> Option<&'static Module> {
    MODULES.iter().find(|m| m.key == key)
}

/// The module an API path (the full path, `/api/v1/...`) belongs to.
pub fn module_of(path: &str) -> Option<&'static str> {
    let rest = path.strip_prefix("/api/v1")?;
    let under = |p: &str| rest == p || rest.starts_with(&format!("{p}/"));
    if under("/timers") {
        return Some("structures");
    }
    if let Some(unit) = rest.strip_prefix("/leadership/units/") {
        let mut parts = unit.split('/');
        parts.next();
        if parts.next() == Some("structures") {
            return Some("structures");
        }
    }
    ["fleets", "doctrines", "srp", "buyback"]
        .into_iter()
        .find(|m| under(&format!("/{m}")))
}

pub fn parse(value: Option<&serde_json::Value>) -> BTreeMap<String, bool> {
    value
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Every module and whether it is on.
pub async fn states<'e, E: sqlx::PgExecutor<'e>>(
    db: E,
) -> Result<BTreeMap<&'static str, bool>, sqlx::Error> {
    let stored: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
            .bind(CONFIG_KEY)
            .fetch_optional(db)
            .await?;
    let saved = parse(stored.as_ref());
    Ok(MODULES
        .iter()
        .map(|m| (m.key, saved.get(m.key).copied().unwrap_or(true)))
        .collect())
}

/// Modules that are off, for `/api/v1/me`.
pub async fn off(db: &PgPool) -> Result<Vec<&'static str>, sqlx::Error> {
    Ok(states(db)
        .await?
        .into_iter()
        .filter(|(_, on)| !on)
        .map(|(k, _)| k)
        .collect())
}

/// Refuses the API of a module that is off. Runs on every request; reads the setting only for
/// paths that belong to a module.
pub async fn gate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if let Some(key) = module_of(request.uri().path()) {
        match states(&state.db).await {
            Ok(on) if on.get(key) == Some(&false) => {
                return (StatusCode::NOT_FOUND, "This module is turned off").into_response();
            }
            Ok(_) => {}
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
    next.run(request).await
}

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/org/modules", get(admin_get).put(admin_put))
}

#[derive(Serialize)]
struct ModuleView {
    key: &'static str,
    label: &'static str,
    categories: &'static [&'static str],
    on: bool,
}

async fn admin_get(
    State(state): State<AppState>,
    account: CurrentAccount,
) -> Result<Json<Vec<ModuleView>>, AdminError> {
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    let on = states(&state.db).await.map_err(db_error)?;
    Ok(Json(
        MODULES
            .iter()
            .map(|m| ModuleView {
                key: m.key,
                label: m.label,
                categories: m.categories,
                on: on[m.key],
            })
            .collect(),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModulesInput {
    /// Module → on. Modules left out keep their setting.
    modules: BTreeMap<String, bool>,
}

async fn admin_put(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<ModulesInput>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    account
        .require(crate::org::PERMISSION)
        .map_err(|(s, m)| (s, m.to_string()))?;
    if let Some(unknown) = input.modules.keys().find(|k| module(k).is_none()) {
        return Err(bad(format!("Unknown module '{unknown}'")));
    }
    crate::mfa::require_step_up(
        &state,
        &account,
        crate::mfa::Level::Any,
        "org.module_changed",
    )
    .await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before = states(&mut *tx).await.map_err(db_error)?;
    let mut after = before.clone();
    for (k, on) in &input.modules {
        if let Some(m) = module(k) {
            after.insert(m.key, *on);
        }
    }
    sqlx::query(
        "INSERT INTO system_config (key, value, updated_at) VALUES ($1, $2, NOW())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = NOW()",
    )
    .bind(CONFIG_KEY)
    .bind(serde_json::json!(after))
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    for (k, on) in &after {
        if before[k] != *on {
            audit(
                &mut tx,
                account.account_id,
                ip,
                "org.module_changed",
                "config",
                CONFIG_KEY,
                serde_json::json!({ "module": k, "on": on }),
            )
            .await?;
        }
    }
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_map_to_their_module() {
        assert_eq!(module_of("/api/v1/timers"), Some("structures"));
        assert_eq!(module_of("/api/v1/timers/5"), Some("structures"));
        assert_eq!(
            module_of("/api/v1/leadership/units/abc/structures/webhook"),
            Some("structures")
        );
        assert_eq!(module_of("/api/v1/leadership/units/abc/members"), None);
        assert_eq!(module_of("/api/v1/fleets/pap/x"), Some("fleets"));
        assert_eq!(module_of("/api/v1/srp/mine"), Some("srp"));
        assert_eq!(module_of("/api/v1/buyback"), Some("buyback"));
        assert_eq!(module_of("/api/v1/doctrinesx"), None);
        assert_eq!(module_of("/api/v1/me"), None);
        assert_eq!(module_of("/fleets"), None);
    }

    #[test]
    fn every_module_category_exists() {
        for m in MODULES {
            for c in m.categories {
                assert!(crate::scopes::category(c).is_some(), "{c}");
            }
        }
    }
}
