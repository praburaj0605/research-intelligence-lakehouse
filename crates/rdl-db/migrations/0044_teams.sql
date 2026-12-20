-- AM-3 / TD-074: teams. A team is a named set of organisation members that is
-- granted access to projects in one step. Each team has exactly one source:
-- `local` (managed here) or `idp` (membership mirrors a group claim from the
-- identity provider and is read-only here). Which sources an organisation
-- allows is `tenants.team_source`. A team grant never exceeds the member's
-- organisation role: read-only and auditor members stay read-only.
ALTER TABLE tenants ADD COLUMN team_source text NOT NULL DEFAULT 'both'
    CHECK (team_source IN ('idp', 'local', 'both'));

CREATE TABLE teams (
    tenant_id      uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    id             uuid NOT NULL DEFAULT gen_random_uuid(),
    name           text NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    source         text NOT NULL CHECK (source IN ('local', 'idp')),
    external_group text,
    created_by     uuid NOT NULL REFERENCES users (id),
    created_at     timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, id),
    CHECK ((source = 'idp') = (external_group IS NOT NULL AND length(external_group) BETWEEN 1 AND 200))
);
CREATE UNIQUE INDEX teams_name ON teams (tenant_id, lower(name));
CREATE UNIQUE INDEX teams_group ON teams (tenant_id, external_group) WHERE external_group IS NOT NULL;

CREATE TABLE team_members (
    tenant_id  uuid NOT NULL,
    team_id    uuid NOT NULL,
    user_id    uuid NOT NULL,
    source     text NOT NULL CHECK (source IN ('manual', 'idp')),
    added_by   uuid REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, team_id, user_id),
    FOREIGN KEY (tenant_id, team_id) REFERENCES teams (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, user_id) REFERENCES memberships (tenant_id, user_id) ON DELETE CASCADE
);
CREATE INDEX team_members_user ON team_members (tenant_id, user_id);

CREATE TABLE team_grants (
    tenant_id  uuid NOT NULL,
    team_id    uuid NOT NULL,
    project_id uuid NOT NULL,
    role       text NOT NULL CHECK (role IN ('researcher', 'collaborator', 'read_only')),
    granted_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, team_id, project_id),
    FOREIGN KEY (tenant_id, team_id) REFERENCES teams (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX team_grants_project ON team_grants (tenant_id, project_id);

DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['teams', 'team_members', 'team_grants'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO rdl_app', t);
    EXECUTE format('GRANT SELECT ON %I TO rdl_policy', t);
  END LOOP;
END $$;
CREATE POLICY teams_tenant ON teams USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY team_members_tenant ON team_members USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
-- A grant on a project can be written by whoever can manage that project.
CREATE POLICY team_grants_tenant ON team_grants
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id() AND app_project_manageable(project_id));
GRANT SELECT ON tenants TO rdl_policy;
GRANT SELECT, UPDATE (team_source) ON tenants TO rdl_app;

-- Project access now includes teams: seeing a restricted project, and (unless
-- the member's organisation role is read-only or auditor) changing it when the
-- grant is more than read-only.
CREATE OR REPLACE FUNCTION app_project_member(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM project_members m
                   WHERE m.tenant_id = app_tenant_id() AND m.project_id = p AND m.user_id = app_user_id())
        OR EXISTS (SELECT 1 FROM team_grants g JOIN team_members tm
                     ON tm.tenant_id = g.tenant_id AND tm.team_id = g.team_id
                   WHERE g.tenant_id = app_tenant_id() AND g.project_id = p AND tm.user_id = app_user_id())
        OR EXISTS (SELECT 1 FROM memberships ms
                   WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role IN ('tenant_admin', 'data_steward'))
$$;

CREATE OR REPLACE FUNCTION app_project_writable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        pr.visibility = 'tenant'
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
ALTER FUNCTION app_project_member(uuid) OWNER TO rdl_policy;
ALTER FUNCTION app_project_writable(uuid) OWNER TO rdl_policy;
