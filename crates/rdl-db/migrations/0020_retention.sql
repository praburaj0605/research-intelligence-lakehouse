-- US-10.3: archive, retention and deletion (TD-032). An archived project is
-- read-only; deleting one is a background job that removes its lake tables,
-- stored objects and rows. The audit trail is kept (it does not reference
-- projects). A tenant may set how long archived projects are kept.
ALTER TABLE projects
    ADD COLUMN archived_at           timestamptz,
    ADD COLUMN archived_by           uuid REFERENCES users (id),
    ADD COLUMN deletion_requested_at timestamptz,
    ADD CONSTRAINT projects_delete_archived CHECK (deletion_requested_at IS NULL OR archived_at IS NOT NULL);
GRANT DELETE ON projects TO rdl_app;

ALTER TABLE tenant_quotas
    ADD COLUMN archive_retention_days integer CHECK (archive_retention_days BETWEEN 1 AND 36500);

-- Writes into an archived project are refused (object_not_in_prerequisite_state).
CREATE OR REPLACE FUNCTION app_check_project_write() RETURNS trigger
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
    -- New rows of any kind, and changes to content, are refused once archived;
    -- runs already in flight may still record their outcome.
    IF (TG_OP = 'INSERT' OR TG_ARGV[0] = 'content')
       AND EXISTS (SELECT 1 FROM projects WHERE id = NEW.project_id AND archived_at IS NOT NULL) THEN
        RAISE EXCEPTION 'project is archived' USING ERRCODE = '55000';
    END IF;
    IF TG_ARGV[0] = 'content' AND NOT app_project_writable(NEW.project_id) THEN
        RAISE EXCEPTION 'project is read-only for this user' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION app_check_project_write() OWNER TO rdl_policy;

-- Archived projects past their tenant's retention, for the worker's sweep.
-- Runs as rdl_policy (no tenant context needed); returns ids only.
CREATE FUNCTION app_projects_due_for_deletion(max_rows integer) RETURNS TABLE (tenant_id uuid, project_id uuid, archived_by uuid)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT p.tenant_id, p.id, p.archived_by FROM projects p JOIN tenant_quotas q ON q.tenant_id = p.tenant_id
    WHERE p.archived_at IS NOT NULL AND p.deletion_requested_at IS NULL AND q.archive_retention_days IS NOT NULL
      AND p.archived_at < now() - make_interval(days => q.archive_retention_days)
    ORDER BY p.archived_at LIMIT max_rows
$$;
GRANT SELECT ON tenant_quotas TO rdl_policy;
ALTER FUNCTION app_projects_due_for_deletion(integer) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_projects_due_for_deletion(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_projects_due_for_deletion(integer) TO rdl_worker;
