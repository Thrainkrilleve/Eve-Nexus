// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An example Sovrel add-on: greets the signed-in pilot, counts their visits, and checks how
//! many pilots are online in EVE.
//!
//! - `GET /api/v1/addons/hello/` greets the pilot.
//! - `POST /api/v1/addons/hello/visits` counts a visit and returns the count.
//! - `DELETE /api/v1/addons/hello/visits` resets every count; needs `addon.hello.reset`.
//! - `GET /api/v1/addons/hello/tranquility` is what the `status` job last read from ESI.
//! - `GET /api/v1/addons/hello/org` counts Sovrel's members and lists the pilot's characters.
//! - `GET /api/v1/addons/hello/where` borrows a Location token for the pilot's main and asks
//!   ESI where it is. The pilot agrees on the consent screen first.
//! - Resetting the counts posts a line to the Discord channel an admin set.
//! - The `status` job runs every 5 minutes and reads EVE's server status from ESI, the one
//!   host in its `network.hosts`.

// The generated bindings, not this code, trip this lint.
#![allow(clippy::too_many_arguments)]

wit_bindgen::generate!({
    path: "../../../crates/addon-kit/wit",
    world: "addon-with-jobs",
});

use serde_json::json;
use sovrel::addon::host::{Level, get_caller, log};
use sovrel::addon::kv;
use sovrel::addon::net::{HttpRequest, HttpResponse, fetch};
use sovrel::addon::org;

const STATUS_KEY: &str = "tranquility";

struct Hello;

fn answer(status: u16, body: serde_json::Value) -> Response {
    Response {
        status,
        body: body.to_string().into_bytes(),
    }
}

fn storage_error(e: String) -> Response {
    log(Level::Error, &format!("storage: {e}"));
    answer(500, json!({ "error": "Storage failed" }))
}

/// A GET to ESI, with an access token when given.
fn esi_get(path: &str, token: Option<&str>) -> Result<HttpResponse, String> {
    let mut headers = vec![("x-compatibility-date".to_string(), "2025-08-26".to_string())];
    if let Some(t) = token {
        headers.push(("authorization".into(), format!("Bearer {t}")));
    }
    fetch(&HttpRequest {
        method: "GET".into(),
        url: format!("https://esi.evetech.net{path}"),
        headers,
        body: vec![],
    })
}

/// Where the pilot's main is: borrow its token, read its location, name the system.
fn where_is(main: Option<i64>) -> Result<serde_json::Value, String> {
    let main = main.ok_or("You have no main character")?;
    let token = org::esi_token(main)?;
    let loc = esi_get(
        &format!("/characters/{main}/location"),
        Some(&token.access_token),
    )?;
    if loc.status != 200 {
        return Err(format!("ESI answered {}", loc.status));
    }
    let loc: serde_json::Value = serde_json::from_slice(&loc.body).map_err(|e| e.to_string())?;
    let system = loc["solar_system_id"]
        .as_i64()
        .ok_or("ESI gave no system")?;
    let named = esi_get(&format!("/universe/systems/{system}"), None)?;
    let name = serde_json::from_slice::<serde_json::Value>(&named.body)
        .ok()
        .and_then(|v| v["name"].as_str().map(String::from));
    Ok(json!({ "system_id": system, "system": name }))
}

/// Reads EVE's server status and keeps the player count with the time it was read.
fn check_status() -> Result<(), String> {
    let resp = fetch(&HttpRequest {
        method: "GET".into(),
        url: "https://esi.evetech.net/status".into(),
        headers: vec![("x-compatibility-date".into(), "2025-08-26".into())],
        body: vec![],
    })?;
    if resp.status != 200 {
        return Err(format!("ESI answered {}", resp.status));
    }
    let status: serde_json::Value =
        serde_json::from_slice(&resp.body).map_err(|e| format!("ESI's answer: {e}"))?;
    let players = status["players"]
        .as_u64()
        .ok_or("ESI's answer has no player count")?;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    kv::set(
        STATUS_KEY,
        json!({ "players": players, "checked_at": at })
            .to_string()
            .as_bytes(),
    )?;
    log(Level::Info, &format!("{players} pilots online"));
    Ok(())
}

impl Guest for Hello {
    fn run_job(name: String) -> Result<(), String> {
        match name.as_str() {
            "status" => check_status(),
            other => Err(format!("No job called '{other}'")),
        }
    }

    fn handle_request(req: Request) -> Response {
        let Some(caller) = get_caller() else {
            return answer(401, json!({ "error": "Not signed in" }));
        };
        let key = format!("visits/{}", caller.account_id);
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/") => answer(
                200,
                json!({
                    "hello": caller.main_character_name,
                    "state": caller.state,
                    "permissions": caller.permissions,
                }),
            ),
            ("POST", "/visits") => {
                let seen = match kv::get(&key) {
                    Ok(v) => v
                        .and_then(|b| String::from_utf8(b).ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0),
                    Err(e) => return storage_error(e),
                };
                let visits = seen + 1;
                if let Err(e) = kv::set(&key, visits.to_string().as_bytes()) {
                    return storage_error(e);
                }
                log(Level::Info, &format!("visit {visits}"));
                answer(200, json!({ "visits": visits }))
            }
            ("DELETE", "/visits") => {
                if !caller.permissions.iter().any(|p| p == "reset") {
                    return answer(403, json!({ "error": "Needs addon.hello.reset" }));
                }
                let keys = match kv::list_keys("visits/", None, 1000) {
                    Ok(k) => k,
                    Err(e) => return storage_error(e),
                };
                let n = keys.len();
                let ops: Vec<kv::Op> = keys.into_iter().map(kv::Op::Delete).collect();
                if let Err(e) = kv::batch(&ops) {
                    return storage_error(e);
                }
                let who = caller.main_character_name.as_deref().unwrap_or("A pilot");
                if let Err(e) = org::discord_send(&format!("{who} reset everyone's visit counts."))
                {
                    log(Level::Warn, &format!("Discord: {e}"));
                }
                answer(200, json!({ "reset": n }))
            }
            ("GET", "/org") => {
                let members = org::members().map(|m| m.len());
                let mine = org::characters(&caller.account_id).unwrap_or_default();
                answer(
                    200,
                    json!({
                        "members": members.ok(),
                        "characters": mine.iter().map(|c| &c.name).collect::<Vec<_>>(),
                    }),
                )
            }
            ("GET", "/where") => match where_is(caller.main_character_id) {
                Ok(v) => answer(200, v),
                Err(e) => answer(409, json!({ "error": e })),
            },
            ("GET", "/tranquility") => match kv::get(STATUS_KEY) {
                Ok(Some(b)) => answer(
                    200,
                    serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null),
                ),
                Ok(None) => answer(200, json!({ "players": null })),
                Err(e) => storage_error(e),
            },
            _ => answer(404, json!({ "error": "No such route" })),
        }
    }
}

export!(Hello);
