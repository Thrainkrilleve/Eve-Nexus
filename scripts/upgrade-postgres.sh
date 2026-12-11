#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Moves a Sovrel install's database to the Postgres major in docker-compose.yml, by dump and
# restore. Run it from the install folder, after checking out the release that moves Postgres
# and before `docker compose up`. See docs/wiki/Operations.md ("Upgrading PostgreSQL").
#
#   scripts/upgrade-postgres.sh check        what would happen; changes nothing (the default)
#   scripts/upgrade-postgres.sh run          the upgrade
#   scripts/upgrade-postgres.sh rollback     back to the old major's data, kept by `run`
#   scripts/upgrade-postgres.sh forget-old   delete the old major's data once you're sure
#
# How the data is laid out in the `pgdata` volume:
#   Postgres 17 and older (old layout)   the volume's root is the data folder
#   Postgres 18 and newer                <major>/docker, the image's default PGDATA
#   Kept by `run` for rollback           kept/<major>, with kept/<major>.origin saying where
#                                        it came from ("root" or "<major>/docker")
#
# The new image refuses to start while old data sits where it would look for it, so starting
# the new release before this script has run fails with an error instead of starting on an
# empty database. `run` moves the old data to kept/, which that check doesn't look at.
#
# Linux and macOS, or WSL on Windows (Docker Desktop already uses it). Needs the docker CLI
# with Compose v2, and a .env that `docker compose config` accepts.

set -Eeuo pipefail

# The image that reads each old major's data. Only used to dump it.
old_image_for() {
    case "$1" in
        17) echo "postgres:17.12-alpine" ;;
        18) echo "postgres:18.7-alpine" ;;
        *) return 1 ;;
    esac
}

DB_USER=${POSTGRES_USER_NAME:-sovrel_owner}
DB_NAME=${POSTGRES_DB_NAME:-sovrel}
HEALTH_TIMEOUT=${HEALTH_TIMEOUT:-300}

log() { printf '%s upgrade-postgres: %s\n' "$(date -u +%H:%M:%S)" "$*"; }
die() { printf 'upgrade-postgres: %s\n' "$*" >&2; exit 1; }

compose() { docker compose --progress quiet "$@"; }

need_tools() {
    command -v docker >/dev/null || die "the docker CLI isn't installed or isn't on PATH"
    docker compose version >/dev/null 2>&1 || die "Docker Compose v2 (docker compose) is needed"
    [ -f docker-compose.yml ] || die "run this from the Sovrel install folder (where docker-compose.yml is)"
    compose config -q || die "docker compose config failed; fix .env first"
}

# Project name, volume and network, as Compose names them.
discover() {
    PROJECT=$(compose config --format json | awk -F'"' '$2 == "name" { print $4; exit }')
    [ -n "$PROJECT" ] || die "couldn't read the Compose project name"
    VOLUME="${PROJECT}_pgdata"
    NETWORK="${PROJECT}_internal"
    NEW_IMAGE=$(compose config --images | grep -E '^postgres:' | sort -u)
    [ "$(printf '%s\n' "$NEW_IMAGE" | wc -l)" -eq 1 ] \
        || die "docker-compose.yml should name one postgres image, found: $NEW_IMAGE"
    NEW_MAJOR=$(printf '%s' "$NEW_IMAGE" | sed -n 's/^postgres:\([0-9][0-9]*\).*/\1/p')
    [ -n "$NEW_MAJOR" ] || die "couldn't read the major version from $NEW_IMAGE"
    TEMP_OLD="${PROJECT}-pgupgrade-old"
}

# Runs a shell snippet as root against the volume, mounted at /v.
in_volume() {
    docker run --rm --network none -v "$VOLUME:/v" --entrypoint sh "$NEW_IMAGE" -c "$1"
}

# Sets OLD_MAJOR / OLD_ORIGIN (the data to upgrade), CUR_PRESENT (new major's data exists),
# KEPT_MAJOR / KEPT_ORIGIN (data kept by an earlier run), VOLUME_EXISTS.
read_state() {
    OLD_MAJOR="" OLD_ORIGIN="" CUR_PRESENT="" KEPT_MAJOR="" KEPT_ORIGIN="" VOLUME_EXISTS=""
    if ! docker volume inspect "$VOLUME" >/dev/null 2>&1; then
        return 0
    fi
    VOLUME_EXISTS=1
    local out line
    out=$(in_volume '
        [ -s /v/PG_VERSION ] && echo "root $(cat /v/PG_VERSION)"
        for d in /v/*/docker; do
            [ -s "$d/PG_VERSION" ] && echo "dir $(cat "$d/PG_VERSION")"
        done
        for k in /v/kept/*.origin; do
            [ -f "$k" ] && echo "kept $(basename "$k" .origin) $(cat "$k")"
        done
        true')
    while IFS= read -r line; do
        set -- $line
        case "$1" in
            root) OLD_MAJOR=$2 OLD_ORIGIN=root ;;
            dir)
                if [ "$2" = "$NEW_MAJOR" ]; then CUR_PRESENT=1
                elif [ "$2" -lt "$NEW_MAJOR" ]; then OLD_MAJOR=$2 OLD_ORIGIN="$2/docker"
                else die "the volume holds Postgres $2 data, newer than $NEW_IMAGE"
                fi ;;
            kept) KEPT_MAJOR=$2 KEPT_ORIGIN=$3 ;;
        esac
    done <<<"$out"
    if [ "$OLD_ORIGIN" = root ] && [ "$OLD_MAJOR" -ge "$NEW_MAJOR" ]; then
        die "the volume's root holds Postgres $OLD_MAJOR data; this script only upgrades"
    fi
}

running_services() { compose ps --services --status running 2>/dev/null || true; }

stop_writers() {
    log "stopping sovrel, backup and postgres"
    compose stop sovrel backup postgres >/dev/null 2>&1 || true
}

wait_pg_container() {
    local name=$1 i
    for i in $(seq 1 60); do
        if docker exec "$name" pg_isready -U "$DB_USER" -d "$DB_NAME" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    docker logs --tail 30 "$name" >&2 || true
    die "postgres in $name didn't become ready"
}

wait_compose_postgres() {
    local i
    for i in $(seq 1 90); do
        if compose exec -T postgres pg_isready -U "$DB_USER" -d "$DB_NAME" >/dev/null 2>&1; then
            # The image's first start runs initdb and the init scripts on a temporary server,
            # then restarts. Ready twice, a few seconds apart, means the real server.
            sleep 3
            if compose exec -T postgres pg_isready -U "$DB_USER" -d "$DB_NAME" >/dev/null 2>&1; then
                return 0
            fi
        fi
        sleep 1
    done
    compose logs --tail 40 postgres >&2 || true
    die "the new postgres didn't become ready"
}

# Runs a shell snippet in a one-off backup container (the new major's client tools, PG* from
# docker-compose.yml, /backups mounted). The backup service runs as root with DAC_OVERRIDE.
in_backup() {
    compose run --rm --no-deps -T --entrypoint sh "$@"
}

COUNT_SQL="SELECT format('%I.%I', n.nspname, c.relname) || ' ' ||
  (xpath('/row/c/text()', query_to_xml(format('SELECT count(*) AS c FROM %I.%I', n.nspname, c.relname), false, true, '')))[1]::text
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema')
  AND n.nspname NOT LIKE 'pg_toast%' AND n.nspname NOT LIKE 'pg_temp%'
ORDER BY 1"

# $1 host, $2 file under /backups: row counts of every table.
count_rows() {
    in_backup -e PGHOST="$1" -e COUNT_SQL="$COUNT_SQL" backup -c \
        'psql -X -A -t -v ON_ERROR_STOP=1 -c "$COUNT_SQL" > "/backups/$0"' "$2"
}

# $1 host, $2 dump name under /backups. pg_dump from the new major reads the old server.
dump_db() {
    log "dumping the database to ${2} (backup folder)"
    in_backup -e PGHOST="$1" backup -c '
        set -e
        umask 077
        pg_dump -Fc -f "/backups/.$0.partial"
        pg_restore --list "/backups/.$0.partial" >/dev/null
        mv "/backups/.$0.partial" "/backups/$0"' "$2" \
        || die "the dump failed; nothing has been changed, start the stack again with your previous release"
}

health_wait() {
    local cid status i
    cid=$(compose ps -q sovrel)
    [ -n "$cid" ] || die "the sovrel container isn't running"
    for i in $(seq 1 "$HEALTH_TIMEOUT"); do
        status=$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}none{{end}}' "$cid" 2>/dev/null || echo gone)
        case "$status" in
            healthy) return 0 ;;
            none) return 0 ;;
            gone) die "the sovrel container stopped; see docker compose logs sovrel" ;;
        esac
        sleep 1
    done
    return 1
}

cleanup_temp() { docker rm -f "$TEMP_OLD" >/dev/null 2>&1 || true; }

# Puts kept/<major> back where it came from and removes the new major's data folder.
restore_kept_files() {
    local major=$1 origin=$2
    log "putting the Postgres $major data back and removing the Postgres $NEW_MAJOR data"
    in_volume "
        set -e
        rm -rf /v/$NEW_MAJOR
        if [ '$origin' = root ]; then
            for e in /v/kept/$major/* /v/kept/$major/.[!.]*; do
                [ -e \"\$e\" ] && mv \"\$e\" /v/
            done
            rmdir /v/kept/$major
        else
            mkdir -p \"/v/\$(dirname '$origin')\"
            mv /v/kept/$major \"/v/$origin\"
        fi
        rm -f /v/kept/$major.origin
        rmdir /v/kept 2>/dev/null || true"
}

cmd_check() {
    read_state
    echo "Compose file:  $NEW_IMAGE (Postgres $NEW_MAJOR)"
    if [ -n "$VOLUME_EXISTS" ]; then echo "Volume:        $VOLUME"
    else echo "Volume:        $VOLUME (not created yet)"
    fi
    if [ -n "$OLD_MAJOR" ] && [ -z "$CUR_PRESENT" ]; then
        echo "Data:          Postgres $OLD_MAJOR ($OLD_ORIGIN)"
        echo "Next step:     scripts/upgrade-postgres.sh run"
    elif [ -n "$OLD_MAJOR" ]; then
        echo "Data:          Postgres $OLD_MAJOR ($OLD_ORIGIN) and Postgres $NEW_MAJOR side by side"
        echo "Next step:     this needs a person; see docs/wiki/Operations.md"
    elif [ -n "$CUR_PRESENT" ]; then
        echo "Data:          Postgres $NEW_MAJOR, up to date"
        [ -n "$KEPT_MAJOR" ] && echo "Kept:          Postgres $KEPT_MAJOR (for rollback; forget-old deletes it)"
    else
        echo "Data:          none yet; a fresh install starts on Postgres $NEW_MAJOR"
    fi
}

cmd_run() {
    read_state
    if [ -n "$CUR_PRESENT" ]; then
        log "already on Postgres $NEW_MAJOR; nothing to do"
        return 0
    fi
    [ -n "$OLD_MAJOR" ] || { log "no existing data; a fresh install starts on Postgres $NEW_MAJOR"; return 0; }
    [ -z "$KEPT_MAJOR" ] || die "kept/$KEPT_MAJOR already exists from an earlier run; see docs/wiki/Operations.md"
    local old_image
    old_image=$(old_image_for "$OLD_MAJOR") || die "this script doesn't know an image for Postgres $OLD_MAJOR"

    log "upgrading Postgres $OLD_MAJOR to $NEW_MAJOR (dump and restore)"
    docker pull -q "$old_image" >/dev/null
    docker pull -q "$NEW_IMAGE" >/dev/null

    # Room for the new copy next to the old one, and for the dump.
    local need have
    need=$(in_volume "du -sk /v | cut -f1")
    have=$(in_volume "df -Pk /v | awk 'NR==2 { print \$4 }'")
    if [ "$have" -lt $((need * 2)) ]; then
        die "not enough free disk: the database uses $((need / 1024)) MB, $((need * 2 / 1024)) MB free is needed, $((have / 1024)) MB is free"
    fi

    stop_writers
    trap on_exit EXIT

    local stamp dump counts_old counts_new
    stamp=$(date -u +%Y-%m-%dT%H%M%SZ)
    dump="sovrel-pg${OLD_MAJOR}-before-upgrade-${stamp}.dump"
    counts_old=".rowcounts-pg${OLD_MAJOR}-${stamp}.txt"
    counts_new=".rowcounts-pg${NEW_MAJOR}-${stamp}.txt"

    # The old major, on its own data, reachable only from the Compose network as pgupgrade-old.
    local mount=/var/lib/postgresql/data
    [ "$OLD_ORIGIN" = root ] || mount=/var/lib/postgresql
    cleanup_temp
    # The network is gone after a `docker compose down`; creating the backup container brings it back.
    docker network inspect "$NETWORK" >/dev/null 2>&1 || compose create backup >/dev/null
    docker run -d --name "$TEMP_OLD" --network "$NETWORK" --network-alias pgupgrade-old \
        -v "$VOLUME:$mount" "$old_image" >/dev/null
    wait_pg_container "$TEMP_OLD"
    dump_db pgupgrade-old "$dump"
    count_rows pgupgrade-old "$counts_old"
    docker stop "$TEMP_OLD" >/dev/null
    cleanup_temp

    # Set the old data aside, inside the same volume, where the new image won't look.
    log "keeping the Postgres $OLD_MAJOR data in the volume as kept/$OLD_MAJOR"
    in_volume "
        set -e
        mkdir -p /v/kept
        # A start of the new image before this script leaves an empty $NEW_MAJOR/docker behind.
        if [ -d /v/$NEW_MAJOR ]; then
            if [ -n \"\$(find /v/$NEW_MAJOR -type f | head -n 1)\" ]; then
                echo 'the volume has files under $NEW_MAJOR/ but no database; see docs/wiki/Operations.md' >&2
                exit 1
            fi
            rm -rf /v/$NEW_MAJOR
        fi
        if [ '$OLD_ORIGIN' = root ]; then
            mkdir /v/kept/$OLD_MAJOR
            for e in /v/* /v/.[!.]*; do
                case \"\$e\" in /v/kept|'/v/.[!.]*'|'/v/*') continue ;; esac
                [ -e \"\$e\" ] && mv \"\$e\" /v/kept/$OLD_MAJOR/
            done
            chmod 700 /v/kept/$OLD_MAJOR
        else
            mv /v/$OLD_ORIGIN /v/kept/$OLD_MAJOR
            rmdir /v/$OLD_MAJOR 2>/dev/null || true
        fi
        echo '$OLD_ORIGIN' > /v/kept/$OLD_MAJOR.origin"

    # From here a failure puts the old data back, so the previous release starts as before.
    CRITICAL="$OLD_MAJOR|$OLD_ORIGIN|$dump"

    log "starting Postgres $NEW_MAJOR on an empty data folder"
    compose up -d --no-deps --force-recreate postgres >/dev/null
    wait_compose_postgres

    log "restoring"
    in_backup -e PGHOST=postgres backup -c \
        'pg_restore --exit-on-error --single-transaction -d "$PGDATABASE" "/backups/$0"' "$dump"
    compose exec -T postgres vacuumdb -U "$DB_USER" -d "$DB_NAME" --analyze-in-stages >/dev/null

    count_rows postgres "$counts_new"
    if ! in_backup backup -c 'cmp -s "/backups/$0" "/backups/$1"' "$counts_old" "$counts_new"; then
        in_backup backup -c 'diff "/backups/$0" "/backups/$1"' "$counts_old" "$counts_new" >&2 || true
        die "row counts differ after the restore"
    fi
    in_backup backup -c 'rm -f "/backups/$0" "/backups/$1"' "$counts_old" "$counts_new"
    log "every table has the same number of rows as before"

    log "starting sovrel and the backup service"
    compose up -d backup sovrel >/dev/null
    health_wait || die "sovrel didn't report healthy within ${HEALTH_TIMEOUT}s; see docker compose logs sovrel"
    CRITICAL=""

    log "taking a first backup on Postgres $NEW_MAJOR"
    compose exec -T backup sh /usr/local/bin/backup.sh now \
        || log "the first backup failed; check docker compose logs backup"

    cat <<EOF

Done: Sovrel runs on Postgres $NEW_MAJOR.

- The dump from before the upgrade is $dump in the backup folder.
- The Postgres $OLD_MAJOR data is kept in the volume for rollback:
    scripts/upgrade-postgres.sh rollback
  then check out your previous release and run docker compose up -d. A rollback loses
  everything written after this upgrade.
- Once you're sure, free the space: scripts/upgrade-postgres.sh forget-old
- Start the rest of your stack as usual (add --profile caddy if you use it):
    docker compose up -d
EOF
}

CRITICAL=""

on_exit() {
    local rc=$?
    cleanup_temp
    if [ "$rc" -ne 0 ] && [ -n "$CRITICAL" ]; then
        local major origin dump
        IFS='|' read -r major origin dump <<<"$CRITICAL"
        CRITICAL=""
        on_failure "$major" "$origin" "$dump"
    fi
}

on_failure() {
    local major=$1 origin=$2 dump=$3
    set +e
    log "the upgrade failed; putting things back"
    compose stop sovrel backup postgres >/dev/null 2>&1
    restore_kept_files "$major" "$origin"
    cat >&2 <<EOF

The upgrade did not finish, and the Postgres $major data is back where it was.
To run Sovrel as before: check out your previous release, then docker compose up -d.
The dump taken first is $dump in the backup folder.
EOF
    exit 1
}

cmd_rollback() {
    read_state
    [ -n "$KEPT_MAJOR" ] || die "there's no kept data to roll back to"
    [ -n "$CUR_PRESENT" ] || die "there's no Postgres $NEW_MAJOR data; nothing to roll back"
    [ "${1:-}" = "--yes" ] || {
        echo "This stops Sovrel, saves a dump of the Postgres $NEW_MAJOR database to the backup folder,"
        echo "deletes the Postgres $NEW_MAJOR data and puts the Postgres $KEPT_MAJOR data back."
        echo "Everything written since the upgrade is only in that dump afterwards."
        echo "Run again with --yes to go ahead."
        exit 1
    }
    local stamp dump
    stamp=$(date -u +%Y-%m-%dT%H%M%SZ)
    dump="sovrel-pg${NEW_MAJOR}-before-rollback-${stamp}.dump"
    compose stop sovrel backup >/dev/null 2>&1 || true
    compose up -d --no-deps postgres >/dev/null
    wait_compose_postgres
    dump_db postgres "$dump"
    compose stop postgres >/dev/null
    restore_kept_files "$KEPT_MAJOR" "$KEPT_ORIGIN"
    cat <<EOF

Rolled back to the Postgres $KEPT_MAJOR data. The Postgres $NEW_MAJOR database is saved as $dump.
Now check out your previous release (git checkout <tag>, and its SOVREL_IMAGE), then:
    docker compose up -d
EOF
}

cmd_forget_old() {
    read_state
    [ -n "$KEPT_MAJOR" ] || { log "nothing kept; nothing to delete"; return 0; }
    [ -n "$CUR_PRESENT" ] || die "there's no Postgres $NEW_MAJOR data; refusing to delete the only copy"
    [ "${1:-}" = "--yes" ] || {
        echo "This deletes the Postgres $KEPT_MAJOR data kept for rollback. After it, the only way back"
        echo "is a restore from a dump. Run again with --yes to go ahead."
        exit 1
    }
    in_volume "rm -rf /v/kept"
    log "deleted the kept Postgres $KEPT_MAJOR data"
}

main() {
    local cmd=${1:-check}
    [ $# -gt 0 ] && shift
    need_tools
    discover
    case "$cmd" in
        check) cmd_check ;;
        run) cmd_run ;;
        rollback) cmd_rollback "$@" ;;
        forget-old) cmd_forget_old "$@" ;;
        -h|--help|help) sed -n '5,25p' "$0" | sed 's/^# \{0,1\}//' ;;
        *) die "unknown command '$cmd' (check, run, rollback, forget-old)" ;;
    esac
}

main "$@"
