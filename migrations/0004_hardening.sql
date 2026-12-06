-- migrations/0004_hardening.sql
-- Fixes from the Phase 1 code review. New migration (rather than edits to 0001-0003) so
-- databases that already applied earlier migrations keep valid SQLx checksums.

-- ============================================================================
-- 1. JOB QUEUE: dead-letter state + stale-lock recovery
-- ============================================================================
-- Exhausted jobs used to keep locked_at set forever, indistinguishable from in-flight jobs.
ALTER TABLE background_jobs ADD COLUMN failed_at TIMESTAMPTZ;

DROP INDEX IF EXISTS idx_background_jobs_poll;
CREATE INDEX idx_background_jobs_poll
    ON background_jobs (priority, run_at)
    WHERE locked_at IS NULL AND failed_at IS NULL;

-- Supports release_stale_locks() scanning for expired leases.
CREATE INDEX idx_background_jobs_locked
    ON background_jobs (locked_at)
    WHERE locked_at IS NOT NULL AND failed_at IS NULL;

-- ============================================================================
-- 2. SDE: track CCP's JSONL release id instead of the retired S3 checksum
-- ============================================================================
ALTER TABLE sde_meta RENAME COLUMN checksum TO release;
ALTER TABLE sde_meta ADD COLUMN build_number BIGINT;

-- ============================================================================
-- 3. STATES: exactly one default, well-formed rules
-- ============================================================================
CREATE UNIQUE INDEX idx_states_single_default ON states (is_default) WHERE is_default;

-- corporation / alliance / faction rules match the main character's affiliation by entity_id.
-- standing_min rules: entity_id is the corp/alliance whose contact list is consulted, and the
-- main's corp, alliance, or character must hold a standing >= min_standing on that list.
ALTER TABLE state_rules ADD CONSTRAINT state_rules_shape CHECK (
    entity_id IS NOT NULL AND (
        (entity_type IN ('corporation', 'alliance', 'faction') AND min_standing IS NULL)
        -- IS NOT NULL is required: a CHECK that evaluates to NULL counts as passing.
        OR (entity_type = 'standing_min' AND min_standing IS NOT NULL AND min_standing BETWEEN -10 AND 10)
    )
);

-- Contact standings set by an owner corp/alliance, populated by the ESI contacts sync job.
CREATE TABLE contact_standings (
    owner_id      BIGINT NOT NULL,       -- corp/alliance that set the standing
    contact_id    BIGINT NOT NULL,       -- character / corporation / alliance / faction
    contact_type  TEXT   NOT NULL CHECK (contact_type IN ('character', 'corporation', 'alliance', 'faction')),
    standing      REAL   NOT NULL CHECK (standing BETWEEN -10 AND 10),
    synced_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (owner_id, contact_id)
);

-- ============================================================================
-- 4. GROUPS: at most one pending request per (group, account)
-- ============================================================================
CREATE UNIQUE INDEX idx_group_requests_one_pending
    ON group_requests (group_id, account_id)
    WHERE status = 'pending';

-- ============================================================================
-- 5. AUDIT LOG: actually immutable
-- ============================================================================
-- Rows may only be inserted. The single permitted UPDATE is the FK's ON DELETE SET NULL
-- clearing actor_account_id when an account is deleted; every other column must be unchanged.
CREATE FUNCTION audit_logs_block_mutation() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'UPDATE'
       AND NEW.actor_account_id IS NULL
       AND OLD.actor_account_id IS NOT NULL
       AND (NEW.id, NEW.action, NEW.target_type, NEW.target_id, NEW.metadata, NEW.client_ip, NEW.created_at)
           IS NOT DISTINCT FROM
           (OLD.id, OLD.action, OLD.target_type, OLD.target_id, OLD.metadata, OLD.client_ip, OLD.created_at)
    THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'audit_logs is append-only (% rejected)', TG_OP;
END;
$$;

CREATE TRIGGER audit_logs_immutable_rows
    BEFORE UPDATE OR DELETE ON audit_logs
    FOR EACH ROW EXECUTE FUNCTION audit_logs_block_mutation();

CREATE TRIGGER audit_logs_no_truncate
    BEFORE TRUNCATE ON audit_logs
    FOR EACH STATEMENT EXECUTE FUNCTION audit_logs_block_mutation();

-- ============================================================================
-- 6. SYSTEM CONFIG: secrets must be stored encrypted, never as plaintext JSONB
-- ============================================================================
-- Secret values are sealed with the token vault (AES-256-GCM, AAD = 'system_config:<key>').
ALTER TABLE system_config
    ADD COLUMN secret_ciphertext  BYTEA,
    ADD COLUMN secret_nonce       BYTEA,
    ADD COLUMN secret_key_version SMALLINT,
    ADD CONSTRAINT system_config_secret_encrypted CHECK (
        (is_secret AND value = 'null'::jsonb
            AND secret_ciphertext IS NOT NULL AND secret_nonce IS NOT NULL AND secret_key_version IS NOT NULL)
        OR (NOT is_secret
            AND secret_ciphertext IS NULL AND secret_nonce IS NULL AND secret_key_version IS NULL)
    );

-- ============================================================================
-- 7. TOKEN VAULT: ciphertexts are now bound to their character_id (AES-GCM AAD)
-- ============================================================================
-- Tokens sealed before this migration cannot be opened with the new AAD, so ask the pilot to
-- re-authenticate rather than failing silently in the ESI engine.
UPDATE esi_tokens
SET status = 'revoked',
    last_error = 'Re-authentication required: token vault format upgraded',
    updated_at = NOW();

-- ============================================================================
-- 8. RBAC: permission gating edge diagnostics (/api/v1/admin/health)
-- ============================================================================
INSERT INTO permissions (code, description) VALUES
    ('admin.system.view', 'View system health, edge diagnostics, and telemetry');
