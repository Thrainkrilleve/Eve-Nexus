# Requirements

## Server

| | Minimum | Recommended |
|---|---|---|
| OS | Any 64-bit Linux, Windows 10/11 or Server 2019+, macOS | Linux (Debian/Ubuntu LTS) |
| CPU / RAM | 1 vCPU / 1 GB (plus what PostgreSQL needs) | 2 vCPU / 4 GB |
| Disk | 2 GB free (the database is about 20 MB after the static data import and grows with pilots) | 20 GB SSD |
| Database | PostgreSQL **17** or newer | PostgreSQL 17, on the same host or LAN |
| Docker | Optional: Docker Engine or Docker Desktop with Compose v2 | The easiest install: Compose runs Sovrel and PostgreSQL for you |

## To build Sovrel yourself

Not needed with Docker Compose, which builds the image for you, or with the signed release image
(`ghcr.io/thrainkrilleve/sovrel`, see [Verifying a release](Installation.md#verifying-a-release)).

| Tool | Version | Check with |
|---|---|---|
| Rust | 1.94 or newer (edition 2024, and SQLx 0.9's minimum) | `rustc --version` |
| Node.js | 20 LTS or newer | `node --version` |
| Git | any recent | `git --version` |

Install Rust from <https://rustup.rs> and Node from <https://nodejs.org>. Building takes a few
minutes and about 3 GB of disk space for the build cache. You can build on another machine and
copy the single `core-api` binary across, as long as the OS and CPU architecture match.

## Network

**Inbound:** one HTTPS address your pilots can reach, for example `https://auth.example.com`.
Sovrel itself listens on plain HTTP (port 8080 by default) behind a reverse proxy or tunnel that
handles HTTPS. See [Installation, step 7](Installation.md#7-put-it-behind-https).

**Outbound** (HTTPS, port 443) from the server to:

| Host | Used for |
|---|---|
| `login.eveonline.com` | EVE SSO sign-in and signing keys |
| `esi.evetech.net` | Character affiliations, names, later all ESI data |
| `sde.evetech.net` | CCP's static data (items, systems, regions) at startup and every 6 hours |
| `www.cloudflare.com` | Only if `TRUST_CLOUDFLARE_IPS=true`: daily refresh of Cloudflare's IP ranges |
| `discord.com` | Only with the Discord integration: account linking, roles and nicknames |
| Cloudflare's tunnel network | Only with the built-in Cloudflare Tunnel (outbound port 7844, or 443 as a fallback) |
| `ghcr.io` | Only to pull the release image |
| `api.github.com` | Daily check for a newer Sovrel release, unless `UPDATE_CHECK=off` (see [Telemetry](Telemetry.md#update-check)) |
| The telemetry receiver | Only if a superadmin turns on the daily usage report (see [Telemetry](Telemetry.md)) |

Pilots' browsers also load portraits and logos from `images.evetech.net`.

## Accounts you need

- An **EVE Online developer application** at <https://developers.eveonline.com> (free; any EVE
  account can create one). See [Installation, step 1](Installation.md#1-register-an-eve-application).
- A **domain name** for the public address (recommended; required for HTTPS).
