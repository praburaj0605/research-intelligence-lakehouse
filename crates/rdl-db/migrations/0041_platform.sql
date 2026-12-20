-- AM-1 (TD-072): organisation lifecycle, platform operator roles, platform audit log.
--
-- Platform roles are held in their own table, never in `memberships`, so they
-- can not leak into tenant role checks. None of them reads research data.
-- Every platform operation is a SECURITY DEFINER function owned by `rdl_policy`
-- (BYPASSRLS): it checks the caller's platform role itself, writes the platform
-- audit event and, when it touches one organisation, that organisation's own
-- audit event, in the same transaction.

ALTER TABLE tenants
    ADD COLUMN status text NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'suspended', 'pending_deletion', 'erased')),
    ADD COLUMN plan text NOT NULL DEFAULT 'standard' CHECK (length(plan) BETWEEN 1 AND 40),
    ADD COLUMN status_reason text CHECK (length(status_reason) <= 500),
    ADD COLUMN status_changed_at timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN deletion_scheduled_at timestamptz;

CREATE TABLE platform_members (
    user_id    uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    role       text NOT NULL CHECK (role IN ('platform_owner', 'platform_operator', 'platform_auditor', 'support')),
    added_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE platform_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE platform_members FORCE  ROW LEVEL SECURITY;
-- A person can read their own platform role; nothing else, and no writes.
CREATE POLICY platform_members_self ON platform_members FOR SELECT USING (user_id = app_user_id());
GRANT SELECT ON platform_members TO rdl_app;

CREATE TABLE platform_audit_events (
    id          uuid PRIMARY KEY,
    actor_id    uuid,
    action      text NOT NULL CHECK (action ~ '^[a-z_]+\.[a-z_]+$'),
    tenant_id   uuid,                     -- no FK: the log outlives the organisation
    outcome     text NOT NULL CHECK (outcome IN ('success', 'denied', 'failure')),
    metadata    jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (pg_column_size(metadata) <= 4096),
    occurred_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX platform_audit_time ON platform_audit_events (occurred_at DESC, id DESC);
CREATE TRIGGER platform_audit_no_update_delete
    BEFORE UPDATE OR DELETE ON platform_audit_events
    FOR EACH ROW EXECUTE FUNCTION audit_events_immutable();
CREATE TRIGGER platform_audit_no_truncate
    BEFORE TRUNCATE ON platform_audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_immutable();
ALTER TABLE platform_audit_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE platform_audit_events FORCE  ROW LEVEL SECURITY;
-- No policy and no grant for rdl_app: only the definer functions below touch it.

GRANT SELECT, INSERT, UPDATE, DELETE ON platform_members TO rdl_policy;
GRANT SELECT, INSERT ON platform_audit_events TO rdl_policy;
GRANT SELECT, INSERT, UPDATE ON tenants TO rdl_policy;
GRANT SELECT ON memberships, workspaces, users TO rdl_policy;
GRANT SELECT, INSERT ON invitations, audit_events TO rdl_policy;

-- The caller's platform role, or NULL.
CREATE FUNCTION app_platform_role() RETURNS text
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$ SELECT role FROM platform_members WHERE user_id = app_user_id() $$;

CREATE FUNCTION platform_require(allowed text[]) RETURNS text
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE r text := app_platform_role();
BEGIN
    IF r IS NULL OR NOT (r = ANY (allowed)) THEN
        RAISE EXCEPTION 'platform role required' USING ERRCODE = 'insufficient_privilege';
    END IF;
    RETURN r;
END $$;

CREATE FUNCTION platform_log(p_action text, p_tenant uuid, p_meta jsonb) RETURNS void
    LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$ INSERT INTO platform_audit_events (id, actor_id, action, tenant_id, outcome, metadata)
          VALUES (gen_random_uuid(), app_user_id(), p_action, p_tenant, 'success', p_meta) $$;

-- First platform owner. Only while there is none, and only for the caller.
CREATE FUNCTION platform_bootstrap_owner() RETURNS boolean
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    LOCK TABLE platform_members IN SHARE ROW EXCLUSIVE MODE;
    IF EXISTS (SELECT 1 FROM platform_members WHERE role = 'platform_owner') THEN
        RETURN false;
    END IF;
    INSERT INTO platform_members (user_id, role, added_by) VALUES (app_user_id(), 'platform_owner', app_user_id())
        ON CONFLICT (user_id) DO UPDATE SET role = 'platform_owner';
    PERFORM platform_log('platform_member.set', NULL, jsonb_build_object('role', 'platform_owner', 'bootstrap', true));
    RETURN true;
END $$;

-- Add, change or remove (role NULL) a platform member by email. Owners only;
-- the last owner can neither be demoted nor removed.
CREATE FUNCTION platform_set_member(p_email text, p_role text) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE uid uuid; cur text; owners int;
BEGIN
    PERFORM platform_require(ARRAY['platform_owner']);
    IF p_role IS NOT NULL AND p_role NOT IN ('platform_owner', 'platform_operator', 'platform_auditor', 'support') THEN
        RAISE EXCEPTION 'invalid role' USING ERRCODE = '22023';
    END IF;
    SELECT id INTO uid FROM users WHERE lower(email) = lower(p_email);
    IF uid IS NULL THEN RAISE EXCEPTION 'no such user' USING ERRCODE = 'P0002'; END IF;
    LOCK TABLE platform_members IN SHARE ROW EXCLUSIVE MODE;
    SELECT role INTO cur FROM platform_members WHERE user_id = uid;
    SELECT count(*) INTO owners FROM platform_members WHERE role = 'platform_owner';
    IF cur = 'platform_owner' AND p_role IS DISTINCT FROM 'platform_owner' AND owners <= 1 THEN
        RAISE EXCEPTION 'last owner' USING ERRCODE = '55P03';
    END IF;
    IF p_role IS NULL THEN
        DELETE FROM platform_members WHERE user_id = uid;
    ELSE
        INSERT INTO platform_members (user_id, role, added_by) VALUES (uid, p_role, app_user_id())
            ON CONFLICT (user_id) DO UPDATE SET role = EXCLUDED.role, added_by = EXCLUDED.added_by;
    END IF;
    PERFORM platform_log('platform_member.set', NULL, jsonb_build_object('user', uid, 'from', cur, 'role', p_role));
    RETURN uid;
END $$;

CREATE FUNCTION platform_list_members() RETURNS TABLE (user_id uuid, email text, role text, created_at timestamptz)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_auditor']);
    RETURN QUERY SELECT m.user_id, u.email, m.role, m.created_at
                   FROM platform_members m JOIN users u ON u.id = m.user_id ORDER BY m.created_at;
END $$;

CREATE FUNCTION platform_list_tenants() RETURNS TABLE (
    id uuid, name text, plan text, status text, status_reason text, created_at timestamptz,
    status_changed_at timestamptz, deletion_scheduled_at timestamptz, members bigint, workspaces bigint)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator', 'platform_auditor', 'support']);
    RETURN QUERY
        SELECT t.id, t.name, t.plan, t.status, t.status_reason, t.created_at, t.status_changed_at, t.deletion_scheduled_at,
               (SELECT count(*) FROM memberships m WHERE m.tenant_id = t.id),
               (SELECT count(*) FROM workspaces w WHERE w.tenant_id = t.id)
          FROM tenants t WHERE t.kind = 'organization' ORDER BY t.created_at DESC, t.id;
END $$;

-- Create an organisation and invite its first admin (who accepts on sign-in
-- with that verified email, like any invitation).
CREATE FUNCTION platform_create_tenant(p_name text, p_plan text, p_owner_email text) RETURNS uuid
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE tid uuid := gen_random_uuid(); em text := lower(trim(p_owner_email)); nm text := trim(p_name);
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator']);
    IF length(nm) NOT BETWEEN 1 AND 200 THEN RAISE EXCEPTION 'name' USING ERRCODE = '22023'; END IF;
    IF length(em) > 320 OR position('@' in em) <= 1 THEN RAISE EXCEPTION 'email' USING ERRCODE = '22023'; END IF;
    INSERT INTO tenants (id, kind, name, created_by, plan) VALUES (tid, 'organization', nm, app_user_id(), coalesce(nullif(trim(p_plan), ''), 'standard'));
    INSERT INTO invitations (id, tenant_id, email, role, invited_by, expires_at)
        VALUES (gen_random_uuid(), tid, em, 'tenant_admin', app_user_id(), now() + interval '14 days');
    PERFORM platform_log('tenant.provision', tid, jsonb_build_object('plan', coalesce(nullif(trim(p_plan), ''), 'standard')));
    INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
        VALUES (gen_random_uuid(), tid, app_user_id(), 'tenant.provision', 'tenant', tid, 'success', '{"by":"platform"}');
    RETURN tid;
END $$;

-- Lifecycle: active <-> suspended, active/suspended -> pending_deletion (30-day
-- grace), pending_deletion -> active (cancel). `erased` is set only by the
-- erasure job. A reason is required to suspend or schedule deletion.
CREATE FUNCTION platform_set_tenant_status(p_tenant uuid, p_status text, p_reason text) RETURNS text
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
DECLARE cur text; rsn text := nullif(trim(coalesce(p_reason, '')), '');
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_operator']);
    SELECT status INTO cur FROM tenants WHERE id = p_tenant AND kind = 'organization' FOR UPDATE;
    IF cur IS NULL THEN RAISE EXCEPTION 'no such organisation' USING ERRCODE = 'P0002'; END IF;
    IF p_status IN ('suspended', 'pending_deletion') AND rsn IS NULL THEN
        RAISE EXCEPTION 'reason required' USING ERRCODE = '22023';
    END IF;
    IF length(coalesce(rsn, '')) > 500 THEN RAISE EXCEPTION 'reason too long' USING ERRCODE = '22023'; END IF;
    IF NOT ((cur = 'active' AND p_status IN ('suspended', 'pending_deletion'))
         OR (cur = 'suspended' AND p_status IN ('active', 'pending_deletion'))
         OR (cur = 'pending_deletion' AND p_status = 'active')) THEN
        RAISE EXCEPTION 'transition not allowed' USING ERRCODE = '55P03';
    END IF;
    UPDATE tenants SET status = p_status, status_reason = rsn, status_changed_at = now(),
           deletion_scheduled_at = CASE WHEN p_status = 'pending_deletion' THEN now() + interval '30 days' END
     WHERE id = p_tenant;
    PERFORM platform_log('tenant.status', p_tenant, jsonb_build_object('from', cur, 'to', p_status));
    INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
        VALUES (gen_random_uuid(), p_tenant, app_user_id(), 'tenant.status', 'tenant', p_tenant, 'success',
                jsonb_build_object('by', 'platform', 'from', cur, 'to', p_status));
    RETURN p_status;
END $$;

CREATE FUNCTION platform_list_audit(p_limit int, p_before timestamptz) RETURNS TABLE (
    id uuid, actor_id uuid, action text, tenant_id uuid, outcome text, metadata jsonb, occurred_at timestamptz)
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp
    AS $$
BEGIN
    PERFORM platform_require(ARRAY['platform_owner', 'platform_auditor']);
    RETURN QUERY SELECT e.id, e.actor_id, e.action, e.tenant_id, e.outcome, e.metadata, e.occurred_at
                   FROM platform_audit_events e
                  WHERE p_before IS NULL OR e.occurred_at < p_before
                  ORDER BY e.occurred_at DESC, e.id DESC LIMIT least(greatest(p_limit, 1), 200);
END $$;

-- The status of one organisation for a member, to refuse work in a suspended
-- one. Runs as the caller (tenants_visibility already limits it to members).
CREATE FUNCTION tenant_status(p_tenant uuid) RETURNS text
    LANGUAGE sql STABLE SET search_path = public, pg_temp
    AS $$ SELECT status FROM tenants WHERE id = p_tenant $$;

DO $$
DECLARE f text;
BEGIN
    FOREACH f IN ARRAY ARRAY[
        'app_platform_role()', 'platform_require(text[])',
        'platform_bootstrap_owner()', 'platform_set_member(text, text)', 'platform_list_members()',
        'platform_list_tenants()', 'platform_create_tenant(text, text, text)',
        'platform_set_tenant_status(uuid, text, text)', 'platform_list_audit(int, timestamptz)']
    LOOP
        EXECUTE format('ALTER FUNCTION %s OWNER TO rdl_policy', f);
        EXECUTE format('REVOKE ALL ON FUNCTION %s FROM PUBLIC', f);
        EXECUTE format('GRANT EXECUTE ON FUNCTION %s TO rdl_app', f);
    END LOOP;
END $$;
GRANT EXECUTE ON FUNCTION tenant_status(uuid) TO rdl_app;
-- Internal helper: callable only by the definer functions (as their owner),
-- never by the application role, so nobody can forge platform audit events.
ALTER FUNCTION platform_log(text, uuid, jsonb) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION platform_log(text, uuid, jsonb) FROM PUBLIC;
