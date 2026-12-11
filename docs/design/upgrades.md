<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Keeping every component current

Status: **proposal, 2026-12-11.** Nothing here is built except the Dependabot rule. It extends
[IT operations](it-operations.md): the host commands, `sovrel update` and `sovrel rollback` are
defined there.

## The goal

No install gets stuck on an old version, least of all when a security fix is out, and no
upgrade breaks a running service. Two kinds of change need different handling:

- **Minor and patch releases** carry security fixes and don't change data formats. They should
  reach installs within days, with no manual step.
- **Major releases** can change data formats, configuration or behaviour. They get a planned,
  tested path with a backup and a way back, and they happen on a schedule, well before the old
  major stops getting fixes.

## What an install runs

| Component | Pinned in | Keeps data? | What a major means | Support window (checked 2026-12-11) |
|---|---|---|---|---|
| PostgreSQL | `docker-compose.yml` (`postgres`, `backup`), `docker/ci-runner/docker-compose.yml`, the `docker run` lines in `ci.yml`, `coverage.yml`, `api-scan.yml` | Yes, the whole database | The data folder can't be read by the new major: dump and restore, or `pg_upgrade` | 17 until 2029-11-08, 18 until 2030-11-14, 19 (out 2026-11-19) until 2031-11-19. Minor releases at least every three months |
| Backup service | `docker-compose.yml` (`postgres` image) | Dumps in `BACKUP_DIR` | `pg_dump` refuses a server newer than itself, so it moves with Postgres | Same as Postgres |
| Sovrel | `SOVREL_IMAGE` in `.env` | Schema, through migrations | Migrations are forward-only; the CI guard and the upgrade test cover them | Ours |
| cloudflared | `docker/cloudflared/Dockerfile` (built on the host) | No, only the token | Calendar versions: each January looks like a "major" to Dependabot but isn't one | Cloudflare supports releases within one year of the newest |
| Caddy (optional) | `docker-compose.yml` | Certificates and ACME account in `caddy_data` | A Caddy 3 could change storage or the command line | 2.11 today; no 3 announced |
| Debian base (Sovrel, cloudflared, CI runner) | `FROM debian:bookworm-slim@…`, `rust:…-slim-bookworm`, `node:…-bookworm-slim` | No | New package versions; CI catches breakage | **Bookworm left regular security support on 2026-07-12.** Debian LTS covers it until 2028-06-30, with some packages left out. Trixie is current |
| Rust, Node | Dockerfiles, CI runner | No | Build only; CI catches breakage | Rust has no majors. Node: even majors are LTS |

## Findings

1. **Dependabot proposed Postgres 18 as an ordinary bump (PR 73).** Merging it would break live
   installs. The 18 image also moved its data folder: `PGDATA` is now
   `/var/lib/postgresql/18/docker` and the image's `VOLUME` is `/var/lib/postgresql`, while our
   volume is mounted at `/var/lib/postgresql/data`. Fixed in part by this PR: Postgres and Caddy
   majors are no longer proposed.
2. **`sovrel update` as designed would never deliver a Postgres or Caddy security fix.** Step 5
   of the update recreates only `sovrel`; Postgres, the tunnel and the backup service "keep
   running". A Postgres minor in a new release would sit in the compose file and never start.
3. **OS fixes reach installs only with a Sovrel release.** The images run `apt-get upgrade` at
   build time, and the Trivy job scans the tree (lockfiles, Dockerfiles), not the released images.
   Between releases, a fixed Debian CVE stays unfixed on every install.
4. **The Debian base is already on LTS** and Dependabot can't move it: codenames are tags, not
   versions.
5. **The CI copies of the Postgres tag are invisible to Dependabot** (`docker run` in workflows),
   so they drift unless someone moves them by hand.
6. **The locally built cloudflared image** (`sovrel-cloudflared:0.4.0`) is rebuilt only when its
   tag changes, so it also misses Debian fixes between releases.

## Minor and patch releases: automatic

1. **Dependabot** keeps proposing minors and patches for every ecosystem, grouped as today. CI
   runs on each.
2. **A CI check that every Postgres tag in the repository matches** (compose files and workflow
   `docker run` lines), so a Dependabot bump that only touches compose fails until the workflows
   follow. Cheap, and it closes finding 5.
3. **A nightly scan of the latest released images** (Sovrel, cloudflared, by digest) with Trivy.
   A fixable High or Critical opens an issue; the maintainer cuts a patch release, which rebuilds
   the images on fresh packages. Closes finding 3.
4. **Publish the cloudflared image** from the release workflow, signed like Sovrel's, instead of
   building it on the host. One less thing to build on the server, and finding 6 goes away.
5. **`sovrel update` recreates every service whose pinned image changed,** not only `sovrel`.
   Postgres minors restart in place (same data format) inside the update window, after the
   backup. The order: backup, migrate, recreate changed services (Postgres first, then
   `sovrel`), health check. Rollback puts back every image it changed. Closes finding 2.

With `sovrel update policy patch`, a security fix in Postgres, cloudflared, Caddy or Debian then
reaches an install within a day of the patch release, with no operator step.

## Major releases: planned

### Policy

- **When:** adopt a new Postgres major once it has reached its `.2` release (about five months
  after the September release) and CI passes on it, and always at least **12 months before the
  running major's end of life**. Sovrel supports one current major and, for one release cycle, the
  previous one, so operators choose their week.
- **Skipping:** allowed. Dump and restore goes from any major to any newer one, so an install on
  17 can go straight to 19.
- **Debian:** move to the next stable within six months of its release, and never run a base that
  is past regular security support for long. Bookworm to trixie is overdue and is an ordinary PR:
  `debian:trixie-slim`, `rust:…-slim-trixie`, `node:…-trixie-slim`, then CI.
- **Node:** take even (LTS) majors only.
- **cloudflared:** every release is fine; it has no state. Stay within Cloudflare's one-year window.
- **Caddy:** a 3.x gets read, tried on a test install, and shipped in a minor release with notes.
- **Every major move ships in a Sovrel minor release whose notes say "needs a manual step"**, so
  automatic updates stop and the operator runs the step.

### `sovrel upgrade postgres [--to <major>]`

Dump and restore, into a new volume, with the old volume left untouched as the way back.

1. **Preflight** (`sovrel doctor` checks plus): the target major is one this Sovrel release
   supports; free disk holds the database twice over plus a dump; the newest backup is good.
2. **Maintenance on.** Stop `sovrel` and `backup`. Nothing writes to the database from here on.
3. **Dump** with the old major's `pg_dump -Fc`, read back with `pg_restore --list`, as the backup
   service does today. Also copy it offsite when that exists.
4. **Stop the old Postgres.** Its volume (`pgdata`) is kept, not renamed and not deleted.
5. **Start the new major on a new volume** (`pgdata-18`) mounted at `/var/lib/postgresql`, the
   image's new layout, with `PGDATA` left at the image's default. The init script creates
   `sovrel_app` as on a fresh install. The new cluster gets data checksums, on by default since 18.
6. **Restore** with the new major's `pg_restore` as `sovrel_owner`. Then `vacuumdb --analyze-in-stages`.
7. **Check:** row counts of every table match the dump's; `_sqlx_migrations` matches; Sovrel
   starts against it with migrations verified; `GET /api/v1/health` answers 200.
8. **Switch the backup service to the new major** and take a first backup on it.
9. **Leave maintenance on** for the operator to turn off, as `sovrel restore` does.
10. **Clean up later:** `sovrel upgrade postgres --forget-old` removes the old volume, refused for
    the first 14 days.

**Rollback:** until step 9, `sovrel rollback` stops the new Postgres and points the compose file
back at the old image and the untouched old volume. No data is lost: nothing wrote to the
database in between. After maintenance is turned off, rolling back loses every write since, as
any rollback does. A dump from 18 is not guaranteed to load into 17, so there is no "carry the
new writes back".

**A guard against an empty database.** If a release with the new major's compose file starts
before the upgrade has run, the new Postgres finds an empty `pgdata-18`, initialises it, and
Sovrel would migrate a fresh, empty schema: a working site with no data. To stop that,
`sovrel install` writes `SOVREL_DB_INITIALIZED=1` to `.env`, and a new init script refuses to
initialise a database when that is set, unless `sovrel upgrade postgres` set
`SOVREL_DB_RESTORING=1` for the run. The container fails with "this install already has a
database: run `sovrel upgrade postgres`". `sovrel doctor` adds the setting to older installs.

**Why dump and restore, not `pg_upgrade`:**

- Alliance databases are small enough that a dump and restore takes minutes, inside a planned
  window.
- `pg_upgrade` needs both majors' binaries in one container. The official image has one; the
  common answer is a third-party image, which our signature chain doesn't cover.
- From 17 to 18, `pg_upgrade` also fails on the checksum mismatch unless the new cluster is made
  with `--no-data-checksums`, which gives up the new default.
- It moves the data folder to the 18 layout and leaves the old volume intact for rollback.

`pg_upgrade --link` stays an option for a large install later. The 18 layout (one volume at
`/var/lib/postgresql`, one folder per major) is what makes it possible.

### Tests

- **CI runs the test suite and the upgrade test on every supported Postgres major** (a matrix of
  the current and the previous major) while both are supported.
- **A new end-to-end test for `sovrel upgrade postgres`:** start the last release on the old major,
  load the seed data, run the upgrade, check counts, health and a rollback. Runs on pull requests
  that touch Postgres tags or the upgrade code, and nightly.
- **Before a major is adopted,** CI runs the suite on it in a non-blocking job, so problems show up
  months early.

## Build slices

1. **This PR:** Dependabot holds Postgres and Caddy majors. Done.
2. **Minor flow:** the tag-match check, `sovrel update` recreating changed services, the nightly
   image scan, the published cloudflared image.
3. **Debian bookworm to trixie,** as a normal PR through CI.
4. **`sovrel upgrade postgres`** with the empty-database guard and its end-to-end test. Needs the
   host tool from IT operations slice 1.
5. **First real use:** a Sovrel minor that moves installs from 17 to the chosen major.

## Open questions

1. **Which Postgres major first:** 18 now (18.7, mature, and it proves the tool early), or wait
   for 19.2 (around May 2027) and go straight from 17 to 19. 17 is supported until November 2029,
   so neither is urgent.
2. **Order of slices 2 and 4:** the minor flow is what keeps installs patched, so it goes first
   unless a major is needed sooner.
