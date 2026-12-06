-- migrations/0010_home_posts.sql
-- Updates on each org unit's home page. Leaders of the unit, or of any unit above it, write
-- them; everyone who can see the unit reads them. Bodies are Markdown, rendered by the web app
-- without raw HTML.

CREATE TABLE home_posts (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    org_unit_id         UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    author_account_id   UUID REFERENCES accounts(id) ON DELETE SET NULL,
    author_character_id BIGINT,                     -- the author's main when posting (kept for display)
    title               TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 120),
    body                TEXT NOT NULL CHECK (char_length(body) <= 20000),
    pinned              BOOLEAN NOT NULL DEFAULT FALSE,
    edited_by           UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_home_posts_feed ON home_posts (org_unit_id, pinned DESC, created_at DESC);

ALTER TABLE org_units ADD CONSTRAINT org_units_about_length CHECK (char_length(about) <= 4000);
