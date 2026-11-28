# Connections

Organisation admins add connections in **Workspace settings → Database connections**. Projects then import tables from them, as whole tables or incrementally, on demand or on a schedule. The platform connects only to hosts that pass the connector policy: public addresses, plus the private networks the operator allows. Secrets are encrypted and never shown again.

| Source | Host | "Database" field | User | Secret |
|---|---|---|---|---|
| PostgreSQL, MySQL/MariaDB, SQL Server | the server | database | a read-only user | password |
| Amazon Redshift | the cluster or workgroup endpoint, port 5439 | database | a read-only user | password |
| Oracle Database | — (through an [on-premises agent](agent.md) only) | | | |
| Snowflake | `<account>.snowflakecomputing.com` | database | user | PKCS#8 private key or programmatic access token |
| Databricks | the workspace host, e.g. `adb-123.azuredatabricks.net` | Unity Catalog catalog | blank, or a service principal's client ID | personal access token, or the service principal's secret |
| Google BigQuery | fixed: `bigquery.googleapis.com` | project ID | — | service account key (JSON) |
| Iceberg REST catalog | the catalog | warehouse | OAuth client ID (optional) | client secret or token |
| Parquet/Delta folders | the storage | bucket or container | access key or account | secret, account key or service account key |

Databases behind a firewall go through an [on-premises agent](agent.md).

## Redshift

Redshift uses the PostgreSQL protocol. Each session is one read-only transaction with a statement timeout. SUPER columns are imported as JSON text, GEOMETRY and GEOGRAPHY as EWKT, VARBYTE as hex.

## Databricks

Imports run through the SQL Statement Execution API on a **SQL warehouse**. Give the SQL warehouse ID from its connection details. Tables are listed from the catalog's `information_schema`.

- **Sign-in.** Leave the user blank and use a personal access token. Or enter a service principal's client ID as the user and its OAuth secret as the secret (machine-to-machine OAuth).
- **Permissions.** The token's identity needs `CAN USE` on the warehouse, plus `USE CATALOG`, `USE SCHEMA` and `SELECT` on what is imported.
- **Large tables.** Results are fetched through external links, as JSON chunks on the workspace's cloud storage. These downloads do not carry the Databricks token, and their hosts must also pass the connector policy. If the operator restricts hosts, allow the workspace's storage host too.
- Arrays, maps and structs are imported as JSON text. Decimals stay exact as text.

## BigQuery

- **Service account.** Create a key for a service account with **BigQuery Data Viewer** on the datasets and **BigQuery Job User** on the project. The platform asks Google for a read-only token (`bigquery.readonly`). The key's `token_uri` must be Google's own. If the operator restricts hosts, allow both `bigquery.googleapis.com` and `oauth2.googleapis.com`.
- **Cost.** Every query sets a cap on bytes billed: ten times the deployment's import size limit, and at least 1 GiB. A query that would scan more fails without being billed. Listing tables runs one small `INFORMATION_SCHEMA` query per dataset location, and BigQuery bills a minimum of 10 MB for each. Reading a table's schema before an export is free.
- Tables are listed as `dataset.table`. Repeated and nested fields, JSON and GEOGRAPHY are imported as JSON text. NUMERIC and BIGNUMERIC stay exact as text. TIMESTAMP is stored in UTC, DATETIME without a time zone.
