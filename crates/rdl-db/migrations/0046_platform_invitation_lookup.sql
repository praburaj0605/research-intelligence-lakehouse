-- AM-1.9: the platform operator who provisions an organisation is not a member
-- of it, so row-level security hides its invitations. This lets the operator
-- find only the pending invitation they just created, to queue its email.
CREATE FUNCTION platform_pending_invitation(p_tenant uuid, p_email text) RETURNS uuid
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator']);
    RETURN (SELECT id FROM invitations
            WHERE tenant_id = p_tenant AND email = lower(trim(p_email)) AND accepted_at IS NULL
            ORDER BY created_at DESC LIMIT 1);
END $$;
ALTER FUNCTION platform_pending_invitation(uuid, text) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_pending_invitation(uuid, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_pending_invitation(uuid, text) TO rdl_app;
GRANT SELECT ON invitations TO rdl_policy;

-- The worker reads the invitation to email it. It acts for whoever queued the
-- job, who may be a platform operator (not a member), so the read bypasses
-- membership but is limited to one invitation of one organisation.
GRANT SELECT ON users TO rdl_policy;
CREATE FUNCTION app_invitation_mail(p_tenant uuid, p_id uuid)
    RETURNS TABLE (email text, role text, tenant_name text, inviter text, expires_at timestamptz)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT i.email, i.role, t.name,
           coalesce(nullif(u.display_name, ''), u.email, 'A colleague'), i.expires_at
      FROM invitations i JOIN tenants t ON t.id = i.tenant_id LEFT JOIN users u ON u.id = i.invited_by
     WHERE i.tenant_id = p_tenant AND i.id = p_id AND i.accepted_at IS NULL AND i.expires_at > now()
$$;
ALTER FUNCTION app_invitation_mail(uuid, uuid) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_invitation_mail(uuid, uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_invitation_mail(uuid, uuid) TO rdl_worker;

-- A job queued by a platform operator for an organisation they do not belong
-- to (the first-admin email) may still run: the worker asks whether the actor
-- is current platform staff.
CREATE FUNCTION app_job_platform_actor(p_user uuid) RETURNS boolean
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (SELECT 1 FROM platform_members WHERE user_id = p_user
                   AND role IN ('platform_owner', 'platform_operator'))
$$;
ALTER FUNCTION app_job_platform_actor(uuid) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_job_platform_actor(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_job_platform_actor(uuid) TO rdl_worker;
GRANT SELECT ON platform_members TO rdl_policy;
