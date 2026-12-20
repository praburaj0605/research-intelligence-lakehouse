-- AM-3.4 / TD-087: workspace owners. An organisation admin names people who
-- manage one workspace: they manage the member lists and team grants of every
-- project in it, and can see those projects even when restricted. They do not
-- gain write access to content, any organisation-wide power, or other
-- workspaces. Guests and read-only or auditor members cannot be owners.
CREATE TABLE workspace_owners (
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    user_id      uuid NOT NULL,
    added_by     uuid NOT NULL REFERENCES users (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, workspace_id, user_id),
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, user_id) REFERENCES memberships (tenant_id, user_id) ON DELETE CASCADE
);
CREATE INDEX workspace_owners_user ON workspace_owners (tenant_id, user_id);
ALTER TABLE workspace_owners ENABLE ROW LEVEL SECURITY;
ALTER TABLE workspace_owners FORCE ROW LEVEL SECURITY;
GRANT SELECT, INSERT, UPDATE, DELETE ON workspace_owners TO rdl_app;
GRANT SELECT ON workspace_owners TO rdl_policy;
CREATE POLICY workspace_owners_tenant ON workspace_owners
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());

-- The current user owns the workspace of project `p` (and is still allowed to).
CREATE FUNCTION app_workspace_owner_of(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr
                   JOIN workspace_owners wo ON wo.tenant_id = pr.tenant_id AND wo.workspace_id = pr.workspace_id
                   JOIN memberships ms ON ms.tenant_id = wo.tenant_id AND ms.user_id = wo.user_id
                   WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND wo.user_id = app_user_id()
                     AND ms.role NOT IN ('read_only', 'auditor') AND NOT app_is_guest())
$$;
ALTER FUNCTION app_workspace_owner_of(uuid) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_workspace_owner_of(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_workspace_owner_of(uuid) TO rdl_app, rdl_worker;

-- Managing a project's members and seeing it: workspace owners join the list.
CREATE OR REPLACE FUNCTION app_project_manageable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        (pr.visibility = 'tenant' AND NOT app_is_guest())
        OR EXISTS (SELECT 1 FROM project_members m WHERE m.tenant_id = pr.tenant_id AND m.project_id = pr.id
                     AND m.user_id = app_user_id() AND m.role = 'project_owner')
        OR app_workspace_owner_of(pr.id)
        OR EXISTS (SELECT 1 FROM memberships ms WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role = 'tenant_admin')))
$$;
CREATE OR REPLACE FUNCTION app_project_member(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM project_members m
                   WHERE m.tenant_id = app_tenant_id() AND m.project_id = p AND m.user_id = app_user_id())
        OR EXISTS (SELECT 1 FROM team_grants g JOIN team_members tm
                     ON tm.tenant_id = g.tenant_id AND tm.team_id = g.team_id
                   WHERE g.tenant_id = app_tenant_id() AND g.project_id = p AND tm.user_id = app_user_id())
        OR app_workspace_owner_of(p)
        OR EXISTS (SELECT 1 FROM memberships ms
                   WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role IN ('tenant_admin', 'data_steward'))
$$;
ALTER FUNCTION app_project_manageable(uuid) OWNER TO rdl_policy;
ALTER FUNCTION app_project_member(uuid) OWNER TO rdl_policy;
GRANT SELECT ON projects, project_members, memberships, team_grants, team_members TO rdl_policy;

SELECT grant_eraser_on_tenant_tables();
