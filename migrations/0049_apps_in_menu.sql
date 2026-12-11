-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Apps in the menu: where members open an app, and whether it is listed at all.
-- launch_url NULL means the site behind the app's first redirect URI.
ALTER TABLE oidc_clients
    ADD COLUMN launch_url TEXT,
    ADD COLUMN in_menu    BOOLEAN NOT NULL DEFAULT TRUE;
