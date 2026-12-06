-- migrations/0002_sessions_consent_and_pg_queue.sql

-- 1. EXPLICIT OPT-IN SCOPE CONSENT (CCP Tracking Compliance)
CREATE TABLE scope_consents (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id       UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_id     BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    consented_scopes TEXT[] NOT NULL,
    policy_version   TEXT NOT NULL,
    client_ip        INET,
    consented_at     TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_scope_consents_char ON scope_consents (character_id, consented_at DESC);

-- 2. SERVER-SIDE AUTH SESSIONS
CREATE TABLE sessions (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    token_hash      BYTEA NOT NULL UNIQUE,
    expires_at      TIMESTAMPTZ NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_sessions_expires ON sessions (expires_at);

-- 3. POSTGRES-BACKED JOB QUEUE (Replaces NATS until Phase 4 Plugins)
CREATE TYPE job_priority AS ENUM ('critical', 'standard', 'background');

CREATE TABLE background_jobs (
    id              BIGSERIAL PRIMARY KEY,
    queue           TEXT NOT NULL,                 -- e.g., 'esi.character.sync', 'discord.role.sync'
    priority        job_priority NOT NULL DEFAULT 'standard',
    payload         JSONB NOT NULL,
    run_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    attempts        SMALLINT NOT NULL DEFAULT 0,
    max_attempts    SMALLINT NOT NULL DEFAULT 5,
    locked_at       TIMESTAMPTZ,
    last_error      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_background_jobs_poll
    ON background_jobs (priority, run_at)
    WHERE locked_at IS NULL;

-- 4. ESI ETAG (304) CACHE TABLE
CREATE TABLE esi_etag_cache (
    cache_key       TEXT PRIMARY KEY,              -- e.g., 'char:12345:assets:p1'
    etag            TEXT NOT NULL,
    expires_at      TIMESTAMPTZ NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
