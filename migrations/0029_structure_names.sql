-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Player-structure names. ESI GET /universe/structures/{id}/ needs the character's token
-- and returns 403 when that character cannot dock. A successful name is stored once
-- (character_id 0) and reused. A 403 is stored for that character so the next page does
-- not ask ESI again until the row ages out. Stations stay in eve_entity_names.

CREATE TABLE structure_name_cache (
    structure_id    BIGINT NOT NULL,
    -- 0: a name anyone may show, or a structure ESI said does not exist.
    -- A character id: that character's token was denied (not on the structure ACL).
    character_id    BIGINT NOT NULL,
    name            TEXT,
    solar_system_id INTEGER,
    denied          BOOLEAN NOT NULL,
    resolved_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (structure_id, character_id),
    CONSTRAINT structure_name_cache_shape CHECK (
        (denied AND name IS NULL) OR (NOT denied AND name IS NOT NULL)
    )
);
