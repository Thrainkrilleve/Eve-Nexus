-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- ESI token loan for apps (docs/design/esi-token-loan.md). An app that signs in with Sovrel can
-- borrow a short-lived EVE access token for a pilot's character, limited to the scope
-- categories the app declares, the pilot agreed to on its consent screen, and the pilot still
-- shares. Numbered after the fit simulator's 0042.

-- Categories (scopes.rs CATEGORIES keys) the app may borrow.
ALTER TABLE oidc_clients ADD COLUMN esi_categories TEXT[] NOT NULL DEFAULT '{}';

-- Categories the pilot agreed to lend this app. A wider list on the app asks again.
ALTER TABLE oidc_grants ADD COLUMN esi_categories TEXT[] NOT NULL DEFAULT '{}';

-- One row per token fetched from EVE for an app. Repeat calls while that token is still good
-- are served from memory and not written. Kept 90 days.
CREATE TABLE esi_token_loans (
    id            BIGSERIAL PRIMARY KEY,
    client_id     UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id    UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_id  BIGINT NOT NULL,
    categories    TEXT[] NOT NULL,
    lent_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX esi_token_loans_account ON esi_token_loans (account_id, lent_at DESC);
CREATE INDEX esi_token_loans_lent_at ON esi_token_loans (lent_at);
