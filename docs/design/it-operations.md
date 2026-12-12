<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# IT operations

Status: **design, reworked 2026-12-11.** The IT page's first read-outs and actions are built (December 2026); the host tool isn't. The [What exists today](#what-exists-today)
table says which parts are already built. This replaces the 2026-12-06 design, which put
update, restore and backup-export buttons on a web page and ran updates through a sidecar that
held the Docker socket.

## The direction

**The server looks after itself, and the host's command line is where people change it. The IT
page is a window, not a control panel.**

Sovrel faces the internet. Anything its web pages can trigger, a stolen admin session, an XSS
bug or a CSRF mistake can trigger too. The host is reached by SSH or a console, which whoever
runs an alliance server already has and already protects. So:

- **Routine work runs by itself:** daily backups and the copy offsite, updates (if the operator
  turns them on), the SDE import, token refreshes and the job janitor.
- **Rare or dangerous work is a host command:** restore, backup export, updates run by hand,
  rollback, config checks, rotating keys. No web button does any of these.
- **The IT page reads.** It shows how the install is doing, and a cheat sheet of the commands.
  It keeps a few low-risk actions that are also useful from a phone: retry a failed job,
  maintenance mode, run the SDE import, run a Discord sync.

What that removes from the old design:

- **No Docker socket in any container,** so no `sovrel-ops` sidecar, no ops token and no
  allowlisted container API.
- **No database owner credentials in the running app container.** Migrations run as a step of
  install and update (below), not at every start.
- **No restore, export or update button** for an attacker to reach. No typed phrases for them
  either, since there's nothing to confirm in a browser.
- **No in-app backup encryption keyed from the vault key.** Backups are encrypted to a key the
  server never holds (below).

The cost: a restore needs a shell on the host. Every command is in the docs, and the IT page
lists them, so nobody has to guess.

## Hosts

| Host | Docker | Status |
|---|---|---|
| Linux (Ubuntu, Debian and the like) | Docker Engine | Supported, the main target |
| Linux | Docker Desktop | Supported. Desktop runs the engine in a VM; the host tool talks to it through the Docker CLI's context, as `docker` does |
| Windows 10/11 or Server | Docker Desktop (WSL 2) | Supported |
| Windows Server | Docker Engine | Supported where Linux containers run |
| Bare metal (no Docker) | | Later. The wiki's systemd and NSSM installs stay, without the automation below |

The operator picks the host at install. The commands are the same everywhere: `sovrel` on Linux,
`sovrel.exe` on Windows. Only the scheduler under automatic updates and backups differs: a
systemd timer on Linux, Task Scheduler on Windows.

## The host tool

One program, the same `core-api` binary the image runs, also shipped with each release as a
host download named `sovrel` (`sovrel.exe` on Windows) and signed like the image. On the host
it drives Docker Compose through the `docker` CLI in the install folder. Inside the container,
the same subcommands that need the database run in-process. The host tool calls them with
`docker compose run --rm` or `exec`, so it never holds a database connection of its own.

| Command | What it does | Status |
|---|---|---|
| `sovrel install` | Asks for the host, the domain, the EVE application, the update policy and the backup target. Writes `.env` and the Compose files, pulls the signed image, runs migrations, starts the stack and registers the schedules | Planned. Absorbs the setup wizard's host half |
| `sovrel status` | What the IT page shows, in the terminal | Planned |
| `sovrel doctor` | Checks `.env` (required settings, the vault key's format, `PUBLIC_URL`), the EVE callback, the tunnel, disk space, the backup target being reachable and writable, the clock, and the image signature. Runs before start and on demand. Exit code 0 means all good | Planned |
| `sovrel update [--check] [<version>]` | One update, as below. `--check` only says what would happen | Planned |
| `sovrel update policy <off\|patch\|all> [--window 03:00-05:00]` | Sets automatic updates | Planned |
| `sovrel rollback` | Back to the image and the backup from before the last update | Planned |
| `sovrel backup now` | A backup now, and its offsite copy | Planned (today: `docker compose exec backup backup.sh now`) |
| `sovrel backup list` | Local and offsite backups, with size and whether each was verified | Planned |
| `sovrel backup export <name> <path>` | Copies one backup out, still encrypted | Planned |
| `sovrel restore <name>` | Restore, as below | Planned (today: `pg_restore` by hand, in Operations) |
| `sovrel upgrade postgres` | A new Postgres major by dump and restore, with the old data kept for rollback. See [Keeping every component current](upgrades.md) | Planned (today: `scripts/upgrade-postgres.sh`) |
| `sovrel logs [--since 1h]` | Sovrel's log, from `docker compose logs` | Planned |
| `sovrel jobs [failed]`, `sovrel jobs retry <id>` | The job queue | Planned |
| `sovrel maintenance <on\|off>` | Maintenance mode, for when the site is unreachable | Planned |
| `sovrel admin …` | The local admin account | Built, as `core-api admin <init\|status\|disable\|enable\|password\|reset-mfa\|recovery-codes>` |
| `sovrel mfa-reset <character>` | Clears an admin's second factor | Built, as `core-api mfa-reset` |
| `sovrel addon …` | The add-on author kit | Built, as `core-api addon` |

Every command that changes something writes the audit log with no actor and `"via": "cli"`, as
`core-api admin` does today.

## Updates

**The operator chooses**, at install and later with `sovrel update policy`:

- **Off.** The IT page and a Discord notice say when a release is out, and the operator runs
  `sovrel update`.
- **Patches only** (`x.y.Z`), in a time window. Minor and major releases wait for a person.
- **All releases,** in a time window.

`sovrel install` registers the schedule itself (a systemd timer, or a Task Scheduler task on
Windows), so nobody writes cron lines. Automatic updates stay off until one update has finished
by hand on that install.

**Each run:**

1. **Check.** The target is a release tag, newer than what runs, and allowed by the policy. Read
   the release notes for "needs a manual step" and stop there if it says so. Also stop if the
   target's Postgres image is a new major for the data on disk: that is `sovrel upgrade
   postgres`, never an update. `--check` stops here, and lists which services would be
   recreated.
2. **Verify.** Pull the image and check its signature (cosign, keyless, the release workflow's
   identity), then pin it by digest. Tags can be moved; a digest can't. An image that fails the
   check is never started.
3. **Back up**, and wait for the offsite copy. A failed backup stops the update.
4. **Postgres first,** if the release changed its image. Only a minor or patch gets here (same
   data format, step 1 stops a major), so it restarts in place on the same volume.
5. **Migrate,** in a one-off container from the new image, as the schema owner.
6. **Recreate every service whose image changed,** not only `sovrel`: `sovrel`, then `backup`,
   `cloudflared` and `caddy` (when its profile is on). A service whose image didn't change keeps
   running. Never `compose down`. A release often moves only the Postgres, cloudflared or Caddy
   tag for a security fix; recreating only `sovrel` would leave that fix sitting in the compose
   file and never running.
7. **Check health:** `GET /api/v1/health` answers 200 within a few minutes, the log shows no
   start-up error, and every recreated service is running (Postgres and the backup service
   healthy).
8. **On failure, roll back:** every image step 4 or 6 changed goes back to its previous tag or
   digest, then the backup from step 3. A Postgres minor can go back within its major.
9. **Report** the outcome, with the services it recreated, to the IT page and to Discord.

Until `sovrel update` exists, the update in [Operations](../wiki/Operations.md#upgrading) is
`docker compose pull` and `docker compose up -d`, which already recreates every service whose
image changed. It just doesn't back up, check or roll back first.

There's no source build on the server. Building from source stays possible for developers, not
for this path.

**Rollback loses data.** Restoring the step 3 backup throws away everything written since:
sign-ins, timers, SRP claims, audit rows. An automatic rollback happens within minutes of the
update, so the loss is small, but the Discord notice and `sovrel rollback` both say so plainly.
`sovrel rollback` long after an update asks for confirmation and says how old the backup is.

## Backups

The daily `backup` service stays (built: `pg_dump`, a read-back check, retention, status on System
Health). It gains:

- **An offsite copy,** set in `.env` on the host:

    | Target | Setting |
    |---|---|
    | Cloudflare R2, Amazon S3 or anything S3-compatible | Endpoint, bucket, prefix, access key |
    | A network share or NAS | A mounted path |
    | A PostgreSQL database on the local network | A connection string. Each backup is restored into it, so it is a warm copy, not replication |

    `sovrel doctor` checks the target is reachable and writable. A backup counts as offsite only
    once the copy is confirmed.

- **Encryption to a key the server doesn't hold.** Files are encrypted with a public key (for
  example an `age` recipient) set in `.env`. The private key lives with the operator, in a
  password manager. A stolen backup, or a leaked bucket, is unreadable. `sovrel restore` asks for
  the private key. The warm Postgres copy is the exception: it holds plain data, so it belongs
  on a trusted network.
- **Retention offsite** as well as locally, with the newest three always kept.
- **Its own image,** signed with the release: the Postgres client tools of the same major, plus
  the upload and encryption tools. The running app container gets none of them.

The status the backup service records gains the offsite result, so the IT page can say "last
backup 03:00, offsite OK".

**Restore** (`sovrel restore <name>`, host only):

1. Refuse when the backup's schema is newer than the image, or when the disk can't hold it.
2. Turn maintenance on and stop `sovrel`.
3. Take a backup of the current database first. If that fails, stop.
4. Restore, then migrate forward with the current image.
5. Start `sovrel`, check health, and leave maintenance on for the operator to turn off.

**Export** (`sovrel backup export`) copies a file out, still encrypted. There is no download over
the web.

## The IT page

System Health grew into the IT page (`admin.system.view` to read; Admin → IT, still at `/admin/health`). It reads; it doesn't run
host work.

| Shows | Source | Status |
|---|---|---|
| Database, SDE release, public URL and callback, affiliation interval, edge warnings | Today's System Health | Built |
| Version, and whether a newer release is out | The update check | Built |
| Last backup, and whether it failed or is late | The `backup` service's status | Built |
| Whether the last backup reached offsite | The `backup` service's status | Planned |
| Update policy, last update, the services it recreated, its result, a rollback if there was one | Written by `sovrel update` | Planned |
| Schema version | `_sqlx_migrations` | Built |
| Image digest | The running process | Planned. The process can't see its own digest; `sovrel update` will record it |
| Job queue: waiting, retrying, running, failed, each failure's last error | `background_jobs` | Built (`it.rs`) |
| The static data check: last run, result, running now | The SDE loop, in memory | Built |
| Tunnel: connected, restarts | The `cloudflared` service (Sovrel no longer runs the connector, so how it reads this is open) | Planned |
| Disk free on the backup volume | The `backup` service's status | Planned |
| **Commands**: a pop-out cheat sheet of the host commands, for the host this install runs on | Static text | Built for today's `docker compose` commands. Switches to `sovrel …` as the host tool lands |

**Actions that stay on the page,** each with its own permission, the same-origin check and an
audit row:

| Action | Permission | Status |
|---|---|---|
| Retry a failed job | `it.retry_job` | Built |
| Run the SDE import now | `it.trigger_sde_import` | Built: wakes the SDE loop, which imports only a newer release |
| Run a Discord sync now | `it.trigger_discord_sync` | Built: marks every linked account due and queues the sweep. A per-user re-sync is on Admin → Users |
| Maintenance mode on or off | `it.maintenance_mode` | Built, with a confirmation. Admin → Emergency keeps its own switch with a typed phrase. In maintenance the page and this switch stay open |
| The anonymous usage report switch | superadmin | Built, on System Health |

**Logs stay on the host** (`sovrel logs`). The old plan's in-app log ring needed secrets masked
before lines were stored, and pattern masking is best-effort. Showing a failed job's last error
covers what the page needs.

**Maintenance mode** is already held in memory and read from the database only at start and
when it changes, so the per-request check costs nothing. It needs to stay that way with more
than one process (a later concern).

## Discord notices

A webhook for operations, set in `.env` on the host, never on a web page. Events: backup failed,
backup late, offsite copy failed, update available, update applied, update rolled back,
maintenance on and off. Each says what happened, when, the version or backup name, and which
command to run next. No log lines, no player data.

## Permissions

- `admin.system.view`: read the IT page (as today).
- `it.retry_job`, `it.trigger_sde_import`, `it.trigger_discord_sync`, `it.maintenance_mode`: the
  page's actions. Attached to a State or a hidden group on Access Control, like any other code.

That's all. The old `it.*` codes for backups, restore, export, updates and settings are gone,
because those things aren't on the web.

## Security

- **The host is the trust boundary for everything dangerous.** Protect SSH as you would the
  vault key: whoever has a shell on the host already has `.env`.
- **The app container** keeps the vault key, the EVE secret and the API role's password. It
  loses the schema owner's password and never gets the Docker socket.
- **Backups** are encrypted to a key the server lacks. The offsite credentials can write and
  list; where the provider allows it, they can't delete (object lock or a lifecycle rule
  does), so a compromised server can't wipe its own history.
- **Updates** only start images whose signature checks out, pinned by digest.
- **Fail closed.** A bad signature, a failed backup, a failed `doctor` check or a schema newer
  than the image stops the run and says why.
- The threat model gains the host tool and the backup target in the PR that builds them.

## What exists today

| Piece | Where |
|---|---|
| Daily backups with a read-back check and retention, status on System Health | `backup` service, `docker/backup/backup.sh`, `backup_status.rs` |
| Update check (no install) | `update_check.rs`, System Health |
| Signed release images on GHCR, verifiable with cosign | Release workflow; [Installation](../wiki/Installation.md#2-get-sovrel-and-check-the-image) |
| Maintenance mode and emergency revoke, typed phrase | Admin → Emergency, `emergency.rs` |
| Migrations at start, as the owner when `DATABASE_MIGRATE_URL` is set | `main.rs`, `docker-compose.yml` |
| Local admin, MFA reset and add-on kit commands | `core-api admin`, `core-api mfa-reset`, `core-api addon` |
| Dead-lettered jobs deleted after a week | `jobs.rs` |
| Container health check | `core-api --health` |

## Build slices

1. **Commands and the cheat sheet.** `sovrel status`, `doctor`, `logs`, `jobs`, `backup now/list/export`,
   `restore` and `maintenance`, on Linux and Windows. The Operations page and the IT page's
   pop-out list them. Compose switches from building the image to the signed image by digest.
2. **Updates.** `sovrel update` by hand, with signature check, backup, migrate as a step,
   recreating every changed service, health check and rollback. Migrations leave the app's start-up, and the owner password leaves the
   app container.
3. **Automatic updates and offsite backups.** The policy, the schedulers, encryption, the
   offsite targets, and the Discord notices.
4. **`sovrel install`.** The guided install that sets all of it up. This is the host half of the
   setup wizard in the build order.
5. **The IT page's remaining read-outs and actions.**

## Open questions

1. **Signature checking on the host:** build sigstore verification into the binary, or require
   `cosign` installed. Built in is one less thing to install; it's also more code to keep right.
2. **Upload and encryption tooling:** a library in the binary, or tools in the backup image
   (`rclone`, `age`). The image route is less code; the library route works the same on a
   bare-metal install later.
3. **Bare metal on Cloudflare Workers.** Sovrel is a long-running Rust server with background
   jobs, WebAssembly add-ons and a PostgreSQL database. Workers run short requests in V8
   isolates. A port would be a different program. Bare metal here means a plain Linux or Windows
   host without Docker. Whether any part (for example the public sign-in edge) could sit on
   Workers is a separate question.
4. **Several app processes.** Maintenance mode and the add-on runtime assume one. Not needed yet.
