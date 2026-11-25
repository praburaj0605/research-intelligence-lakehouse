-- Platform security log (KI-013). Records events that belong to no tenant
-- the actor can see, e.g. a non-member probing another tenant's ids.
-- * rdl_app may only INSERT (no SELECT): tenants and the API cannot read it.
-- * rdl_security_reader (granted to platform security staff / SIEM export)
--   may read it. Append-only for every role, like audit_events.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'rdl_security_reader') THEN
        CREATE ROLE rdl_security_reader NOLOGIN NOBYPASSRLS;
    END IF;
END
$$;

CREATE TABLE security_events (
    id               uuid PRIMARY KEY,
    kind             text NOT NULL CHECK (kind ~ '^[a-z][a-z_.]{1,62}$'),
    actor_id         uuid,
    target_tenant_id uuid,
    action           text NOT NULL CHECK (length(action) <= 100),
    request_id       text DEFAULT nullif(current_setting('app.request_id', true), ''),
    metadata         jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (pg_column_size(metadata) <= 2048),
    occurred_at      timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX security_events_time ON security_events (occurred_at DESC);
CREATE INDEX security_events_actor ON security_events (actor_id, occurred_at DESC);

CREATE TRIGGER security_events_no_update_delete
    BEFORE UPDATE OR DELETE ON security_events
    FOR EACH ROW EXECUTE FUNCTION audit_events_immutable();
CREATE TRIGGER security_events_no_truncate
    BEFORE TRUNCATE ON security_events
    FOR EACH STATEMENT EXECUTE FUNCTION audit_events_immutable();

ALTER TABLE security_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE security_events FORCE  ROW LEVEL SECURITY;
CREATE POLICY security_events_insert ON security_events FOR INSERT TO rdl_app WITH CHECK (true);
CREATE POLICY security_events_read ON security_events FOR SELECT TO rdl_security_reader USING (true);

GRANT INSERT ON security_events TO rdl_app;
GRANT SELECT ON security_events TO rdl_security_reader;
