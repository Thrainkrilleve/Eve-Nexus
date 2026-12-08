<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Telemetry receiver

A Cloudflare Worker that stores the opt-in daily report from Sovrel installs in a D1
database. What it accepts and why: [docs/design/telemetry.md](../../docs/design/telemetry.md).

It keeps one row per install per day: the random install ID, the version and three error
counts. It never reads or stores the sender's IP address, headers or location, and Workers
logs are off in `wrangler.toml`.

## Set it up (once)

Run these from this folder. `npx wrangler login` opens a browser to sign in to Cloudflare.

```sh
npx wrangler login
npx wrangler d1 create sovrel-telemetry
```

Copy the `database_id` it prints into `wrangler.toml`. `workers_dev` is off, so also set
`routes` there to your own domain (the domain must be on the same Cloudflare account). Then:

```sh
npx wrangler d1 execute sovrel-telemetry --remote --file schema.sql
npx wrangler deploy
```

The report endpoint is `https://<your domain>/v1/report`. Keep the domain in `routes`
rather than adding it only in the dashboard: a deploy replaces dashboard-only routes.
To make it the default for every install, set `DEFAULT_RECEIVER` in
`crates/core-api/src/telemetry.rs` to that URL. An install can also point at it with
`TELEMETRY_URL`.

## Check it

```sh
curl -i -X POST https://<your domain>/v1/report \
  -H 'Content-Type: application/json' \
  -d '{"schema":1,"install_id":"00000000-0000-4000-8000-000000000000","version":"0.0.0","counts":{"server_errors":0,"job_failures":0,"jobs_dead_lettered":0}}'
```

`204` means it was stored. Remove the test row afterwards:

```sh
npx wrangler d1 execute sovrel-telemetry --remote --command "DELETE FROM reports WHERE install_id = '00000000-0000-4000-8000-000000000000'"
```

## Read the numbers

`queries.sql` has the questions we ask: active installs in the last 7 and 30 days, versions in
use, and installs reporting errors. Run one with:

```sh
npx wrangler d1 execute sovrel-telemetry --remote --command "<query>"
```

The Worker deletes reports older than a year every day (the cron in `wrangler.toml`).
