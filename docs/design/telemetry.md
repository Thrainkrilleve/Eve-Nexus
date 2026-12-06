<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Install telemetry (opt-in)

Status: built (December 2026). `crates/core-api/src/telemetry.rs`, the card on System Health,
and the receiver in `telemetry/worker/`.

## Why

We don't know how many alliances run Nexus, which versions they run, or whether an install is
quietly failing. One small, anonymous, daily report from installs that agree to send it
answers those three questions and nothing else.

## Rules

1. **Off by default.** A superadmin turns it on from System Health. Nothing is sent before
   that, and nothing is sent after it is turned off.
2. **The admin sees exactly what is sent.** The card shows the next report as JSON, built by
   the same function that builds the real one.
3. **No identifying data.** No domain, name, character, corporation, alliance, member count or
   error text. The report is a random ID, the version and three counts.
4. **The receiver never stores IP addresses.** Its code lives in this repository so any admin
   can check that.
5. **Failure is silent and harmless.** A report that can't be sent is dropped and logged at
   `debug`. It never blocks or slows anything else.

## The report

```json
{
  "schema": 1,
  "install_id": "5f0c6c1e-8a43-4f61-9d3c-2a7b9b4f2c11",
  "version": "0.2.0",
  "counts": {
    "server_errors": 0,
    "job_failures": 3,
    "jobs_dead_lettered": 0
  }
}
```

| Field | Meaning |
|---|---|
| `install_id` | Random UUID made the first time telemetry is turned on, kept in `system_config`. Not derived from anything about the install. Turning telemetry off and on again keeps it. |
| `version` | `CARGO_PKG_VERSION` of the running `core-api`. |
| `server_errors` | Responses with a 5xx status since the last report. |
| `job_failures` | Background job attempts that returned an error since the last report. |
| `jobs_dead_lettered` | Jobs that ran out of retries in the last 24 hours (from `background_jobs.failed_at`). |

The first two counts are kept in memory and reset after each report is sent, so a restart
loses them. That is acceptable for a trend.

## Sending

- A task checks once an hour. When telemetry is on and the last report is 24 hours old or more,
  it claims the slot by updating `telemetry.last_sent_at` (one statement, so two processes can't
  both send), then posts the report.
- It uses its own HTTP client. The shared client's User-Agent contains `PUBLIC_URL`; this one
  sends `EVE-Nexus-telemetry`, follows no redirects, sends no cookies and times out after 10 s.
- Only `https://` receivers are accepted.
- The receiver is `TELEMETRY_URL`, or the project's receiver when unset. Setting
  `TELEMETRY_URL=off` disables telemetry for the install, whatever the switch says. The admin
  card shows which receiver is used.

## Settings (`system_config`)

| Key | Value |
|---|---|
| `telemetry.enabled` | `true` / `false` |
| `telemetry.install_id` | UUID string |
| `telemetry.last_sent_at` | RFC 3339 time of the last claimed send |

Changing the switch needs a superadmin, the same-origin check and a step-up (either factor),
and is written to the audit log as `telemetry.enabled_changed`.

## API

- `GET /api/v1/admin/telemetry` (`admin.system.view`): switch, receiver, last sent, and the
  preview report (with the real install ID, or `null` before the first opt-in).
- `PUT /api/v1/admin/telemetry` `{ "enabled": bool }`: superadmin only.

## Receiver (`telemetry/worker/`)

A Cloudflare Worker with a D1 database.

- `POST /v1/report` takes the JSON above. Anything else, a body over 1 KB, unknown fields, a
  bad UUID or a count outside 0–1,000,000,000 gets `400`.
- One row per install per UTC day (`INSERT … ON CONFLICT DO UPDATE`), so a chatty or replayed
  install can't inflate the numbers beyond one row a day.
- Stored: install ID, day, version, the three counts, time received. Not stored: IP address,
  headers, country. Workers logs stay off.
- A daily cron deletes reports older than a year.
- Anyone can post a fake report. The numbers are a guide, not an audit.
- `telemetry/worker/queries.sql` has the questions we ask: active installs in the last 7 and
  30 days, versions in use, installs reporting errors.
