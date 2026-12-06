-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- One row per install per UTC day. No IP address, headers or location are stored.
CREATE TABLE IF NOT EXISTS reports (
    install_id         TEXT    NOT NULL,
    day                TEXT    NOT NULL,  -- YYYY-MM-DD (UTC)
    version            TEXT    NOT NULL,
    server_errors      INTEGER NOT NULL,
    job_failures       INTEGER NOT NULL,
    jobs_dead_lettered INTEGER NOT NULL,
    received_at        TEXT    NOT NULL,  -- ISO 8601 (UTC)
    PRIMARY KEY (install_id, day)
);

CREATE INDEX IF NOT EXISTS reports_day ON reports (day);
