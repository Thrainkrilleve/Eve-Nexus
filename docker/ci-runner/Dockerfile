# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Ephemeral GitHub Actions runner for this repository. The process is uid 1001.
# There is no Docker client: jobs must not drive a daemon. Caches are bind mounts.

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e

ARG RUNNER_VERSION=2.338.2
ARG RUNNER_SHA256=baebf204307bac6193480852732f0aba2ae97b6c5597c244f4d5558390147c40
ARG RUST_VERSION=1.100.1
ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ARG NODE_VERSION=26.14.0
ARG NODE_SHA256=9d71dc178e15eb59247e7acfc863b1ad501d0c8feffbec81ff775d43cfb0e8f1

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl git tar xz-utils python3 \
      build-essential pkg-config libssl-dev \
      postgresql-client \
 && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL -o /tmp/node.tar.xz "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
 && echo "${NODE_SHA256}  /tmp/node.tar.xz" | sha256sum -c - \
 && tar -xJf /tmp/node.tar.xz -C /usr/local --strip-components=1 \
 && rm /tmp/node.tar.xz \
 && node --version | grep -q "^v${NODE_VERSION}"

RUN groupadd --gid 1001 runner \
 && useradd --uid 1001 --gid 1001 --create-home --shell /bin/bash runner

ENV RUSTUP_HOME=/opt/rustup-seed \
    CARGO_HOME=/opt/cargo-seed
RUN curl -fsSL -o /tmp/rustup-init "https://static.rust-lang.org/rustup/archive/${RUSTUP_VERSION}/x86_64-unknown-linux-gnu/rustup-init" \
 && echo "${RUSTUP_SHA256}  /tmp/rustup-init" | sha256sum -c - \
 && chmod +x /tmp/rustup-init \
 && /tmp/rustup-init -y --no-modify-path --default-toolchain "${RUST_VERSION}" --profile minimal \
 && rm /tmp/rustup-init \
 && /opt/cargo-seed/bin/rustup component add rustfmt clippy \
 && /opt/cargo-seed/bin/rustup default "${RUST_VERSION}"

RUN curl -fsSL -o /tmp/runner.tgz "https://github.com/actions/runner/releases/download/v${RUNNER_VERSION}/actions-runner-linux-x64-${RUNNER_VERSION}.tar.gz" \
 && echo "${RUNNER_SHA256}  /tmp/runner.tgz" | sha256sum -c - \
 && mkdir -p /opt/actions-runner \
 && tar -xzf /tmp/runner.tgz -C /opt/actions-runner \
 && rm /tmp/runner.tgz \
 && /opt/actions-runner/bin/installdependencies.sh \
 && chown -R runner:runner /opt/actions-runner

COPY entrypoint.sh /usr/local/bin/ci-runner-entrypoint
RUN chmod 0755 /usr/local/bin/ci-runner-entrypoint

ENV RUNNER_WORKDIR=/work \
    RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    NPM_CONFIG_CACHE=/opt/npm \
    TRIVY_CACHE_DIR=/opt/trivy \
    RUNNER_TOOL_CACHE=/opt/toolcache \
    PATH=/opt/cargo/bin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    RUNNER_NAME=sovrel-ci

USER 1001:1001
WORKDIR /opt/actions-runner
ENTRYPOINT ["/usr/local/bin/ci-runner-entrypoint"]
