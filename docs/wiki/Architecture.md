<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Architecture

How Sovrel is put together: the pieces, how a request flows through them, and where data lives.
For the security side of the same picture, see the [threat model](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md)
on GitHub.

## The pieces

```
 Browser ──HTTPS──► edge (Caddy / Cloudflare Tunnel / your proxy) ────────HTTP──► core-api
                                                                                     │
                     ┌───────────────────────────────────────────────────────────────┤
                     ▼                    ▼                     ▼                     ▼
                PostgreSQL 18     EVE SSO, ESI, SDE        Discord API      telemetry receiver
                                  (CCP)                    (optional)       (opt-in, off by default)
```

| Piece | What it is |
|---|---|
| `core-api` | One Rust program (Axum on Tokio). It serves the JSON API under `/api/v1`, the sign-in flows under `/sso` and `/discord`, the OIDC provider, and the web app itself. It also runs the background workers. |
| Web app | React 19 + Vite + Tailwind 4, built into `web/dist` and embedded in the `core-api` binary at compile time. There is no separate web server. |
| PostgreSQL | The only state. Schema changes are SQLx migrations in `migrations/`, applied at startup. |
| `esi-engine` crate | The ESI client (ETag cache, rate limits, error budget), the job queue, the static data (SDE) importer and name resolution. |
| `shared-models` crate | Types shared between the crates. |
| `cloudflared` | Compose service that runs the Cloudflare Tunnel connector with only its connector token. It sits on the edge network and can't reach PostgreSQL. Admin → Tunnel can create the tunnel at Cloudflare; it doesn't start or stop this container. |
| `caddy` | Optional Compose service (`--profile caddy`) that gets a certificate and forwards HTTPS to `core-api`. |
| `backup` | Compose service that dumps the database every day, checks each dump and prunes old ones. |

## A request

1. The edge terminates TLS and forwards to `core-api`. Forwarding headers are trusted only from
   peers listed in `TRUSTED_PROXIES` (or Cloudflare's ranges when `TRUST_CLOUDFLARE_IPS=true`).
2. Middleware adds security headers (CSP, HSTS on HTTPS, frame denial), applies the maintenance
   gate and rate limits sign-in.
3. The session extractor reads the `sovrel_session` cookie, looks up the SHA-256 of its token and
   loads the account with its permissions. API routes are deny-by-default: each handler asks for
   a named permission (`account.require("…")`), and dangerous admin actions also require a fresh
   second factor (step-up).
4. Handlers talk to PostgreSQL with SQLx (parameterised queries only) and write an audit row in
   the same transaction for anything that changes access.

## Sign-in and access

- Pilots sign in with EVE SSO (OAuth 2.0 with PKCE). The returned JWT is verified against CCP's
  published keys. Linked alts join the account held in the server-side session.
- Refresh tokens are encrypted with AES-256-GCM under `VAULT_MASTER_KEYS` (versioned, so keys can
  be rotated) and bound to their character.
- The **state engine** decides each account's State (member, ally, guest…) from priority-ordered
  rules on corporation, alliance, standings and more. Groups and Discord roles follow from it.
- Sovrel is also an **OIDC provider**, so other alliance tools can use "Sign in with Sovrel"
  instead of holding their own EVE application.

## Background work

`core-api` runs three loops alongside the web server, all in the same process:

- a **scheduler** that queues periodic sweeps (affiliation checks, token refresh, contacts,
  corporation and wallet data, Discord sync) every few minutes;
- a **worker** that claims jobs from the `background_jobs` table in priority order and retries
  failures with backoff, dead-lettering a job after its last attempt;
- a **janitor** that frees jobs whose worker died and removes old dead letters.

The queue lives in PostgreSQL, so there is no message broker to run. Running more than one
`core-api` against the same database is not supported yet (rate-limit and cache state is per
process).

## Data

| Data | Where | Notes |
|---|---|---|
| Accounts, characters, States, Groups | PostgreSQL | |
| ESI refresh tokens and other secrets | PostgreSQL, sealed | AES-256-GCM; a CHECK constraint refuses unsealed secrets |
| Sessions | PostgreSQL | Only the SHA-256 of each token |
| Character summaries and corp data | PostgreSQL | Refreshed by the background sweeps |
| Audit log | PostgreSQL | Append-only for the API's database role |
| Settings changed in the UI | `system_config` table | Environment variables cover the rest ([Configuration](Configuration.md)) |

## Outside services

| Service | Used for | Required |
|---|---|---|
| EVE SSO, ESI, SDE, image server (CCP) | Sign-in and all EVE data | Yes |
| Discord | Role and nickname sync | No |
| Cloudflare | Built-in tunnel | No |
| Telemetry receiver | Opt-in daily usage report ([Telemetry](Telemetry.md)) | No, off by default |

## Where to read more

- Code layout and how to build: [Development](Development.md).
- Design notes for individual features: [`docs/design/`](https://github.com/Thrainkrilleve/Sovrel/tree/main/docs/design)
  on GitHub.
- Security boundaries, cookies and known gaps: [Threat model](https://github.com/Thrainkrilleve/Sovrel/blob/main/docs/security/threat-model.md).
