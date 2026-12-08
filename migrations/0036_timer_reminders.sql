-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Timer board, part 2 (docs/design/timers.md): new timers posted at once, reminder steps and
-- pings chosen per page, and timers read from structure notifications (skyhooks, sovereignty,
-- customs offices, mercenary dens), which EVE's structure list doesn't carry.

ALTER TABLE timers
    DROP CONSTRAINT timers_check,
    DROP CONSTRAINT timers_source_check,
    DROP CONSTRAINT timers_kind_check,
    -- The notification a timer was read from ('notifications' timers).
    ADD COLUMN notification_id BIGINT,
    -- Posted to Discord as a new timer. Existing timers count as posted.
    ADD COLUMN announced_at TIMESTAMPTZ,
    -- The reminder steps already handled, in minutes before the timer (see remind_minutes).
    ADD COLUMN reminded_steps INTEGER[] NOT NULL DEFAULT '{}';

UPDATE timers SET announced_at = created_at;
UPDATE timers SET reminded_steps = '{60}' WHERE reminded_at IS NOT NULL;

ALTER TABLE timers
    ADD CONSTRAINT timers_kind_check CHECK (kind IN
        ('armor', 'hull', 'reinforced', 'anchoring', 'unanchoring', 'sov', 'moon', 'other')),
    ADD CONSTRAINT timers_source_check CHECK (source IN ('manual', 'structures', 'notifications')),
    ADD CONSTRAINT timers_source_ids CHECK (CASE source
        WHEN 'manual' THEN structure_id IS NULL AND notification_id IS NULL
        WHEN 'structures' THEN structure_id IS NOT NULL AND notification_id IS NULL
        ELSE notification_id IS NOT NULL END);

CREATE UNIQUE INDEX idx_timers_notification ON timers (notification_id)
    WHERE source = 'notifications';
DROP INDEX idx_timers_due;
CREATE INDEX idx_timers_ends ON timers (ends_at);

ALTER TABLE timer_webhooks
    -- none, here, everyone, or role:<Discord role ID>.
    ADD COLUMN ping TEXT NOT NULL DEFAULT 'none'
        CHECK (ping ~ '^(none|here|everyone|role:[0-9]{15,21})$'),
    -- Ping on new-timer posts too, not only on reminders.
    ADD COLUMN ping_new BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN announce_new BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN remind_minutes INTEGER[] NOT NULL DEFAULT '{60}'
        CHECK (cardinality(remind_minutes) BETWEEN 1 AND 7
               AND remind_minutes <@ ARRAY[1440, 360, 180, 60, 30, 15, 5]);
