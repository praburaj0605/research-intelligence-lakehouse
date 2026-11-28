-- EN-1.4 (TD-064): on-premises connector agents, for databases behind an
-- institution's firewall. The agent runs inside the network, holds the
-- database credentials itself and only calls out to the platform over HTTPS:
-- it publishes the tables it can read and pulls export tasks. The platform
-- never connects in. A token belongs to one agent; only its SHA-256 is stored.

CREATE TABLE connection_agents (
    id           uuid PRIMARY KEY,
    tenant_id    uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80),
    token_sha256 text NOT NULL UNIQUE CHECK (token_sha256 ~ '^[0-9a-f]{64}$'),
    created_by   uuid NOT NULL REFERENCES users (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz,
    version      text CHECK (char_length(version) <= 40),
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, name)
);

-- A connection through an agent names a source in the agent's own
-- configuration (by the connection's name); host, database, user and password
-- live only there. Oracle is reachable only this way.
ALTER TABLE data_connections ADD COLUMN agent_id uuid;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_agent
    FOREIGN KEY (tenant_id, agent_id) REFERENCES connection_agents (tenant_id, id);
ALTER TABLE data_connections ADD COLUMN agent_tables jsonb
    CHECK (agent_tables IS NULL OR (jsonb_typeof(agent_tables) = 'array' AND octet_length(agent_tables::text) <= 8388608));
ALTER TABLE data_connections ADD COLUMN agent_tables_at timestamptz;

ALTER TABLE data_connections DROP CONSTRAINT data_connections_kind_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_kind_check
    CHECK (kind IN ('postgres', 'mysql', 'sqlserver', 'oracle', 'iceberg_rest', 's3_files', 'azure_files', 'gcs_files', 'snowflake'));
ALTER TABLE data_connections ADD CONSTRAINT data_connections_agent_kind
    CHECK (agent_id IS NULL AND kind <> 'oracle' OR agent_id IS NOT NULL AND kind IN ('postgres', 'mysql', 'sqlserver', 'oracle'));
ALTER TABLE data_connections DROP CONSTRAINT data_connections_host_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_host_check
    CHECK (char_length(host) <= 253 AND (agent_id IS NOT NULL OR char_length(host) >= 1));
ALTER TABLE data_connections DROP CONSTRAINT data_connections_database_name_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_database_name_check
    CHECK (char_length(database_name) <= 128 AND (agent_id IS NOT NULL OR char_length(database_name) >= 1));
ALTER TABLE data_connections DROP CONSTRAINT data_connections_username_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_username_check
    CHECK (char_length(username) <= 128 AND (agent_id IS NOT NULL OR kind IN ('iceberg_rest', 'gcs_files') OR char_length(username) >= 1));

-- One export for an agent to run. `request` carries everything the agent
-- needs (table, cursor, limits); the result is recorded as the import's
-- creator (`actor`), exactly as a run by the worker would be.
CREATE TABLE agent_tasks (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    agent_id      uuid NOT NULL,
    connection_id uuid NOT NULL,
    import_id     uuid NOT NULL,
    actor         uuid NOT NULL REFERENCES users (id),
    target_table  uuid,
    request       jsonb NOT NULL CHECK (jsonb_typeof(request) = 'object' AND octet_length(request::text) <= 4096),
    status        text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'done', 'failed')),
    error         text CHECK (char_length(error) <= 1000),
    created_at    timestamptz NOT NULL DEFAULT now(),
    claimed_at    timestamptz,
    finished_at   timestamptz,
    FOREIGN KEY (tenant_id, agent_id) REFERENCES connection_agents (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, connection_id) REFERENCES data_connections (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, import_id) REFERENCES data_imports (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX agent_tasks_queue ON agent_tasks (agent_id, created_at) WHERE status = 'queued';
CREATE INDEX agent_tasks_open ON agent_tasks (created_at) WHERE status IN ('queued', 'running');
-- One open task per import: a second run waits for the first.
CREATE UNIQUE INDEX agent_tasks_one_open ON agent_tasks (import_id) WHERE status IN ('queued', 'running');

DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['connection_agents', 'agent_tasks'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())', t || '_tenant', t);
    EXECUTE format('GRANT SELECT, INSERT, UPDATE, DELETE ON %I TO rdl_app', t);
  END LOOP;
END $$;

-- The token is the only credential an agent has: a narrow definer function
-- finds its organisation, records the contact and returns who created it.
CREATE FUNCTION app_agent_token(hash text, agent_version text)
    RETURNS TABLE (tenant_id uuid, agent_id uuid, created_by uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    UPDATE connection_agents SET last_seen_at = now(), version = left(agent_version, 40)
     WHERE token_sha256 = hash
     RETURNING connection_agents.tenant_id, connection_agents.id, connection_agents.created_by
$$;
GRANT SELECT, UPDATE ON connection_agents TO rdl_policy;
ALTER FUNCTION app_agent_token(text, text) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_agent_token(text, text) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_agent_token(text, text) TO rdl_app;

-- Tasks nobody finished: queued ones after a day (the agent is not running),
-- claimed ones after `running_hours` (it stopped mid-export). The task and its
-- import are marked failed, across tenants, by the worker's periodic sweep.
CREATE FUNCTION app_expire_agent_tasks(running_hours int)
    RETURNS integer
    LANGUAGE plpgsql SECURITY DEFINER SET search_path = public, pg_temp AS $$
DECLARE n integer;
BEGIN
    WITH gone AS (
        UPDATE agent_tasks SET status = 'failed', finished_at = now(),
               error = CASE WHEN status = 'queued'
                            THEN 'The on-premises agent did not pick up this import within a day. Check that it is running.'
                            ELSE 'The on-premises agent stopped before finishing this import.' END
         WHERE status = 'queued' AND created_at < now() - interval '1 day'
            OR status = 'running' AND claimed_at < now() - make_interval(hours => running_hours)
        RETURNING tenant_id, import_id, error
    )
    UPDATE data_imports d SET last_status = 'failed', last_error = gone.error, updated_at = now()
      FROM gone WHERE d.tenant_id = gone.tenant_id AND d.id = gone.import_id AND d.last_status = 'running';
    GET DIAGNOSTICS n = ROW_COUNT;
    RETURN n;
END $$;
GRANT SELECT, UPDATE ON agent_tasks, data_imports TO rdl_policy;
ALTER FUNCTION app_expire_agent_tasks(int) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_expire_agent_tasks(int) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_expire_agent_tasks(int) TO rdl_app;
