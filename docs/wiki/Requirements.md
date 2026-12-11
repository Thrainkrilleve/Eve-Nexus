# Requirements

## Server

Sovrel runs in Docker. Docker Compose starts Sovrel, PostgreSQL 17 and the backup service for
you, so there is nothing else to install.

| | Minimum | Recommended |
|---|---|---|
| OS | 64-bit Linux with Docker Engine or Docker Desktop; Windows 10/11 with Docker Desktop (WSL 2) | Linux (Debian/Ubuntu LTS) |
| Docker | Docker Compose v2.24 or newer (`docker compose version`) | The latest Docker release |
| Architecture | `amd64` or `arm64` (the release image is built for both) | |
| CPU / RAM | 1 vCPU / 1 GB (plus what PostgreSQL needs) | 2 vCPU / 4 GB |
| Disk | 2 GB free (the database is about 20 MB after the static data import and grows with pilots), plus room for the daily backups | 20 GB SSD |

Building the image on the server instead of pulling the signed release image takes about 10
minutes and about 3 GB of extra disk for the build cache. To build Sovrel outside Docker, for
work on its code, see [Development](Development.md).

## Network

**Inbound:** one HTTPS address your pilots can reach, for example `https://auth.example.com`.
Sovrel itself listens on plain HTTP (port 8080 by default) behind a reverse proxy or tunnel that
handles HTTPS. See [Installation, step 6](Installation.md#6-put-it-behind-https).

**Outbound** (HTTPS, port 443) from the server to:

| Host | Used for |
|---|---|
| `login.eveonline.com` | EVE SSO sign-in and signing keys |
| `esi.evetech.net` | Character affiliations, names, later all ESI data |
| `sde.evetech.net` | CCP's static data (items, systems, regions) at startup and every 6 hours |
| `www.cloudflare.com` | Only if `TRUST_CLOUDFLARE_IPS=true`: daily refresh of Cloudflare's IP ranges |
| `discord.com` | Only with the Discord integration: account linking, roles and nicknames |
| Cloudflare's tunnel network | Only with the Cloudflare Tunnel (`cloudflared` service; outbound port 7844, or 443 as a fallback) |
| `ghcr.io` | To pull the signed release image |
| Docker Hub (`registry-1.docker.io`) | To pull the PostgreSQL and Caddy images, and the base images when building (a build on the server also downloads from `registry.npmjs.org` and `crates.io`) |
| `api.cloudflare.com` | Only while creating, changing or removing the tunnel on Admin → Tunnel |
| `api.github.com` | Daily check for a newer Sovrel release, unless `UPDATE_CHECK=off` (see [Telemetry](Telemetry.md#update-check)) |
| The telemetry receiver | Only if a superadmin turns on the daily usage report (see [Telemetry](Telemetry.md)) |

Pilots' browsers also load portraits and logos from `images.evetech.net`.

## Accounts you need

- An **EVE Online developer application** at <https://developers.eveonline.com> (free; any EVE
  account can create one). See [Installation, step 1](Installation.md#1-register-an-eve-application).
- A **domain name** for the public address (recommended; required for HTTPS).
