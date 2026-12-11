// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An example Sovrel add-on: greets the signed-in pilot and counts their visits.
//!
//! - `GET /api/v1/addons/hello/` greets the pilot.
//! - `POST /api/v1/addons/hello/visits` counts a visit and returns the count.
//! - `DELETE /api/v1/addons/hello/visits` resets every count; needs `addon.hello.reset`.

wit_bindgen::generate!({
    path: "../../../crates/core-api/wit",
    world: "addon",
});

use serde_json::json;
use sovrel::addon::host::{Level, get_caller, log};
use sovrel::addon::kv;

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

impl Guest for Hello {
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
            _ => answer(404, json!({ "error": "No such route" })),
        }
    }
}

export!(Hello);
