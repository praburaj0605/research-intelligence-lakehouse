-- US-6.7: versioned tables. A file can be appended to an existing table of
-- its project; each append is an Iceberg snapshot recorded here, so queries
-- and analyses can name the exact data they ran on.
ALTER TABLE dataset_tables ADD CONSTRAINT dataset_tables_tenant_id_unique UNIQUE (tenant_id, id);

ALTER TABLE upload_sessions ADD COLUMN target_table_id uuid;
ALTER TABLE upload_sessions ADD CONSTRAINT upload_sessions_target_table
    FOREIGN KEY (tenant_id, target_table_id) REFERENCES dataset_tables (tenant_id, id) ON DELETE CASCADE;
ALTER TABLE dataset_files ADD COLUMN target_table_id uuid;
ALTER TABLE dataset_files ADD CONSTRAINT dataset_files_target_table
    FOREIGN KEY (tenant_id, target_table_id) REFERENCES dataset_tables (tenant_id, id) ON DELETE CASCADE;

CREATE TABLE dataset_table_versions (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    table_id        uuid NOT NULL,
    dataset_file_id uuid NOT NULL,
    version         integer NOT NULL CHECK (version >= 1),
    snapshot_id     bigint NOT NULL,
    rows_added      bigint NOT NULL CHECK (rows_added >= 0),
    total_rows      bigint NOT NULL CHECK (total_rows >= 0),
    column_count    integer NOT NULL CHECK (column_count >= 0),
    added_columns   jsonb NOT NULL DEFAULT '[]',
    job_id          uuid,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, table_id, version),
    UNIQUE (tenant_id, table_id, snapshot_id),
    UNIQUE (tenant_id, dataset_file_id),
    FOREIGN KEY (tenant_id, table_id) REFERENCES dataset_tables (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, dataset_file_id) REFERENCES dataset_files (tenant_id, id) ON DELETE CASCADE
);
INSERT INTO dataset_table_versions (id, tenant_id, table_id, dataset_file_id, version, snapshot_id, rows_added,
                                    total_rows, column_count, job_id, created_at)
SELECT gen_random_uuid(), tenant_id, id, dataset_file_id, 1, snapshot_id, row_count, row_count, column_count, job_id, created_at
FROM dataset_tables;

ALTER TABLE dataset_table_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE dataset_table_versions FORCE  ROW LEVEL SECURITY;
CREATE POLICY dataset_table_versions_tenant ON dataset_table_versions
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON dataset_table_versions TO rdl_app;
