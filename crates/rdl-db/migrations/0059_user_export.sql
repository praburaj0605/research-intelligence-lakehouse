-- C2: a person can download the personal data the platform holds about them.
-- The function reads the signed-in user from the session (app.user_id), never from an
-- argument, so it can only ever describe the caller. It returns who they are, where they
-- belong, and what they did (their own query text and audit trail). It does not return
-- other people's data or the research data itself.
GRANT SELECT ON users, memberships, tenants, project_members, projects, team_members, teams,
    query_runs, audit_events TO rdl_policy;

CREATE FUNCTION app_user_export() RETURNS jsonb
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE me uuid := app_user_id();
BEGIN
    IF me IS NULL THEN RAISE EXCEPTION 'no user' USING ERRCODE = '42501'; END IF;
    RETURN jsonb_build_object(
        'generated_at', now(),
        'profile', (SELECT jsonb_build_object('id', u.id, 'subject', u.subject, 'email', u.email,
                                              'display_name', u.display_name, 'created_at', u.created_at)
                      FROM users u WHERE u.id = me),
        'organisations', COALESCE((
            SELECT jsonb_agg(jsonb_build_object(
                'id', t.id, 'name', t.name, 'kind', t.kind, 'role', m.role, 'is_owner', m.is_owner,
                'joined_at', m.created_at,
                'projects', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                                'project_id', pm.project_id, 'title', p.title, 'role', pm.role, 'since', pm.created_at))
                              FROM project_members pm JOIN projects p ON p.id = pm.project_id
                             WHERE pm.tenant_id = t.id AND pm.user_id = me), '[]'::jsonb),
                'teams', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                                'team_id', tm.team_id, 'name', tt.name, 'source', tm.source, 'since', tm.created_at))
                              FROM team_members tm JOIN teams tt ON tt.tenant_id = tm.tenant_id AND tt.id = tm.team_id
                             WHERE tm.tenant_id = t.id AND tm.user_id = me), '[]'::jsonb)
                ) ORDER BY t.name)
              FROM memberships m JOIN tenants t ON t.id = m.tenant_id WHERE m.user_id = me), '[]'::jsonb),
        'queries', COALESCE((
            SELECT jsonb_agg(jsonb_build_object('id', q.id, 'tenant_id', q.tenant_id, 'project_id', q.project_id,
                                                'mode', q.mode, 'sql', q.sql_text, 'status', q.status,
                                                'created_at', q.created_at) ORDER BY q.created_at DESC)
              FROM (SELECT * FROM query_runs WHERE actor_id = me ORDER BY created_at DESC LIMIT 1000) q), '[]'::jsonb),
        'activity', COALESCE((
            SELECT jsonb_agg(jsonb_build_object('at', a.occurred_at, 'tenant_id', a.tenant_id, 'action', a.action,
                                                'resource_type', a.resource_type, 'resource_id', a.resource_id,
                                                'outcome', a.outcome) ORDER BY a.occurred_at DESC)
              FROM (SELECT * FROM audit_events WHERE actor_id = me ORDER BY occurred_at DESC LIMIT 2000) a), '[]'::jsonb),
        'limits', jsonb_build_object('queries', 1000, 'activity', 2000));
END $$;
ALTER FUNCTION app_user_export() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_user_export() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_user_export() TO rdl_app;
