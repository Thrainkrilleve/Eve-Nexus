-- migrations/0001_core_identity_and_access.sql
-- PostgreSQL 17+ | EVE Nexus Phase 1 Core Schema

CREATE EXTENSION IF NOT EXISTS "pgcrypto";

-- ============================================================================
-- 1. SYSTEM CONFIGURATION (Zero-CLI Web Setup Wizard)
-- ============================================================================
CREATE TABLE system_config (
    key         TEXT PRIMARY KEY,
    value       JSONB NOT NULL,
    is_secret   BOOLEAN NOT NULL DEFAULT FALSE,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ============================================================================
-- 2. PRIORITY-ORDERED STATES & SCOPE PROFILES
-- ============================================================================
CREATE TABLE states (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug            TEXT NOT NULL UNIQUE,          -- e.g., 'member', 'ally', 'applicant', 'guest'
    name            TEXT NOT NULL,
    priority        INTEGER NOT NULL UNIQUE,       -- Higher number wins (e.g., Member=100, Guest=0)
    is_default      BOOLEAN NOT NULL DEFAULT FALSE,
    required_scopes TEXT[] NOT NULL DEFAULT '{}',  -- Unified Scope Profile ("Auth Once")
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TYPE state_rule_entity_type AS ENUM (
    'corporation',
    'alliance',
    'faction',
    'standing_min'
);

CREATE TABLE state_rules (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    state_id        UUID NOT NULL REFERENCES states(id) ON DELETE CASCADE,
    entity_type     state_rule_entity_type NOT NULL,
    entity_id       BIGINT,                        -- EVE Corp/Alliance/Faction ID
    min_standing    REAL,                          -- Used when entity_type = 'standing_min'
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_state_rules_lookup ON state_rules (entity_type, entity_id);

-- ============================================================================
-- 3. ACCOUNTS & MAIN/ALT CHARACTER GRAPH
-- ============================================================================
CREATE TABLE accounts (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    state_id        UUID REFERENCES states(id) ON DELETE SET NULL,
    is_superadmin   BOOLEAN NOT NULL DEFAULT FALSE,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    discord_id      BIGINT UNIQUE,                 -- Linked Discord snowflake
    discord_nick    TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE characters (
    character_id    BIGINT PRIMARY KEY,            -- CCP EVE Character ID (globally unique)
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_name  TEXT NOT NULL,
    owner_hash      TEXT NOT NULL,                 -- Detects character transfers via EVE SSO
    is_main         BOOLEAN NOT NULL DEFAULT FALSE,
    corporation_id  BIGINT NOT NULL,
    alliance_id     BIGINT,
    faction_id      BIGINT,
    security_status REAL,
    last_synced_at  TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Enforce strictly one Main character per account
CREATE UNIQUE INDEX idx_characters_one_main_per_account
    ON characters (account_id)
    WHERE is_main = TRUE;

CREATE INDEX idx_characters_account ON characters (account_id);
CREATE INDEX idx_characters_corp_alliance ON characters (corporation_id, alliance_id);

-- ============================================================================
-- 4. ENVELOPE-ENCRYPTED EVE SSO TOKEN VAULT
-- ============================================================================
CREATE TYPE token_status AS ENUM (
    'valid',
    'missing_scopes',
    'revoked',
    'owner_changed'
);

CREATE TABLE esi_tokens (
    character_id            BIGINT PRIMARY KEY REFERENCES characters(character_id) ON DELETE CASCADE,
    key_version             SMALLINT NOT NULL DEFAULT 1, -- Supports zero-downtime key rotation
    encrypted_refresh_token BYTEA NOT NULL,              -- AES-256-GCM ciphertext
    nonce                   BYTEA NOT NULL,
    granted_scopes          TEXT[] NOT NULL DEFAULT '{}',
    status                  token_status NOT NULL DEFAULT 'valid',
    last_error              TEXT,
    last_refreshed_at       TIMESTAMPTZ,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_esi_tokens_status ON esi_tokens (status);

-- ============================================================================
-- 5. GROUPS, SIGS & SCOPED RBAC PERMISSIONS
-- ============================================================================
CREATE TYPE group_kind AS ENUM (
    'auto',         -- Tied to State, Corp, Alliance, or in-game Corp Roles
    'open',         -- Self-joinable by eligible States
    'requestable',  -- Requires Group Manager approval
    'hidden'        -- Invite-only (BLOPS, Recon, Cap Fleet, Leadership)
);

CREATE TABLE groups (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    slug            TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    kind            group_kind NOT NULL DEFAULT 'requestable',
    discord_role_id BIGINT,
    auto_rule       JSONB,                         -- Optional structured auto-assignment rule
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE group_eligible_states (
    group_id        UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    state_id        UUID NOT NULL REFERENCES states(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, state_id)
);

CREATE TABLE group_memberships (
    group_id        UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    is_manager      BOOLEAN NOT NULL DEFAULT FALSE,
    joined_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (group_id, account_id)
);

CREATE TYPE group_request_status AS ENUM ('pending', 'approved', 'rejected');

CREATE TABLE group_requests (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    group_id        UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    status          group_request_status NOT NULL DEFAULT 'pending',
    note            TEXT,
    reviewed_by     UUID REFERENCES accounts(id) ON DELETE SET NULL,
    reviewed_at     TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Clean, human-readable scoped permissions (e.g., 'hr.audit.view', 'ops.timers.manage')
CREATE TABLE permissions (
    code            TEXT PRIMARY KEY,
    description     TEXT NOT NULL
);

CREATE TABLE state_permissions (
    state_id        UUID NOT NULL REFERENCES states(id) ON DELETE CASCADE,
    permission_code TEXT NOT NULL REFERENCES permissions(code) ON DELETE CASCADE,
    PRIMARY KEY (state_id, permission_code)
);

CREATE TABLE group_permissions (
    group_id        UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    permission_code TEXT NOT NULL REFERENCES permissions(code) ON DELETE CASCADE,
    PRIMARY KEY (group_id, permission_code)
);

-- ============================================================================
-- 6. IMMUTABLE SECURITY AUDIT LOG
-- ============================================================================
CREATE TABLE audit_logs (
    id               BIGSERIAL PRIMARY KEY,
    actor_account_id UUID REFERENCES accounts(id) ON DELETE SET NULL,
    action           TEXT NOT NULL,                -- e.g., 'user.state_changed', 'token.revoked'
    target_type      TEXT NOT NULL,                -- e.g., 'account', 'character', 'group', 'config'
    target_id        TEXT NOT NULL,
    metadata         JSONB NOT NULL DEFAULT '{}',
    client_ip        INET,                         -- Populated strictly from TRUSTED_PROXIES
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX idx_audit_logs_created_at ON audit_logs (created_at DESC);
CREATE INDEX idx_audit_logs_target ON audit_logs (target_type, target_id);
CREATE INDEX idx_audit_logs_actor ON audit_logs (actor_account_id);

-- Seed baseline default Guest state and core RBAC permissions
INSERT INTO states (slug, name, priority, is_default, required_scopes)
VALUES ('guest', 'Guest', 0, TRUE, '{}');

INSERT INTO permissions (code, description) VALUES
    ('hr.audit.view',       'View unified pilot dossiers and alt graphs'),
    ('hr.applications.act', 'Claim, approve, or reject recruitment applications'),
    ('ops.timers.manage',   'Create, edit, and delete structure and sov timers'),
    ('ops.fleets.manage',   'Create fleets, send pings, and record PAP snapshots'),
    ('ops.srp.approve',     'Review, approve, and mark SRP payouts as paid'),
    ('admin.states.manage', 'Configure states, rules, and RBAC permissions'),
    ('admin.oidc.manage',   'Register and manage external OIDC client applications'),
    ('admin.plugins.manage','Register, enable, and monitor out-of-process plugins');
