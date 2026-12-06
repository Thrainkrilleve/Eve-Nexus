#!/bin/bash
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Trim CI caches on the host. Does not talk to Docker and does not touch
# production volumes. Run from cron, for example:
#   15 5 * * * CI_DATA_DIR=/home/you/ci-runner-data /path/to/Eve-Nexus/docker/ci-runner/cleanup.sh
# Cap the engine build cache separately, on the engine that built this stack
# (not the PaaS engine): docker builder prune --keep-storage 8gb

set -euo pipefail

data="${CI_DATA_DIR:-$(cd "$(dirname "$0")" && pwd)/data}"
limit_kb=$((25 * 1024 * 1024))

if [ ! -d "${data}" ]; then
  echo "ci-cleanup: ${data} does not exist" >&2
  exit 0
fi

# Job checkouts are wiped by the runner. Anything left here is from a crash.
if [ -d "${data}/work" ]; then
  find "${data}/work" -mindepth 1 -maxdepth 1 -mtime +1 -exec rm -rf {} +
fi

# npm and Cargo git checkouts can be fetched again. The registry and the
# toolchain stay until a human deletes them. Trivy's vulnerability DB under
# trivy/ is also regenerable; drop copies older than two weeks.
if [ -d "${data}/npm" ]; then
  find "${data}/npm" -mindepth 1 -delete
fi
if [ -d "${data}/cargo/git/checkouts" ]; then
  rm -rf "${data}/cargo/git/checkouts"
fi
if [ -d "${data}/trivy" ]; then
  find "${data}/trivy" -type f -mtime +14 -delete
fi

used_kb=$(du -sk "${data}" | awk '{print $1}')
echo "ci-cleanup: ${data} is $((used_kb / 1024)) MiB (plan for 15–25 GiB)"
df -h "${data}"
if [ "${used_kb}" -gt "${limit_kb}" ]; then
  echo "ci-cleanup: over 25 GiB. Delete ${data}/cargo/registry or ${data}/rustup if this is not a live toolchain you still want." >&2
  exit 1
fi
