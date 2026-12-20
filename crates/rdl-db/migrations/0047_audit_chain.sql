-- AM-5.5 / TD-078: tamper evidence. Every audit event carries its position in
-- a per-organisation chain (`seq`) and a hash over its content and the
-- previous event's hash. Removing, reordering or editing an event breaks the
-- chain from that point, and `audit_chain_verify` finds where. The platform
-- log has one chain of its own. An external copy (export) lets an auditor
-- check the database against a record the database cannot rewrite.
ALTER TABLE audit_events ADD COLUMN seq bigint, ADD COLUMN prev_hash bytea, ADD COLUMN row_hash bytea;
ALTER TABLE platform_audit_events ADD COLUMN seq bigint, ADD COLUMN prev_hash bytea, ADD COLUMN row_hash bytea;

CREATE FUNCTION audit_canon(p_id uuid, p_tenant uuid, p_actor uuid, p_action text, p_rtype text,
                            p_rid uuid, p_outcome text, p_req text, p_meta jsonb, p_at timestamptz)
    RETURNS bytea LANGUAGE sql IMMUTABLE AS $$
    SELECT convert_to(concat_ws('|', p_id, coalesce(p_tenant::text, ''), coalesce(p_actor::text, ''), p_action,
                                coalesce(p_rtype, ''), coalesce(p_rid::text, ''), p_outcome, coalesce(p_req, ''),
                                p_meta::text, ((extract(epoch FROM p_at) * 1000000)::bigint)::text), 'UTF8')
$$;

-- Backfill existing rows (the owner is subject to FORCE ROW LEVEL SECURITY, so
-- it is lifted for the length of this migration only).
ALTER TABLE audit_events NO FORCE ROW LEVEL SECURITY;
ALTER TABLE platform_audit_events NO FORCE ROW LEVEL SECURITY;
ALTER TABLE audit_events DISABLE TRIGGER audit_events_no_update_delete;
ALTER TABLE platform_audit_events DISABLE TRIGGER platform_audit_no_update_delete;
DO $$
DECLARE r record; prev bytea := '\x00'; cur uuid; n bigint := 0; h bytea; first boolean := true;
BEGIN
  FOR r IN SELECT * FROM audit_events ORDER BY tenant_id, occurred_at, id LOOP
    IF first OR cur IS DISTINCT FROM r.tenant_id THEN cur := r.tenant_id; prev := '\x00'; n := 0; first := false; END IF;
    n := n + 1;
    h := sha256(prev || audit_canon(r.id, r.tenant_id, r.actor_id, r.action, r.resource_type, r.resource_id,
                                    r.outcome, r.request_id, r.metadata, r.occurred_at));
    UPDATE audit_events SET seq = n, prev_hash = prev, row_hash = h WHERE id = r.id;
    prev := h;
  END LOOP;
  prev := '\x00'; n := 0;
  FOR r IN SELECT * FROM platform_audit_events ORDER BY occurred_at, id LOOP
    n := n + 1;
    h := sha256(prev || audit_canon(r.id, r.tenant_id, r.actor_id, r.action, 'platform', NULL,
                                    r.outcome, NULL, r.metadata, r.occurred_at));
    UPDATE platform_audit_events SET seq = n, prev_hash = prev, row_hash = h WHERE id = r.id;
    prev := h;
  END LOOP;
END $$;
ALTER TABLE audit_events ENABLE TRIGGER audit_events_no_update_delete;
ALTER TABLE platform_audit_events ENABLE TRIGGER platform_audit_no_update_delete;
ALTER TABLE audit_events FORCE ROW LEVEL SECURITY;
ALTER TABLE platform_audit_events FORCE ROW LEVEL SECURITY;
ALTER TABLE audit_events ALTER COLUMN seq SET NOT NULL, ALTER COLUMN prev_hash SET NOT NULL, ALTER COLUMN row_hash SET NOT NULL;
ALTER TABLE platform_audit_events ALTER COLUMN seq SET NOT NULL, ALTER COLUMN prev_hash SET NOT NULL, ALTER COLUMN row_hash SET NOT NULL;
CREATE UNIQUE INDEX audit_events_chain ON audit_events (tenant_id, seq);
CREATE UNIQUE INDEX platform_audit_chain ON platform_audit_events (seq);

-- New events extend the chain. Serialised per organisation (and for the
-- platform log) so two concurrent writers cannot fork it.
GRANT SELECT ON audit_events, platform_audit_events TO rdl_policy;
CREATE FUNCTION audit_events_chain() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE ps bigint; ph bytea;
BEGIN
  PERFORM pg_advisory_xact_lock(hashtextextended('audit:' || NEW.tenant_id::text, 0));
  SELECT seq, row_hash INTO ps, ph FROM audit_events WHERE tenant_id = NEW.tenant_id ORDER BY seq DESC LIMIT 1;
  NEW.seq := coalesce(ps, 0) + 1;
  NEW.prev_hash := coalesce(ph, '\x00');
  NEW.row_hash := sha256(NEW.prev_hash || audit_canon(NEW.id, NEW.tenant_id, NEW.actor_id, NEW.action,
        NEW.resource_type, NEW.resource_id, NEW.outcome, NEW.request_id, NEW.metadata, NEW.occurred_at));
  RETURN NEW;
END $$;
ALTER FUNCTION audit_events_chain() OWNER TO rdl_policy;
CREATE TRIGGER audit_events_chain BEFORE INSERT ON audit_events FOR EACH ROW EXECUTE FUNCTION audit_events_chain();

CREATE FUNCTION platform_audit_chain() RETURNS trigger
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE ps bigint; ph bytea;
BEGIN
  PERFORM pg_advisory_xact_lock(hashtextextended('audit:platform', 0));
  SELECT seq, row_hash INTO ps, ph FROM platform_audit_events ORDER BY seq DESC LIMIT 1;
  NEW.seq := coalesce(ps, 0) + 1;
  NEW.prev_hash := coalesce(ph, '\x00');
  NEW.row_hash := sha256(NEW.prev_hash || audit_canon(NEW.id, NEW.tenant_id, NEW.actor_id, NEW.action,
        'platform', NULL, NEW.outcome, NULL, NEW.metadata, NEW.occurred_at));
  RETURN NEW;
END $$;
ALTER FUNCTION platform_audit_chain() OWNER TO rdl_policy;
CREATE TRIGGER platform_audit_chain BEFORE INSERT ON platform_audit_events FOR EACH ROW EXECUTE FUNCTION platform_audit_chain();

-- First broken position of the caller's organisation chain, or NULL when intact.
CREATE FUNCTION audit_chain_verify() RETURNS bigint
    LANGUAGE plpgsql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE r record; prev bytea := '\x00'; n bigint := 0;
BEGIN
  IF app_tenant_id() IS NULL THEN RAISE EXCEPTION 'no organisation' USING ERRCODE = '42501'; END IF;
  FOR r IN SELECT * FROM audit_events WHERE tenant_id = app_tenant_id() ORDER BY seq LOOP
    n := n + 1;
    IF r.seq <> n OR r.prev_hash <> prev OR r.row_hash <> sha256(prev || audit_canon(r.id, r.tenant_id,
         r.actor_id, r.action, r.resource_type, r.resource_id, r.outcome, r.request_id, r.metadata, r.occurred_at)) THEN
      RETURN n;
    END IF;
    prev := r.row_hash;
  END LOOP;
  RETURN NULL;
END $$;
ALTER FUNCTION audit_chain_verify() OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION audit_chain_verify() FROM PUBLIC;
GRANT EXECUTE ON FUNCTION audit_chain_verify() TO rdl_app;
