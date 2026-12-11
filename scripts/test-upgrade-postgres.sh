#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# End-to-end test of scripts/upgrade-postgres.sh, the way an existing install meets it:
#
#   1. The last release on the old Postgres major runs and gets some data.
#   2. Its operator checks out the new release and starts it before running the script. The
#      new Postgres image must refuse to start, and the old data must be untouched.
#   3. check, then run: the data moves to the new major, Sovrel (the image under test) starts
#      healthy, runs its newer migrations, and the data reads back exactly as it was.
#   4. rollback: the old release starts again on the old data.
#   5. run again, forget-old, and a last run that finds nothing to do.
#
# CI runs it in .github/workflows/pg-upgrade.yml with the image built from the tree. Locally,
# from the repository root, on a machine with no Sovrel install (the Compose networks use
# fixed subnets):
#
#   NEW_IMAGE=sovrel:dev OLD_IMAGE=ghcr.io/thrainkrilleve/sovrel:v0.4.0 scripts/test-upgrade-postgres.sh
#
# Settings:
#   OLD_REF        the release to upgrade from (default v0.4.0, the last one on Postgres 17)
#   OLD_IMAGE      the Sovrel image for OLD_REF (default its signed GHCR image)
#   NEW_IMAGE      the Sovrel image under test (required)
#   CHECK_MIGRATIONS  1 (default) to require Sovrel's migration table; 0 for a stand-in image
#   KEEP=1         leave the stack and the work folder behind for a look

set -Eeuo pipefail

OLD_REF=${OLD_REF:-v0.4.0}
OLD_IMAGE=${OLD_IMAGE:-ghcr.io/thrainkrilleve/sovrel:${OLD_REF}}
NEW_IMAGE=${NEW_IMAGE:?set NEW_IMAGE to the Sovrel image under test}
CHECK_MIGRATIONS=${CHECK_MIGRATIONS:-1}
HEALTH_TIMEOUT=${HEALTH_TIMEOUT:-300}

# Its own project name, so a developer's own stack (project "sovrel") keeps its volume.
export COMPOSE_PROJECT_NAME=sovrel-pgtest
export HEALTH_TIMEOUT

REPO=$(git rev-parse --show-toplevel)
WORK=$(mktemp -d)
OLD="$WORK/old"
NEW="$WORK/new"
VOLUME="${COMPOSE_PROJECT_NAME}_pgdata"

step() { printf '\n=== %s\n' "$*"; }
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }

old() { (cd "$OLD" && docker compose --progress quiet "$@"); }
new() { (cd "$NEW" && docker compose --progress quiet "$@"); }
upgrade() { (cd "$NEW" && scripts/upgrade-postgres.sh "$@"); }

# $1 old|new, then SQL: one value back, as the schema owner.
sql() {
    local side=$1
    shift
    "$side" exec -T postgres psql -X -A -t -v ON_ERROR_STOP=1 -U sovrel_owner -d sovrel -c "$1"
}

wait_healthy() {
    local side=$1 cid status i
    for i in $(seq 1 "$HEALTH_TIMEOUT"); do
        cid=$("$side" ps -q sovrel)
        status=$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$cid" 2>/dev/null || echo gone)
        case "$status" in
            healthy|none) return 0 ;;
        esac
        sleep 1
    done
    "$side" logs --tail 60 sovrel >&2 || true
    fail "sovrel ($side) didn't become healthy within ${HEALTH_TIMEOUT}s"
}

# What the volume holds, as the upgrade script lays it out.
volume_layout() {
    docker run --rm --network none -v "$VOLUME:/v" --entrypoint sh postgres:18.7-alpine -c '
        [ -s /v/PG_VERSION ] && echo "root:$(cat /v/PG_VERSION)"
        for d in /v/*/docker; do [ -s "$d/PG_VERSION" ] && echo "dir:$(cat "$d/PG_VERSION")"; done
        [ -d /v/kept ] && ls /v/kept | sed "s/^/kept:/"
        true' | sort | tr '\n' ' '
}

FINGERPRINT_SQL="SELECT count(*) || ':' || md5(string_agg(t::text, '|' ORDER BY id)) FROM ci_upgrade_probe t"
# Sovrel's applied migrations, or -1 without its table (a stand-in image).
migrations() {
    if [ "$(sql "$1" "SELECT to_regclass('public._sqlx_migrations') IS NULL")" = t ]; then
        echo -1
    else
        sql "$1" "SELECT count(*) FROM _sqlx_migrations WHERE success"
    fi
}

cleanup() {
    local rc=$?
    if [ "$rc" -ne 0 ]; then
        echo "--- logs (new)" >&2
        new logs --tail 80 2>&1 >&2 || true
        echo "--- logs (old)" >&2
        old logs --tail 80 2>&1 >&2 || true
    fi
    if [ "${KEEP:-0}" = 1 ]; then
        echo "KEEP=1: work folder $WORK, project $COMPOSE_PROJECT_NAME left in place"
        return
    fi
    new down -v --remove-orphans >/dev/null 2>&1 || true
    old down -v --remove-orphans >/dev/null 2>&1 || true
    docker volume rm -f "$VOLUME" >/dev/null 2>&1 || true
    # The backup folders hold files written as root by the backup container.
    docker run --rm -v "$WORK:/w" --entrypoint sh postgres:18.7-alpine -c 'rm -rf /w/old /w/new' \
        >/dev/null 2>&1 || true
    rm -rf "$WORK"
}
trap cleanup EXIT

step "setting up $OLD_REF (old) and this tree (new) in $WORK"
mkdir -p "$OLD" "$NEW/scripts"
git -C "$REPO" archive "$OLD_REF" docker-compose.yml docker | tar -x -C "$OLD"
cp "$REPO/docker-compose.yml" "$NEW/"
cp -R "$REPO/docker" "$NEW/"
cp "$REPO/scripts/upgrade-postgres.sh" "$NEW/scripts/"
vault_key="1:$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')"
for dir in "$OLD" "$NEW"; do
    cat > "$dir/.env" <<EOF
POSTGRES_PASSWORD=ownerpass$RANDOM$RANDOM
POSTGRES_APP_PASSWORD=apppass$RANDOM$RANDOM
VAULT_MASTER_KEYS=$vault_key
EVE_CLIENT_ID=ci-not-a-real-client
EVE_CLIENT_SECRET=ci-not-a-real-secret
PUBLIC_URL=http://localhost:8080
TELEMETRY_URL=off
UPDATE_CHECK=off
SOVREL_IMAGE=$NEW_IMAGE
EOF
done
# Both releases read the same database, so they need the same passwords.
cp "$OLD/.env" "$NEW/.env"

# The old release's compose file names its own Sovrel image (v0.4.0 built it locally).
old_sovrel_image=$(old config --images | grep -Ev '^(postgres|caddy|sovrel-cloudflared)[:@]' | sort -u)
[ "$(printf '%s\n' "$old_sovrel_image" | wc -l)" -eq 1 ] || fail "can't tell $OLD_REF's Sovrel image: $old_sovrel_image"
docker image inspect "$OLD_IMAGE" >/dev/null 2>&1 || docker pull -q "$OLD_IMAGE"
if [ "$old_sovrel_image" != "$OLD_IMAGE" ]; then
    docker tag "$OLD_IMAGE" "$old_sovrel_image"
fi
old_pg=$(old config --images | grep -E '^postgres:' | sort -u)
new_pg=$(new config --images | grep -E '^postgres:' | sort -u)
echo "old: $old_pg with $OLD_IMAGE"
echo "new: $new_pg with $NEW_IMAGE"
[ "$old_pg" != "$new_pg" ] || fail "$OLD_REF and this tree use the same Postgres image; nothing to upgrade"

step "1. $OLD_REF starts on $old_pg and gets some data"
old up -d --no-build postgres sovrel backup
wait_healthy old
old_version=$(sql old "SHOW server_version_num")
sql old "CREATE TABLE ci_upgrade_probe (id bigint PRIMARY KEY, note text, at timestamptz,
           doc jsonb, raw bytea, amount numeric(20,2));
         INSERT INTO ci_upgrade_probe
         SELECT i, 'row ' || i || ' ÆØÅ 漢字 🚀', timestamptz '2026-01-01' + i * interval '37 minutes',
                jsonb_build_object('i', i, 'tags', jsonb_build_array('a', i % 7)),
                decode(md5(i::text), 'hex'), i * 1.25
         FROM generate_series(1, 20000) AS i;
         GRANT SELECT ON ci_upgrade_probe TO sovrel_app;" >/dev/null
before=$(sql old "$FINGERPRINT_SQL")
migrations_before=$(migrations old)
echo "Postgres $old_version, probe $before, migrations applied: $migrations_before"
if [ "$CHECK_MIGRATIONS" = 1 ] && [ "$migrations_before" -le 0 ]; then
    fail "$OLD_REF applied no migrations"
fi

step "2. starting the new release before the script: Postgres must refuse"
# A person reading the release notes after the fact. The old release is stopped first, as
# `docker compose up -d` from the new checkout would recreate it.
old stop
new up -d --no-deps postgres || true
sleep 15
if new exec -T postgres pg_isready -U sovrel_owner -d sovrel >/dev/null 2>&1; then
    fail "$new_pg started on the old data folder"
fi
pg_log=$(new logs postgres 2>&1)
grep -q 'pg_upgrade' <<<"$pg_log" || fail "the new Postgres didn't explain why it stopped"
new stop postgres
layout=$(volume_layout)
echo "volume: $layout"
case "$layout" in *root:*) ;; *) fail "the old data moved: $layout" ;; esac

step "3. check, then run"
out=$(upgrade check)
echo "$out"
grep -q "Next step:     scripts/upgrade-postgres.sh run" <<<"$out" || fail "check didn't propose run"
upgrade run
wait_healthy new
new_version=$(sql new "SHOW server_version_num")
after=$(sql new "$FINGERPRINT_SQL")
migrations_after=$(migrations new)
echo "Postgres $new_version, probe $after, migrations applied: $migrations_after"
[ "${new_version:0:2}" -gt "${old_version:0:2}" ] || fail "still on Postgres $new_version"
[ "$after" = "$before" ] || fail "the data changed: $before before, $after after"
if [ "$CHECK_MIGRATIONS" = 1 ] && [ "$migrations_after" -lt "$migrations_before" ]; then
    fail "fewer migrations after the upgrade ($migrations_after) than before ($migrations_before)"
fi
# Sovrel connects as the app role: the new Postgres creates it from the init script, and the
# restore brings back its grants.
[ "$(sql new "SELECT has_database_privilege('sovrel_app', 'sovrel', 'CONNECT')
               AND has_table_privilege('sovrel_app', 'ci_upgrade_probe', 'SELECT')")" = t ] \
    || fail "the app role lost its grants"
layout=$(volume_layout)
echo "volume: $layout"
case "$layout" in *kept:*) ;; *) fail "the old data wasn't kept: $layout" ;; esac
backups=$(new exec -T backup ls /backups)
grep -Eq '^sovrel-[0-9TZ:-]+\.dump$' <<<"$backups" || fail "no backup was taken on the new Postgres"
grep -Eq '^sovrel-pg[0-9]+-before-upgrade-.*\.dump$' <<<"$backups" \
    || fail "the dump from before the upgrade is missing"
out=$(upgrade check)
grep -q "up to date" <<<"$out" || fail "check doesn't report the upgrade as done"

step "4. rollback, and the old release starts again"
if upgrade rollback >/dev/null 2>&1; then fail "rollback ran without --yes"; fi
upgrade rollback --yes
new stop
old up -d --no-build postgres sovrel backup
wait_healthy old
[ "$(sql old "SHOW server_version_num")" = "$old_version" ] || fail "not back on Postgres $old_version"
[ "$(sql old "$FINGERPRINT_SQL")" = "$before" ] || fail "the data changed across the rollback"
[ "$(migrations old)" = "$migrations_before" ] || fail "the old data has the new migrations"
layout=$(volume_layout)
echo "volume: $layout"
case "$layout" in *kept*|*dir:*) fail "rollback left new data behind: $layout" ;; esac

step "5. upgrade again, forget the old data, and a run with nothing to do"
old stop
upgrade run
wait_healthy new
[ "$(sql new "$FINGERPRINT_SQL")" = "$before" ] || fail "the data changed on the second upgrade"
if upgrade forget-old >/dev/null 2>&1; then fail "forget-old ran without --yes"; fi
upgrade forget-old --yes
layout=$(volume_layout)
echo "volume: $layout"
case "$layout" in *kept*|*root:*) fail "forget-old left old data behind: $layout" ;; esac
out=$(upgrade run)
echo "$out"
grep -q "nothing to do" <<<"$out" || fail "a second run wasn't a no-op"
wait_healthy new

step "passed: $old_pg to $new_pg, with rollback"
