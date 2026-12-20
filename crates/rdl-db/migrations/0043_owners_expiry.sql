-- AM-2 (TD-073): organisation owners, expiring access, deletion requests.
--
-- An owner is a tenant admin with `is_owner`: it holds the actions that can
-- rewire who gets in (single sign-on mapping, SCIM tokens, ownership itself,
-- a deletion request). Every organisation always has at least one owner.
-- Roles in RLS and in the role enum are unchanged, so nothing else moves.

ALTER TABLE memberships
    ADD COLUMN is_owner boolean NOT NULL DEFAULT false,
    ADD COLUMN valid_until timestamptz,
    ADD CONSTRAINT memberships_owner_is_admin CHECK (NOT is_owner OR role = 'tenant_admin'),
    ADD CONSTRAINT memberships_owner_never_expires CHECK (NOT is_owner OR valid_until IS NULL);
ALTER TABLE invitations
    ADD COLUMN as_owner boolean NOT NULL DEFAULT false,
    ADD COLUMN grant_valid_until timestamptz,
    ADD CONSTRAINT invitations_owner_is_admin CHECK (NOT as_owner OR role = 'tenant_admin');
ALTER TABLE tenants ADD COLUMN deletion_requested_at timestamptz;

GRANT UPDATE, DELETE ON memberships TO rdl_policy;
GRANT UPDATE ON tenants TO rdl_policy;

-- Backfill under the policy role (the table is FORCE row-level security).
CREATE FUNCTION am2_backfill() RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
BEGIN
    UPDATE memberships m SET is_owner = true
      FROM tenants t
     WHERE t.id = m.tenant_id AND m.role = 'tenant_admin' AND m.user_id = t.created_by;
    -- Organisations whose creator is not an admin (provisioned by an operator,
    -- or the creator left): the earliest admin becomes the owner.
    UPDATE memberships m SET is_owner = true
     WHERE m.role = 'tenant_admin'
       AND NOT EXISTS (SELECT 1 FROM memberships o WHERE o.tenant_id = m.tenant_id AND o.is_owner)
       AND (m.created_at, m.user_id) = (SELECT a.created_at, a.user_id FROM memberships a
                                         WHERE a.tenant_id = m.tenant_id AND a.role = 'tenant_admin'
                                         ORDER BY a.created_at, a.user_id LIMIT 1);
END $$;
ALTER FUNCTION am2_backfill() OWNER TO rdl_policy;
SELECT am2_backfill();
DROP FUNCTION am2_backfill();

-- Platform provisioning now invites the first admin as an owner.
CREATE OR REPLACE FUNCTION platform_create_tenant(p_name text, p_plan text, p_owner_email text) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE tid uuid := gen_random_uuid(); em text := lower(trim(p_owner_email)); nm text := trim(p_name);
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator']);
    IF length(nm) NOT BETWEEN 1 AND 200 THEN RAISE EXCEPTION 'name' USING ERRCODE = '22023'; END IF;
    IF length(em) > 320 OR position('@' in em) <= 1 THEN RAISE EXCEPTION 'email' USING ERRCODE = '22023'; END IF;
    INSERT INTO tenants (id, kind, name, created_by, plan) VALUES (tid, 'organization', nm, app_user_id(), coalesce(nullif(trim(p_plan), ''), 'standard'));
    INSERT INTO invitations (id, tenant_id, email, role, invited_by, expires_at, as_owner)
        VALUES (gen_random_uuid(), tid, em, 'tenant_admin', app_user_id(), now() + interval '14 days', true);
    PERFORM platform_log('tenant.provision', tid, jsonb_build_object('plan', coalesce(nullif(trim(p_plan), ''), 'standard')));
    INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
        VALUES (gen_random_uuid(), tid, app_user_id(), 'tenant.provision', 'tenant', tid, 'success', '{"by":"platform"}');
    RETURN tid;
END $$;

-- An owner asks the platform to delete the organisation. Recorded in both logs;
-- the operator decides (platform_set_tenant_status). Callable only by an owner.
CREATE FUNCTION tenant_request_deletion(p_tenant uuid) RETURNS void
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM memberships WHERE tenant_id = p_tenant AND user_id = app_user_id()
                      AND is_owner AND (valid_until IS NULL OR valid_until > now())) THEN
        RAISE EXCEPTION 'owner required' USING ERRCODE = '42501';
    END IF;
    UPDATE tenants SET deletion_requested_at = now() WHERE id = p_tenant AND kind = 'organization' AND status = 'active';
    IF NOT FOUND THEN RAISE EXCEPTION 'not active' USING ERRCODE = '55P03'; END IF;
    PERFORM platform_log('tenant.deletion_requested', p_tenant, '{}'::jsonb);
    INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
        VALUES (gen_random_uuid(), p_tenant, app_user_id(), 'tenant.deletion_requested', 'tenant', p_tenant, 'success', '{}');
END $$;
ALTER FUNCTION tenant_request_deletion(uuid) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION tenant_request_deletion(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION tenant_request_deletion(uuid) TO rdl_app;

-- Remove memberships whose access has expired and record each in the
-- organisation's log. Owners never expire (CHECK above), so an organisation
-- can not lose its last admin this way. Run by the worker.
CREATE FUNCTION expire_memberships() RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE n integer := 0; r record;
BEGIN
    FOR r IN DELETE FROM memberships WHERE valid_until IS NOT NULL AND valid_until <= now()
             RETURNING tenant_id, user_id, role LOOP
        INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
            VALUES (gen_random_uuid(), r.tenant_id, NULL, 'membership.expire', 'user', r.user_id, 'success',
                    jsonb_build_object('role', r.role));
        n := n + 1;
    END LOOP;
    RETURN n;
END $$;
ALTER FUNCTION expire_memberships() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION expire_memberships() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION expire_memberships() TO rdl_worker;

-- platform_list_tenants also shows deletion requests.
DROP FUNCTION platform_list_tenants();
CREATE FUNCTION platform_list_tenants() RETURNS TABLE (
    id uuid, name text, plan text, status text, status_reason text, created_at timestamptz,
    status_changed_at timestamptz, deletion_scheduled_at timestamptz, deletion_requested_at timestamptz,
    members bigint, workspaces bigint)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator', 'platform_auditor', 'support']);
    RETURN QUERY
        SELECT t.id, t.name, t.plan, t.status, t.status_reason, t.created_at, t.status_changed_at,
               t.deletion_scheduled_at, t.deletion_requested_at,
               (SELECT count(*) FROM memberships m WHERE m.tenant_id = t.id),
               (SELECT count(*) FROM workspaces w WHERE w.tenant_id = t.id)
          FROM tenants t WHERE t.kind = 'organization' ORDER BY t.created_at DESC, t.id;
END $$;
ALTER FUNCTION platform_list_tenants() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_list_tenants() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION platform_list_tenants() TO rdl_app;
