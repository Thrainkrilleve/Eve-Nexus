-- migrations/0006_sync_jobs.sql
-- Support tables and indexes for the periodic sync jobs (token refresh, affiliation re-sync,
-- contacts sync).

-- Contact-list sync status per owner (the corp / alliance a `standing_min` rule names).
-- Kept separately from contact_standings because an owner can legitimately have no contacts.
CREATE TABLE contact_sync_status (
    owner_id            BIGINT PRIMARY KEY,
    owner_kind          TEXT CHECK (owner_kind IN ('corporation', 'alliance')),
    source_character_id BIGINT,                     -- whose token read the list
    attempted_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    synced_at           TIMESTAMPTZ,                -- last success
    contact_count       INTEGER,
    last_error          TEXT
);

-- Token refresh sweep: usable tokens, oldest refresh first.
CREATE INDEX idx_esi_tokens_refresh_due
    ON esi_tokens (last_refreshed_at NULLS FIRST)
    WHERE status IN ('valid', 'missing_scopes');

-- Affiliation sweep: oldest sync first.
CREATE INDEX idx_characters_last_synced
    ON characters (last_synced_at NULLS FIRST);

-- Contacts sync: find a character in the owner corp / alliance.
CREATE INDEX idx_characters_alliance ON characters (alliance_id) WHERE alliance_id IS NOT NULL;

-- Scheduler: "is a job for this queue already pending?"
CREATE INDEX idx_background_jobs_queue_open
    ON background_jobs (queue)
    WHERE failed_at IS NULL;
