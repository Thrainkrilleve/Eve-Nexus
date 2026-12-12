<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Writing add-ons

An add-on adds a feature to Sovrel without changing Sovrel. Any admin can install one from
**Admin → Add-ons**, and anyone can write one. It is a WebAssembly component that runs in a
sandbox: it reaches only what its package asks for and the admin approved, never Sovrel's own
data, files or secrets.

An add-on can have:

- **its own API**, at `/api/v1/addons/<slug>/`, for signed-in pilots;
- **pages** in Sovrel's menu;
- **storage**, a private key–value store;
- **background jobs** on a schedule;
- **network access** to the hosts it lists;
- **reads from Sovrel**: the member list, ESI tokens that pilots agree to lend, and a Discord
  channel.

Installing and running add-ons is covered in [Operations](Operations.md#add-ons). This page is
for authors.

## The kit

`sovrel-addon` makes, builds, packs, signs and test-installs add-ons. Install it with Rust:

```sh
cargo install --git https://github.com/Thrainkrilleve/Sovrel sovrel-addon
```

Then, for the language you write in:

- **Rust:** `rustup target add wasm32-wasip2`.
- **TypeScript:** Node.js 20 or newer. The template's own `package.json` brings
  [jco](https://github.com/bytecodealliance/jco), which turns TypeScript into a component.

The Sovrel image has the same commands (`docker compose exec sovrel core-api addon <command>`),
but no Rust or Node.js and a read-only file system, so build and pack on your own machine.

## Start one

```sh
sovrel-addon new my-addon          # Rust
sovrel-addon new my-addon --ts     # TypeScript
```

The folder's name becomes the add-on's slug. Either template is a working add-on: a page, an
API route, a background job and storage, with its own `README.md`.

| File | What it is |
|---|---|
| `addon.toml` | What the add-on is and what it asks for. The admin approves all of it. |
| `src/lib.rs` or `src/addon.ts` | The add-on: answers requests and runs jobs. |
| `ui/` | Its pages. |
| `wit/sovrel-addon.wit` | The interface to Sovrel. `sovrel-addon wit` refreshes it. |

## Build, pack and sign

```sh
sovrel-addon keygen ../my-addon.key        # once
sovrel-addon pack --key ../my-addon.key    # writes my-addon-0.1.0.sovrel-addon
```

`pack` builds first (`--no-build` skips that), then zips `addon.toml`, `addon.wasm` and `ui/`
and signs them. `SOVREL_ADDON_KEY` can name the key instead of `--key`.

**Keep the key secret and keep a copy.** Sovrel trusts a key the first time an add-on is
installed. An update signed by another key makes the admin accept the new key first, and an
unsigned package needs the admin to tick a box saying they trust it anyway.

## Try it on a local Sovrel

```sh
export SOVREL_SESSION=...    # the sovrel_session cookie of a signed-in admin tab
sovrel-addon dev --server http://localhost:8080 --key ../my-addon.key
```

`dev` builds and installs the add-on each time you save a file, and prints its log as it
grows. It installs without the review screen, so it only talks to a Sovrel on your machine
unless you add `--remote`. When Sovrel wants a passkey before installing, confirm on
Admin → Add-ons in the browser, then save a file to try again.

## addon.toml

```toml
slug = "zkill-feed"            # 3–40 lowercase letters, digits and dashes
name = "Kill feed"
version = "0.1.0"              # semver; each update must be newer
description = "One sentence."  # optional
author = "Your corporation"    # optional
homepage = "https://…"         # optional, https
sovrel_version = ">=0.5"       # optional: the Sovrel versions it runs on

[[pages]]                      # any number
path = "feed"                  # opens at /addons/zkill-feed/feed
title = "Kill feed"
section = "apps"               # personal, operations, management, apps or admin
permission = "view"            # optional: one of its own permissions

[permissions]                  # its own, as addon.zkill-feed.<code> in Access Control
settings = "Change what the kill feed posts"

[[jobs]]                       # any number
name = "poll"
every = "10m"                  # 1m to 30d, in m, h or d

[storage]
quota_mb = 20                  # 10 when left out

[network]
hosts = ["zkillboard.com"]     # exact host names, https only

[sovrel]
members = true                 # read the member list
esi_categories = ["killmails"] # borrow ESI tokens, for pilots who agree
discord = true                 # post to a Discord channel an admin picks
```

Unknown keys are refused, so a typo can't slip through. The ESI categories are the ones on
Admin → Organisation: `core`, `skills`, `location`, `contacts`, `killmails`, `corp_contacts`,
`wallet`, `assets`, `contracts`, `market`, `notifications`, `mail`, `fleets`, `fittings`, `places`.

## Requests

Sovrel checks the session, then calls `handle-request` with:

- the method;
- the path after the slug, starting with `/`;
- the query without `?`;
- the body as bytes.

The add-on answers with a status and a body, which Sovrel sends as JSON. Guests and
signed-out visitors never reach the add-on.

`get-caller()` says who is calling:

- their account id, main character and State;
- which of the add-on's own permissions they hold, without the `addon.<slug>.` prefix.

Check a permission before doing what it guards. In Rust:

```rust
wit_bindgen::generate!({ path: "wit", world: "addon-with-jobs" });

use serde_json::json;
use sovrel::addon::host::{get_caller, log, Level};
use sovrel::addon::kv;

struct Addon;

fn answer(status: u16, body: serde_json::Value) -> Response {
    Response { status, body: body.to_string().into_bytes() }
}

fn route(req: &Request) -> Result<Response, String> {
    let caller = get_caller().ok_or("no caller")?;
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/notes") => {
            let note = kv::get(&format!("note/{}", caller.account_id))?;
            let text = note.map(|v| String::from_utf8_lossy(&v).into_owned());
            Ok(answer(200, json!({ "note": text })))
        }
        ("DELETE", "/notes") => {
            if !caller.permissions.iter().any(|p| p == "settings") {
                return Ok(answer(403, json!({ "error": "Not allowed" })));
            }
            let keys = kv::list_keys("note/", None, 1000)?;
            kv::batch(&keys.into_iter().map(kv::Op::Delete).collect::<Vec<_>>())?;
            Ok(answer(200, json!({ "deleted": true })))
        }
        _ => Ok(answer(404, json!({ "error": "Not found" }))),
    }
}

impl Guest for Addon {
    fn handle_request(req: Request) -> Response {
        route(&req).unwrap_or_else(|e| {
            log(Level::Error, &e);
            answer(500, json!({ "error": "Something went wrong" }))
        })
    }

    fn run_job(_name: String) -> Result<(), String> {
        Ok(())
    }
}

export!(Addon);
```

The same in TypeScript:

```ts
import { getCaller, log } from "sovrel:addon/host@0.1.2";
import * as kv from "sovrel:addon/kv@0.1.2";
import type { Request, Response } from "sovrel:addon/types@0.1.2";

const enc = new TextEncoder();
const dec = new TextDecoder();
const answer = (status: number, body: unknown): Response => ({
  status,
  body: enc.encode(JSON.stringify(body)),
});

export function handleRequest(req: Request): Response {
  try {
    const caller = getCaller();
    if (!caller) throw new Error("no caller");
    if (req.method === "GET" && req.path === "/notes") {
      const v = kv.get(`note/${caller.accountId}`);
      return answer(200, { note: v ? dec.decode(v) : null });
    }
    return answer(404, { error: "Not found" });
  } catch (e) {
    log("error", String(e));
    return answer(500, { error: "Something went wrong" });
  }
}

export function runJob(_name: string): void {}
```

The version in the import names (`@0.1.2`) is the WIT version in your `wit/` folder;
`sovrel-addon new` writes the right one.

## Host calls

Everything an add-on can do outside its own code goes through these calls. In Rust they're
modules generated from the WIT (`sovrel::addon::kv::get`). In TypeScript they're imports:

```ts
import * as kv from "sovrel:addon/kv@0.1.2";
```

A call that fails returns an `Err` in Rust and throws the message in TypeScript.

| Call | What it does |
|---|---|
| `host.get-caller()` | The pilot making the request; none in a job. |
| `host.log(level, line)` | A line in the add-on's log, on its card. |
| `kv.get`, `set`, `delete` | Its storage. Keys up to 512 bytes, values up to 1 MB. |
| `kv.list-keys(prefix, after, limit)` | Keys in order, up to 1,000 at a time. |
| `kv.batch(ops)` | Several sets and deletes, all or none. |
| `net.fetch(request)` | An https call to a listed host. Returns status, headers and body. A 3xx comes back as it is. |
| `org.characters(account)` | An account's characters, main first. The caller's own always; anyone else's needs `members`. |
| `org.members()` | Every member: active accounts outside the Guest State, each with its main, State and groups. Needs `members`. |
| `org.groups()`, `org.states()` | Slugs and names. Need `members`. |
| `org.esi-token(character)` | An access token for one character. Needs `esi_categories`; more below. |
| `org.discord-send(text)` | Up to 2,000 characters to the add-on's Discord channel, mentions off. Needs `discord`. |

**Calling a listed host.** `fetch` takes the method, the full https URL, headers and a body,
and returns the status, headers and body. A non-2xx answer is not an error; check the status:

```rust
use sovrel::addon::net::{fetch, HttpRequest};

let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: "https://esi.evetech.net/status".into(),
    headers: vec![("x-compatibility-date".into(), "2025-08-26".into())],
    body: vec![],
})?;
if resp.status != 200 {
    return Err(format!("ESI answered {}", resp.status));
}
let status: serde_json::Value = serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
```

**Borrowing a pilot's ESI access**, here for the caller's main:

```rust
use sovrel::addon::org;

let main = get_caller().and_then(|c| c.main_character_id).ok_or("no main")?;
let token = org::esi_token(main)?; // fails the same way for every refusal
let resp = fetch(&HttpRequest {
    method: "GET".into(),
    url: format!("https://esi.evetech.net/characters/{main}/location"),
    headers: vec![
        ("authorization".into(), format!("Bearer {}", token.access_token)),
        ("x-compatibility-date".into(), "2025-08-26".into()),
    ],
    body: vec![],
})?;
```

**Reading members and posting to Discord:**

```rust
let members = org::members()?;
let in_fc = members.iter().filter(|m| m.groups.iter().any(|g| g == "fc")).count();
org::discord_send(&format!("{in_fc} FCs are registered."))?;
```

`esi-token` works only for characters whose pilot agreed to lend this add-on its categories.
The first time a pilot opens one of its pages, Sovrel asks them, and they can take it back on
Connected Services. What you get:

- **Scope:** narrowed to what the character shares now;
- **Lifetime:** about 20 minutes; never a refresh token;
- **Record:** every loan is recorded;
- **Refusals:** all give the same error, so an add-on can't tell who exists or who agreed.

It works in jobs too.

## Jobs

List each job in `addon.toml`. Build for the `addon-with-jobs` world, which adds the
`run-job` export; both templates do. Sovrel calls `run-job(name)` on the schedule, with no
caller.

To count a failure, return an error (Rust) or throw (TypeScript). Five failures in a row pause
the job until an admin presses **Run now**. A run that is still going when the next one is due
is skipped.

```toml
[[jobs]]
name = "poll"
every = "10m"
```

```rust
fn run_job(name: String) -> Result<(), String> {
    match name.as_str() {
        "poll" => {
            let resp = fetch(&HttpRequest {
                method: "GET".into(),
                url: "https://zkillboard.com/api/kills/allianceID/99000001/".into(),
                headers: vec![("accept".into(), "application/json".into())],
                body: vec![],
            })?;
            kv::set("last-poll", &resp.body)?;
            Ok(())
        }
        _ => Err(format!("no job named {name}")),
    }
}
```

## Pages

A page is `ui/<path>.html`, `ui/<path>/index.html`, or `ui/index.html` for a single-page app.
It runs in a sandboxed frame:

- it has no network, so nothing can be fetched;
- it reaches nothing of Sovrel's;
- its scripts must be files, not inline.

It loads the bridge with `<script src="/addon-ui/sovrel-addon.js"></script>`, which gives
`window.Sovrel`:

- `await Sovrel.call(method, path, body)` calls the add-on's API as the pilot and returns
  `{ status, body }`;
- `await Sovrel.me()` gives the pilot's main and which of the add-on's permissions they hold;
- `await Sovrel.theme()` gives `{ mode, accent }`, to match Sovrel's colours;
- `Sovrel.navigate("/ops/timers")` opens a Sovrel page.

The frame fits its height to the page by itself. Page files are served without a session, so
keep data behind the API, not in the files.

`ui/notes.html`:

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <title>Notes</title>
    <script src="/addon-ui/sovrel-addon.js"></script>
    <script src="notes.js" defer></script>
  </head>
  <body>
    <h2 id="hello">Notes</h2>
    <p id="note"></p>
  </body>
</html>
```

`ui/notes.js`:

```js
(async function () {
  const theme = await Sovrel.theme();
  document.documentElement.style.setProperty("--accent", theme.accent);

  const me = await Sovrel.me();
  document.getElementById("hello").textContent = `Notes for ${me.character_name ?? "you"}`;

  // Calls GET /api/v1/addons/<slug>/notes as the pilot.
  const r = await Sovrel.call("GET", "/notes");
  document.getElementById("note").textContent =
    r.status === 200 ? r.body.note ?? "No note yet." : r.body.error;
})();
```

## Limits

| What | Limit |
|---|---|
| Request | 5 seconds; 1 MB in and out |
| Job | 60 seconds |
| Memory | 64 MB |
| Running at once | 4 requests and jobs together, per Sovrel |
| Network call | 10 seconds and 5 MB, and no longer than the request or job has left; 600 calls a minute |
| Calls to ESI | Refused while 50 or fewer of ESI's 100 errors a minute are left |
| Discord | 30 posts a minute |
| Package | 20 MB |

A call that breaks a limit is stopped: a request gets 502 or 504, and a job gets an error. Sovrel
and other add-ons keep running.

ESI's error limit is counted per server, so an add-on's failing ESI calls count against Sovrel's
own. Sovrel watches the error headers on every ESI answer an add-on gets. While the budget is
low, `fetch` to `esi.evetech.net` returns an error saying how long ESI calls are paused, and
Sovrel keeps the rest of the budget for itself.

A TypeScript add-on carries its JavaScript engine, so it is about 4 MB packed against tens of
kilobytes for Rust, and Sovrel takes about a second to compile it when it is installed.
Requests are as quick either way.

## Publishing

1. Raise `version` in `addon.toml` for each release; an update must be newer than what is
   installed.
2. Run `sovrel-addon pack --key <key>`.
3. Put the `.sovrel-addon` file somewhere with an https address, such as a GitHub release.

Admins can install it from the file or from that address (**Read from address** on Admin →
Add-ons). Before they install, they see:

- everything it asks for;
- its signing key's fingerprint;
- on an update, what changed.

Pilots are asked again when an update borrows a new ESI category.

## Examples

- [`examples/addons/hello`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/hello): every host call in one small add-on.
- [`examples/addons/zkill-feed`](https://github.com/Thrainkrilleve/Sovrel/tree/main/examples/addons/zkill-feed): the organisation's kills from
  zKillboard, on a page and in Discord.
