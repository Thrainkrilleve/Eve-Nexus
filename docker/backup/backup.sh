#!/bin/sh
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Daily PostgreSQL backups for Sovrel (the `backup` service in docker-compose.yml).
#
#   backup.sh          run forever: back up at BACKUP_HOUR (UTC) every day, and once at start
#                      if the newest backup is more than a day old
#   backup.sh now      one backup now, then exit (docker compose exec backup backup.sh now)
#
# A failed backup is tried again every hour until one works.
#
# Each backup is a pg_dump custom-format file in /backups, checked with pg_restore --list
# before it counts. Backups older than BACKUP_KEEP_DAYS are deleted after a good run, but the
# newest three always stay, so a run of failures never deletes the last good copies. The
# result goes to system_config ('backup.status') for System Health; the details are in this
# container's log.
#
# Connection: PGHOST, PGUSER, PGPASSWORD, PGDATABASE (set by docker-compose.yml).

set -u
umask 077

DIR=/backups
HOUR=${BACKUP_HOUR:-3}
KEEP=${BACKUP_KEEP_DAYS:-14}
MIN_KEEP=3

log() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) backup: $*"; }

case "$HOUR" in ''|*[!0-9]*) log "BACKUP_HOUR must be 0-23"; exit 1 ;; esac
case "$KEEP" in ''|*[!0-9]*) log "BACKUP_KEEP_DAYS must be a number of days"; exit 1 ;; esac
if [ "$HOUR" -gt 23 ] || [ "$KEEP" -lt 1 ]; then
    log "BACKUP_HOUR must be 0-23 and BACKUP_KEEP_DAYS at least 1"
    exit 1
fi

# Records the outcome for System Health. $1 ok|failed, $2 file, $3 bytes, $4 reason.
record() {
    psql -q -X -v ON_ERROR_STOP=1 \
        -v ok="$1" -v file="$2" -v bytes="$3" -v reason="$4" -v keep="$KEEP" -v hour="$HOUR" <<'SQL' >/dev/null || log "could not record the result in the database"
INSERT INTO system_config (key, value, updated_at)
VALUES ('backup.status', jsonb_build_object(
        'ok', :'ok' = 'ok',
        'at', to_char(NOW() AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"'),
        'file', :'file',
        'bytes', (:'bytes')::bigint,
        'reason', :'reason',
        'keep_days', (:'keep')::int,
        'hour_utc', (:'hour')::int,
        'last_ok_at', CASE WHEN :'ok' = 'ok'
            THEN to_char(NOW() AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS"Z"') END,
        'last_ok_file', CASE WHEN :'ok' = 'ok' THEN :'file' END,
        'last_ok_bytes', CASE WHEN :'ok' = 'ok' THEN (:'bytes')::bigint END),
    NOW())
ON CONFLICT (key) DO UPDATE SET
    value = CASE WHEN EXCLUDED.value->>'ok' = 'true' THEN EXCLUDED.value
        ELSE EXCLUDED.value
            || jsonb_build_object(
                'last_ok_at', system_config.value->'last_ok_at',
                'last_ok_file', system_config.value->'last_ok_file',
                'last_ok_bytes', system_config.value->'last_ok_bytes') END,
    updated_at = NOW();
SQL
}

backup() {
    name="sovrel-$(date -u +%Y-%m-%dT%H%M%SZ).dump"
    part="$DIR/.$name.partial"
    if ! touch "$part" 2>/dev/null; then
        log "can't write to $DIR (check the folder's owner and BACKUP_DIR)"
        record failed "" 0 "the backup folder isn't writable"
        return 1
    fi
    log "starting $name"
    if ! pg_dump -Fc -f "$part"; then
        rm -f "$part"
        log "pg_dump failed"
        record failed "" 0 "pg_dump failed"
        return 1
    fi
    if ! pg_restore --list "$part" >/dev/null; then
        rm -f "$part"
        log "the new dump isn't readable"
        record failed "" 0 "the dump could not be read back"
        return 1
    fi
    mv "$part" "$DIR/$name"
    bytes=$(wc -c <"$DIR/$name" | tr -d ' ')
    log "done $name ($bytes bytes)"
    prune
    record ok "$name" "$bytes" ""
}

# Deletes backups older than KEEP days, except the newest MIN_KEEP.
prune() {
    # Names sort by time; newest first.
    ls -1 "$DIR" | grep -E '^sovrel-[0-9TZ:-]+\.dump$' | sort -r | tail -n +$((MIN_KEEP + 1)) |
        while read -r f; do
            if [ -n "$(find "$DIR/$f" -mmin +"$((KEEP * 1440))" 2>/dev/null)" ]; then
                rm -f "$DIR/$f" && log "deleted $f (older than $KEEP days)"
            fi
        done
    # Leftovers from a run that was killed mid-dump.
    find "$DIR" -maxdepth 1 -name '.sovrel-*.partial' -mmin +1440 -exec rm -f {} \;
}

# Seconds until the next HOUR:00 UTC (a full day if that's now).
until_next() {
    now=$(date -u +%s)
    wait=$(( (HOUR * 3600 - now % 86400 + 86400) % 86400 ))
    [ "$wait" -eq 0 ] && wait=86400
    echo "$wait"
}

wait_for_db() {
    i=0
    until pg_isready -q; do
        i=$((i + 1))
        [ "$i" -ge 60 ] && { log "database not reachable"; return 1; }
        sleep 2
    done
}

if [ "${1:-}" = "now" ]; then
    wait_for_db && backup
    exit $?
fi

log "daily at $(printf '%02d' "$HOUR"):00 UTC into $DIR, kept $KEEP days"
failed=0
# A backup at start if none is newer than a day (first install, or the server was off).
if [ -z "$(find "$DIR" -maxdepth 1 -name 'sovrel-*.dump' -mmin -1440 2>/dev/null)" ]; then
    if wait_for_db && backup; then failed=0; else failed=1; fi
fi
while :; do
    if [ "$failed" -eq 1 ]; then sleep 3600; else sleep "$(until_next)"; fi
    if wait_for_db && backup; then failed=0; else failed=1; fi
done
