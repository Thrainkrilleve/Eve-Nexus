-- migrations/0008_consent_withdrawal.sql
-- Pilots can withdraw consent for sensitive (audit) scopes. Consent rows are kept as the record
-- of what was agreed and when; withdrawal is stamped on them rather than deleting them.
ALTER TABLE scope_consents
    ADD COLUMN withdrawn_at TIMESTAMPTZ,
    ADD COLUMN withdrawn_ip INET;

CREATE INDEX idx_scope_consents_active
    ON scope_consents (character_id)
    WHERE withdrawn_at IS NULL;
