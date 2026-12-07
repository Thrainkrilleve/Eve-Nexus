-- Built-in Cloudflare Tunnel (Admin → Tunnel). One row at most.
--
-- Sovrel creates the tunnel, its public hostname and the DNS record through the Cloudflare API,
-- then runs cloudflared itself. Both tokens are sealed with the vault key (AES-GCM, bound to
-- their purpose), like ESI refresh tokens.
CREATE TABLE tunnel_config (
    id                    BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
    hostname              TEXT NOT NULL,
    account_id            TEXT NOT NULL,
    zone_id               TEXT NOT NULL,
    zone_name             TEXT NOT NULL,
    tunnel_id             TEXT NOT NULL,
    tunnel_name           TEXT NOT NULL,
    dns_record_id         TEXT,
    key_version           SMALLINT NOT NULL,
    api_token             BYTEA NOT NULL,
    api_token_nonce       BYTEA NOT NULL,
    connector_token       BYTEA NOT NULL,
    connector_token_nonce BYTEA NOT NULL,
    enabled               BOOLEAN NOT NULL DEFAULT TRUE,
    created_by            UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
