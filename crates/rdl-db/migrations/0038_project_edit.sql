-- US-3.1: a project's details (title, description, domain, questions, tags)
-- can be edited by anyone who may write its content; an archived project stays
-- read-only. Archiving, restoring and visibility change other columns and keep
-- their own rules.
CREATE FUNCTION app_check_project_details() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    IF app_user_id() IS NULL THEN
        RETURN NEW;
    END IF;
    IF NOT app_project_visible(OLD.id) THEN
        RAISE EXCEPTION 'project not found' USING ERRCODE = 'P0002';
    END IF;
    IF OLD.archived_at IS NOT NULL THEN
        RAISE EXCEPTION 'project is archived' USING ERRCODE = '55000';
    END IF;
    IF NOT app_project_writable(OLD.id) THEN
        RAISE EXCEPTION 'project is read-only for this user' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION app_check_project_details() OWNER TO rdl_policy;
CREATE TRIGGER projects_details_write BEFORE UPDATE OF title, description, domain, questions, tags ON projects
    FOR EACH ROW EXECUTE FUNCTION app_check_project_details();
