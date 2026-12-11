-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Add-ons installed inside Sovrel (docs/design/addons.md), slice 1: the runtime and installing.

CREATE TABLE addons (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug            TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    version         TEXT NOT NULL,
    author          TEXT,
    homepage        TEXT,
    -- Ed25519 public key the installed package was signed with, trusted on first install.
    -- NULL when an admin installed it without a signature.
    signing_key     BYTEA,
    -- uninstalled: kept 30 days with its data, then deleted.
    status          TEXT NOT NULL CHECK (status IN ('enabled', 'disabled', 'uninstalled')),
    manifest        JSONB NOT NULL,
    -- The capabilities the admin approved, as shown on the install screen.
    approved        JSONB NOT NULL,
    installed_by    UUID REFERENCES accounts(id) ON DELETE SET NULL,
    installed_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    uninstalled_at  TIMESTAMPTZ
);

-- The installed package and the one before it, for rolling back.
CREATE TABLE addon_packages (
    addon_id        UUID NOT NULL REFERENCES addons(id) ON DELETE CASCADE,
    version         TEXT NOT NULL,
    -- The whole package as uploaded (it holds ui/ for pages).
    package         BYTEA NOT NULL,
    wasm            BYTEA NOT NULL,
    -- sha256 of wasm: the compiled-code cache key.
    sha256          BYTEA NOT NULL,
    is_current      BOOLEAN NOT NULL DEFAULT FALSE,
    uploaded_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (addon_id, sha256)
);
CREATE UNIQUE INDEX addon_packages_one_current ON addon_packages (addon_id) WHERE is_current;

-- Each add-on's private key-value store. Inside every backup.
CREATE TABLE addon_kv (
    addon_id        UUID NOT NULL REFERENCES addons(id) ON DELETE CASCADE,
    key             TEXT NOT NULL,
    value           BYTEA NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (addon_id, key)
);

-- An add-on's own log lines, the last 1,000 per add-on.
CREATE TABLE addon_logs (
    id              BIGSERIAL PRIMARY KEY,
    addon_id        UUID NOT NULL REFERENCES addons(id) ON DELETE CASCADE,
    at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    level           TEXT NOT NULL CHECK (level IN ('debug', 'info', 'warn', 'error')),
    line            TEXT NOT NULL
);
CREATE INDEX addon_logs_by_addon ON addon_logs (addon_id, id DESC);

-- A package an admin uploaded and is reviewing; installed or gone within 30 minutes.
CREATE TABLE addon_uploads (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    package         BYTEA NOT NULL,
    source_url      TEXT,
    created_by      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at      TIMESTAMPTZ NOT NULL
);

INSERT INTO permissions (code, description) VALUES
    ('admin.addons.manage', 'Install, update, turn off and remove add-ons');
