-- migrations/0005_name_resolution.sql
-- Static names from CCP's SDE (categories, regions, constellations, factions) plus a cache for
-- dynamic names that only ESI knows (characters, corporations, alliances, NPC stations).

CREATE TABLE sde_categories (
    category_id     INTEGER PRIMARY KEY,
    name            TEXT NOT NULL,
    published       BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE sde_regions (
    region_id       INTEGER PRIMARY KEY,
    name            TEXT NOT NULL
);

CREATE TABLE sde_constellations (
    constellation_id INTEGER PRIMARY KEY,
    region_id        INTEGER NOT NULL,
    name             TEXT NOT NULL
);

CREATE TABLE sde_factions (
    faction_id      INTEGER PRIMARY KEY,
    name            TEXT NOT NULL
);

-- Names resolved through ESI POST /universe/names. `category` is ESI's category
-- (character, corporation, alliance, station, ...). IDs ESI rejected are cached as
-- 'unresolvable' with a NULL name so they are not retried on every request.
CREATE TABLE eve_entity_names (
    id              BIGINT PRIMARY KEY,
    category        TEXT NOT NULL,
    name            TEXT,
    resolved_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT eve_entity_names_shape CHECK ((category = 'unresolvable') = (name IS NULL))
);

-- Existing installs imported the SDE without the new tables. Forget the recorded release so
-- the next sync re-imports everything in one transaction.
DELETE FROM sde_meta;
