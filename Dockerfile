# syntax=docker/dockerfile:1
# SPDX-FileCopyrightText: 2026 Thrainkrilleve
# SPDX-License-Identifier: AGPL-3.0-only

# Sovrel: one static-ish binary with the web UI embedded.
#   docker build -t sovrel:dev .   (releases: .github/workflows/release.yml builds and signs it)

# 1. Web UI (embedded into the binary by rust-embed, so it must exist before step 2).
#    The output is plain JS and CSS, so build it once on the build machine's platform
#    instead of once per target platform under emulation.
FROM --platform=$BUILDPLATFORM node:26-bookworm-slim@sha256:c54438ba7af5c051f986abcbd084d07111a0c442343f3c27941806a4dddcb57c AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

# 2. Server. Migrations are compiled in, too.
FROM rust:1.100-slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS server
# OpenSSL for webauthn-rs (passkeys and security keys, admin MFA).
RUN apt-get update \
 && apt-get install -y --no-install-recommends pkg-config libssl-dev \
 && rm -rf /var/lib/apt/lists/*
# One target cache per platform, so amd64 and arm64 builds never share build output.
ARG TARGETPLATFORM
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
COPY --from=web /src/web/dist web/dist
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,id=sovrel-target-$TARGETPLATFORM \
    cargo build --release --locked -p core-api \
 && cp target/release/core-api /usr/local/bin/core-api

# 3. Runtime: CA certificates for HTTPS to CCP, Discord and Cloudflare, and libssl3 for
#    webauthn-rs (admin MFA). Nothing else.
#    bookworm-slim lags the security archive, so upgrade before installing anything.
#    That picks up the fixed libpam, zlib, and zstd packages.
FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
RUN apt-get update \
 && apt-get upgrade -y --no-install-recommends \
 && apt-get install -y --no-install-recommends ca-certificates libssl3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --no-create-home sovrel
COPY --from=server /usr/local/bin/core-api /usr/local/bin/core-api
USER sovrel
ENV BIND_ADDR=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=40s --retries=3 \
  CMD ["/usr/local/bin/core-api", "--health"]
CMD ["core-api"]
