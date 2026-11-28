import type { ConnectionKind, TlsMode } from "../../api/schemas";

export const KIND_LABEL: Record<ConnectionKind, string> = {
  postgres: "PostgreSQL",
  mysql: "MySQL or MariaDB",
  sqlserver: "SQL Server or Azure SQL",
  iceberg_rest: "Iceberg catalog (REST)",
};
export const DEFAULT_PORT: Record<ConnectionKind, number> = { postgres: 5432, mysql: 3306, sqlserver: 1433, iceberg_rest: 443 };
export const isCatalog = (k: ConnectionKind) => k === "iceberg_rest";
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
export const scheduleLabel = (h: number | null) => SCHEDULES.find((s) => s.hours === h)?.label ?? `Every ${h} hours`;
