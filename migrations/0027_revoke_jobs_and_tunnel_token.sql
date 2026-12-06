-- Emergency revoke progress, and stop keeping the Cloudflare connector token.
--
-- The connector token is shown once when a tunnel is created and then lives only in the
-- cloudflared container. The API token is pasted on each change or removal and is not stored.
-- Existing ciphertext is wiped here so a database copy cannot recover either token.

ALTER TABLE tunnel_config
    ALTER COLUMN api_token DROP NOT NULL,
    ALTER COLUMN api_token_nonce DROP NOT NULL,
    ALTER COLUMN connector_token DROP NOT NULL,
    ALTER COLUMN connector_token_nonce DROP NOT NULL;

UPDATE tunnel_config SET
    api_token = NULL,
    api_token_nonce = NULL,
    connector_token = NULL,
    connector_token_nonce = NULL,
    updated_at = NOW();

-- One row per kill-switch or ban revoke. `running` until the background CCP loop finishes
-- or the process restarts (then `interrupted`: the plaintext is already gone, so it cannot
-- be resumed). done/failed are updated as each character is attempted.
CREATE TABLE emergency_revoke_jobs (
    id                  UUID PRIMARY KEY,
    actor_account_id    UUID REFERENCES accounts(id) ON DELETE SET NULL,
    scope_account_id    UUID,
    total               INTEGER NOT NULL,
    done                INTEGER NOT NULL DEFAULT 0,
    failed              INTEGER NOT NULL DEFAULT 0,
    status              TEXT NOT NULL,
    maintenance         BOOLEAN NOT NULL DEFAULT FALSE,
    sessions            BIGINT NOT NULL DEFAULT 0,
    oidc_access         BIGINT NOT NULL DEFAULT 0,
    oidc_refresh        BIGINT NOT NULL DEFAULT 0,
    wiped               BIGINT NOT NULL DEFAULT 0,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at         TIMESTAMPTZ
);

CREATE INDEX emergency_revoke_jobs_created ON emergency_revoke_jobs (created_at DESC);
