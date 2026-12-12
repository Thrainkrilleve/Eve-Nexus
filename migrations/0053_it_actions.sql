-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- The IT page's actions (docs/design/it-operations.md). Reading the page stays
-- admin.system.view; each action has its own code so it can be handed out alone.
INSERT INTO permissions (code, description) VALUES
    ('it.retry_job', 'Retry a background job that failed on the IT page'),
    ('it.trigger_sde_import', 'Check for and import new EVE static data now'),
    ('it.trigger_discord_sync', 'Re-check every linked pilot''s Discord roles now'),
    ('it.maintenance_mode', 'Turn maintenance mode on or off from the IT page');
