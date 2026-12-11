<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Telemetry: what Sovrel sends

Sovrel can send the project one small, anonymous report a day. It helps us see how many
installs are running, which versions they run, and whether they are hitting errors.

**It is off until you turn it on.** Nothing is sent before that.

## Turning it on or off

System Health → **Anonymous usage report** → **Send the daily report**. Only a superadmin can
change it, Sovrel asks for your second factor first, and the change is written to the audit
log. The same card shows the next report exactly as it would be sent.

To make sure an install never sends it, whatever the switch says, set `TELEMETRY_URL=off`
(see [Configuration](Configuration.md)).

## What the report contains

```json
{
  "schema": 1,
  "install_id": "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11",
  "version": "0.4.0",
  "counts": {
    "server_errors": 0,
    "job_failures": 3,
    "jobs_dead_lettered": 0
  }
}
```

| Field | What it is |
|---|---|
| `install_id` | A random ID made when the report is first turned on. It isn't based on anything about your install. |
| `version` | The Sovrel version you run. |
| `server_errors` | How many requests failed with a server error since the last report. |
| `job_failures` | How many background job attempts failed since the last report. |
| `jobs_dead_lettered` | How many background jobs gave up after all their retries in the last 24 hours. |

That's all. No domain, alliance, corporation, character or member data, and no error text.
The request carries the User-Agent `Sovrel-telemetry`, not your `PUBLIC_URL`.

## Where it goes

To the project's receiver at `https://telemetry.thrainkrill.space/v1/report`, a small
Cloudflare Worker whose code is in this repository (`telemetry/worker/`). It keeps one row per install per day and never stores IP addresses.
Reports older than a year are deleted.

## Update check

Separate from the report, and on by default: once a day Sovrel asks GitHub which Sovrel release
is the latest (`api.github.com/repos/Thrainkrilleve/Sovrel/releases/latest`). System Health
shows this server's version and, when there is one, a newer release with a link to its notes.

The request sends nothing about your install: no ID, version, domain or member data. Its
User-Agent is `Sovrel-update-check`. GitHub sees your server's IP address, as it does for any
download. The answer is kept in memory only. Set `UPDATE_CHECK=off` to stop it.
