-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Timer board (docs/design/timers.md). Each timer is posted for one org unit, its reach: members
-- of that unit and of every unit under it see it, and so do leaders above it. Pilots with
-- ops.timers.manage add timers for their own units; leaders add them for the units they lead.
-- Our own structures' reinforcement, anchoring and unanchoring timers are added from the
-- structure list. A Discord reminder goes to the reach's webhook an hour before each timer.

CREATE TABLE timers (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    unit_id         UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL CHECK (kind IN
                        ('armor', 'hull', 'anchoring', 'unanchoring', 'sov', 'moon', 'other')),
    -- Whose structure: ours to defend, theirs to attack, or someone else's fight.
    side            TEXT NOT NULL CHECK (side IN ('friendly', 'hostile', 'third_party')),
    system_id       INTEGER NOT NULL,
    structure_type  TEXT,
    structure_name  TEXT,
    owner           TEXT,
    notes           TEXT NOT NULL DEFAULT '',
    ends_at         TIMESTAMPTZ NOT NULL,
    -- 'structures': read from corp_structures (structure_id set), kept in step by the sweep.
    source          TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'structures')),
    structure_id    BIGINT,
    created_by      UUID REFERENCES accounts(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by      UUID REFERENCES accounts(id) ON DELETE SET NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- The Discord reminder: sent, or skipped (no webhook). NULL: still to send.
    reminded_at     TIMESTAMPTZ,
    remind_error    TEXT,
    CHECK ((source = 'structures') = (structure_id IS NOT NULL)),
    CHECK (char_length(notes) <= 1000)
);
CREATE INDEX idx_timers_unit_ends ON timers (unit_id, ends_at);
CREATE INDEX idx_timers_due ON timers (ends_at) WHERE reminded_at IS NULL;
CREATE UNIQUE INDEX idx_timers_structure ON timers (structure_id, kind, ends_at)
    WHERE source = 'structures';

-- One Discord webhook per unit, sealed with the token vault like the structure alert webhooks.
CREATE TABLE timer_webhooks (
    unit_id      UUID PRIMARY KEY REFERENCES org_units(id) ON DELETE CASCADE,
    ciphertext   BYTEA NOT NULL,
    nonce        BYTEA NOT NULL,
    key_version  SMALLINT NOT NULL,
    set_by       UUID REFERENCES accounts(id) ON DELETE SET NULL,
    set_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
