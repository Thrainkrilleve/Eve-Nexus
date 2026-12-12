<!-- SPDX-FileCopyrightText: 2026 Thrainkrilleve -->
<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Keeping every component current

Status: **proposal, 2026-12-11.** Built so far: the Dependabot rule, the move to Postgres 18
(`scripts/upgrade-postgres.sh`) and its end-to-end test in CI. The `sovrel update` fix below is
in the design only, because `sovrel update` itself isn't built yet. It extends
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
   volume was mounted at `/var/lib/postgresql/data`. Fixed: Postgres and Caddy majors are no
   longer proposed, and the move to 18 goes through the upgrade script below.
2. **`sovrel update` as designed would never deliver a Postgres or Caddy security fix.** Step 5
   of the update recreated only `sovrel`; Postgres, the tunnel and the backup service "kept
   running". A Postgres minor in a new release would sit in the compose file and never start.
   Fixed in the design ([IT operations, Updates](it-operations.md#updates)); `sovrel update`
   isn't built yet, and today's manual update (`docker compose pull`, `docker compose up -d`)
   never had the problem.
3. **OS fixes reach installs only with a Sovrel release.** The images run `apt-get upgrade` at
   build time, and the Trivy job scans the tree (lockfiles, Dockerfiles), not the released images.
   Between releases, a fixed Debian CVE stays unfixed on every install.
4. **The Debian base is already on LTS** and Dependabot can't move it: codenames are tags, not
   versions.
5. **The CI copies of the Postgres tag are invisible to Dependabot** (`docker run` in workflows),
   so they drift unless someone moves them by hand.
6. **The locally built cloudflared image** (`sovrel-cloudflared:0.5.0`) is rebuilt only when its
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
   backup. The order: backup, Postgres, migrate, `sovrel`, then the other changed services,
   health check. A Postgres major stops the update and points to `sovrel upgrade postgres`.
   Rollback puts back every image it changed. In the design now; closes finding 2 when
   `sovrel update` is built.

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

### Moving to a new Postgres major

Built as `scripts/upgrade-postgres.sh` (`check`, `run`, `rollback`, `forget-old`), run on the host
from the install folder; how to use it is in Operations → Upgrading PostgreSQL. It becomes
`sovrel upgrade postgres` when the host tool exists. Dump and restore, inside the same volume,
with the old data kept as the way back.

**The volume layout.** From 18 the image keeps data in `<major>/docker` under one mount at
`/var/lib/postgresql`. A 17 install has its data at the volume's root. The script moves old data
to `kept/<major>` (with `kept/<major>.origin` saying where it came from) and never deletes it
until `forget-old`. Moving within one volume is a rename: no copy and no extra disk.

**The guard against an empty database comes from the image.** When the 18 image finds no data at
`18/docker` but finds `PG_VERSION` at the mount's root or in any other `*/docker`, it exits with
an error instead of initialising. So a release that moves to 18, started before the script, fails
loudly rather than giving Sovrel an empty database. `kept/` doesn't match those paths, which is
why the script moves old data there. The same check covers 18 to 19.

`run`:

1. **Check:** the compose file names one Postgres image, the volume holds an older major, and
   there is free disk for twice the database.
2. **Stop** `sovrel`, `backup` and `postgres`.
3. **Dump** with the new major's `pg_dump` (it reads older servers) from a temporary container of
   the old major on the old data, on the Compose network, into the backup folder. Read it back
   with `pg_restore --list`, and record every table's row count.
4. **Set the old data aside** in `kept/<major>`.
5. **Start the new major** through Compose. The image initialises it as on a fresh install,
   including the `sovrel_app` role, with data checksums (on by default since 18).
6. **Restore** in one transaction, `vacuumdb --analyze-in-stages`, and compare row counts.
7. **Start** `backup` and `sovrel`, wait for the container to report healthy, and take a first
   backup on the new major.

A failure from step 4 to 7 stops everything and puts the old data back, so the previous release
starts as it was. `rollback --yes` does the same later, after saving the new major's database as
a dump; everything written since the upgrade is then only in that dump, because a newer major's
dump isn't guaranteed to load into an older one.

Tested on Docker 29 with Compose 5.7: a 17.12 database with all migrations applied and 200,000
extra rows, upgraded to 18.7; a failed health check putting 17 back; a rollback after writes,
with the old release starting on the restored data; a stack shut down with `docker compose down`
before the run; and a fresh install starting straight on 18. Starting 18 on 17's data without
the script was refused by the image as expected.

**Why dump and restore, not `pg_upgrade`:**

- Alliance databases are small enough that a dump and restore takes minutes, inside a planned
  window.
- `pg_upgrade` needs both majors' binaries in one container. The official image has one; the
  common answer is a third-party image, which our signature chain doesn't cover.
- From 17 to 18, `pg_upgrade` also fails on the checksum mismatch unless the new cluster is made
  with `--no-data-checksums`, which gives up the new default.

`pg_upgrade --link` stays an option for a large install later. The 18 layout (one volume at
`/var/lib/postgresql`, one folder per major) is what makes it possible.

### Tests

- **CI runs the test suite and the upgrade test on every supported Postgres major** (a matrix of
  the current and the previous major) while both are supported.
- **An end-to-end test of the upgrade script in CI:** start the last release on the old major,
  load the seed data, run the upgrade, check counts, health and a rollback. **Built:**
  `.github/workflows/pg-upgrade.yml` runs `scripts/test-upgrade-postgres.sh` on pull requests
  that touch the compose file, the Postgres or backup files, migrations, the `Dockerfile` or the
  script, weekly, and by hand. It builds the Sovrel image from the tree, so the new release's
  own migrations run on the upgraded database. It also checks that the new release refuses to
  start before the script has run. Not a required check, because it builds the release image.
- **Before a major is adopted,** CI runs the suite on it in a non-blocking job, so problems show up
  months early.

## Build slices

1. **Dependabot holds Postgres and Caddy majors.** Done.
2. **Minor flow:** the tag-match check, the nightly image scan, the published cloudflared image.
   `sovrel update` recreating changed services is designed and gets built with IT operations
   slice 2.
3. **Debian bookworm to trixie,** as a normal PR through CI.
4. **Postgres 17 to 18 by dump and restore** (chosen 2026-12-11). Done as a script; it moves
   into the host tool with IT operations slice 1. Tested end to end in CI
   (`.github/workflows/pg-upgrade.yml`): v0.4.0 on 17 with data, the image from the tree on 18,
   rollback, upgrade again, `forget-old`.
5. **First real use:** the next Sovrel minor release, which moves installs to 18.

## Open questions

1. **Order of slices 2 and 3:** the minor flow is what keeps installs patched, so it goes next.
