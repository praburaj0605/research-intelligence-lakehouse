-- Tenancy foundation: users, tenants, memberships, workspaces, projects.
-- Isolation is enforced twice: every repository query filters by tenant, and
-- row-level security (FORCE'd, so it applies to the table owner too) denies
-- any row whose tenant does not match the transaction's app.tenant_id.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'rdl_app') THEN
        CREATE ROLE rdl_app NOLOGIN NOBYPASSRLS;
    END IF;
END
$$;

CREATE FUNCTION app_tenant_id() RETURNS uuid
    LANGUAGE sql STABLE
    AS $$ SELECT nullif(current_setting('app.tenant_id', true), '')::uuid $$;

CREATE FUNCTION app_user_id() RETURNS uuid
    LANGUAGE sql STABLE
    AS $$ SELECT nullif(current_setting('app.user_id', true), '')::uuid $$;

CREATE TABLE users (
    id           uuid PRIMARY KEY,
    subject      text NOT NULL UNIQUE,          -- OIDC "sub" claim
    email        text,
    display_name text,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_email_lower ON users (lower(email)) WHERE email IS NOT NULL;

CREATE TABLE tenants (
    id         uuid PRIMARY KEY,
    kind       text NOT NULL CHECK (kind IN ('personal', 'organization')),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    created_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now()
);
-- One personal tenant per user; makes first-login provisioning idempotent.
CREATE UNIQUE INDEX tenants_one_personal_per_user ON tenants (created_by) WHERE kind = 'personal';

CREATE TABLE memberships (
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    user_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role       text NOT NULL CHECK (role IN ('tenant_admin', 'workspace_owner', 'project_owner',
                   'researcher', 'collaborator', 'data_steward', 'auditor', 'read_only')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, user_id)
);
CREATE INDEX memberships_user ON memberships (user_id);

CREATE TABLE workspaces (
    id         uuid PRIMARY KEY,
    tenant_id  uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    created_by uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, name),
    UNIQUE (tenant_id, id)
);

CREATE TABLE projects (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL,
    workspace_id uuid NOT NULL,
    title        text NOT NULL CHECK (length(title) BETWEEN 1 AND 300),
    description  text NOT NULL DEFAULT '',
    domain       text NOT NULL DEFAULT '',
    questions    text[] NOT NULL DEFAULT '{}',
    tags         text[] NOT NULL DEFAULT '{}',
    created_by   uuid NOT NULL REFERENCES users (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    -- Composite FK: a project can only live in a workspace of its own tenant.
    FOREIGN KEY (tenant_id, workspace_id) REFERENCES workspaces (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX projects_tenant_workspace ON projects (tenant_id, workspace_id);

-- Row-level security -------------------------------------------------------
ALTER TABLE tenants     ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenants     FORCE  ROW LEVEL SECURITY;
ALTER TABLE memberships ENABLE ROW LEVEL SECURITY;
ALTER TABLE memberships FORCE  ROW LEVEL SECURITY;
ALTER TABLE workspaces  ENABLE ROW LEVEL SECURITY;
ALTER TABLE workspaces  FORCE  ROW LEVEL SECURITY;
ALTER TABLE projects    ENABLE ROW LEVEL SECURITY;
ALTER TABLE projects    FORCE  ROW LEVEL SECURITY;

-- A user sees their own memberships across tenants (to list "my tenants"),
-- and all memberships of the tenant currently in scope.
CREATE POLICY memberships_visibility ON memberships
    USING (tenant_id = app_tenant_id() OR user_id = app_user_id())
    WITH CHECK (tenant_id = app_tenant_id());

CREATE POLICY tenants_visibility ON tenants
    USING (id = app_tenant_id()
           OR id IN (SELECT m.tenant_id FROM memberships m WHERE m.user_id = app_user_id()))
    WITH CHECK (id = app_tenant_id());

CREATE POLICY workspaces_tenant ON workspaces
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id());

CREATE POLICY projects_tenant ON projects
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT, UPDATE ON users, tenants, memberships, workspaces, projects TO rdl_app;
GRANT DELETE ON memberships, workspaces, projects TO rdl_app;
GRANT EXECUTE ON FUNCTION app_tenant_id(), app_user_id() TO rdl_app;
