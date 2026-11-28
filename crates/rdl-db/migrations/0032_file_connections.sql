-- EN-2.2 (TD-057): Parquet and Delta Lake folders in object storage as
-- connection kinds. `database_name` is the bucket or container, `path` the
-- prefix, `username` the access key id / storage account (empty for GCS),
-- and the secret the key (a service account key JSON for GCS).

ALTER TABLE data_connections DROP CONSTRAINT data_connections_kind_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_kind_check
    CHECK (kind IN ('postgres', 'mysql', 'sqlserver', 'iceberg_rest', 's3_files', 'azure_files', 'gcs_files'));

ALTER TABLE data_connections DROP CONSTRAINT data_connections_username_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_username_check
    CHECK (char_length(username) <= 128 AND (kind IN ('iceberg_rest', 'gcs_files') OR char_length(username) >= 1));
