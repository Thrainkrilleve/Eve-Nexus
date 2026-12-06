-- migrations/0003_sde_tables.sql

CREATE TABLE sde_meta (
    id              SMALLINT PRIMARY KEY CHECK (id = 1),
    checksum        TEXT NOT NULL,
    source_url      TEXT NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE sde_groups (
    group_id        INTEGER PRIMARY KEY,
    category_id     INTEGER NOT NULL,
    name            TEXT NOT NULL,
    published       BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE TABLE sde_types (
    type_id         INTEGER PRIMARY KEY,
    group_id        INTEGER NOT NULL,
    name            TEXT NOT NULL,
    volume          DOUBLE PRECISION,
    published       BOOLEAN NOT NULL DEFAULT TRUE
);

CREATE INDEX idx_sde_types_group ON sde_types (group_id);
CREATE INDEX idx_sde_types_name ON sde_types (name);

CREATE TABLE sde_solar_systems (
    solar_system_id  INTEGER PRIMARY KEY,
    constellation_id INTEGER NOT NULL,
    region_id        INTEGER NOT NULL,
    name             TEXT NOT NULL,
    security         REAL NOT NULL
);

CREATE INDEX idx_sde_systems_name ON sde_solar_systems (name);
