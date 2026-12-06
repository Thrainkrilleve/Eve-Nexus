-- Permission for the emergency ESI revoke. Nobody is granted it: a superadmin passes
-- every permission check, and an operator can hand this code to a group later.

INSERT INTO permissions (code, description) VALUES
    ('admin.emergency.revoke', 'Revoke ESI grants at CCP, wipe stored refresh tokens, and sign pilots out');
