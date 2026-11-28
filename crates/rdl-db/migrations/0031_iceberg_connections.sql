-- EN-2.1 (TD-052): an Iceberg REST catalog (Polaris / Snowflake Open Catalog,
-- Unity Catalog, Lakekeeper, Nessie, ...) as a connection kind. Its tables are
-- copied in through the same imports as database tables: `database_name` holds
-- the warehouse, `path` the catalog's URL path, `username` the OAuth2 client id
-- (empty when the secret is a bearer token), and an import's `source_schema`
-- the namespace (levels joined by '.').

ALTER TABLE data_connections DROP CONSTRAINT data_connections_kind_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_kind_check
    CHECK (kind IN ('postgres', 'mysql', 'sqlserver', 'iceberg_rest'));

ALTER TABLE data_connections DROP CONSTRAINT data_connections_username_check;
ALTER TABLE data_connections ADD CONSTRAINT data_connections_username_check
    CHECK (char_length(username) <= 128 AND (kind = 'iceberg_rest' OR char_length(username) >= 1));

ALTER TABLE data_connections ADD COLUMN path text NOT NULL DEFAULT ''
    CHECK (char_length(path) <= 256 AND (path = '' OR path ~ '^/[A-Za-z0-9._~/%-]*$'));

-- OAuth2 scope for catalogs that need one (Polaris / Open Catalog:
-- `PRINCIPAL_ROLE:ALL` or a named role); empty = the client's default.
ALTER TABLE data_connections ADD COLUMN oauth_scope text NOT NULL DEFAULT ''
    CHECK (char_length(oauth_scope) <= 200 AND oauth_scope !~ '[[:cntrl:]]');
