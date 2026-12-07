-- Corporation wallets (corp_wallet.rs). A director or accountant connects their corp's wallet
-- once; Sovrel reads it hourly with that character's token. Alliances have no wallet in EVE: their
-- page adds up the wallets of the member corps that are connected.

-- The character whose token reads each corporation's wallet.
CREATE TABLE corp_wallet_sources (
    corporation_id BIGINT      PRIMARY KEY,
    character_id   BIGINT      NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    connected_by   UUID        REFERENCES accounts(id) ON DELETE SET NULL,
    connected_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    fetched_at     TIMESTAMPTZ,
    -- Why the last read failed (role lost, left the corp, token gone); NULL once it works again.
    last_error     TEXT,
    error_at       TIMESTAMPTZ
);

-- Balance of each of the seven wallet divisions, as of the last read.
CREATE TABLE corp_wallet_balances (
    corporation_id BIGINT      NOT NULL,
    division       SMALLINT    NOT NULL,
    balance        FLOAT8      NOT NULL,
    updated_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (corporation_id, division)
);

-- Journal entries per division. EVE shows 30 days; Sovrel keeps them 180 days, like pilots'.
CREATE TABLE corp_wallet_journal (
    corporation_id  BIGINT      NOT NULL,
    division        SMALLINT    NOT NULL,
    ref_id          BIGINT      NOT NULL,
    date            TIMESTAMPTZ NOT NULL,
    ref_type        TEXT        NOT NULL,
    amount          FLOAT8,
    balance         FLOAT8,
    first_party_id  BIGINT,
    second_party_id BIGINT,
    description     TEXT        NOT NULL DEFAULT '',
    reason          TEXT,
    context_id      BIGINT,
    context_id_type TEXT,
    tax             FLOAT8,
    tax_receiver_id BIGINT,
    PRIMARY KEY (corporation_id, division, ref_id)
);

CREATE INDEX corp_wallet_journal_date ON corp_wallet_journal (corporation_id, date DESC);
