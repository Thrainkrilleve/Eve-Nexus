# Sovrel IT Wiki

For the people who install and run Sovrel for an alliance or corporation. Pilots don't need
any of this; they just sign in with EVE Online.

## Start here

| I want to… | Read |
|---|---|
| Check whether my server can run Sovrel | [Requirements](Requirements.md) |
| Install Sovrel for the first time | [Installation](Installation.md) |
| Look up a setting | [Configuration](Configuration.md) |
| Upgrade, back up, rotate keys, read logs | [Operations](Operations.md) |
| Fix something that's broken | [Troubleshooting](Troubleshooting.md) |
| Ask for help on Discord or GitHub | [Getting Help](Getting-Help.md) |
| See what pilots, leaders and admins do | [Using Sovrel](Using-Sovrel.md) |
| Respond to a leak or a stolen login | [Incident runbook](../security/incident-runbook.md) |
| See how the pieces fit together | [Architecture](Architecture.md) |
| Build Sovrel or work on its code | [Development](Development.md) |
| Connect another app (sign-in, read API, ESI) | [Connecting apps](Connecting-Apps.md) |
| Write an add-on | [Writing add-ons](Writing-Add-ons.md) |
| See what the optional usage report sends | [Telemetry](Telemetry.md) |

## What Sovrel is, in one paragraph

Sovrel is one server program (`core-api`) plus a PostgreSQL database, run together with Docker
Compose. Pilots sign in through EVE Online's SSO. Sovrel stores their characters and encrypted
ESI tokens, works out what each account may access, and serves the web interface from the same
program, so there's no separate web server or worker process. Compose also runs a daily backup
service, and optionally Caddy or a Cloudflare Tunnel connector for HTTPS. Sovrel talks to four
CCP services: EVE SSO, ESI, the static data export (SDE) and the image server. Discord and the
Cloudflare Tunnel are optional.

```text
 Pilots' browsers ──HTTPS──> [ Caddy / Cloudflare Tunnel / your proxy ] ──HTTP──> sovrel :8080 ──> postgres
                                                                                     │
                                            login.eveonline.com, esi.evetech.net, sde.evetech.net
```

## Which version

These pages follow the `main` branch. What changed in each release, and how to upgrade to it,
is in the [changelog](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md).

## Conventions on these pages

- Commands are shown for **Linux** (bash) and **Windows** (PowerShell) where they differ.
- `<like-this>` means "replace with your value".
- Anything marked **Secret** must never be pasted into Discord, a ticket, or a screenshot.
