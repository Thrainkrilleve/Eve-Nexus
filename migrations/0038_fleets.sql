-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Fleets and PAPs (docs/design/fleets.md). A fleet is posted for one org unit, like a timer:
-- members of that unit and below see it; leaders of it or above see who was there. A PAP
-- records that a character was in a fleet, read from EVE (the FC's fleet) or claimed through
-- a PAP link. Both are kept a year.

CREATE TABLE fleets (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    unit_id          UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    name             TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    kind             TEXT NOT NULL CHECK (kind IN
                         ('cta', 'stratop', 'roam', 'home_defense', 'mining', 'training', 'other')),
    doctrine         TEXT NOT NULL DEFAULT '' CHECK (char_length(doctrine) <= 100),
    -- The character whose EVE fleet is tracked. Must belong to the creator's account.
    fc_character_id  BIGINT REFERENCES characters(character_id) ON DELETE SET NULL,
    created_by       UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    started_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    ended_at         TIMESTAMPTZ,
    -- Tracking with EVE: read the FC's fleet every sweep until this time.
    tracking_until   TIMESTAMPTZ,
    esi_fleet_id     BIGINT,
    tracked_at       TIMESTAMPTZ,
    track_error      TEXT,
    -- The PAP link: SHA-256 of the code in the URL, and when it stops working.
    link_hash        BYTEA UNIQUE,
    link_expires_at  TIMESTAMPTZ,
    CHECK ((link_hash IS NULL) = (link_expires_at IS NULL))
);
CREATE INDEX idx_fleets_unit_started ON fleets (unit_id, started_at DESC);
CREATE INDEX idx_fleets_tracking ON fleets (tracking_until) WHERE tracking_until IS NOT NULL;

CREATE TABLE fleet_paps (
    fleet_id         UUID NOT NULL REFERENCES fleets(id) ON DELETE CASCADE,
    -- Not a foreign key: characters in an EVE fleet that aren't registered get a PAP too.
    character_id     BIGINT NOT NULL,
    ship_type_id     INTEGER,
    solar_system_id  INTEGER,
    source           TEXT NOT NULL CHECK (source IN ('esi', 'link', 'manual')),
    recorded_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    recorded_by      UUID REFERENCES accounts(id) ON DELETE SET NULL,
    PRIMARY KEY (fleet_id, character_id)
);
CREATE INDEX idx_fleet_paps_character ON fleet_paps (character_id, recorded_at DESC);
