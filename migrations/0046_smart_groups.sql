-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Smart groups: membership that follows rules. See docs/design/smart-groups.md.
--
-- groups.auto_rule (since 0001) holds the rule tree; NULL means no rules. A group of kind
-- 'auto' is filled by its rules; open, requestable and hidden groups with rules are
-- "checked": joining needs the rules to pass, and failing them later removes the member.
-- Manual members stay whatever the rules say.

ALTER TABLE groups
    ADD COLUMN grace_days SMALLINT NOT NULL DEFAULT 0 CHECK (grace_days BETWEEN 0 AND 30),
    ADD COLUMN rules_checked_at TIMESTAMPTZ;

-- A member who stopped passing the rules, kept until expires_at.
CREATE TABLE group_rule_grace (
    group_id    UUID NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    failed_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at  TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (group_id, account_id)
);
CREATE INDEX idx_group_rule_grace_account ON group_rule_grace (account_id);
