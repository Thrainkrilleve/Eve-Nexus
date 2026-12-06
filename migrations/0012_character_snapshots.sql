-- migrations/0012_character_snapshots.sql
-- What the character page shows, one row per character and section (public, skills, location,
-- wallet, assets, contracts, mail, killmails, contacts). Only summaries are kept (counts,
-- totals, the latest few items), not full copies of the pilot's data. A section's row is
-- deleted as soon as its scopes are no longer usable (category switched off, token lost).

CREATE TABLE character_snapshots (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    section         TEXT NOT NULL,
    data            JSONB,
    fetched_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    error           TEXT,
    PRIMARY KEY (character_id, section)
);

CREATE INDEX idx_character_snapshots_due ON character_snapshots (section, fetched_at);
