-- AM-6.1: per-organisation usage for the platform console. Counts only; no
-- research data. Readable by any platform role.
GRANT SELECT ON query_runs TO rdl_policy;
CREATE FUNCTION platform_usage() RETURNS TABLE (
    tenant_id uuid, queries_today bigint, queries_7d bigint, last_query_at timestamptz,
    active_users_7d bigint)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator', 'platform_auditor', 'support']);
    RETURN QUERY
        SELECT t.id,
               count(q.id) FILTER (WHERE q.created_at >= date_trunc('day', now() AT TIME ZONE 'utc') AT TIME ZONE 'utc'),
               count(q.id) FILTER (WHERE q.created_at >= now() - interval '7 days'),
               max(q.created_at),
               count(DISTINCT q.actor_id) FILTER (WHERE q.created_at >= now() - interval '7 days')
          FROM tenants t LEFT JOIN query_runs q ON q.tenant_id = t.id
         WHERE t.kind = 'organization'
         GROUP BY t.id ORDER BY t.id;
END $$;
ALTER FUNCTION platform_usage() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_usage() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_usage() TO rdl_app;
