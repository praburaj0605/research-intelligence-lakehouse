-- Append-only audit log (US-10.2, doc 04 §9).
-- Tamper resistance: rdl_app gets INSERT/SELECT only, and a trigger rejects
-- UPDATE/DELETE for every role (including the owner) except during an
-- explicit, separately-audited retention purge (future US-10.3).

CREATE TABLE audit_events (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL,              -- no FK: audit outlives the rows it describes
    actor_id      uuid,
    action        text NOT NULL CHECK (action ~ '^[a-z_]+\.[a-z_]+$'),
    resource_type text NOT NULL,
    resource_id   uuid,
    outcome       text NOT NULL CHECK (outcome IN ('success', 'denied', 'failure')),
    request_id    text DEFAULT nullif(current_setting('app.request_id', true), ''),
    metadata      jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (pg_column_size(metadata) <= 4096),
    occurred_at   timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX audit_events_tenant_time ON audit_events (tenant_id, occurred_at DESC, id DESC);

CREATE FUNCTION audit_events_immutable() RETURNS trigger
    LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit_events is append-only' USING ERRCODE = 'insufficient_privilege';
END $$;

CREATE TRIGGER audit_events_no_update_delete
    BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION audit_events_immutable();
CREATE TRIGGER audit_events_no_truncate
    BEFORE TRUNCATE ON audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_immutable();

ALTER TABLE audit_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_events FORCE  ROW LEVEL SECURITY;
CREATE POLICY audit_events_tenant ON audit_events
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id());

GRANT SELECT, INSERT ON audit_events TO rdl_app;
