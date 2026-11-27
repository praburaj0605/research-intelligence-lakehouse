-- US-3.2 (TD-041): a project's research design: hypotheses, variables,
-- methodology notes and milestones. One table; `details` holds the fields
-- of each kind, validated by the API. The copilot reads hypotheses and
-- variables as project context; exports include every item.
CREATE TABLE project_design_items (
    id          uuid PRIMARY KEY,
    tenant_id   uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id  uuid NOT NULL,
    kind        text NOT NULL CHECK (kind IN ('hypothesis', 'variable', 'note', 'milestone')),
    title       text NOT NULL CHECK (char_length(title) BETWEEN 1 AND 300),
    body        text NOT NULL DEFAULT '' CHECK (char_length(body) <= 20000),
    details     jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(details) = 'object' AND octet_length(details::text) <= 16384),
    position    integer NOT NULL DEFAULT 0,
    created_by  uuid NOT NULL REFERENCES users (id),
    updated_by  uuid NOT NULL REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX project_design_items_project ON project_design_items (tenant_id, project_id, kind, position, created_at);

ALTER TABLE project_design_items ENABLE ROW LEVEL SECURITY;
ALTER TABLE project_design_items FORCE ROW LEVEL SECURITY;
CREATE POLICY project_design_items_tenant ON project_design_items
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON project_design_items TO rdl_app;

-- Content of the project: writing needs a writing role, and an archived
-- project is read-only (the same checks as reports and files).
CREATE TRIGGER project_design_items_project_write BEFORE INSERT OR UPDATE ON project_design_items
    FOR EACH ROW EXECUTE FUNCTION app_check_project_write('content');

-- Deleting is a change too. A cascade from erasing the whole project
-- (pg_trigger_depth() > 1) is allowed.
CREATE FUNCTION app_check_design_delete() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF pg_trigger_depth() > 1 OR app_user_id() IS NULL THEN
        RETURN OLD;
    END IF;
    IF NOT app_project_visible(OLD.project_id) THEN
        RAISE EXCEPTION 'project not found' USING ERRCODE = 'P0002';
    END IF;
    IF EXISTS (SELECT 1 FROM projects WHERE id = OLD.project_id AND archived_at IS NOT NULL) THEN
        RAISE EXCEPTION 'project is archived' USING ERRCODE = '55000';
    END IF;
    IF NOT app_project_writable(OLD.project_id) THEN
        RAISE EXCEPTION 'project is read-only for this user' USING ERRCODE = '42501';
    END IF;
    RETURN OLD;
END $$;
ALTER FUNCTION app_check_design_delete() OWNER TO rdl_policy;
CREATE TRIGGER project_design_items_project_delete BEFORE DELETE ON project_design_items
    FOR EACH ROW EXECUTE FUNCTION app_check_design_delete();
