import type { ConnectionKind, TlsMode } from "../../api/schemas";

export const KIND_LABEL: Record<ConnectionKind, string> = {
  postgres: "PostgreSQL",
  mysql: "MySQL or MariaDB",
  sqlserver: "SQL Server or Azure SQL",
  oracle: "Oracle Database",
  redshift: "Amazon Redshift",
  iceberg_rest: "Iceberg catalog (REST)",
  s3_files: "Parquet or Delta files in S3-compatible storage",
  azure_files: "Parquet or Delta files in Azure Blob / ADLS",
  gcs_files: "Parquet or Delta files in Google Cloud Storage",
  snowflake: "Snowflake",
  databricks: "Databricks",
  bigquery: "Google BigQuery",
};
export const DEFAULT_PORT: Record<ConnectionKind, number> = {
  postgres: 5432,
  mysql: 3306,
  sqlserver: 1433,
  oracle: 1521,
  redshift: 5439,
  iceberg_rest: 443,
  s3_files: 443,
  azure_files: 443,
  gcs_files: 443,
  snowflake: 443,
  databricks: 443,
  bigquery: 443,
};
export const isCatalog = (k: ConnectionKind) => k === "iceberg_rest";
/** Databases an on-premises agent can read (EN-1.4); Oracle only that way. */
export const AGENT_KINDS: ConnectionKind[] = [
  "postgres",
  "mysql",
  "sqlserver",
  "oracle",
];
export const isFiles = (k: ConnectionKind) =>
  k === "s3_files" || k === "azure_files" || k === "gcs_files";

/** How the shared connection fields read for each kind (EN-2.2). */
export interface FieldLabels {
  host?: string;
  database: string;
  username?: string;
  password: string;
  usernameOptional?: boolean;
  path?: string;
  /** The host is derived (Azure) or fixed (GCS), so it is not asked for. */
  fixedHost?: (username: string) => string;
  /** Always TLS with a checked certificate: no encryption choice. */
  tlsOnly?: boolean;
  /** Snowflake and Databricks: the warehouse (required), with its label and hint. */
  warehouse?: { label: string; hint: string };
  /** Snowflake: a role to use. */
  role?: boolean;
}
const DATABASE: FieldLabels = {
  host: "Host",
  database: "Database name",
  username: "Username",
  password: "Password",
};
export const FIELDS: Record<ConnectionKind, FieldLabels> = {
  postgres: DATABASE,
  mysql: DATABASE,
  sqlserver: DATABASE,
  oracle: DATABASE,
  redshift: DATABASE,
  iceberg_rest: {
    host: "Host",
    database: "Warehouse",
    username: "Client ID",
    usernameOptional: true,
    password: "Client secret or token",
    path: "URL path",
  },
  s3_files: {
    host: "Endpoint host",
    database: "Bucket",
    username: "Access key ID",
    password: "Secret access key",
    path: "Folder",
  },
  azure_files: {
    database: "Container",
    username: "Storage account",
    password: "Account key",
    path: "Folder",
    fixedHost: (a) => `${a.trim().toLowerCase()}.blob.core.windows.net`,
  },
  gcs_files: {
    database: "Bucket",
    password: "Service account key (JSON)",
    path: "Folder",
    fixedHost: () => "storage.googleapis.com",
  },
  snowflake: {
    host: "Account host",
    database: "Database",
    username: "User",
    password: "Private key (PEM) or access token",
    tlsOnly: true,
    warehouse: {
      label: "Warehouse",
      hint: "Runs the import queries; an extra-small one is enough.",
    },
    role: true,
  },
  databricks: {
    host: "Workspace host",
    database: "Catalog",
    username: "Service principal client ID",
    usernameOptional: true,
    password: "Access token or client secret",
    tlsOnly: true,
    warehouse: {
      label: "SQL warehouse ID",
      hint: "From the SQL warehouse's connection details. It runs the import queries.",
    },
  },
  bigquery: {
    database: "Project ID",
    password: "Service account key (JSON)",
    fixedHost: () => "bigquery.googleapis.com",
  },
};
export const TLS_LABEL: Record<TlsMode, string> = {
  verify_full: "Encrypted, certificate checked (recommended)",
  require: "Encrypted, any certificate",
  disable: "Not encrypted",
};
/** Refresh choices, in hours; null = only when someone asks. */
export const SCHEDULES: { hours: number | null; label: string }[] = [
  { hours: null, label: "Only when I ask" },
  { hours: 1, label: "Every hour" },
  { hours: 24, label: "Every day" },
  { hours: 168, label: "Every week" },
];
export const scheduleLabel = (h: number | null) =>
  SCHEDULES.find((s) => s.hours === h)?.label ?? `Every ${h} hours`;
