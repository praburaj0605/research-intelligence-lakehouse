-- US-10.4: institutional SSO role mapping (TD-033). A tenant maps identity
-- provider groups (or verified email domains) to roles; on sign-in matching
-- users join or have their role updated, and users who no longer match are
-- removed. Only memberships the mapping created (source 'sso') are changed;
-- manual and invited memberships are left alone.
CREATE TABLE tenant_sso (
    tenant_id     uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    enabled       boolean NOT NULL DEFAULT false,
    -- Claim holding the user's groups; dots descend into objects (e.g. realm_access.roles).
    group_claim   text NOT NULL DEFAULT 'groups' CHECK (group_claim ~ '^[A-Za-z0-9_:/.-]{1,100}$'),
    -- [{"group": "...", "role": "..."}]
    group_roles   jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(group_roles) = 'array' AND jsonb_array_length(group_roles) <= 100),
    email_domains text[] NOT NULL DEFAULT '{}' CHECK (cardinality(email_domains) <= 50),
    domain_role   text CHECK (domain_role IN ('workspace_owner', 'project_owner', 'researcher', 'collaborator', 'data_steward', 'auditor', 'read_only')),
    deprovision   boolean NOT NULL DEFAULT true,
    updated_by    uuid REFERENCES users (id),
    updated_at    timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE tenant_sso ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenant_sso FORCE  ROW LEVEL SECURITY;
CREATE POLICY tenant_sso_tenant ON tenant_sso
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON tenant_sso TO rdl_app;

ALTER TABLE memberships ADD COLUMN source text NOT NULL DEFAULT 'manual' CHECK (source IN ('manual', 'invitation', 'sso'));
GRANT DELETE ON memberships TO rdl_app;

-- Enabled mappings across tenants, read at sign-in before the user belongs
-- to them. Runs as rdl_policy; returns only mapping configuration.
CREATE FUNCTION app_sso_configs() RETURNS TABLE (tenant_id uuid, group_claim text, group_roles jsonb, email_domains text[], domain_role text, deprovision boolean)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT tenant_id, group_claim, group_roles, email_domains, domain_role, deprovision FROM tenant_sso WHERE enabled
$$;
GRANT SELECT ON tenant_sso TO rdl_policy;
ALTER FUNCTION app_sso_configs() OWNER TO rdl_policy;
