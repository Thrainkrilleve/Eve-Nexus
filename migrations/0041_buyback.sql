-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Buyback (docs/design/buyback.md). A program belongs to one org unit and names the character
-- pilots make item exchange contracts to. Pilots get a quote at a share of the Jita buy price;
-- the sweep finds the contract (by the quote's code in its description) through the buyback
-- character's Contracts sharing and checks its price and items.

INSERT INTO permissions (code, description) VALUES
    ('ops.buyback.manage', 'Run buyback programs and see their quotes and contracts')
ON CONFLICT (code) DO NOTHING;

CREATE TABLE buyback_programs (
    id                     UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    unit_id                UUID NOT NULL UNIQUE REFERENCES org_units(id) ON DELETE CASCADE,
    name                   TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    -- The character pilots contract to; its owner shares Contracts so Sovrel can match.
    receiver_character_id  BIGINT NOT NULL REFERENCES characters(character_id),
    -- Where to make the contract (station or structure name, as pilots see it in game).
    location               TEXT NOT NULL DEFAULT '' CHECK (char_length(location) <= 100),
    -- Share of the Jita buy price paid, in percent.
    rate_percent           SMALLINT NOT NULL DEFAULT 90 CHECK (rate_percent BETWEEN 1 AND 100),
    quote_hours            SMALLINT NOT NULL DEFAULT 24 CHECK (quote_hours BETWEEN 1 AND 168),
    enabled                BOOLEAN NOT NULL DEFAULT TRUE,
    -- Why the last contract read failed (login gone, Contracts not shared); NULL once it works.
    last_error             TEXT,
    checked_at             TIMESTAMPTZ,
    updated_by             UUID REFERENCES accounts(id) ON DELETE SET NULL,
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE buyback_quotes (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    program_id    UUID NOT NULL REFERENCES buyback_programs(id) ON DELETE CASCADE,
    account_id    UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    -- Put in the contract's description; unique so the sweep can find it.
    code          TEXT NOT NULL UNIQUE,
    -- [{"type_id": 34, "quantity": 1000, "unit_price": 3.5}, ...]: what was priced.
    items         JSONB NOT NULL,
    -- Whole ISK the contract must ask for.
    total         BIGINT NOT NULL CHECK (total >= 0),
    rate_percent  SMALLINT NOT NULL,
    status        TEXT NOT NULL DEFAULT 'open'
                  CHECK (status IN ('open', 'matched', 'problem', 'expired')),
    problem       TEXT,
    contract_id   BIGINT,
    contract_status TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at    TIMESTAMPTZ NOT NULL,
    matched_at    TIMESTAMPTZ
);
CREATE INDEX idx_buyback_quotes_program ON buyback_quotes (program_id, status, created_at DESC);
CREATE INDEX idx_buyback_quotes_account ON buyback_quotes (account_id, created_at DESC);

-- Best buy order at a trade hub, read from ESI and kept an hour.
CREATE TABLE market_hub_prices (
    type_id     INTEGER NOT NULL,
    hub         TEXT NOT NULL,
    buy_max     DOUBLE PRECISION,
    fetched_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (type_id, hub)
);
