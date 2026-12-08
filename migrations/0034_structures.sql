-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Corporation structures (docs/design/structures.md). A leader connects a character with the
-- Station Manager or Director role; Sovrel reads the corporation's Upwell structures with it,
-- and that character's EVE notifications for attacks, reinforcements and fuel. Alerts go to a
-- Discord webhook set per corporation.

-- One reading character per corporation, like corp_wallet_sources.
CREATE TABLE structure_sources (
    corporation_id       BIGINT PRIMARY KEY,
    character_id         BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    connected_by         UUID REFERENCES accounts(id) ON DELETE SET NULL,
    connected_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The structure list (hourly).
    fetched_at           TIMESTAMPTZ,
    last_error           TEXT,
    error_at             TIMESTAMPTZ,
    -- The character's notifications (every 10 minutes).
    notified_at          TIMESTAMPTZ,
    notify_error         TEXT,
    notify_error_at      TIMESTAMPTZ,
    -- The Discord webhook, sealed with the token vault. All three or none.
    webhook_ciphertext   BYTEA,
    webhook_nonce        BYTEA,
    webhook_key_version  SMALLINT,
    CHECK ((webhook_ciphertext IS NULL) = (webhook_nonce IS NULL)
       AND (webhook_ciphertext IS NULL) = (webhook_key_version IS NULL))
);
CREATE INDEX idx_structure_sources_character ON structure_sources (character_id);

-- What GET /corporations/{id}/structures returned last. A structure missing from a later read
-- is gone (unanchored or destroyed) and its row is deleted.
CREATE TABLE corp_structures (
    structure_id          BIGINT PRIMARY KEY,
    corporation_id        BIGINT NOT NULL REFERENCES structure_sources(corporation_id) ON DELETE CASCADE,
    type_id               INTEGER NOT NULL,
    name                  TEXT,
    system_id             INTEGER NOT NULL,
    state                 TEXT NOT NULL,
    fuel_expires          TIMESTAMPTZ,
    state_timer_start     TIMESTAMPTZ,
    state_timer_end       TIMESTAMPTZ,
    unanchors_at          TIMESTAMPTZ,
    reinforce_hour        SMALLINT,
    next_reinforce_hour   SMALLINT,
    next_reinforce_apply  TIMESTAMPTZ,
    services              JSONB NOT NULL DEFAULT '[]',
    -- The lowest fuel warning already sent, in hours (168, 72 or 24). Cleared on refuel.
    fuel_alerted_hours    SMALLINT,
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_corp_structures_corp ON corp_structures (corporation_id);

-- Structure notifications from the reading character, kept 90 days. Only the kinds Sovrel
-- knows (attacks, reinforcements, fuel, anchoring) are stored; the rest are not.
CREATE TABLE structure_events (
    corporation_id   BIGINT NOT NULL REFERENCES structure_sources(corporation_id) ON DELETE CASCADE,
    notification_id  BIGINT NOT NULL,
    kind             TEXT NOT NULL,
    timestamp        TIMESTAMPTZ NOT NULL,
    structure_id     BIGINT,
    system_id        INTEGER,
    type_id          INTEGER,
    timer_ends       TIMESTAMPTZ,
    details          JSONB NOT NULL DEFAULT '{}',
    -- Sent to Discord, or skipped (too old, no webhook). NULL: still to send.
    posted_at        TIMESTAMPTZ,
    post_error       TEXT,
    PRIMARY KEY (corporation_id, notification_id)
);
CREATE INDEX idx_structure_events_time ON structure_events (corporation_id, timestamp DESC);
CREATE INDEX idx_structure_events_unposted ON structure_events (timestamp) WHERE posted_at IS NULL;
