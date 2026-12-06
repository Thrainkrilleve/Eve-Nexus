-- migrations/0009_org_tree.sql
-- One install serves a whole coalition: coalition › alliances › corporations, each with its own
-- page. See docs/design/coalition-structure.md.
--
-- Membership is not stored: it follows each account's main character (org_base_unit below).
-- Leadership is not stored either: org_unit_leaders derives it from in-game roles (CEO,
-- directors, the alliance's executor corp) and from each unit's leadership group.

CREATE TABLE org_units (
    id                  UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    kind                TEXT NOT NULL CHECK (kind IN ('coalition', 'alliance', 'corporation')),
    parent_id           UUID REFERENCES org_units(id) ON DELETE CASCADE,
    eve_id              BIGINT,                         -- alliance / corporation ID; NULL for the coalition
    name                TEXT NOT NULL,
    slug                TEXT NOT NULL UNIQUE,           -- coalition | alliance-<id> | corp-<id>
    about               TEXT NOT NULL DEFAULT '',
    leader_group_id     UUID REFERENCES groups(id) ON DELETE SET NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT org_units_eve_id CHECK ((kind = 'coalition') = (eve_id IS NULL)),
    CONSTRAINT org_units_coalition_is_root CHECK (kind <> 'coalition' OR parent_id IS NULL),
    CONSTRAINT org_units_not_own_parent CHECK (parent_id IS DISTINCT FROM id)
);

-- Exactly one root: the coalition, or the alliance / corporation of a single-org install.
CREATE UNIQUE INDEX org_units_one_root ON org_units ((TRUE)) WHERE parent_id IS NULL;
CREATE UNIQUE INDEX org_units_eve ON org_units (kind, eve_id);
CREATE INDEX org_units_parent ON org_units (parent_id);
-- A leadership group leads one unit.
CREATE UNIQUE INDEX org_units_leader_group ON org_units (leader_group_id) WHERE leader_group_id IS NOT NULL;

-- Public ESI data the leadership rules need, refreshed hourly by the org sync.
CREATE TABLE eve_corporation_info (
    corporation_id      BIGINT PRIMARY KEY,
    name                TEXT NOT NULL,
    ceo_id              BIGINT,
    alliance_id         BIGINT,
    member_count        INTEGER,
    synced_at           TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE eve_alliance_info (
    alliance_id             BIGINT PRIMARY KEY,
    name                    TEXT NOT NULL,
    executor_corporation_id BIGINT,
    synced_at               TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- In-game corporation roles, read with esi-characters.read_corporation_roles.v1.
CREATE TABLE character_corp_roles (
    character_id        BIGINT PRIMARY KEY REFERENCES characters(character_id) ON DELETE CASCADE,
    corporation_id      BIGINT NOT NULL,                -- the corp the roles were read in
    roles               TEXT[] NOT NULL DEFAULT '{}',
    synced_at           TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

INSERT INTO permissions (code, description) VALUES
    ('admin.org.manage', 'Set up the coalition, its member alliances and leadership groups');

-- The unit an account belongs to, from its main's corporation and alliance: the corporation's
-- unit if it sits under the main's alliance (or is the root), otherwise the alliance's unit.
-- NULL when the main is outside the org.
CREATE FUNCTION org_base_unit(p_corp BIGINT, p_alliance BIGINT) RETURNS UUID
LANGUAGE sql STABLE AS $$
    SELECT u.id
    FROM org_units u LEFT JOIN org_units p ON p.id = u.parent_id
    WHERE (u.kind = 'corporation' AND u.eve_id = p_corp
           AND (u.parent_id IS NULL OR (p.kind = 'alliance' AND p.eve_id = p_alliance)))
       OR (u.kind = 'alliance' AND u.eve_id = p_alliance)
    ORDER BY (u.kind = 'corporation') DESC
    LIMIT 1
$$;

-- The unit and every unit above it; depth 0 is the unit itself.
CREATE FUNCTION org_ancestors(p_unit UUID) RETURNS TABLE (id UUID, depth INT)
LANGUAGE sql STABLE AS $$
    WITH RECURSIVE up AS (
        SELECT u.id, u.parent_id, 0 AS depth FROM org_units u WHERE u.id = p_unit
        UNION ALL
        SELECT u.id, u.parent_id, up.depth + 1
        FROM org_units u JOIN up ON u.id = up.parent_id
        WHERE up.depth < 8
    )
    SELECT up.id, up.depth FROM up
$$;

-- Who leads each unit, and why. Recomputed on every read, so leaving the corp or losing a
-- role ends leadership as soon as the affiliation / roles sync notices.
--   ceo / director:                  of the unit's corporation (characters currently in it)
--   executor_ceo / executor_director: of the alliance's executor corporation
--   group:                           members of the unit's leadership group
-- Director roles older than 26 hours (token gone or scope withdrawn) no longer count.
CREATE VIEW org_unit_leaders AS
WITH corp_leaders AS (
    SELECT c.account_id, c.character_id, c.corporation_id, 'ceo'::text AS source
    FROM characters c
    JOIN eve_corporation_info i ON i.corporation_id = c.corporation_id AND i.ceo_id = c.character_id
    UNION
    SELECT c.account_id, c.character_id, c.corporation_id, 'director'
    FROM characters c
    JOIN character_corp_roles r ON r.character_id = c.character_id AND r.corporation_id = c.corporation_id
    WHERE 'Director' = ANY (r.roles) AND r.synced_at > NOW() - INTERVAL '26 hours'
)
SELECT u.id AS org_unit_id, l.account_id, l.character_id, l.source
FROM org_units u
JOIN corp_leaders l ON u.kind = 'corporation' AND l.corporation_id = u.eve_id
UNION ALL
SELECT u.id, l.account_id, l.character_id, 'executor_' || l.source
FROM org_units u
JOIN eve_alliance_info a ON u.kind = 'alliance' AND a.alliance_id = u.eve_id
JOIN corp_leaders l ON l.corporation_id = a.executor_corporation_id
UNION ALL
SELECT u.id, gm.account_id, NULL::bigint, 'group'
FROM org_units u
JOIN group_memberships gm ON gm.group_id = u.leader_group_id;
