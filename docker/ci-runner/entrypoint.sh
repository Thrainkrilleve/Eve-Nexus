#!/bin/bash
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Registers an ephemeral runner, runs one job, then exits. Compose restarts the
# container, which registers again. The work directory is wiped first. Cargo,
# rustup and npm caches stay on the CI_DATA_DIR mounts.

set -euo pipefail

fail() {
  echo "ci-runner: $*" >&2
  sleep 15
  exit 1
}

if [ "$(id -u)" -eq 0 ]; then
  fail "refusing to run as root"
fi

: "${GITHUB_REPOSITORY:?Set GITHUB_REPOSITORY to owner/repo}"

seed_dir() {
  local seed="$1" dest="$2"
  if [ ! -w "${dest}" ] && [ ! -w "$(dirname "${dest}")" ]; then
    fail "${dest} is not writable by uid $(id -u). On the host: install -d -o 1001 -g 1001 ${dest}"
  fi
  mkdir -p "${dest}"
  if [ ! -e "${dest}/.seeded" ]; then
    # No -a: that tries to keep root ownership, and this process has no capabilities.
    cp -R "${seed}/." "${dest}/"
    touch "${dest}/.seeded"
  fi
}

# A volume can keep .seeded after bin/ was lost. The seed copy does not delete
# the registry or the advisory DB.
if [ ! -x /opt/cargo/bin/cargo ] || [ ! -x /opt/cargo/bin/rustup ]; then
  rm -f /opt/cargo/.seeded
fi
if [ ! -d /opt/rustup/toolchains ]; then
  rm -f /opt/rustup/.seeded
fi
seed_dir /opt/rustup-seed /opt/rustup
seed_dir /opt/cargo-seed /opt/cargo
mkdir -p "${NPM_CONFIG_CACHE}" "${TRIVY_CACHE_DIR}" "${RUNNER_TOOL_CACHE}" "${RUNNER_WORKDIR}"

# Registration files must be writable. The image copy is on the read-only root.
runner_dir=/home/runner/actions-runner
mkdir -p "${runner_dir}"
cp -R /opt/actions-runner/. "${runner_dir}/"
cd "${runner_dir}"

rm -f .runner .credentials .credentials_rsaparams .service
if [ -d "${RUNNER_WORKDIR}" ]; then
  find "${RUNNER_WORKDIR}" -mindepth 1 -delete
fi
mkdir -p "${RUNNER_WORKDIR}"

token=""
if [ -n "${RUNNER_PAT:-}" ]; then
  payload=$(curl -fsSL -X POST \
    -H "Authorization: Bearer ${RUNNER_PAT}" \
    -H "Accept: application/vnd.github+json" \
    -H "X-GitHub-Api-Version: 2022-11-28" \
    "https://api.github.com/repos/${GITHUB_REPOSITORY}/actions/runners/registration-token") \
    || fail "could not mint a registration token. Check RUNNER_PAT and GITHUB_REPOSITORY."
  token=$(printf '%s' "${payload}" | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
elif [ -n "${RUNNER_TOKEN:-}" ]; then
  echo "ci-runner: RUNNER_TOKEN expires about an hour after GitHub issued it. A later restart needs a new token, or RUNNER_PAT." >&2
  token="${RUNNER_TOKEN}"
else
  fail "set RUNNER_PAT or RUNNER_TOKEN in the env file"
fi

# A new name each start. Re-registering the same name while the previous
# ephemeral runner is still connected loops on "Runner connect error: Conflict".
runner_name="${RUNNER_NAME:-sovrel-ci}-$(head -c4 /dev/urandom | od -An -tx1 | tr -d ' \n')"
echo "ci-runner: registering ${runner_name}" >&2

./config.sh --unattended --ephemeral --disableupdate --replace \
  --url "https://github.com/${GITHUB_REPOSITORY}" \
  --token "${token}" \
  --name "${runner_name}" \
  --labels "self-hosted,linux,x64,sovrel" \
  --work "${RUNNER_WORKDIR}"

unset token RUNNER_TOKEN RUNNER_PAT payload

# Runner.Listener applies this file to itself and to every job. Without it,
# job steps do not see /opt/cargo/bin, and rustup-init then fails because /tmp
# is noexec.
cat > .env <<'EOF'
CARGO_HOME=/opt/cargo
RUSTUP_HOME=/opt/rustup
NPM_CONFIG_CACHE=/opt/npm
TRIVY_CACHE_DIR=/opt/trivy
RUNNER_TOOL_CACHE=/opt/toolcache
PATH=/opt/cargo/bin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
EOF

exec ./run.sh
