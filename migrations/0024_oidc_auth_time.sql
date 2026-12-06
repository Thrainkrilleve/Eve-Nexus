-- When the pilot last authenticated, so ID tokens can carry auth_time and max_age / prompt=login
-- can require a fresh EVE sign-in. Existing rows use the migration time, which only makes
-- already-open sessions look newly authenticated until they sign in again.

ALTER TABLE sessions
    ADD COLUMN authenticated_at TIMESTAMPTZ NOT NULL DEFAULT NOW();

ALTER TABLE oidc_auth_codes
    ADD COLUMN auth_time TIMESTAMPTZ NOT NULL DEFAULT NOW();

ALTER TABLE oidc_refresh_tokens
    ADD COLUMN auth_time TIMESTAMPTZ NOT NULL DEFAULT NOW();
