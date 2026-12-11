-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Custom menus (docs/design/custom-menu.md). The org's default layout lives in system_config
-- under 'org.menu_layout'; a pilot's own layout, when they made one, is here.
CREATE TABLE account_menu_layouts (
    account_id  UUID PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    layout      JSONB NOT NULL,
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
