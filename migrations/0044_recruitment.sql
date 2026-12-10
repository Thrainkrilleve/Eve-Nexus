-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Recruitment, applications and the HR snapshot (docs/design/recruitment.md).

-- A corporation's public recruiting page. Holding corps can't recruit (checked in code).
CREATE TABLE recruitment_pages (
    org_unit_id        UUID PRIMARY KEY REFERENCES org_units(id) ON DELETE CASCADE,
    is_open            BOOLEAN NOT NULL DEFAULT FALSE,
    headline           TEXT NOT NULL DEFAULT '' CHECK (char_length(headline) <= 120),
    body               TEXT NOT NULL DEFAULT '' CHECK (char_length(body) <= 4000),
    requirements       TEXT NOT NULL DEFAULT '' CHECK (char_length(requirements) <= 4000),
    recruiter_group_id UUID REFERENCES groups(id) ON DELETE SET NULL,
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by         UUID REFERENCES accounts(id) ON DELETE SET NULL
);
CREATE INDEX recruitment_pages_open ON recruitment_pages (is_open) WHERE is_open;

-- Its questions, in order. Saving the page replaces them; applications keep their own copy.
CREATE TABLE recruitment_questions (
    id          BIGSERIAL PRIMARY KEY,
    org_unit_id UUID NOT NULL REFERENCES recruitment_pages(org_unit_id) ON DELETE CASCADE,
    position    INT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('short', 'long', 'choice')),
    prompt      TEXT NOT NULL CHECK (char_length(prompt) BETWEEN 1 AND 300),
    choices     TEXT[] NOT NULL DEFAULT '{}',
    required    BOOLEAN NOT NULL DEFAULT TRUE,
    UNIQUE (org_unit_id, position)
);

CREATE TABLE hr_applications (
    id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    account_id       UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_id     BIGINT NOT NULL,
    org_unit_id      UUID NOT NULL REFERENCES org_units(id) ON DELETE CASCADE,
    -- [{"prompt": ..., "kind": ..., "answer": ...}], as asked.
    answers          JSONB NOT NULL DEFAULT '[]',
    -- Categories (scopes.rs keys) the account didn't share when it applied.
    missing          TEXT[] NOT NULL DEFAULT '{}',
    status           TEXT NOT NULL DEFAULT 'new'
                     CHECK (status IN ('new', 'claimed', 'approved', 'rejected', 'withdrawn')),
    claimed_by       UUID REFERENCES accounts(id) ON DELETE SET NULL,
    decided_by       UUID REFERENCES accounts(id) ON DELETE SET NULL,
    note             TEXT NOT NULL DEFAULT '' CHECK (char_length(note) <= 4000),
    submitted_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    decided_at       TIMESTAMPTZ,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
-- One open application per account and corporation.
CREATE UNIQUE INDEX hr_applications_one_open ON hr_applications (account_id, org_unit_id)
    WHERE status IN ('new', 'claimed');
CREATE INDEX hr_applications_unit ON hr_applications (org_unit_id, submitted_at DESC);
CREATE INDEX hr_applications_account ON hr_applications (account_id);

-- What a category held when a pilot who applied switched it off. Kept for leaders until the
-- background-check retention runs out; the stored rows themselves are deleted as before.
CREATE TABLE hr_snapshots (
    id           BIGSERIAL PRIMARY KEY,
    account_id   UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    character_id BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    category     TEXT NOT NULL,
    -- {"tables": [{"title", "columns", "rows", "truncated"}]}
    data         JSONB NOT NULL,
    captured_at  TIMESTAMPTZ,
    frozen_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (character_id, category)
);
CREATE INDEX hr_snapshots_account ON hr_snapshots (account_id);
CREATE INDEX hr_snapshots_frozen ON hr_snapshots (frozen_at);
