-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Scope model (docs/design/scope-model.md): a pilot's answer when asked for a category.
-- Only declines are stored. A grant is what the token holds, and switching a category off
-- stays in scope_restrictions. A decline stands until the pilot changes it or grants it.
CREATE TABLE scope_answers (
    character_id  BIGINT NOT NULL REFERENCES characters(character_id) ON DELETE CASCADE,
    category      TEXT NOT NULL,
    answer        TEXT NOT NULL CHECK (answer IN ('declined')),
    answered_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (character_id, category)
);
