-- AM-1.8 / TD-076: erase an organisation once its deletion grace period has
-- passed. The worker first erases every project (lake tables, stored objects,
-- rows: TD-032), then calls tenant_erase_rows(), which removes every remaining
-- row that belongs to the organisation and leaves a tombstone: the tenants row
-- (status `erased`, name cleared) and the audit logs, which are append-only.
DO $$ BEGIN
  IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'rdl_eraser') THEN
    CREATE ROLE rdl_eraser NOLOGIN BYPASSRLS;
  END IF;
END $$;
GRANT USAGE ON SCHEMA public TO rdl_eraser;
GRANT SELECT, UPDATE ON tenants TO rdl_eraser;
GRANT SELECT, DELETE ON projects TO rdl_eraser;

-- Every table that references tenants (teams, grants and later tables
-- included) is deletable by the eraser. A test checks this stays true.
CREATE FUNCTION grant_eraser_on_tenant_tables() RETURNS void
    LANGUAGE plpgsql AS $$
DECLARE r record;
BEGIN
  FOR r IN SELECT DISTINCT conrelid::regclass::text AS t FROM pg_constraint
           WHERE confrelid = 'tenants'::regclass AND contype = 'f' LOOP
    EXECUTE format('GRANT SELECT, DELETE ON %s TO rdl_eraser', r.t);
  END LOOP;
END $$;
SELECT grant_eraser_on_tenant_tables();

-- Organisations whose grace period is over, with an admin to act as.
CREATE FUNCTION app_tenants_due_for_erasure(max_rows integer) RETURNS TABLE (tenant_id uuid, admin_id uuid)
    LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT t.id, (SELECT m.user_id FROM memberships m WHERE m.tenant_id = t.id AND m.role = 'tenant_admin'
                  ORDER BY m.is_owner DESC, m.created_at LIMIT 1)
    FROM tenants t
    WHERE t.status = 'pending_deletion' AND t.deletion_scheduled_at <= now()
    ORDER BY t.deletion_scheduled_at LIMIT max_rows
$$;
ALTER FUNCTION app_tenants_due_for_erasure(integer) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_tenants_due_for_erasure(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_tenants_due_for_erasure(integer) TO rdl_worker;

CREATE FUNCTION tenant_erase_rows(p_tenant uuid) RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE r record; n integer := 0; c bigint;
BEGIN
  IF NOT EXISTS (SELECT 1 FROM tenants WHERE id = p_tenant AND status = 'pending_deletion'
                 AND deletion_scheduled_at <= now()) THEN
    RAISE EXCEPTION 'organisation is not due for erasure' USING ERRCODE = '55000';
  END IF;
  IF EXISTS (SELECT 1 FROM projects WHERE tenant_id = p_tenant) THEN
    RAISE EXCEPTION 'projects must be erased first' USING ERRCODE = '55000';
  END IF;
  FOR r IN SELECT DISTINCT conrelid::regclass::text AS t FROM pg_constraint
           WHERE confrelid = 'tenants'::regclass AND contype = 'f' LOOP
    EXECUTE format('DELETE FROM %s WHERE tenant_id = $1', r.t) USING p_tenant;
    GET DIAGNOSTICS c = ROW_COUNT;
    n := n + c;
  END LOOP;
  UPDATE tenants SET status = 'erased', name = '[erased]', status_reason = NULL,
                     status_changed_at = now(), deletion_scheduled_at = NULL
   WHERE id = p_tenant;
  INSERT INTO platform_audit_events (id, actor_id, action, tenant_id, outcome, metadata)
  VALUES (gen_random_uuid(), NULL, 'tenant.erase', p_tenant, 'success', jsonb_build_object('rows', n));
  RETURN n;
END $$;
ALTER FUNCTION tenant_erase_rows(uuid) OWNER TO rdl_eraser;
GRANT INSERT ON platform_audit_events TO rdl_eraser;
REVOKE ALL ON FUNCTION tenant_erase_rows(uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION tenant_erase_rows(uuid) TO rdl_worker;
