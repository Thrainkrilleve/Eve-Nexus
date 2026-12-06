-- migrations/0007_discord.sql
-- Discord sync: linked Discord users on accounts, a Discord role per State, and sync status.

-- accounts.discord_id (UNIQUE) and accounts.discord_nick exist since 0001.
ALTER TABLE accounts
    ADD COLUMN discord_username   TEXT,
    ADD COLUMN discord_avatar     TEXT,          -- avatar hash, for cdn.discordapp.com
    ADD COLUMN discord_linked_at  TIMESTAMPTZ,
    ADD COLUMN discord_synced_at  TIMESTAMPTZ,   -- last successful role sync
    ADD COLUMN discord_in_guild   BOOLEAN,       -- NULL until the first sync
    ADD COLUMN discord_sync_error TEXT;

-- Role given to every pilot in the State (groups.discord_role_id exists since 0001).
ALTER TABLE states ADD COLUMN discord_role_id BIGINT;

CREATE INDEX idx_accounts_discord_sync
    ON accounts (discord_synced_at NULLS FIRST)
    WHERE discord_id IS NOT NULL;

-- Roles that were managed until an admin unmapped them (State/group deleted, or its role
-- changed). The sync strips them from members; a row is deleted once every linked account has
-- been synced since it was retired.
CREATE TABLE discord_retired_roles (
    role_id     BIGINT PRIMARY KEY,
    retired_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
