-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Add-ons, slice 4: reading Sovrel, borrowing ESI and posting to Discord (docs/design/addons.md).

-- A pilot's agreement to lend an add-on the ESI categories it declares. The categories are the
-- ones agreed to: an update that adds one asks again.
CREATE TABLE addon_consents (
    addon_id        UUID NOT NULL REFERENCES addons(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    esi_categories  TEXT[] NOT NULL,
    agreed_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (addon_id, account_id)
);
CREATE INDEX addon_consents_account ON addon_consents (account_id);

-- The Discord webhook an admin set for an add-on, sealed with the vault like timer webhooks.
CREATE TABLE addon_discord (
    addon_id        UUID PRIMARY KEY REFERENCES addons(id) ON DELETE CASCADE,
    ciphertext      BYTEA NOT NULL,
    nonce           BYTEA NOT NULL,
    key_version     SMALLINT NOT NULL,
    set_by          UUID REFERENCES accounts(id) ON DELETE SET NULL,
    set_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Loans to add-ons are recorded next to loans to apps: one or the other.
ALTER TABLE esi_token_loans ALTER COLUMN client_id DROP NOT NULL;
ALTER TABLE esi_token_loans ADD COLUMN addon_id UUID REFERENCES addons(id) ON DELETE CASCADE;
ALTER TABLE esi_token_loans ADD CONSTRAINT esi_token_loans_one_borrower
    CHECK ((client_id IS NULL) <> (addon_id IS NULL));
CREATE INDEX esi_token_loans_addon ON esi_token_loans (addon_id, account_id) WHERE addon_id IS NOT NULL;
