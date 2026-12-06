-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Manual group membership and a per-account State override.
-- Precedence lives in crates/core-api/src/groups.rs and docs/wiki/Operations.md.
--
-- Group: a manual add, including "add anyway", stays through a move from one
-- member State to another. It is removed when the pilot falls from a member
-- State to a non-member State (Guest, Blue, or any State with no corporation
-- or alliance rule). That removal is audited with reason 'left organization'.
-- An automatic membership is removed when the State stops being eligible.
-- A manual remove writes a block so a later open join or approval cannot put
-- them back; the next manual add deletes that block.
--
-- State: while state_override_id is set and the expiry is null or still in
-- the future, affiliation re-check keeps that State. If affiliation itself
-- is a non-member State, a non-member override is cleared early. An override
-- that forces a member State is kept and flagged in the audit log. Clearing
-- the override, or letting it expire, returns the account to automatic
-- evaluation.

ALTER TABLE group_memberships
    ADD COLUMN source TEXT NOT NULL DEFAULT 'automatic'
        CHECK (source IN ('automatic', 'manual')),
    ADD COLUMN added_by UUID REFERENCES accounts(id) ON DELETE SET NULL;

CREATE TABLE group_membership_blocks (
    group_id    UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    blocked_by  UUID REFERENCES accounts(id) ON DELETE SET NULL,
    blocked_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (group_id, account_id)
);

ALTER TABLE accounts
    ADD COLUMN state_override_id UUID REFERENCES states(id) ON DELETE SET NULL,
    ADD COLUMN state_override_reason TEXT,
    ADD COLUMN state_override_by UUID REFERENCES accounts(id) ON DELETE SET NULL,
    ADD COLUMN state_override_at TIMESTAMPTZ,
    ADD COLUMN state_override_until TIMESTAMPTZ;

CREATE INDEX idx_accounts_state ON accounts (state_id);

INSERT INTO permissions (code, description) VALUES
    ('groups.members.manage', 'Add and remove group members by hand'),
    ('states.members.manage', 'Force or clear a pilot''s State');
