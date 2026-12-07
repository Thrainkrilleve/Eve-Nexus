-- Idle timeout for sessions. Absolute expiry stays expires_at (14 days from sign-in).
ALTER TABLE sessions
    ADD COLUMN last_seen_at TIMESTAMPTZ NOT NULL DEFAULT NOW();

CREATE INDEX idx_sessions_last_seen ON sessions (last_seen_at);

-- A second copy of each audit row. The app role may insert (the trigger does) but
-- cannot change or delete the copy. DEFAULT PRIVILEGES from 0021 would grant those
-- too, so they are revoked when the role exists.
CREATE TABLE audit_log_copies (
    LIKE audit_logs INCLUDING ALL
);

CREATE OR REPLACE FUNCTION copy_audit_log() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO audit_log_copies
    SELECT NEW.*;
    RETURN NEW;
END;
$$;

CREATE TRIGGER audit_logs_copy
    AFTER INSERT ON audit_logs
    FOR EACH ROW EXECUTE FUNCTION copy_audit_log();

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'sovrel_app') THEN
        REVOKE UPDATE, DELETE ON audit_log_copies FROM sovrel_app;
        GRANT INSERT ON audit_log_copies TO sovrel_app;
    END IF;
END $$;
