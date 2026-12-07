# EVE Nexus IT Wiki

For the people who install and run EVE Nexus for an alliance or corporation. Pilots don't need
any of this; they just sign in with EVE Online.

## Start here

| I want to… | Read |
|---|---|
| Check whether my server can run Nexus | [Requirements](Requirements.md) |
| Install Nexus for the first time | [Installation](Installation.md) |
| Look up a setting | [Configuration](Configuration.md) |
| Upgrade, back up, rotate keys, read logs | [Operations](Operations.md) |
| Fix something that's broken | [Troubleshooting](Troubleshooting.md) |
| Ask for help on Discord | [Getting Help](Getting-Help.md) |
| See how the pieces fit together | [Architecture](Architecture.md) |
| Build Nexus or work on its code | [Development](Development.md) |
| See what the optional usage report sends | [Telemetry](Telemetry.md) |

## What Nexus is, in one paragraph

EVE Nexus is a single server program (`core-api`) plus a PostgreSQL database. Pilots sign in through
EVE Online's SSO. Nexus stores their characters and encrypted ESI tokens, works out what each
account may access, and serves the web interface from the same program. There's no separate
web server or worker process to run today. It talks to four CCP services: EVE SSO, ESI, the static
data export (SDE) and the image server.

```
 Pilots' browsers ──HTTPS──> [ your proxy / Cloudflare ] ──HTTP──> core-api :8080 ──> PostgreSQL
                                                                     │
                                       login.eveonline.com, esi.evetech.net, sde.evetech.net
```

## Current status

Nexus is in **Phase 1**: sign-in, alt linking, one disclosure screen before sign-in with per-category switches afterwards, the token vault,
name lookups and System Health all work. Timers, fleets, SRP, HR and the other modules on the
[roadmap](../ROADMAP.md) are not built yet and are hidden from the menu until they are.

## Conventions on these pages

- Commands are shown for **Linux** (bash) and **Windows** (PowerShell) where they differ.
- `<like-this>` means "replace with your value".
- Anything marked **Secret** must never be pasted into Discord, a ticket, or a screenshot.
