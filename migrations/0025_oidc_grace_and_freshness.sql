-- One grace retry per rotated refresh token, and the freshness the authorize
-- request demanded, re-checked when the pilot approves consent.

ALTER TABLE oidc_refresh_tokens
    ADD COLUMN grace_used_at TIMESTAMPTZ;

ALTER TABLE oidc_transactions
    ADD COLUMN login_required BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN max_age_secs BIGINT,
    ADD COLUMN min_auth_time TIMESTAMPTZ;
