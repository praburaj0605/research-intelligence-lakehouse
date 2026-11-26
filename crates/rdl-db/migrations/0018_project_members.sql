-- ID-005 / US-3.5: project-level membership. A project is visible to the
-- whole tenant (`tenant`, the default and previous behaviour) or only to its
-- members (`members`). Tenant admins and data stewards see every project.
-- Visibility is enforced by row-level security on the project and on every
-- row that belongs to it, so an invisible project and its data read as
-- nonexistent everywhere. Permissions within a visible project are checked
-- by the application with the member's project role (TD-030).
ALTER TABLE projects ADD COLUMN visibility text NOT NULL DEFAULT 'tenant' CHECK (visibility IN ('tenant', 'members'));

CREATE TABLE project_members (
    tenant_id  uuid NOT NULL,
    project_id uuid NOT NULL,
    user_id    uuid NOT NULL,
    role       text NOT NULL CHECK (role IN ('project_owner', 'researcher', 'collaborator', 'read_only')),
    added_by   uuid NOT NULL REFERENCES users (id),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (tenant_id, project_id, user_id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    -- Only tenant members can be project members; leaving the tenant removes them.
    FOREIGN KEY (tenant_id, user_id) REFERENCES memberships (tenant_id, user_id) ON DELETE CASCADE
);
CREATE INDEX project_members_user ON project_members (tenant_id, user_id);
ALTER TABLE project_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE project_members FORCE  ROW LEVEL SECURITY;
GRANT SELECT, INSERT, UPDATE, DELETE ON project_members TO rdl_app;

-- Policy helpers read projects, members and memberships themselves; running
-- them as the caller would re-enter these same policies (infinite recursion).
-- They run as a NOLOGIN role that bypasses RLS, take no input but a project
-- id, read the caller only from the session context, and return a boolean.
DO $$ BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'rdl_policy') THEN
    CREATE ROLE rdl_policy NOLOGIN BYPASSRLS;
  END IF;
END $$;
GRANT USAGE ON SCHEMA public TO rdl_policy;
GRANT SELECT ON projects, project_members, memberships TO rdl_policy;

-- The current user may see project `p` beyond its visibility: as a member, or
-- as a tenant admin or data steward.
CREATE FUNCTION app_project_member(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM project_members m
                   WHERE m.tenant_id = app_tenant_id() AND m.project_id = p AND m.user_id = app_user_id())
        OR EXISTS (SELECT 1 FROM memberships ms
                   WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role IN ('tenant_admin', 'data_steward'))
$$;

DROP POLICY projects_tenant ON projects;
CREATE POLICY projects_tenant ON projects
    USING (tenant_id = app_tenant_id() AND (visibility = 'tenant' OR app_project_member(id)))
    WITH CHECK (tenant_id = app_tenant_id());

-- Rows of project `p` are visible to the current user unless `p` is one of
-- the tenant's projects hidden from them (same rule as the projects policy).
-- An id that is no project of this tenant is not "hidden": such a row cannot
-- exist (composite foreign keys), and on insert the foreign key reports it as
-- not found, exactly as for another tenant's project.
CREATE FUNCTION app_project_visible(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT NOT EXISTS (SELECT 1 FROM projects WHERE id = p AND tenant_id = app_tenant_id()
                       AND NOT (visibility = 'tenant' OR app_project_member(p)))
$$;

-- The current user may change project `p`'s content: any visible user of a
-- tenant-visible project (tenant roles decide, as before), otherwise members
-- with a writing role and tenant admins. Data stewards review, never write.
CREATE FUNCTION app_project_writable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        pr.visibility = 'tenant'
        OR EXISTS (SELECT 1 FROM project_members m WHERE m.tenant_id = pr.tenant_id AND m.project_id = p
                     AND m.user_id = app_user_id() AND m.role <> 'read_only')
        OR EXISTS (SELECT 1 FROM memberships ms WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role = 'tenant_admin')))
$$;

-- Reads: rows of an invisible project do not exist for the caller.
DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['upload_sessions', 'dataset_files', 'dataset_tables', 'reports', 'query_runs', 'ai_runs', 'stats_runs'] LOOP
    EXECUTE format('DROP POLICY %I ON %I', t || '_tenant', t);
    EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))'
                   ' WITH CHECK (tenant_id = app_tenant_id())', t || '_tenant', t);
  END LOOP;
END $$;

-- Writes: checked by a trigger so the two refusals stay distinct. A project
-- the caller cannot see raises no_data_found (reported as "not found", like a
-- project of another tenant, which the foreign key rejects); a visible project
-- the caller may not change raises insufficient_privilege (403). Content
-- (uploads, files, tables, reports) needs a writing role; activity (queries,
-- copilot and statistical runs, jobs) only visibility, as read-only users may
-- run queries. Without a user context (system tasks under worker roles) the
-- row policies of those roles apply instead.
CREATE FUNCTION app_check_project_write() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF NEW.project_id IS NULL OR app_user_id() IS NULL THEN
        RETURN NEW;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM projects WHERE id = NEW.project_id AND tenant_id = NEW.tenant_id) THEN
        RETURN NEW;
    END IF;
    IF NOT app_project_visible(NEW.project_id) THEN
        RAISE EXCEPTION 'project not found' USING ERRCODE = 'P0002';
    END IF;
    IF TG_ARGV[0] = 'content' AND NOT app_project_writable(NEW.project_id) THEN
        RAISE EXCEPTION 'project is read-only for this user' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION app_check_project_write() OWNER TO rdl_policy;
DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['upload_sessions', 'dataset_files', 'dataset_tables', 'reports'] LOOP
    EXECUTE format('CREATE TRIGGER %I BEFORE INSERT OR UPDATE ON %I FOR EACH ROW EXECUTE FUNCTION app_check_project_write(%L)',
                   t || '_project_write', t, 'content');
  END LOOP;
  FOREACH t IN ARRAY ARRAY['query_runs', 'ai_runs', 'stats_runs', 'jobs'] LOOP
    EXECUTE format('CREATE TRIGGER %I BEFORE INSERT OR UPDATE ON %I FOR EACH ROW EXECUTE FUNCTION app_check_project_write(%L)',
                   t || '_project_write', t, 'activity');
  END LOOP;
END $$;

-- Membership of a restricted project is managed by its owners and tenant admins.
CREATE FUNCTION app_project_manageable(p uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM projects pr WHERE pr.id = p AND pr.tenant_id = app_tenant_id() AND (
        pr.visibility = 'tenant'
        OR EXISTS (SELECT 1 FROM project_members m WHERE m.tenant_id = pr.tenant_id AND m.project_id = pr.id
                     AND m.user_id = app_user_id() AND m.role = 'project_owner')
        OR EXISTS (SELECT 1 FROM memberships ms WHERE ms.tenant_id = app_tenant_id() AND ms.user_id = app_user_id()
                     AND ms.role = 'tenant_admin')))
$$;
CREATE POLICY project_members_tenant ON project_members
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id() AND app_project_manageable(project_id));

DO $$ DECLARE f text; BEGIN
  FOREACH f IN ARRAY ARRAY['app_project_member(uuid)', 'app_project_visible(uuid)', 'app_project_writable(uuid)', 'app_project_manageable(uuid)'] LOOP
    EXECUTE format('ALTER FUNCTION %s OWNER TO rdl_policy', f);
  END LOOP;
END $$;

DROP POLICY jobs_tenant ON jobs;
CREATE POLICY jobs_tenant ON jobs
    USING (tenant_id = app_tenant_id() AND (project_id IS NULL OR app_project_visible(project_id)))
    WITH CHECK (tenant_id = app_tenant_id());

-- Rows that belong to a project through their parent follow the parent.
DROP POLICY upload_parts_tenant ON upload_parts;
CREATE POLICY upload_parts_tenant ON upload_parts
    USING (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM upload_sessions s WHERE s.tenant_id = upload_parts.tenant_id AND s.id = upload_parts.session_id))
    WITH CHECK (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM upload_sessions s WHERE s.tenant_id = upload_parts.tenant_id AND s.id = upload_parts.session_id));
DROP POLICY dataset_profiles_tenant ON dataset_profiles;
CREATE POLICY dataset_profiles_tenant ON dataset_profiles
    USING (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM dataset_files f WHERE f.tenant_id = dataset_profiles.tenant_id AND f.id = dataset_profiles.dataset_file_id))
    WITH CHECK (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM dataset_files f WHERE f.tenant_id = dataset_profiles.tenant_id AND f.id = dataset_profiles.dataset_file_id));
DROP POLICY dataset_table_versions_tenant ON dataset_table_versions;
CREATE POLICY dataset_table_versions_tenant ON dataset_table_versions
    USING (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM dataset_tables t WHERE t.tenant_id = dataset_table_versions.tenant_id AND t.id = dataset_table_versions.table_id))
    WITH CHECK (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM dataset_tables t WHERE t.tenant_id = dataset_table_versions.tenant_id AND t.id = dataset_table_versions.table_id));
DROP POLICY ai_steps_tenant ON ai_steps;
CREATE POLICY ai_steps_tenant ON ai_steps
    USING (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM ai_runs r WHERE r.tenant_id = ai_steps.tenant_id AND r.id = ai_steps.run_id))
    WITH CHECK (tenant_id = app_tenant_id() AND EXISTS (SELECT 1 FROM ai_runs r WHERE r.tenant_id = ai_steps.tenant_id AND r.id = ai_steps.run_id));
