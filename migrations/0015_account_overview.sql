-- Account overview, first cut: the detail rows behind Skills, Clones, Assets and Wallet
-- (docs/design/character-and-user-management.md, section A).
--
-- The character sweep (crates/core-api/src/pilot.rs) fills these next to the summaries in
-- character_snapshots. Skills, the queue, clones and assets are replaced on every read. The
-- wallet journal, wallet transactions and SP history are added to and kept for 180 days.
-- Every row of a character goes as soon as its category is switched off or its token is lost.

CREATE TABLE character_skills (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    skill_id        INTEGER NOT NULL,
    trained_level   SMALLINT NOT NULL,
    active_level    SMALLINT NOT NULL,
    skillpoints     BIGINT NOT NULL,
    PRIMARY KEY (character_id, skill_id)
);

CREATE TABLE character_skill_queue (
    character_id      BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    queue_position    INTEGER NOT NULL,
    skill_id          INTEGER NOT NULL,
    finished_level    SMALLINT NOT NULL,
    start_date        TIMESTAMPTZ,
    finish_date       TIMESTAMPTZ,
    level_start_sp    BIGINT,
    level_end_sp      BIGINT,
    training_start_sp BIGINT,
    PRIMARY KEY (character_id, queue_position)
);

-- One row per character and day: the SP graph.
CREATE TABLE character_sp_history (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    day             DATE NOT NULL,
    total_sp        BIGINT NOT NULL,
    unallocated_sp  BIGINT NOT NULL,
    PRIMARY KEY (character_id, day)
);

CREATE TABLE character_jump_clones (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    jump_clone_id   BIGINT NOT NULL,
    location_id     BIGINT NOT NULL,
    location_type   TEXT NOT NULL,
    name            TEXT,
    implants        INTEGER[] NOT NULL DEFAULT '{}',
    PRIMARY KEY (character_id, jump_clone_id)
);

CREATE TABLE character_assets (
    character_id      BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    item_id           BIGINT NOT NULL,
    type_id           INTEGER NOT NULL,
    quantity          BIGINT NOT NULL,
    location_id       BIGINT NOT NULL,
    location_type     TEXT NOT NULL,
    location_flag     TEXT NOT NULL,
    is_singleton      BOOLEAN NOT NULL,
    is_blueprint_copy BOOLEAN NOT NULL DEFAULT FALSE,
    -- The station, structure or system the item is in, through any ships and containers.
    root_location_id  BIGINT NOT NULL,
    -- The pilot's own name for a ship or container.
    name              TEXT,
    PRIMARY KEY (character_id, item_id)
);

CREATE INDEX idx_character_assets_location ON character_assets (character_id, location_id);
CREATE INDEX idx_character_assets_root ON character_assets (character_id, root_location_id);

CREATE TABLE wallet_journal (
    character_id     BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    ref_id           BIGINT NOT NULL,
    date             TIMESTAMPTZ NOT NULL,
    ref_type         TEXT NOT NULL,
    amount           DOUBLE PRECISION,
    balance          DOUBLE PRECISION,
    first_party_id   BIGINT,
    second_party_id  BIGINT,
    description      TEXT NOT NULL DEFAULT '',
    reason           TEXT,
    context_id       BIGINT,
    context_id_type  TEXT,
    tax              DOUBLE PRECISION,
    tax_receiver_id  BIGINT,
    PRIMARY KEY (character_id, ref_id)
);

CREATE INDEX idx_wallet_journal_date ON wallet_journal (character_id, date DESC);
CREATE INDEX idx_wallet_journal_retention ON wallet_journal (date);

CREATE TABLE wallet_transactions (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    transaction_id  BIGINT NOT NULL,
    date            TIMESTAMPTZ NOT NULL,
    type_id         INTEGER NOT NULL,
    quantity        INTEGER NOT NULL,
    unit_price      DOUBLE PRECISION NOT NULL,
    client_id       BIGINT NOT NULL,
    location_id     BIGINT NOT NULL,
    is_buy          BOOLEAN NOT NULL,
    is_personal     BOOLEAN NOT NULL,
    journal_ref_id  BIGINT,
    PRIMARY KEY (character_id, transaction_id)
);

CREATE INDEX idx_wallet_transactions_date ON wallet_transactions (character_id, date DESC);
CREATE INDEX idx_wallet_transactions_retention ON wallet_transactions (date);

-- CCP's average and adjusted prices (public /markets/prices), refreshed daily. Asset values use
-- the average price; it is an estimate, not what the items would sell for.
CREATE TABLE market_prices (
    type_id         INTEGER PRIMARY KEY,
    average_price   DOUBLE PRECISION,
    adjusted_price  DOUBLE PRECISION,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
