-- US-5.4 / US-5.5 (TD-044): suggestions about a project's data: what a
-- column means (from its profile, US-5.3) and joins between tables (from
-- measured value overlap). Researchers accept, reject or edit them; the
-- copilot reads only accepted ones.
--
-- One row per subject (`subject_key`): a refresh updates proposed rows and
-- never touches a decided one.
CREATE TABLE data_suggestions (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id   uuid NOT NULL,
    kind         text NOT NULL CHECK (kind IN ('column_meaning', 'join')),
    subject_key  text NOT NULL CHECK (char_length(subject_key) BETWEEN 1 AND 600),
    proposal     jsonb NOT NULL CHECK (jsonb_typeof(proposal) = 'object' AND octet_length(proposal::text) <= 8192),
    confidence   double precision NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
    evidence     jsonb NOT NULL CHECK (jsonb_typeof(evidence) = 'array' AND octet_length(evidence::text) <= 8192),
    status       text NOT NULL DEFAULT 'proposed' CHECK (status IN ('proposed', 'accepted', 'rejected')),
    decision     jsonb CHECK (decision IS NULL OR (jsonb_typeof(decision) = 'object' AND octet_length(decision::text) <= 4096)),
    decided_by   uuid REFERENCES users (id),
    decided_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, project_id, kind, subject_key),
    CHECK ((status = 'proposed') = (decided_at IS NULL)),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX data_suggestions_project ON data_suggestions (tenant_id, project_id, status, kind);

ALTER TABLE data_suggestions ENABLE ROW LEVEL SECURITY;
ALTER TABLE data_suggestions FORCE ROW LEVEL SECURITY;
CREATE POLICY data_suggestions_tenant ON data_suggestions
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON data_suggestions TO rdl_app;

CREATE TRIGGER data_suggestions_project_write BEFORE INSERT OR UPDATE ON data_suggestions
    FOR EACH ROW EXECUTE FUNCTION app_check_project_write('content');

-- A refresh deletes proposed suggestions whose subject is gone; that is a
-- change of content too. A cascade from erasing the project is allowed.
CREATE FUNCTION app_check_suggestion_delete() RETURNS trigger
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
ALTER FUNCTION app_check_suggestion_delete() OWNER TO rdl_policy;
CREATE TRIGGER data_suggestions_project_delete BEFORE DELETE ON data_suggestions
    FOR EACH ROW EXECUTE FUNCTION app_check_suggestion_delete();
