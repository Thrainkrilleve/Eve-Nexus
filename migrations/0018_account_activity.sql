-- The rest of the account overview (account_activity.rs): market orders, contracts, mail,
-- notifications, contacts, kills. Each table belongs to one scope category (pilot.rs TABLES), so
-- its rows are deleted when the pilot switches that category off or the token is lost.

-- Open orders and the last 90 days of finished ones (ESI keeps no more).
CREATE TABLE character_market_orders (
    character_id    BIGINT      NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    order_id        BIGINT      NOT NULL,
    type_id         INTEGER     NOT NULL,
    region_id       INTEGER     NOT NULL,
    location_id     BIGINT      NOT NULL,
    is_buy_order    BOOLEAN     NOT NULL,
    price           FLOAT8      NOT NULL,
    volume_total    INTEGER     NOT NULL,
    volume_remain   INTEGER     NOT NULL,
    issued          TIMESTAMPTZ NOT NULL,
    duration        INTEGER     NOT NULL,
    state           TEXT        NOT NULL,   -- open | expired | cancelled
    escrow          FLOAT8,
    is_corporation  BOOLEAN     NOT NULL DEFAULT FALSE,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (character_id, order_id)
);
CREATE INDEX idx_market_orders_issued ON character_market_orders (character_id, issued DESC);

CREATE TABLE character_contracts (
    character_id          BIGINT      NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    contract_id           BIGINT      NOT NULL,
    kind                  TEXT        NOT NULL,   -- item_exchange | auction | courier | loan
    status                TEXT        NOT NULL,
    availability          TEXT        NOT NULL,
    issuer_id             BIGINT      NOT NULL,
    issuer_corporation_id BIGINT      NOT NULL,
    assignee_id           BIGINT,
    acceptor_id           BIGINT,
    for_corporation       BOOLEAN     NOT NULL DEFAULT FALSE,
    date_issued           TIMESTAMPTZ NOT NULL,
    date_expired          TIMESTAMPTZ,
    date_accepted         TIMESTAMPTZ,
    date_completed        TIMESTAMPTZ,
    price                 FLOAT8,
    reward                FLOAT8,
    collateral            FLOAT8,
    buyout                FLOAT8,
    volume                FLOAT8,
    title                 TEXT,
    start_location_id     BIGINT,
    end_location_id       BIGINT,
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (character_id, contract_id)
);
CREATE INDEX idx_contracts_issued ON character_contracts (character_id, date_issued DESC);

-- Mail headers only. Bodies are fetched from EVE when someone opens a mail, never stored.
CREATE TABLE character_mail (
    character_id  BIGINT      NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    mail_id       BIGINT      NOT NULL,
    from_id       BIGINT,
    subject       TEXT        NOT NULL DEFAULT '',
    timestamp     TIMESTAMPTZ NOT NULL,
    is_read       BOOLEAN,
    labels        INTEGER[]   NOT NULL DEFAULT '{}',
    recipients    JSONB       NOT NULL DEFAULT '[]',   -- [[id, "character" | "corporation" | ...]]
    PRIMARY KEY (character_id, mail_id)
);
CREATE INDEX idx_mail_time ON character_mail (character_id, timestamp DESC);

CREATE TABLE character_notifications (
    character_id    BIGINT      NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    notification_id BIGINT      NOT NULL,
    kind            TEXT        NOT NULL,
    sender_id       BIGINT,
    sender_type     TEXT,
    timestamp       TIMESTAMPTZ NOT NULL,
    is_read         BOOLEAN,
    text            TEXT,
    PRIMARY KEY (character_id, notification_id)
);
CREATE INDEX idx_notifications_time ON character_notifications (character_id, timestamp DESC);

CREATE TABLE character_contacts (
    character_id BIGINT  NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    contact_id   BIGINT  NOT NULL,
    contact_type TEXT    NOT NULL,   -- character | corporation | alliance | faction
    standing     FLOAT8  NOT NULL,
    is_watched   BOOLEAN NOT NULL DEFAULT FALSE,
    is_blocked   BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (character_id, contact_id)
);

-- Standings NPC factions, corporations and agents have towards the character.
CREATE TABLE character_standings (
    character_id BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    from_id      BIGINT NOT NULL,
    from_type    TEXT   NOT NULL,   -- agent | npc_corp | faction
    standing     FLOAT8 NOT NULL,
    PRIMARY KEY (character_id, from_id)
);

-- Which killmails each character was in (kills and losses).
CREATE TABLE character_killmails (
    character_id  BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    killmail_id   BIGINT NOT NULL,
    killmail_hash TEXT   NOT NULL,
    PRIMARY KEY (character_id, killmail_id)
);

-- Killmails themselves are public and never change once made, so they are shared and kept.
CREATE TABLE killmails (
    killmail_id           BIGINT      PRIMARY KEY,
    killmail_time         TIMESTAMPTZ NOT NULL,
    solar_system_id       INTEGER     NOT NULL,
    victim_character_id   BIGINT,
    victim_corporation_id BIGINT,
    victim_alliance_id    BIGINT,
    ship_type_id          INTEGER     NOT NULL,
    attackers             INTEGER     NOT NULL,
    -- Characters on the killmail (victim and attackers), to tell kills from losses.
    attacker_ids          BIGINT[]    NOT NULL DEFAULT '{}',
    final_blow_id         BIGINT,
    -- Ship plus dropped and destroyed items at CCP's average price when read.
    value                 FLOAT8,
    fetched_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_killmails_time ON killmails (killmail_time DESC);
