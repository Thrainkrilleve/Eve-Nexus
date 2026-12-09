-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Doctrines and fits (docs/design/doctrines.md). A doctrine is posted for one org unit: members
-- of that unit and below see it. Pilots with ops.doctrines.manage manage doctrines for their own
-- units; leaders for the units they lead.

INSERT INTO permissions (code, description) VALUES
    ('ops.doctrines.manage', 'Create and edit doctrines and their fits')
ON CONFLICT (code) DO NOTHING;

CREATE TABLE doctrines (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    unit_id      UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    name         TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    description  TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 2000),
    created_by   UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by   UUID REFERENCES accounts(id) ON DELETE SET NULL,
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_doctrines_unit ON doctrines (unit_id);

CREATE TABLE doctrine_fits (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    doctrine_id   UUID NOT NULL REFERENCES doctrines(id) ON DELETE CASCADE,
    name          TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 100),
    role          TEXT NOT NULL DEFAULT '' CHECK (char_length(role) <= 50),
    ship_type_id  INTEGER NOT NULL,
    eft           TEXT NOT NULL CHECK (char_length(eft) <= 20000),
    -- [{"type_id": 2048, "flag": "LoSlot0", "quantity": 1}, ...], as ESI's fittings use.
    items         JSONB NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_doctrine_fits_doctrine ON doctrine_fits (doctrine_id);
