<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Add-ons installed inside Sovrel

Status: agreed 2026-12-10. All five slices built 2026-12-10: runtime and install, pages, jobs and network, reading Sovrel and ESI, and the author kit. Choices made: an add-on can have its own
pages, its own API and data, background jobs, and read Sovrel and borrow ESI; admins install
from an upload or a URL; network access only to hosts the add-on declares.

Roadmap: build order step 5, second path. The first path (separate apps that sign in with
Sovrel and use the [read API](read-api.md)) works today. This one is for add-ons that anyone can
write and an admin installs from inside Sovrel, like Alliance Auth apps, without rebuilding
Sovrel and without trusting the add-on with more than it was given.

## The rule

**An add-on reaches nothing it didn't declare, and nothing the admin didn't approve.** It runs
as WebAssembly in a sandbox inside the Sovrel process. It has no files, no sockets, no clock
beyond what Sovrel lends, and no database access. Everything goes through a small, typed set of
calls that Sovrel answers and checks.

## What an add-on is

A package file, `name-1.2.0.sovrel-addon` (a zip), with:

- `addon.toml`, the manifest (below);
- `addon.wasm`, a WebAssembly component built against Sovrel's interface (`sovrel:addon`, a WIT
  file published with Sovrel);
- `ui/`, optional static files for its pages (HTML, JS, CSS, images);
- `signature`, an Ed25519 signature over the other files by the author's key.

```toml
slug = "zkill-feed"
name = "zKill feed"
version = "1.2.0"
author = "Example Corp"
homepage = "https://github.com/example/zkill-feed"
sovrel_version = ">=0.4, <0.6"  # Sovrel versions it was built for

[[pages]]                        # entries in the nav, drawn from ui/
path = "feed"                    # shown at /addons/zkill-feed/feed
title = "Kill feed"
section = "operations"
permission = "view"              # one of the add-on's own permissions, or none

[permissions]                    # become addon.zkill-feed.<code> in Access Control
view = "See the kill feed"
manage = "Change the feed's settings"

[[jobs]]
name = "poll"
every = "5m"                     # 1 minute at the shortest

[storage]
quota_mb = 50

[network]
hosts = ["zkillboard.com", "esi.evetech.net"]

[sovrel]                         # what it reads from Sovrel
members = true                   # every member's main, corporation, alliance, State, groups
esi_categories = ["killmails"]   # borrowed per pilot, under the ESI loan rules
discord = false
```

## Installing

**Admin → Add-ons → Install.** Upload a package, or paste an `https` URL to one (fetched with
the same protections as app manifests: public address only, no redirects, 20 MB at most).

Before anything is installed, Sovrel shows:

- name, author, version, homepage, and the signing key's fingerprint;
- every capability in plain words: "Adds a page: Kill feed", "Runs every 5 minutes", "Talks to
  zkillboard.com and esi.evetech.net", "Reads every member's main, corporation and groups",
  "Borrows Killmails access for pilots who agree", "Stores up to 50 MB";
- any problem: an unknown capability, a Sovrel version it wasn't built for, a bad signature.

The admin approves or cancels. Installing needs the new `admin.addons.manage` permission and a
passkey step-up, and is audited.

- **Signature, trust on first use.** The first install remembers the key. An update must be
  signed by the same key, or the admin has to accept the new key explicitly (shown in red).
  An unsigned package can be installed only after ticking "I trust this package without a
  signature".
- **Updates** show what changed. A new capability waits for approval; the add-on keeps
  running the old version until then.
- **Disable** stops its jobs, hides its pages and answers 404 on its API. Data stays.
- **Uninstall** removes it; its data is kept 30 days unless the admin chooses "delete data
  now". Its permissions disappear from Access Control.

## What it can do

### Pages

An add-on's pages appear in the nav and open inside Sovrel's layout, in a sandboxed `iframe`
served from `ui/` with **no same-origin access** (`sandbox="allow-scripts allow-forms"`): the
page can't read Sovrel's cookies, storage or DOM. It talks to Sovrel only with `postMessage`
through a small bridge (`sovrel-addon.js`, shipped with Sovrel):

- `call(method, path, body)`: calls the add-on's own API (below), as the signed-in pilot;
- `me()`: the pilot's main character, State and the add-on permissions they hold;
- `navigate(path)`, `theme()`, `resize(height)`.

The page's Content-Security-Policy allows scripts and styles from the package only, and no
network: everything goes through the bridge. Who sees a page is the page's `permission`.

As built (slice 2): files are served from `/addon-ui/<slug>/<path>` (the file, then
`<path>.html`, `<path>/index.html`, then `index.html`), each with
`Content-Security-Policy: sandbox allow-scripts allow-forms; default-src 'none'; script-src 'self'; connect-src 'none'; frame-ancestors 'self'; ...`
so a file opened outside the frame is sandboxed too. They need no session: a sandboxed frame's
own requests carry no cookies, and the files are the add-on's code, not anyone's data. The
bridge is `/addon-ui/sovrel-addon.js`; Sovrel's side (`web/src/pages/AddonPage.tsx`) answers
only messages from that frame, and passes `call` on only to the add-on's own API (paths that
could leave it, such as `..`, are refused). `GET /api/v1/addon-pages` lists the pages the pilot
may open, for the menu. A page can still navigate its own frame elsewhere, as any web page can;
what it could carry is what its own API gave it.

### Its own API

Requests to `/api/v1/addons/<slug>/...` are checked by Sovrel first (session, Guest lockdown,
the add-on enabled, the route's permission) and then handed to the add-on's
`handle-request` with the caller: account id, main character, State, and which of the add-on's
own permissions they hold. The add-on never sees cookies or tokens. Answers are JSON, at most
1 MB.

### Its own data

A private key–value store: keys up to 512 bytes, values up to 1 MB, list by prefix, atomic
batch writes, inside the quota. Stored in Sovrel's database (`addon_kv`, one row per key,
scoped to the add-on), so it's in every backup. An add-on can't see another's data or any of
Sovrel's tables.

### Background jobs

Each job runs on its schedule through Sovrel's job queue (`jobs.rs`), one at a time per job,
with the same limits as a request but 60 seconds instead of 5. A job that fails five times in a
row is paused and shown on the add-on's page.

As built (slice 3): jobs keep their own schedule in `addon_jobs` rather than Sovrel's queue,
whose sweeps are queued every 5 minutes, too coarse for a 1-minute job. A loop started with the
queue's workers looks every 10 seconds and claims due jobs with one `UPDATE` that moves
`next_run_at` on and sets `running_until` (a 3-minute lease), so a job never runs twice at once,
even across processes, and one that died with Sovrel runs again once the lease passes. Jobs
share the add-on's 4 slots with requests; a run that finds none free is skipped, not failed.
`run-job` is in a second world, `addon-with-jobs`, so add-ons built for requests only (0.1.0)
still run; Sovrel looks the export up by name and refuses at install a package that lists jobs
without it. An update resumes paused jobs and clears their errors.

### Reading Sovrel

Host calls, each checked against what the admin approved:

| Call | Needs | Returns |
|---|---|---|
| `get-caller()` | always | the pilot making the request (not in jobs) |
| `characters(account)` | always, for the caller; `members` for anyone | characters as in the read API |
| `members(filter)` | `members` | every active account's main, corp, alliance, State and groups |
| `groups()`, `states()` | `members` | slugs and names |
| `esi-token(character)` | `esi_categories` | a short-lived access token, as the [ESI loan](esi-token-loan.md) |
| `discord-send(channel, text)` | `discord` | posts through Sovrel's bot to a channel the admin picked |

**ESI.** An add-on borrows like an app: only the declared categories, only for pilots who
agreed (a consent screen the first time a pilot opens the add-on, listing the categories), and
only what each character shares now. Its categories count as "needed" for
[automatic levels](scopes-follow-features.md). Every loan is recorded as today.

As built (slice 4): the calls are the `org` interface in WIT 0.1.2 (`addons/org.rs`).
"Members" are active accounts outside the default (Guest) State; `members()` returns at most
20,000. The loan reuses the app loan's checks and cache (`oidc/esi_loan.rs`), keyed by the
add-on, and refuses a Guest's characters; loans go to `esi_token_loans` with `addon_id` instead
of `client_id`. Consent is `addon_consents`; an update that borrows a new category asks again.
Discord is **one webhook per add-on**, set on its card and sealed with the vault like timer
webhooks, so `discord-send` takes only the text, not a channel. `get-caller()` and
`characters` are separate: the design's `characters(account)` for the caller needs nothing.

### The network

`fetch(request)` reaches only the hosts in `network.hosts`, approved at install: `https` only,
public addresses (checked after DNS and pinned), no redirects to other hosts, 5 MB and 10
seconds per call, 600 calls a minute per add-on. Every other host is refused.

As built (slice 3): `sovrel:addon/net.fetch` in WIT 0.1.1 (`crates/core-api/src/addons/net.rs`).
The host must match a listed name exactly; IP-address URLs, other ports, user names in the URL
and `http` are refused before any lookup. Headers that frame the request (`host`,
`content-length`, `transfer-encoding` and the like) are dropped; the user agent is
`Sovrel/<version> add-on <slug>`.

## Limits and isolation

- **Runtime:** [Wasmtime](https://wasmtime.dev) with the component model. Each call gets a fresh
  instance from a pre-compiled module (compiled when the package is checked, and again the first
  time it runs after Sovrel restarts; kept in memory by the sha256 of `addon.wasm`).
- **CPU:** epoch interruption (ticked every 100 ms): 5 seconds per request, 60 per job; a runaway add-on is
  stopped, not Sovrel.
- **Memory:** 64 MB per instance.
- **Concurrency:** at most 4 calls of one add-on at once; extra requests wait, then answer 503.
- **No WASI filesystem, sockets, environment or arguments.** A clock and random numbers are
  provided.
- **Logs:** an add-on can write log lines; they're kept per add-on (last 1,000) and shown on
  its admin page, never mixed with Sovrel's.
- **Audit:** install, update, approval, disable, uninstall and every permission change are
  audited as `addon.*`. Writes to Sovrel (Discord posts) are audited as the add-on.

## Writing one

Sovrel publishes:

- `sovrel-addon.wit`, the interface;
- a template for **Rust** (`cargo component`) and one for **TypeScript** (`jco componentize`),
  each with a page, an API route, a job and storage;
- `sovrel-addon` CLI: `new`, `build`, `pack` (zip + sign), `keygen`, and `dev`, which runs the
  add-on against a local Sovrel with hot reload;
- a guide in the wiki: the manifest, each host call, the limits, and how to publish.

As built (slice 5): the kit is the `sovrel-addon` crate (`crates/addon-kit`). It holds the
package format, which Sovrel now uses from it, and the WIT (moved from `crates/core-api/wit`).
The Rust template uses plain `cargo build --target wasm32-wasip2` with `wit-bindgen` rather
than `cargo component`. The TypeScript template uses `jco componentize` with StarlingMonkey,
about 4 MB packed. `dev` polls the folder each second, then installs through the admin API
with the `SOVREL_SESSION` cookie, a server on this machine only unless `--remote` is given. It
replaces the review screen, not the passkey step. Made files carry no Sovrel license header.
`core-api addon` runs the same commands. The first real add-on is `examples/addons/zkill-feed`.

## Data

- `addons (id, slug UNIQUE, name, version, author, homepage, signing_key, status
  enabled|disabled|uninstalled, manifest JSONB, approved JSONB, installed_by,
  installed_at, updated_at, uninstalled_at)`.
- `addon_packages (addon_id, version, package BYTEA, wasm BYTEA, sha256, is_current,
  uploaded_at)`, keeping the current and previous version so an update can be rolled back.
  `package` is the file as uploaded, so `ui/` travels with it.
- `addon_uploads (id, package, source_url, created_by, created_at, expires_at)`: a package
  being reviewed, for 30 minutes.
- `addon_kv (addon_id, key, value BYTEA, updated_at)`, primary key `(addon_id, key)`.
- `addon_jobs (addon_id, name, every, next_run_at, last_ok_at, failures, paused)`.
- `addon_logs (addon_id, at, level, line)`, trimmed to 1,000 per add-on.
- `addon_consents (addon_id, account_id, esi_categories, agreed_at)`.
- Permissions `addon.<slug>.<code>` in `permissions`, removed on uninstall.

## Build slices

1. **Runtime and install.** Package format, signature, the install screen, `addons` and
   `addon_packages`, Wasmtime with limits, `handle-request` with `caller()`, the key–value
   store, logs, disable/uninstall. Admin → Add-ons.
2. **Pages.** The `iframe` sandbox, the bridge, nav entries, the add-on's own permissions in
   Access Control.
3. **Jobs and network.** The schedule in the job queue, `fetch` with the host list.
4. **Reading Sovrel and ESI.** `members`, `esi-token` with the pilot consent screen, automatic
   levels, `discord-send`.
5. **Author kit.** WIT, the Rust and TypeScript templates, the CLI, the wiki guide, and a first
   real add-on to prove it end to end (a zKillboard feed for the organisation's kills).

Each slice ships on its own; slice 1 is useful to authors straight away.

## Not in this design

- A shared catalogue of reviewed add-ons. Install from upload or URL comes first; a catalogue
  can point at the same packages later.
- Add-ons that change Sovrel's own pages or data (States, groups, users). They get their own
  pages, API and data only.
- Paid add-ons or licensing.
- Native (non-WebAssembly) plugins. Never: they couldn't be sandboxed.

## Cost

Wasmtime adds roughly 10–15 MB to the container image and a few minutes to a clean build.
Add-ons compile once at install, so a request costs an instance (microseconds) plus the
add-on's own work.
