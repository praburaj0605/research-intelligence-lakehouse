-- AM-5.3 / TD-079: guests are external collaborators. Access always ends
-- (mandatory expiry), the role is collaborator or read-only, and a guest sees
-- only the projects they were added to, never the organisation-wide ones.
ALTER TABLE memberships ADD COLUMN is_guest boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT memberships_guest_limits CHECK (NOT is_guest OR
        (valid_until IS NOT NULL AND NOT is_owner AND role IN ('collaborator', 'read_only')));
ALTER TABLE invitations ADD COLUMN as_guest boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT invitations_guest_limits CHECK (NOT as_guest OR
        (grant_valid_until IS NOT NULL AND NOT as_owner AND role IN ('collaborator', 'read_only')));

CREATE FUNCTION app_is_guest() RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT coalesce((SELECT is_guest FROM memberships
                     WHERE tenant_id = app_tenant_id() AND user_id = app_user_id()), false)
$$;
ALTER FUNCTION app_is_guest() OWNER TO rdl_policy;
GRANT EXECUTE ON FUNCTION app_is_guest() TO rdl_app, rdl_worker;

DROP POLICY projects_tenant ON projects;
CREATE POLICY projects_tenant ON projects
    USING (tenant_id = app_tenant_id() AND ((visibility = 'tenant' AND NOT app_is_guest()) OR app_project_member(id)))
    WITH CHECK (tenant_id = app_tenant_id());

CREATE OR REPLACE FUNCTION app_project_visible(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT NOT EXISTS (SELECT 1 FROM projects WHERE id = p AND tenant_id = app_tenant_id()
                       AND NOT ((visibility = 'tenant' AND NOT app_is_guest()) OR app_project_member(p)))
$$;

CREATE OR REPLACE FUNCTION app_project_writable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        (pr.visibility = 'tenant' AND NOT app_is_guest())
        OR EXISTS (SELECT 1 FROM project_members m WHERE m.tenant_id = pr.tenant_id AND m.project_id = p
                     AND m.user_id = app_user_id() AND m.role <> 'read_only')
        OR EXISTS (SELECT 1 FROM team_grants g JOIN team_members tm
                     ON tm.tenant_id = g.tenant_id AND tm.team_id = g.team_id
                   JOIN memberships ms ON ms.tenant_id = tm.tenant_id AND ms.user_id = tm.user_id
                   WHERE g.tenant_id = pr.tenant_id AND g.project_id = p AND tm.user_id = app_user_id()
                     AND g.role <> 'read_only' AND ms.role NOT IN ('read_only', 'auditor'))
        OR EXISTS (SELECT 1 FROM memberships ms WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role = 'tenant_admin')))
$$;

CREATE OR REPLACE FUNCTION app_project_manageable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        (pr.visibility = 'tenant' AND NOT app_is_guest())
        OR EXISTS (SELECT 1 FROM project_members m WHERE m.tenant_id = pr.tenant_id AND m.project_id = pr.id
                     AND m.user_id = app_user_id() AND m.role = 'project_owner')
        OR EXISTS (SELECT 1 FROM memberships ms WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role = 'tenant_admin')))
$$;
