-- ESI scopes come from the categories enabled on Admin → Organisation, and from each
-- pilot's per-category switch. States no longer carry their own required scopes.
-- Tokens previously flagged only because a State asked for a scope are valid again.
-- Revoked and owner-changed tokens are left as they are. The missing_scopes status
-- stays in the enum so existing rows and code can still name it.

UPDATE esi_tokens
   SET status = 'valid', updated_at = NOW()
 WHERE status = 'missing_scopes';

ALTER TABLE states DROP COLUMN required_scopes;
