-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Ship replacement (docs/design/srp.md). A pilot claims one of their own losses for an org unit;
-- that unit's leaders, and members holding ops.srp.approve, approve or reject it and mark it
-- paid. One claim per killmail.

CREATE TABLE srp_requests (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    unit_id          UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    account_id       UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_id     BIGINT NOT NULL,
    killmail_id      BIGINT NOT NULL UNIQUE REFERENCES killmails(killmail_id),
    fleet_id         UUID REFERENCES fleets(id) ON DELETE SET NULL,
    note             TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 500),
    status           TEXT NOT NULL DEFAULT 'pending'
                     CHECK (status IN ('pending', 'approved', 'rejected', 'paid')),
    -- Whole ISK.
    payout           BIGINT CHECK (payout IS NULL OR payout >= 0),
    reason           TEXT NOT NULL DEFAULT '' CHECK (char_length(reason) <= 500),
    decided_by       UUID REFERENCES accounts(id) ON DELETE SET NULL,
    decided_at       TIMESTAMPTZ,
    paid_by          UUID REFERENCES accounts(id) ON DELETE SET NULL,
    paid_at          TIMESTAMPTZ,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (status NOT IN ('approved', 'paid') OR payout IS NOT NULL)
);
CREATE INDEX idx_srp_unit_status ON srp_requests (unit_id, status, created_at DESC);
CREATE INDEX idx_srp_account ON srp_requests (account_id, created_at DESC);
