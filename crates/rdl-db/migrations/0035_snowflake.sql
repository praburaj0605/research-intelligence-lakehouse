-- EN-2.3 (TD-063): Snowflake as a connection kind, read through its SQL API.
-- `host` is the account host (<account>.snowflakecomputing.com), `database_name`
-- the database, `username` the Snowflake user, and the secret a PKCS#8 private
-- key (key-pair sign-in) or a programmatic access token. A warehouse is needed
-- to run queries; the role is optional (the user's default otherwise).
ALTER TABLE data_connections DROP CONSTRAINT data_connections_kind_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_kind_check
    CHECK (kind IN ('postgres', 'mysql', 'sqlserver', 'iceberg_rest', 's3_files', 'azure_files', 'gcs_files', 'snowflake'));
ALTER TABLE data_connections ADD COLUMN warehouse text NOT NULL DEFAULT ''
    CHECK (char_length(warehouse) <= 255 AND warehouse !~ '[[:cntrl:]"]');
ALTER TABLE data_connections ADD COLUMN role_name text NOT NULL DEFAULT ''
    CHECK (char_length(role_name) <= 255 AND role_name !~ '[[:cntrl:]"]');
