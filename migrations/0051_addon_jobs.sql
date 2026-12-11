-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Add-ons, slice 3: background jobs on a schedule (docs/design/addons.md). One row per job in
-- the add-on's addon.toml, kept in step with it on install and update.

CREATE TABLE addon_jobs (
    addon_id        UUID NOT NULL REFERENCES addons(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    every_secs      INTEGER NOT NULL CHECK (every_secs >= 60),
    next_run_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- Set while a run is under way: no second run starts before it passes. A run that dies
    -- with Sovrel is retried once it has.
    running_until   TIMESTAMPTZ,
    last_run_at     TIMESTAMPTZ,
    last_ok_at      TIMESTAMPTZ,
    last_error      TEXT,
    -- Errors in a row. Five pause the job until an admin resumes it.
    failures        INTEGER NOT NULL DEFAULT 0,
    paused          BOOLEAN NOT NULL DEFAULT FALSE,
    PRIMARY KEY (addon_id, name)
);
CREATE INDEX addon_jobs_due ON addon_jobs (next_run_at) WHERE NOT paused;
