-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Scopes follow features (docs/design/scopes-follow-features.md).
-- An app added from its manifest remembers where the manifest is and where its setup page is.
ALTER TABLE oidc_clients
    ADD COLUMN manifest_url        TEXT,
    ADD COLUMN manifest_fetched_at TIMESTAMPTZ,
    ADD COLUMN setup_uri           TEXT;

-- One-time setup links: the app redeems the code once to receive its client id and secret.
-- The secret is kept sealed with the vault only until the code is used or expires.
CREATE TABLE oidc_setup_codes (
    code_hash         BYTEA PRIMARY KEY,
    client_id         UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    created_by        UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at        TIMESTAMPTZ NOT NULL,
    used_at           TIMESTAMPTZ,
    key_version       SMALLINT,
    secret_ciphertext BYTEA,
    secret_nonce      BYTEA
);
CREATE INDEX idx_oidc_setup_codes_client ON oidc_setup_codes (client_id);
