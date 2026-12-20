-- AM-1.7 (KI-047): workers do not claim jobs of an organisation that is not
-- active. Queued jobs wait and run after it is reinstated; jobs already
-- running finish. The worker role cannot read `tenants` (no tenant context),
-- so the check is a narrow definer function that returns a boolean.
CREATE FUNCTION jobs_tenant_active(p_tenant uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$ SELECT coalesce((SELECT status = 'active' FROM tenants WHERE id = p_tenant), false) $$;
ALTER FUNCTION jobs_tenant_active(uuid) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION jobs_tenant_active(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION jobs_tenant_active(uuid) TO rdl_app, rdl_worker;
