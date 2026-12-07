-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Run one with: npx wrangler d1 execute sovrel-telemetry --remote --command "<query>"

-- Active installs in the last 7 and 30 days.
SELECT
    COUNT(DISTINCT CASE WHEN day >= date('now', '-7 days') THEN install_id END)  AS active_7d,
    COUNT(DISTINCT CASE WHEN day >= date('now', '-30 days') THEN install_id END) AS active_30d
FROM reports;

-- Versions in use (each install's latest report in the last 30 days).
SELECT version, COUNT(*) AS installs
FROM reports r
WHERE day = (SELECT MAX(day) FROM reports WHERE install_id = r.install_id)
  AND day >= date('now', '-30 days')
GROUP BY version
ORDER BY installs DESC;

-- Installs reporting errors in the last 7 days.
SELECT install_id, version,
       SUM(server_errors) AS server_errors,
       SUM(job_failures) AS job_failures,
       SUM(jobs_dead_lettered) AS jobs_dead_lettered
FROM reports
WHERE day >= date('now', '-7 days')
GROUP BY install_id, version
HAVING SUM(server_errors) + SUM(job_failures) + SUM(jobs_dead_lettered) > 0
ORDER BY server_errors DESC, job_failures DESC;

-- Delete reports older than a year (the Worker also does this daily).
DELETE FROM reports WHERE day < date('now', '-365 days');
