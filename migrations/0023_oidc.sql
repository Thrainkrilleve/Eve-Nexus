-- Cut-down OpenID Provider: registered clients, consent, one-time codes, tokens, signing keys.
-- A client with no row in oidc_client_rules allows nobody except superadmins (fail closed).

CREATE TABLE oidc_clients (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    client_id       TEXT NOT NULL UNIQUE,
    name            TEXT NOT NULL,
    kind            TEXT NOT NULL CHECK (kind IN ('confidential', 'public')),
    -- Argon2id PHC string. Null for public clients. Never the secret itself.
    secret_hash     TEXT,
    redirect_uris   TEXT[] NOT NULL,
    allowed_scopes  TEXT[] NOT NULL,
    allow_refresh   BOOLEAN NOT NULL DEFAULT FALSE,
    enabled         BOOLEAN NOT NULL DEFAULT TRUE,
    created_by      UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT oidc_clients_secret_shape CHECK (
        (kind = 'public' AND secret_hash IS NULL)
        OR (kind = 'confidential' AND secret_hash IS NOT NULL)
    ),
    CONSTRAINT oidc_clients_redirects CHECK (cardinality(redirect_uris) BETWEEN 1 AND 10),
    CONSTRAINT oidc_clients_scopes CHECK (cardinality(allowed_scopes) >= 1)
);

CREATE TABLE oidc_client_rules (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    client_id   UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    state_id    UUID REFERENCES states(id) ON DELETE CASCADE,
    group_id    UUID REFERENCES groups(id) ON DELETE CASCADE,
    CONSTRAINT oidc_client_rules_one CHECK (
        (state_id IS NOT NULL AND group_id IS NULL)
        OR (state_id IS NULL AND group_id IS NOT NULL)
    )
);

CREATE UNIQUE INDEX oidc_client_rules_state
    ON oidc_client_rules (client_id, state_id) WHERE state_id IS NOT NULL;
CREATE UNIQUE INDEX oidc_client_rules_group
    ON oidc_client_rules (client_id, group_id) WHERE group_id IS NOT NULL;

-- Scopes the account has agreed to release to this client. Deleting the row revokes consent.
CREATE TABLE oidc_grants (
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    client_id   UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    scopes      TEXT[] NOT NULL,
    granted_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (account_id, client_id)
);

-- In-progress authorize request, while the pilot signs in or reads the consent screen.
CREATE TABLE oidc_transactions (
    id                      UUID PRIMARY KEY,
    client_id               UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id              UUID REFERENCES accounts(id) ON DELETE CASCADE,
    redirect_uri            TEXT NOT NULL,
    scopes                  TEXT[] NOT NULL,
    state                   TEXT NOT NULL DEFAULT '',
    nonce                   TEXT NOT NULL DEFAULT '',
    code_challenge          TEXT NOT NULL,
    prompt_consent          BOOLEAN NOT NULL DEFAULT FALSE,
    expires_at              TIMESTAMPTZ NOT NULL,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX oidc_transactions_expires ON oidc_transactions (expires_at);

-- SHA-256 of the raw code. Single use: used_at is set on the first presentation, success or not.
CREATE TABLE oidc_auth_codes (
    code_hash       BYTEA PRIMARY KEY,
    client_id       UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id      UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    redirect_uri    TEXT NOT NULL,
    scopes          TEXT[] NOT NULL,
    nonce           TEXT NOT NULL DEFAULT '',
    code_challenge  TEXT NOT NULL,
    expires_at      TIMESTAMPTZ NOT NULL,
    used_at         TIMESTAMPTZ,
    -- Set when tokens are issued, so a second presentation can revoke that family.
    family_id       UUID,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE oidc_refresh_tokens (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    family_id   UUID NOT NULL,
    token_hash  BYTEA NOT NULL UNIQUE,
    client_id   UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    scopes      TEXT[] NOT NULL,
    expires_at  TIMESTAMPTZ NOT NULL,
    rotated_at  TIMESTAMPTZ,
    revoked_at  TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX oidc_refresh_family ON oidc_refresh_tokens (family_id);

-- Opaque bearer tokens. Userinfo and revocation look them up by SHA-256; nothing else stores the raw value.
CREATE TABLE oidc_access_tokens (
    token_hash  BYTEA PRIMARY KEY,
    client_id   UUID NOT NULL REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    scopes      TEXT[] NOT NULL,
    family_id   UUID,
    expires_at  TIMESTAMPTZ NOT NULL,
    revoked_at  TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX oidc_access_family ON oidc_access_tokens (family_id);

-- ES256 signing keys. The private key is PKCS#8 DER sealed with the vault master key.
-- retired_at set: no longer signs. publish_until: stay in JWKS until tokens from this key expire.
CREATE TABLE oidc_signing_keys (
    kid             TEXT PRIMARY KEY,
    public_jwk      JSONB NOT NULL,
    key_version     SMALLINT NOT NULL,
    ciphertext      BYTEA NOT NULL,
    nonce           BYTEA NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    retired_at      TIMESTAMPTZ,
    publish_until   TIMESTAMPTZ
);

CREATE UNIQUE INDEX oidc_signing_keys_one_active
    ON oidc_signing_keys ((TRUE))
    WHERE retired_at IS NULL;

-- Confirm step for RP-initiated logout. The browser must POST; a cross-site GET cannot finish it.
CREATE TABLE oidc_logout_requests (
    id                          UUID PRIMARY KEY,
    client_id                   UUID REFERENCES oidc_clients(id) ON DELETE CASCADE,
    account_id                  UUID,
    post_logout_redirect_uri    TEXT,
    state                       TEXT NOT NULL DEFAULT '',
    expires_at                  TIMESTAMPTZ NOT NULL,
    created_at                  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
