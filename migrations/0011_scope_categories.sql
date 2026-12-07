-- migrations/0011_scope_categories.sql
-- Automatic tokens: pilots grant every scope the org asks for once (after one disclosure
-- screen), then switch categories off per character. See crates/core-api/src/scopes.rs.

-- What CCP actually granted, separate from what Sovrel may use. `granted_scopes` stays the set
-- Sovrel uses (everything else reads it): CCP's grant minus the character's restricted categories.
ALTER TABLE esi_tokens ADD COLUMN ccp_scopes TEXT[] NOT NULL DEFAULT '{}';
UPDATE esi_tokens SET ccp_scopes = granted_scopes;

-- Categories a pilot switched off for one character. The row is the record (when, from where);
-- deleting it switches the category back on.
CREATE TABLE scope_restrictions (
    character_id    BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    category        TEXT NOT NULL,
    restricted_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    client_ip       INET,
    PRIMARY KEY (character_id, category)
);
