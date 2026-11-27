-- US-10.3 (TD-036): an archived project can still be exported. Inserts into
-- an archived project stay refused, except an export job: exporting before
-- erasure is the point of archiving. Same function as 0020 otherwise.
CREATE OR REPLACE FUNCTION app_check_project_write() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE
    export_job boolean := false;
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
    IF TG_TABLE_NAME = 'jobs' AND TG_OP = 'INSERT' THEN
        export_job := (to_jsonb(NEW) ->> 'kind') = 'project.export';
    END IF;
    -- New rows of any kind, and changes to content, are refused once archived;
    -- runs already in flight may still record their outcome.
    IF (TG_OP = 'INSERT' OR TG_ARGV[0] = 'content') AND NOT export_job
       AND EXISTS (SELECT 1 FROM projects WHERE id = NEW.project_id AND archived_at IS NOT NULL) THEN
        RAISE EXCEPTION 'project is archived' USING ERRCODE = '55000';
    END IF;
    IF TG_ARGV[0] = 'content' AND NOT app_project_writable(NEW.project_id) THEN
        RAISE EXCEPTION 'project is read-only for this user' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION app_check_project_write() OWNER TO rdl_policy;
