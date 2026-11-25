-- Dataset profiles (US-5.1, 5.2). One row per profiling run of a dataset
-- file; versions increase so earlier profiles stay reproducible.
CREATE TABLE dataset_profiles (
    id              uuid PRIMARY KEY,
    tenant_id       uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    dataset_file_id uuid NOT NULL,
    version         integer NOT NULL CHECK (version >= 1),
    row_count       bigint NOT NULL,
    column_count    integer NOT NULL,
    duplicate_rows  bigint NOT NULL,
    columns         jsonb NOT NULL CHECK (pg_column_size(columns) <= 2097152),
    job_id          uuid,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, dataset_file_id, version),
    FOREIGN KEY (tenant_id, dataset_file_id) REFERENCES dataset_files (tenant_id, id) ON DELETE CASCADE
);

ALTER TABLE dataset_profiles ENABLE ROW LEVEL SECURITY;
ALTER TABLE dataset_profiles FORCE  ROW LEVEL SECURITY;
CREATE POLICY dataset_profiles_tenant ON dataset_profiles
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT ON dataset_profiles TO rdl_app;
