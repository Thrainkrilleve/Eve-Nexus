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
| See how the pieces fit together | [Architecture](Architecture.md) |
| Build Sovrel or work on its code | [Development](Development.md) |
| Write an add-on | [Writing add-ons](Writing-Add-ons.md) |
| See what the optional usage report sends | [Telemetry](Telemetry.md) |

## What Sovrel is, in one paragraph

Sovrel is a single server program (`core-api`) plus a PostgreSQL database. Pilots sign in through
EVE Online's SSO. Sovrel stores their characters and encrypted ESI tokens, works out what each
account may access, and serves the web interface from the same program. There's no separate
web server or worker process to run today. It talks to four CCP services: EVE SSO, ESI, the static
data export (SDE) and the image server. Discord and a Cloudflare Tunnel are optional.

```
 Pilots' browsers ──HTTPS──> [ your proxy / Cloudflare ] ──HTTP──> core-api :8080 ──> PostgreSQL
                                                                     │
                                       login.eveonline.com, esi.evetech.net, sde.evetech.net
```

## Current status

The current release is **v0.2.1** ([changelog](https://github.com/Thrainkrilleve/Sovrel/blob/main/CHANGELOG.md)). What works today: sign-in with EVE Online and alt
linking; States, groups and access rules; Discord roles and nicknames; the character and member
pages for leaders; background checks for leadership and HR; Sovrel as the login for your other
apps (OIDC) and the read API; admin MFA with passkeys and authenticator apps; the emergency
stop; and System Health. Timers, structures, fleets, doctrines, SRP and the other modules on the
[roadmap](../ROADMAP.md) are not built yet and are hidden from the menu until they are.

## Conventions on these pages

- Commands are shown for **Linux** (bash) and **Windows** (PowerShell) where they differ.
- `<like-this>` means "replace with your value".
- Anything marked **Secret** must never be pasted into Discord, a ticket, or a screenshot.
