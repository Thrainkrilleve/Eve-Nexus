#!/bin/sh
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# cloudflared, and only cloudflared. The token is the one environment variable this
# container is given. An empty token means this install is not using a tunnel: stay up
# so `docker compose up` still works, and do not connect anywhere.
set -eu
if [ -z "${TUNNEL_TOKEN:-}" ]; then
  echo "CLOUDFLARE_TUNNEL_TOKEN is not set. The connector is idle."
  exec sleep infinity
fi
exec /usr/local/bin/cloudflared --no-autoupdate tunnel run --url "${TUNNEL_URL:-http://sovrel:8080}"
