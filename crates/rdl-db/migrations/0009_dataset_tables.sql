-- Silver Iceberg tables (US-6.2). One table per dataset file; the catalog
-- (Lakekeeper, TD-019) holds the table metadata, this registry links it to
-- the tenant, project and file under row-level security.
CREATE TABLE dataset_tables (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id      uuid NOT NULL,
    dataset_file_id uuid NOT NULL,
    catalog_namespace text NOT NULL CHECK (char_length(catalog_namespace) BETWEEN 1 AND 255),
    table_name      text NOT NULL CHECK (char_length(table_name) BETWEEN 1 AND 255),
    location        text NOT NULL CHECK (char_length(location) <= 2048),
    snapshot_id     bigint NOT NULL,
    row_count       bigint NOT NULL CHECK (row_count >= 0),
    column_count    integer NOT NULL CHECK (column_count >= 0),
    schema          jsonb NOT NULL CHECK (pg_column_size(schema) <= 2097152),
    job_id          uuid,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, dataset_file_id),
    UNIQUE (tenant_id, catalog_namespace, table_name),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, dataset_file_id) REFERENCES dataset_files (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX dataset_tables_project ON dataset_tables (tenant_id, project_id, created_at DESC);

ALTER TABLE dataset_tables ENABLE ROW LEVEL SECURITY;
ALTER TABLE dataset_tables FORCE  ROW LEVEL SECURITY;
CREATE POLICY dataset_tables_tenant ON dataset_tables
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON dataset_tables TO rdl_app;
