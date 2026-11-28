-- EN-2.4 (TD-065): Amazon Redshift (PostgreSQL protocol), Databricks (SQL
-- Statement Execution API; `warehouse` holds the SQL warehouse id and
-- `database_name` the Unity Catalog catalog) and Google BigQuery (REST jobs
-- API; `database_name` is the project, the secret a service account key).
-- Databricks signs in with a token, or OAuth with a service principal when a
-- client id is given as the user; BigQuery has no user.
ALTER TABLE data_connections DROP CONSTRAINT data_connections_kind_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_kind_check
    CHECK (kind IN ('postgres', 'mysql', 'sqlserver', 'oracle', 'redshift', 'iceberg_rest', 's3_files', 'azure_files', 'gcs_files',
                    'snowflake', 'databricks', 'bigquery'));
ALTER TABLE data_connections DROP CONSTRAINT data_connections_username_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_username_check
    CHECK (char_length(username) <= 128
           AND (agent_id IS NOT NULL OR kind IN ('iceberg_rest', 'gcs_files', 'databricks', 'bigquery') OR char_length(username) >= 1));
