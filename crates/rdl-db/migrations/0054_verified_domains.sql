-- AM-2.5 / TD-086: an organisation may only route sign-ins by an email domain
-- it has proved it controls (a DNS TXT record). One verified owner per domain.
CREATE TABLE tenant_domains (
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    domain      text NOT NULL CHECK (domain = lower(domain) AND domain ~ '^[a-z0-9.-]+\.[a-z0-9-]+$' AND length(domain) <= 253),
    token       text NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    verified_at timestamptz,
    PRIMARY KEY (tenant_id, domain)
);
CREATE UNIQUE INDEX tenant_domains_verified ON tenant_domains (domain) WHERE verified_at IS NOT NULL;
ALTER TABLE tenant_domains ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenant_domains FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_domains_tenant ON tenant_domains
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON tenant_domains TO rdl_app;
GRANT SELECT ON tenant_domains TO rdl_policy;
SELECT grant_eraser_on_tenant_tables();

-- Sign-in only ever sees the verified domains of a mapping.
CREATE OR REPLACE FUNCTION app_sso_configs() RETURNS TABLE (tenant_id uuid, group_claim text, group_roles jsonb, email_domains text[], domain_role text, deprovision boolean)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT s.tenant_id, s.group_claim, s.group_roles,
           ARRAY(SELECT d FROM unnest(s.email_domains) d
                  WHERE EXISTS (SELECT 1 FROM tenant_domains td
                                 WHERE td.tenant_id = s.tenant_id AND td.domain = d AND td.verified_at IS NOT NULL)),
           s.domain_role, s.deprovision
      FROM tenant_sso s WHERE s.enabled
$$;
