-- Admin → Users and the audit log viewer.

INSERT INTO permissions (code, description) VALUES
    ('admin.users.view',   'See every account: characters, State, groups, tokens and history'),
    ('admin.users.manage', 'Change an account: main character, groups, State re-check, sign-outs'),
    ('admin.audit.view',   'Read the audit log');

-- An account's history includes entries about it filed under another target (a group it joined,
-- a character page someone opened).
CREATE INDEX idx_audit_logs_meta_account ON audit_logs ((metadata->>'account_id'))
    WHERE metadata ? 'account_id';
CREATE INDEX idx_audit_logs_meta_owner ON audit_logs ((metadata->>'owner_account_id'))
    WHERE metadata ? 'owner_account_id';
CREATE INDEX idx_audit_logs_action ON audit_logs (action, id DESC);

-- When the account last signed in. Kept on the account, so ending its sessions doesn't erase it.
ALTER TABLE accounts ADD COLUMN last_login_at TIMESTAMPTZ;
UPDATE accounts a SET last_login_at = (SELECT MAX(created_at) FROM sessions s WHERE s.account_id = a.id);

CREATE INDEX idx_sessions_account ON sessions (account_id);
