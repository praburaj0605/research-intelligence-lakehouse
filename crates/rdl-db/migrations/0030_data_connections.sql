-- EN-1.1 / EN-1.2 / EN-1.5 (TD-051): import from relational databases.
-- A connection is an organisation's read-only route to one database, set up by
-- an admin; its password is encrypted by the application (AES-256-GCM, key from
-- deployment secrets) and never leaves the server. An import copies one table
-- of a connection into a project as a virtual upload, so the normal pipeline
-- (scan, checks, raw original, profile, Iceberg table, lineage) applies.

CREATE TABLE data_connections (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    name              text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 120),
    kind              text NOT NULL CHECK (kind IN ('postgres', 'mysql', 'sqlserver')),
    host              text NOT NULL CHECK (char_length(host) BETWEEN 1 AND 253),
    port              integer NOT NULL CHECK (port BETWEEN 1 AND 65535),
    database_name     text NOT NULL CHECK (char_length(database_name) BETWEEN 1 AND 128),
    username          text NOT NULL CHECK (char_length(username) BETWEEN 1 AND 128),
    tls               text NOT NULL DEFAULT 'verify_full' CHECK (tls IN ('verify_full', 'require', 'disable')),
    secret_ciphertext bytea NOT NULL CHECK (octet_length(secret_ciphertext) <= 4096),
    secret_nonce      bytea NOT NULL CHECK (octet_length(secret_nonce) = 12),
    last_tested_at    timestamptz,
    last_test_error   text CHECK (char_length(last_test_error) <= 1000),
    created_by        uuid NOT NULL REFERENCES users (id),
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, name)
);
ALTER TABLE data_connections ENABLE ROW LEVEL SECURITY;
ALTER TABLE data_connections FORCE ROW LEVEL SECURITY;
CREATE POLICY data_connections_tenant ON data_connections
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON data_connections TO rdl_app;

-- One source table copied into one project table. `mode`: `full` replaces the
-- data on every run (a new version in its own Iceberg table); `incremental`
-- appends rows whose `cursor_column` is greater than the last value seen.
CREATE TABLE data_imports (
    id                uuid PRIMARY KEY,
    tenant_id         uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id        uuid NOT NULL,
    connection_id     uuid NOT NULL,
    source_schema     text NOT NULL CHECK (char_length(source_schema) BETWEEN 1 AND 128),
    source_table      text NOT NULL CHECK (char_length(source_table) BETWEEN 1 AND 128),
    mode              text NOT NULL DEFAULT 'full' CHECK (mode IN ('full', 'incremental')),
    cursor_column     text CHECK (char_length(cursor_column) BETWEEN 1 AND 128),
    cursor_value      text CHECK (char_length(cursor_value) <= 200),
    refresh_hours     integer CHECK (refresh_hours BETWEEN 1 AND 8760),
    next_run_at       timestamptz,
    first_file_id     uuid,
    -- The last run's file, and the cursor it read up to: the cursor moves to
    -- `pending_cursor` only once that file is ingested, so a failed run is re-read.
    last_file_id      uuid,
    pending_cursor    text CHECK (char_length(pending_cursor) <= 200),
    last_status       text NOT NULL DEFAULT 'pending' CHECK (last_status IN ('pending', 'running', 'succeeded', 'failed')),
    last_error        text CHECK (char_length(last_error) <= 1000),
    last_run_at       timestamptz,
    last_row_count    bigint,
    created_by        uuid NOT NULL REFERENCES users (id),
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    UNIQUE (tenant_id, project_id, connection_id, source_schema, source_table),
    CHECK ((mode = 'incremental') = (cursor_column IS NOT NULL)),
    CHECK ((refresh_hours IS NULL) = (next_run_at IS NULL)),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, connection_id) REFERENCES data_connections (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX data_imports_project ON data_imports (tenant_id, project_id, created_at DESC);
CREATE INDEX data_imports_due ON data_imports (next_run_at) WHERE next_run_at IS NOT NULL;
ALTER TABLE data_imports ENABLE ROW LEVEL SECURITY;
ALTER TABLE data_imports FORCE ROW LEVEL SECURITY;
CREATE POLICY data_imports_tenant ON data_imports
    USING (tenant_id = app_tenant_id() AND app_project_visible(project_id))
    WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE, DELETE ON data_imports TO rdl_app;
CREATE TRIGGER data_imports_project_write BEFORE INSERT OR UPDATE ON data_imports
    FOR EACH ROW EXECUTE FUNCTION app_check_project_write('content');

-- Where a file came from when it was not uploaded by hand (shown as lineage).
ALTER TABLE dataset_files ADD COLUMN source jsonb
    CHECK (source IS NULL OR (jsonb_typeof(source) = 'object' AND octet_length(source::text) <= 4096));

-- Full refresh: the new file replaces the target table's data. Its version
-- lives in its own Iceberg table, recorded on the version row; the table's
-- current pointer (dataset_tables.table_name) moves to it.
ALTER TABLE upload_sessions ADD COLUMN target_mode text NOT NULL DEFAULT 'append'
    CHECK (target_mode IN ('append', 'replace'));
ALTER TABLE dataset_files ADD COLUMN target_mode text NOT NULL DEFAULT 'append'
    CHECK (target_mode IN ('append', 'replace'));
ALTER TABLE dataset_table_versions ADD COLUMN catalog_namespace text
    CHECK (char_length(catalog_namespace) BETWEEN 1 AND 255);
ALTER TABLE dataset_table_versions ADD COLUMN table_name text
    CHECK (char_length(table_name) BETWEEN 1 AND 255);
ALTER TABLE dataset_table_versions ADD CONSTRAINT dataset_table_versions_own_table
    CHECK ((catalog_namespace IS NULL) = (table_name IS NULL));
-- Versions stay append-only, except that a full refresh records where earlier
-- versions live: only these two columns may be set.
GRANT UPDATE (catalog_namespace, table_name) ON dataset_table_versions TO rdl_app;

-- Scheduled refreshes (EN-1.2): the worker claims due imports across tenants
-- through this one narrow function, which moves each claimed import's next run
-- forward so it is claimed once.
CREATE FUNCTION app_claim_due_imports(max_rows integer)
    RETURNS TABLE (tenant_id uuid, project_id uuid, import_id uuid, actor_id uuid)
    LANGUAGE sql SECURITY DEFINER SET search_path = public, pg_temp AS $$
    UPDATE data_imports d
       SET next_run_at = now() + make_interval(hours => d.refresh_hours)
      FROM (SELECT id FROM data_imports
             WHERE next_run_at IS NOT NULL AND next_run_at <= now() AND last_status <> 'running'
             ORDER BY next_run_at LIMIT greatest(1, least(max_rows, 500))
             FOR UPDATE SKIP LOCKED) due
     WHERE d.id = due.id
    RETURNING d.tenant_id, d.project_id, d.id, d.created_by
$$;
GRANT SELECT, UPDATE ON data_imports TO rdl_policy;
ALTER FUNCTION app_claim_due_imports(integer) OWNER TO rdl_policy;
REVOKE ALL ON FUNCTION app_claim_due_imports(integer) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION app_claim_due_imports(integer) TO rdl_app;
