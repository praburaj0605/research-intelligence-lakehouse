-- AM-5.1 / TD-081: support break-glass. Off unless the organisation turns it
-- on. Platform support staff ask with a reason; an owner of the organisation
-- approves each request; approval creates a time-boxed read-only membership
-- (source `support`) that is visible in the member list and can be revoked at
-- once. Nothing else gives platform staff access to an organisation's data.
ALTER TABLE tenants ADD COLUMN support_access boolean NOT NULL DEFAULT false;
ALTER TABLE memberships DROP CONSTRAINT memberships_source_check;
ALTER TABLE memberships ADD CONSTRAINT memberships_source_check
    CHECK (source IN ('manual', 'invitation', 'sso', 'support')),
    ADD CONSTRAINT memberships_support_limits CHECK (source <> 'support' OR
        (role = 'read_only' AND valid_until IS NOT NULL AND NOT is_owner AND NOT is_guest));
GRANT SELECT, UPDATE (support_access) ON tenants TO rdl_app;
GRANT INSERT ON audit_events TO rdl_policy;

CREATE TABLE support_access_requests (
    id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    requested_by uuid NOT NULL REFERENCES users (id),
    reason       text NOT NULL CHECK (length(reason) BETWEEN 10 AND 500),
    minutes      integer NOT NULL CHECK (minutes BETWEEN 15 AND 240),
    status       text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'denied', 'revoked')),
    decided_by   uuid REFERENCES users (id),
    decided_at   timestamptz,
    expires_at   timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX support_requests_tenant ON support_access_requests (tenant_id, created_at DESC);
CREATE UNIQUE INDEX support_requests_one_open ON support_access_requests (tenant_id, requested_by)
    WHERE status IN ('pending', 'approved');
ALTER TABLE support_access_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE support_access_requests FORCE ROW LEVEL SECURITY;
CREATE POLICY support_requests_tenant ON support_access_requests
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, UPDATE ON support_access_requests TO rdl_app;
GRANT SELECT, INSERT ON support_access_requests TO rdl_policy;

-- Platform support staff ask. Refused unless the organisation switched it on.
CREATE FUNCTION platform_support_request(p_tenant uuid, p_reason text, p_minutes integer) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE v_id uuid;
BEGIN
    PERFORM platform_require(ARRAY['support', 'platform_operator', 'platform_owner']);
    IF NOT EXISTS (SELECT 1 FROM tenants WHERE id = p_tenant AND support_access AND status <> 'erased') THEN
        RAISE EXCEPTION 'this organisation does not allow support access' USING ERRCODE = 'P0002';
    END IF;
    IF p_minutes NOT BETWEEN 15 AND 240 OR length(coalesce(p_reason, '')) NOT BETWEEN 10 AND 500 THEN
        RAISE EXCEPTION 'invalid reason or duration' USING ERRCODE = '22023';
    END IF;
    IF EXISTS (SELECT 1 FROM memberships WHERE tenant_id = p_tenant AND user_id = app_user_id()) THEN
        RAISE EXCEPTION 'already a member of this organisation' USING ERRCODE = '55P03';
    END IF;
    INSERT INTO support_access_requests (tenant_id, requested_by, reason, minutes)
        VALUES (p_tenant, app_user_id(), p_reason, p_minutes) RETURNING id INTO v_id;
    PERFORM platform_log('support.request', p_tenant, jsonb_build_object('request_id', v_id, 'minutes', p_minutes));
    INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
        VALUES (gen_random_uuid(), p_tenant, app_user_id(), 'support.request', 'support_request', v_id, 'success',
                jsonb_build_object('minutes', p_minutes));
    RETURN v_id;
END $$;
ALTER FUNCTION platform_support_request(uuid, text, integer) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_support_request(uuid, text, integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_support_request(uuid, text, integer) TO rdl_app;
-- (platform_log is internal: it is called here as the function's owner.)

CREATE FUNCTION platform_support_mine() RETURNS TABLE (id uuid, tenant_id uuid, tenant_name text, status text,
        reason text, minutes integer, created_at timestamptz, expires_at timestamptz)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    PERFORM platform_require(ARRAY['support', 'platform_operator', 'platform_owner']);
    RETURN QUERY SELECT r.id, r.tenant_id, t.name, r.status, r.reason, r.minutes, r.created_at, r.expires_at
        FROM support_access_requests r JOIN tenants t ON t.id = r.tenant_id
        WHERE r.requested_by = app_user_id() ORDER BY r.created_at DESC LIMIT 100;
END $$;
ALTER FUNCTION platform_support_mine() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_support_mine() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_support_mine() TO rdl_app;
