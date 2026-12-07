#!/bin/sh
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Creates the non-owner role the API connects as. The image's POSTGRES_USER is the
# schema owner and is used only for migrations (DATABASE_MIGRATE_URL).
# The password is letters and digits (it is also placed in a URL) and is passed to
# psql as a quoted literal, not interpolated into the script text.
set -eu
case "${POSTGRES_APP_PASSWORD:-}" in
  ""|*[!A-Za-z0-9]*)
    echo "POSTGRES_APP_PASSWORD must be letters and digits only" >&2
    exit 1
    ;;
esac
case "${POSTGRES_DB:-}" in
  ""|*[!A-Za-z0-9_]*)
    echo "POSTGRES_DB must be letters, digits, or underscore" >&2
    exit 1
    ;;
esac
psql -v ON_ERROR_STOP=1 --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" \
  -v app_pass="$POSTGRES_APP_PASSWORD" -v dbname="$POSTGRES_DB" <<'SQL'
CREATE ROLE sovrel_app LOGIN PASSWORD :'app_pass';
GRANT CONNECT ON DATABASE :"dbname" TO sovrel_app;
SQL
