-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Admin MFA, part 2: the local install account (docs/design/admin-mfa.md). For when EVE
-- sign-in is down or no EVE superadmin can sign in.
--
-- The account is a row in `accounts` with kind 'local', so passkeys, the authenticator app,
-- step-up and the audit log work as they do for EVE accounts. It is always a superadmin and
-- can never hold a character, an ESI token, a Discord link, a State or a group: the checks
-- and triggers below refuse those, so an EVE sign-in can't attach to it.

ALTER TABLE accounts
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'eve' CHECK (kind IN ('eve', 'local'));

ALTER TABLE accounts
    ADD CONSTRAINT accounts_local_shape CHECK (
        kind = 'eve'
        OR (is_superadmin AND discord_id IS NULL AND state_id IS NULL
            AND state_override_id IS NULL AND blacklisted_at IS NULL)
    );

-- The login details. `enabled` is the operator's switch: a disabled account can't sign in and
-- has no sessions. The password is an Argon2id PHC string; recovery codes are separate rows.
CREATE TABLE local_admins (
    account_id     UUID PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    username       TEXT NOT NULL UNIQUE
                   CHECK (username ~ '^[a-z0-9][a-z0-9._-]{2,31}$' AND username <> 'admin'),
    password_hash  TEXT NOT NULL,
    enabled        BOOLEAN NOT NULL DEFAULT FALSE,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    disabled_at    TIMESTAMPTZ
);

-- Ten single-use codes for a lost factor: SHA-256 of a 128-bit random code.
CREATE TABLE local_admin_recovery_codes (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id  UUID NOT NULL REFERENCES local_admins(account_id) ON DELETE CASCADE,
    code_hash   BYTEA NOT NULL UNIQUE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    used_at     TIMESTAMPTZ
);
CREATE INDEX idx_local_admin_recovery_account ON local_admin_recovery_codes (account_id);

-- Failed sign-ins, for the lockout: five per username or twenty per client IP in 15 minutes.
-- The username is stored as typed (lowercased), so unknown names count too.
CREATE TABLE local_admin_failures (
    username   TEXT NOT NULL,
    client_ip  INET,
    failed_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_local_admin_failures_user ON local_admin_failures (username, failed_at);
CREATE INDEX idx_local_admin_failures_ip ON local_admin_failures (client_ip, failed_at);

-- Local sessions live in `sessions` with their own cookie. `recovery` marks a session opened
-- with a recovery code: it can't step up until a new factor is added.
ALTER TABLE sessions
    ADD COLUMN kind TEXT NOT NULL DEFAULT 'eve' CHECK (kind IN ('eve', 'local')),
    ADD COLUMN recovery BOOLEAN NOT NULL DEFAULT FALSE;

-- Refuses rows that would tie a local account to EVE, Discord or a group.
CREATE OR REPLACE FUNCTION refuse_local_account() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM accounts WHERE id = NEW.account_id AND kind = 'local') THEN
        RAISE EXCEPTION 'a local admin account can''t have %', TG_TABLE_NAME
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER characters_not_local BEFORE INSERT OR UPDATE OF account_id ON characters
    FOR EACH ROW EXECUTE FUNCTION refuse_local_account();
CREATE TRIGGER group_memberships_not_local BEFORE INSERT OR UPDATE OF account_id ON group_memberships
    FOR EACH ROW EXECUTE FUNCTION refuse_local_account();
CREATE TRIGGER scope_consents_not_local BEFORE INSERT OR UPDATE OF account_id ON scope_consents
    FOR EACH ROW EXECUTE FUNCTION refuse_local_account();

-- A session's kind must match its account's, so neither cookie can carry the other kind.
CREATE OR REPLACE FUNCTION session_kind_matches() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM accounts WHERE id = NEW.account_id AND kind = NEW.kind) THEN
        RAISE EXCEPTION 'session kind does not match the account'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER sessions_kind_matches BEFORE INSERT OR UPDATE OF account_id, kind ON sessions
    FOR EACH ROW EXECUTE FUNCTION session_kind_matches();
