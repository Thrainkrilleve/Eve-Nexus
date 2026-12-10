-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only
--
-- Alliance Auth import (docs/design/aa-import.md): uploaded export files, and what each AA row
-- became in Sovrel so a later export adds what is new instead of duplicating.

CREATE TABLE import_files (
    id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    source       TEXT NOT NULL DEFAULT 'allianceauth' CHECK (source IN ('allianceauth')),
    -- The export's header line: AA version, counts, exported and skipped apps.
    header       JSONB NOT NULL,
    -- The file as uploaded (gzip). Deleted once applied or discarded.
    file         BYTEA,
    status       TEXT NOT NULL DEFAULT 'uploaded' CHECK (status IN ('uploaded', 'applied', 'discarded')),
    uploaded_by  UUID REFERENCES accounts(id) ON DELETE SET NULL,
    uploaded_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    decided_by   UUID REFERENCES accounts(id) ON DELETE SET NULL,
    decided_at   TIMESTAMPTZ,
    -- What applying did: counts and anything left out.
    report       JSONB
);

CREATE TABLE import_links (
    source     TEXT NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('user', 'state', 'group')),
    source_id  BIGINT NOT NULL,
    target_id  UUID NOT NULL,
    import_id  UUID REFERENCES import_files(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (source, kind, source_id)
);
CREATE INDEX import_links_target ON import_links (target_id);
