// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An example Sovrel add-on: greets the signed-in pilot, counts their visits, and checks how
//! many pilots are online in EVE.
//!
//! - `GET /api/v1/addons/hello/` greets the pilot.
//! - `POST /api/v1/addons/hello/visits` counts a visit and returns the count.
//! - `DELETE /api/v1/addons/hello/visits` resets every count; needs `addon.hello.reset`.
//! - `GET /api/v1/addons/hello/tranquility` is what the `status` job last read from ESI.
//! - The `status` job runs every 5 minutes and reads EVE's server status from ESI, the one
//!   host in its `network.hosts`.

// The generated bindings, not this code, trip this lint.
#![allow(clippy::too_many_arguments)]

wit_bindgen::generate!({
    path: "../../../crates/core-api/wit",
    world: "addon-with-jobs",
});

use serde_json::json;
use sovrel::addon::host::{Level, get_caller, log};
use sovrel::addon::kv;
use sovrel::addon::net::{HttpRequest, fetch};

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
                answer(200, json!({ "reset": n }))
            }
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
