-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Admin MFA, part 1: second factors for EVE accounts and step-up on sessions.
-- See docs/design/admin-mfa.md. The local install account comes in a later migration.

-- Passkeys and security keys. `passkey` is webauthn-rs's credential record: the public key,
-- sign count and flags. The private key never leaves the authenticator.
CREATE TABLE mfa_webauthn_credentials (
    id             UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id     UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    credential_id  BYTEA NOT NULL UNIQUE,
    passkey        JSONB NOT NULL,
    name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 64),
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_used_at   TIMESTAMPTZ
);
CREATE INDEX idx_mfa_webauthn_account ON mfa_webauthn_credentials (account_id);

-- One authenticator-app secret per account, sealed with the token vault
-- (associated data `mfa_totp:{account_id}`). `confirmed_at` is NULL until a correct code.
-- `last_step` is the last accepted 30-second step, so a code is accepted once.
CREATE TABLE mfa_totp (
    account_id        UUID PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    key_version       SMALLINT NOT NULL,
    encrypted_secret  BYTEA NOT NULL,
    nonce             BYTEA NOT NULL,
    confirmed_at      TIMESTAMPTZ,
    last_step         BIGINT NOT NULL DEFAULT 0,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- WebAuthn ceremony state: single use, five minutes, bound to the session that started it.
CREATE TABLE mfa_challenges (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    session_id  UUID NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL CHECK (kind IN ('register', 'authenticate')),
    state       JSONB NOT NULL,
    expires_at  TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_mfa_challenges_expires ON mfa_challenges (expires_at);

-- Failed codes and assertions, for the lockout (five in 15 minutes). In the database so a
-- restart does not clear it.
CREATE TABLE mfa_failures (
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    failed_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_mfa_failures_account ON mfa_failures (account_id, failed_at);

-- When this session last proved a second factor, and which kind. Dangerous actions need
-- one within the last five minutes.
ALTER TABLE sessions
    ADD COLUMN mfa_at TIMESTAMPTZ,
    ADD COLUMN mfa_method TEXT CHECK (mfa_method IN ('webauthn', 'totp'));
