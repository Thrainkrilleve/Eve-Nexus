-- Open and requestable groups are joined without an admin, so they must not carry permissions.
DELETE FROM group_permissions gp
USING groups g
WHERE gp.group_id = g.id AND g.kind IN ('open', 'requestable');

-- When an install creates a non-owner role named nexus_app (see the installation guide),
-- grant it use of the tables but not ownership. The role cannot disable the audit trigger
-- or change the schema. Installs that use one role for everything skip this.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'nexus_app') THEN
        GRANT USAGE ON SCHEMA public TO nexus_app;
        GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO nexus_app;
        GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO nexus_app;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public
            GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO nexus_app;
        ALTER DEFAULT PRIVILEGES IN SCHEMA public
            GRANT USAGE, SELECT ON SEQUENCES TO nexus_app;
    END IF;
END $$;
