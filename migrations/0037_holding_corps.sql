-- SPDX-FileCopyrightText: 2026 Thrainkrilleve
-- SPDX-License-Identifier: AGPL-3.0-only

-- Holding corporations (docs/design/holding-corps.md): a corporation outside the alliance that
-- a member corporation keeps for structures, assets or ISK. Its page hangs under that
-- corporation's page only. Leaders of that corporation (and of the holding corp itself, and
-- superadmins) lead it; alliance and coalition leaders don't, and their roll-ups leave it out.
-- Being in a holding corp gives no membership: pilots belong where their main is.

ALTER TABLE org_units
    ADD COLUMN is_holding BOOLEAN NOT NULL DEFAULT FALSE,
    ADD CONSTRAINT org_units_holding_shape
        CHECK (NOT is_holding OR (kind = 'corporation' AND parent_id IS NOT NULL));

CREATE INDEX org_units_holdings ON org_units (parent_id) WHERE is_holding;

-- Same as 0009, but a holding corp is never the unit a main belongs to.
CREATE OR REPLACE FUNCTION org_base_unit(p_corp BIGINT, p_alliance BIGINT) RETURNS UUID
LANGUAGE sql STABLE AS $$
    SELECT u.id
    FROM org_units u LEFT JOIN org_units p ON p.id = u.parent_id
    WHERE NOT u.is_holding
      AND ((u.kind = 'corporation' AND u.eve_id = p_corp
            AND (u.parent_id IS NULL OR (p.kind = 'alliance' AND p.eve_id = p_alliance)))
           OR (u.kind = 'alliance' AND u.eve_id = p_alliance))
    ORDER BY (u.kind = 'corporation') DESC
    LIMIT 1
$$;
