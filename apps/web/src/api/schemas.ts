// Runtime-validated API contracts. Responses are parsed, not trusted.
import { z } from "zod";

export const TenantWithRole = z.object({
  id: z.string().uuid(),
  kind: z.enum(["personal", "organization"]),
  name: z.string(),
  role: z.string(),
});
export type TenantWithRole = z.infer<typeof TenantWithRole>;

export const Me = z.object({
  user_id: z.string().uuid(),
  subject: z.string(),
  personal_tenant_id: z.string().uuid(),
  tenants: z.array(TenantWithRole),
});
export type Me = z.infer<typeof Me>;

export const Workspace = z.object({
  id: z.string().uuid(),
  tenant_id: z.string().uuid(),
  name: z.string(),
});
export type Workspace = z.infer<typeof Workspace>;

export const Project = z.object({
  id: z.string().uuid(),
  tenant_id: z.string().uuid(),
  workspace_id: z.string().uuid(),
  title: z.string(),
  description: z.string(),
  domain: z.string(),
  questions: z.array(z.string()),
  tags: z.array(z.string()),
  created_at: z.string(),
  archived_at: z.string().nullable().catch(null),
  deletion_requested_at: z.string().nullable().catch(null),
});
export type Project = z.infer<typeof Project>;

export const ApiErrorBody = z.object({
  error: z.object({ code: z.string(), message: z.string() }),
});

export const AuditRecord = z.object({
  id: z.string().uuid(),
  tenant_id: z.string().uuid(),
  actor_id: z.string().uuid().nullable(),
  action: z.string(),
  resource_type: z.string(),
  resource_id: z.string().uuid().nullable(),
  outcome: z.enum(["success", "denied", "failure"]),
  request_id: z.string().nullable(),
  metadata: z.record(z.string(), z.unknown()),
  occurred_at: z.string(),
});
export type AuditRecord = z.infer<typeof AuditRecord>;

export const AuditPage = z.object({
  events: z.array(AuditRecord),
  next_before: z.string().nullable(),
});
export type AuditPage = z.infer<typeof AuditPage>;

export const Job = z.object({
  id: z.string().uuid(),
  kind: z.string(),
  status: z.enum(["queued", "running", "succeeded", "failed", "cancelled"]),
  attempts: z.number(),
  progress: z.number().nullable(),
  error: z.string().nullable(),
});
export type Job = z.infer<typeof Job>;

export const DatasetFile = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  original_name: z.string(),
  format: z.string().nullable(),
  size: z.number(),
  sha256: z.string(),
  status: z.enum(["quarantined", "processing", "ready", "rejected", "failed"]),
  rejection_reason: z.string().nullable(),
  row_count: z.number().nullable(),
  column_count: z.number().nullable(),
  ingest_job_id: z.string().uuid().nullable(),
  created_at: z.string(),
  /** `document` files are kept as uploaded and never become tables (US-3.3). */
  kind: z.enum(["dataset", "document"]).catch("dataset"),
});
export type DatasetFile = z.infer<typeof DatasetFile>;

export const UploadSessionResponse = z.object({
  session: z.object({
    id: z.string().uuid(),
    file_name: z.string(),
    declared_size: z.number(),
  }),
  recommended_part_size: z.number(),
  max_part_size: z.number(),
  max_parts: z.number(),
});
export type UploadSessionResponse = z.infer<typeof UploadSessionResponse>;

export const CompletedUpload = z.object({ file: DatasetFile, job: Job });
export type CompletedUpload = z.infer<typeof CompletedUpload>;

export const ColumnProfile = z.object({
  name: z.string(),
  data_type: z.string(),
  kind: z.enum(["numeric", "text", "boolean", "temporal", "other"]),
  count: z.number(),
  nulls: z.number(),
  null_fraction: z.number(),
  distinct: z.number(),
  distinct_is_lower_bound: z.boolean(),
  likely_identifier: z.boolean(),
  numeric: z
    .object({
      min: z.number(),
      max: z.number(),
      mean: z.number(),
      stddev: z.number(),
      median: z.number(),
    })
    .optional(),
  text: z
    .object({
      min_length: z.number(),
      max_length: z.number(),
      blank: z.number(),
    })
    .optional(),
  boolean: z
    .object({ true_count: z.number(), false_count: z.number() })
    .optional(),
  temporal: z.object({ min: z.string(), max: z.string() }).optional(),
  top_values: z
    .array(z.object({ value: z.string(), count: z.number() }))
    .optional(),
  /** What the column probably means (US-5.3); absent in profiles made before it. */
  semantic: z
    .object({
      role: z.string(),
      unit: z.string().optional(),
      confidence: z.number(),
      evidence: z.array(z.string()),
    })
    .optional(),
});
export type ColumnProfile = z.infer<typeof ColumnProfile>;

export const MEANING_ROLES = [
  "identifier",
  "date",
  "measure",
  "category",
  "flag",
  "contact",
  "text",
  "other",
] as const;
export type MeaningRole = (typeof MEANING_ROLES)[number];

const SuggestionSide = z.object({
  table_id: z.string().uuid(),
  table: z.string(),
  column: z.string(),
});
/** A suggestion about the project's data, reviewed by a researcher (US-5.4, 5.5). */
export const Suggestion = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  kind: z.enum(["column_meaning", "join"]),
  subject_key: z.string(),
  proposal: z.object({
    // column_meaning
    table_id: z.string().uuid().optional(),
    table: z.string().optional(),
    column: z.string().optional(),
    role: z.string().optional(),
    unit: z.string().nullable().optional(),
    // join
    left: SuggestionSide.optional(),
    right: SuggestionSide.optional(),
    cardinality: z
      .enum(["one_to_one", "many_to_one", "many_to_many"])
      .optional(),
    left_coverage: z.number().optional(),
    right_coverage: z.number().optional(),
  }),
  confidence: z.number(),
  evidence: z.array(z.string()),
  status: z.enum(["proposed", "accepted", "rejected"]),
  decision: z
    .object({
      role: z.string().optional(),
      unit: z.string().nullable().optional(),
      note: z.string().optional(),
    })
    .nullable(),
  decided_by: z.string().uuid().nullable(),
  decided_at: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type Suggestion = z.infer<typeof Suggestion>;
export interface SuggestionDecision {
  status: Suggestion["status"];
  role?: string;
  unit?: string;
  note?: string;
}

export const DatasetProfile = z.object({
  id: z.string().uuid(),
  dataset_file_id: z.string().uuid(),
  version: z.number(),
  row_count: z.number(),
  column_count: z.number(),
  duplicate_rows: z.number(),
  columns: z.array(ColumnProfile),
  created_at: z.string(),
});
export type DatasetProfile = z.infer<typeof DatasetProfile>;

export const DatasetTable = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  dataset_file_id: z.string().uuid(),
  catalog_namespace: z.string(),
  table_name: z.string(),
  alias: z.string(),
  title: z.string().optional(),
  description: z.string().optional(),
  tags: z.array(z.string()).optional(),
  /** 64-bit Iceberg id, kept as a string (exceeds JS number precision). */
  snapshot_id: z.string().regex(/^-?\d+$/),
  row_count: z.number(),
  column_count: z.number(),
  created_at: z.string(),
  updated_at: z.string(),
  sensitivity: z
    .enum(["public", "internal", "confidential", "sensitive", "restricted"])
    .catch("internal"),
  sensitive_columns: z.array(z.string()).catch([]),
  classified_by: z.string().uuid().nullable().catch(null),
  classified_at: z.string().nullable().catch(null),
  classification_note: z.string().catch(""),
});
export type DatasetTable = z.infer<typeof DatasetTable>;
export type Sensitivity = DatasetTable["sensitivity"];

const Cell = z.union([z.string(), z.number(), z.boolean(), z.null()]);
const Column = z.object({ name: z.string(), data_type: z.string() });

export const QueryResponse = z.object({
  run_id: z.string().uuid(),
  columns: z.array(Column),
  rows: z.array(z.array(Cell)),
  row_count: z.number(),
  truncated: z.boolean(),
  elapsed_ms: z.number(),
  tables: z.array(z.string()),
});
export type QueryResponse = z.infer<typeof QueryResponse>;

export const QueryRun = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  actor_id: z.string().uuid(),
  mode: z.enum(["interactive", "job"]),
  sql_text: z.string(),
  snapshots: z.record(z.string(), z.string()),
  status: z.enum(["queued", "running", "succeeded", "failed", "cancelled"]),
  error_code: z.string().nullable(),
  error_message: z.string().nullable(),
  row_count: z.number().nullable(),
  truncated: z.boolean().nullable(),
  elapsed_ms: z.number().nullable(),
  result_bytes: z.number().nullable(),
  job_id: z.string().uuid().nullable(),
  created_at: z.string(),
  finished_at: z.string().nullable(),
});
export type QueryRun = z.infer<typeof QueryRun>;

export const ResultPage = z.object({
  columns: z.array(Column),
  rows: z.array(z.array(Cell)),
  offset: z.number(),
  total_rows: z.number(),
});
export type ResultPage = z.infer<typeof ResultPage>;

export const ExplainResponse = z.object({ plan: z.string() });
export type ExplainResponse = z.infer<typeof ExplainResponse>;

export const DatasetSearchHit = z.object({
  table_id: z.string().uuid(),
  project_id: z.string().uuid(),
  project_title: z.string(),
  dataset_file_id: z.string().uuid(),
  alias: z.string(),
  title: z.string(),
  description: z.string(),
  tags: z.array(z.string()),
  row_count: z.number(),
  column_count: z.number(),
  matched_columns: z.array(z.string()),
  rank: z.number(),
  /** TD-068: how close in meaning, when the search used embeddings. */
  similarity: z.number().nullable().default(null),
});
export type DatasetSearchHit = z.infer<typeof DatasetSearchHit>;

export const AiPolicy = z.object({
  enabled: z.boolean(),
  allow_sample_values: z.boolean(),
  runs_per_day: z.number().nullable(),
  /** A named provider of this deployment; null = its default (US-10.6). */
  provider: z.string().nullable().catch(null),
});
export type AiPolicy = z.infer<typeof AiPolicy>;

export const AiProviderOption = z.object({
  name: z.string().nullable(),
  label: z.string(),
});
export type AiProviderOption = z.infer<typeof AiProviderOption>;
export const ProviderTest = z.object({
  ok: z.boolean(),
  label: z.string().nullable(),
  model: z.string().nullable(),
  latency_ms: z.number(),
  error: z.string().nullable(),
});
export type ProviderTest = z.infer<typeof ProviderTest>;
export const AiUsage = z.object({
  provider: z.string().nullable(),
  model: z.string().nullable(),
  runs: z.number(),
  failed_runs: z.number(),
  calls: z.number(),
  input_tokens: z.number(),
  output_tokens: z.number(),
  avg_latency_ms: z.number(),
});
export type AiUsage = z.infer<typeof AiUsage>;

const texts = z.array(z.string()).catch([]);
/** The proposed analysis plan. Model-shaped JSON: every field tolerates absence. */
export const AiPlan = z.object({
  understanding: z.string().catch(""),
  datasets: texts,
  steps: texts,
  assumptions: texts,
  expected_output: z.string().catch(""),
  limitations: texts,
  /** One statistical analysis to run after approval (TD-035). */
  analysis: z
    .object({
      type: z.string(),
      table: z.string(),
      params: z.record(z.string(), z.unknown()).catch({}),
    })
    .nullable()
    .catch(null),
});
export type AiPlan = z.infer<typeof AiPlan>;

export const AiClaim = z.object({
  text: z.string(),
  kind: z.enum(["result", "inference", "hypothesis"]).catch("inference"),
  evidence: texts,
  verified: z.boolean(),
  problems: texts,
});
export type AiClaim = z.infer<typeof AiClaim>;

export const AiEvidence = z.object({
  id: z.string(),
  query_run_id: z.string().nullable().catch(null),
  sql_sha256: z.string().catch(""),
  output_sha256: z.string().catch(""),
  rows: z.number().catch(0),
  truncated: z.boolean().catch(false),
  /** E2: the statistical result. */
  stats_run_id: z.string().nullable().catch(null),
  analysis: z.string().catch(""),
  table: z.string().catch(""),
  n: z.number().nullable().catch(null),
});

export const AiAnswer = z.object({
  summary: z.string().catch(""),
  claims: z.array(AiClaim).catch([]),
  limitations: texts,
  next_steps: texts,
  verified: z.boolean().catch(false),
  unverified_claims: z.number().catch(0),
  evidence: z.array(AiEvidence).catch([]),
});
export type AiAnswer = z.infer<typeof AiAnswer>;

export const AiRun = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  actor_id: z.string().uuid(),
  question: z.string(),
  status: z.enum([
    "planning",
    "awaiting_approval",
    "executing",
    "succeeded",
    "failed",
    "rejected",
    "cancelled",
  ]),
  category: z.string().nullable(),
  plan: AiPlan.nullable(),
  sql_text: z.string().nullable(),
  query_run_id: z.string().uuid().nullable(),
  answer: AiAnswer.nullable(),
  error_message: z.string().nullable(),
  job_id: z.string().uuid().nullable(),
  stats_run_id: z.string().uuid().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type AiRun = z.infer<typeof AiRun>;

export const AiStep = z.object({
  seq: z.number(),
  kind: z.string(),
  name: z.string(),
  ok: z.boolean(),
  model: z.string().nullable(),
  input_tokens: z.number().nullable(),
  output_tokens: z.number().nullable(),
  latency_ms: z.number().nullable(),
  prompt_sha256: z.string().nullable(),
  detail: z.record(z.string(), z.unknown()),
  created_at: z.string(),
});
export type AiStep = z.infer<typeof AiStep>;

const num = z.number().nullable().catch(null);
export const StatsAssumption = z.object({
  name: z.string(),
  test: z.string().nullable().catch(null),
  statistic: num,
  p_value: num,
  passed: z.boolean().nullable().catch(null),
  note: z.string().nullable().catch(null),
});
export type StatsAssumption = z.infer<typeof StatsAssumption>;

export const StatsTable = z.object({
  name: z.string(),
  columns: z.array(z.string()),
  rows: z.array(
    z.array(z.union([z.string(), z.number(), z.boolean(), z.null()])),
  ),
});
export type StatsTable = z.infer<typeof StatsTable>;

/** Engine figures: drawn by kind; unknown kinds are skipped. */
export const StatsFigure = z.union([
  z.object({
    kind: z.literal("histogram"),
    title: z.string(),
    data: z.object({ edges: z.array(num), counts: z.array(z.number()) }),
  }),
  z.object({
    kind: z.literal("bar"),
    title: z.string(),
    data: z.object({
      labels: z.array(z.string()),
      counts: z.array(z.number()),
    }),
  }),
  z.object({
    kind: z.literal("scatter"),
    title: z.string(),
    x: z.string(),
    y: z.string(),
    data: z.object({
      x: z.array(num),
      y: z.array(num),
      sampled: z.boolean().catch(false),
    }),
  }),
  z.object({
    kind: z.literal("box"),
    title: z.string(),
    data: z.array(
      z.object({
        label: z.union([z.string(), z.number(), z.boolean(), z.null()]),
        n: z.number(),
        q1: num,
        median: num,
        q3: num,
        whisker_low: num,
        whisker_high: num,
      }),
    ),
  }),
  z.object({ kind: z.string() }).passthrough(),
]);
export type StatsFigure = z.infer<typeof StatsFigure>;

export const StatsResult = z.object({
  analysis: z.string(),
  method: z.string(),
  n: z.number(),
  statistic: z
    .object({
      name: z.string(),
      value: num,
      df: z.union([z.number(), z.array(z.number()), z.null()]).catch(null),
    })
    .nullable()
    .catch(null),
  p_value: num,
  effect_size: z
    .object({
      name: z.string(),
      value: num,
      ci: z.array(num).nullable().catch(null),
      interpretation: z.string().nullable().catch(null),
    })
    .nullable()
    .catch(null),
  ci: z
    .object({
      name: z.string(),
      estimate: num,
      level: z.number(),
      low: num,
      high: num,
    })
    .optional()
    .catch(undefined),
  assumptions: z.array(StatsAssumption).catch([]),
  alternatives: z
    .array(
      z.object({
        method: z.string(),
        statistic: z.object({ name: z.string(), value: num }),
        p_value: num,
      }),
    )
    .catch([]),
  warnings: z.array(z.string()).catch([]),
  tables: z.array(StatsTable).catch([]),
  figures: z.array(StatsFigure).catch([]),
  summary: z.string().catch(""),
});
export type StatsResult = z.infer<typeof StatsResult>;

export const StatsRun = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  actor_id: z.string().uuid(),
  analysis: z.enum([
    "describe",
    "correlation",
    "ttest",
    "chisquare",
    "anova",
    "regression",
  ]),
  params: z.record(z.string(), z.unknown()),
  table_alias: z.string(),
  sql_text: z.string(),
  sql_sha256: z.string(),
  pins: z.record(z.string(), z.string()),
  snapshots: z.record(z.string(), z.string()).nullable(),
  seed: z.number(),
  rerun_of: z.string().uuid().nullable(),
  status: z.enum(["queued", "running", "succeeded", "failed", "cancelled"]),
  error_code: z.string().nullable(),
  error_message: z.string().nullable(),
  input_rows: z.number().nullable(),
  result: StatsResult.nullable(),
  engine: z.record(z.string(), z.string()).nullable(),
  output_sha256: z.string().nullable(),
  elapsed_ms: z.number().nullable(),
  job_id: z.string().uuid().nullable(),
  created_at: z.string(),
  finished_at: z.string().nullable(),
});
export type StatsRun = z.infer<typeof StatsRun>;
export type StatsAnalysis = StatsRun["analysis"];

export const ReportBlock = z.discriminatedUnion("type", [
  z.object({ type: z.literal("text"), heading: z.string(), body: z.string() }),
  z.object({
    type: z.literal("stats_run"),
    id: z.string().uuid(),
    note: z.string(),
  }),
  z.object({
    type: z.literal("query_run"),
    id: z.string().uuid(),
    note: z.string(),
  }),
  z.object({
    type: z.literal("copilot"),
    id: z.string().uuid(),
    note: z.string(),
  }),
]);
export type ReportBlock = z.infer<typeof ReportBlock>;

export const Report = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  created_by: z.string().uuid(),
  title: z.string(),
  template: z.enum(["research_report", "blank"]),
  status: z.enum(["draft", "final"]),
  blocks: z.array(ReportBlock),
  document_sha256: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
  finalized_at: z.string().nullable(),
});
export type Report = z.infer<typeof Report>;
export type ReportExport = "report.pdf" | "report.md" | "report.html" | "bundle.zip";

/** A link to a final report (TD-067): members of the organisation, or anyone with it. */
export const ReportShare = z.object({
  id: z.string().uuid(),
  report_id: z.string().uuid(),
  audience: z.enum(["organisation", "link"]),
  created_by: z.string().uuid(),
  created_at: z.string(),
  expires_at: z.string(),
  revoked_at: z.string().nullable(),
  view_count: z.number(),
  last_viewed_at: z.string().nullable(),
});
export type ReportShare = z.infer<typeof ReportShare>;
/** The token is returned once, when the share is made. */
export const CreatedShare = ReportShare.extend({ token: z.string() });
export type CreatedShare = z.infer<typeof CreatedShare>;

export const ProjectRole = z.enum([
  "project_owner",
  "researcher",
  "collaborator",
  "read_only",
]);
export type ProjectRole = z.infer<typeof ProjectRole>;
export const ProjectMember = z.object({
  user_id: z.string().uuid(),
  email: z.string().nullable(),
  display_name: z.string().nullable(),
  role: ProjectRole,
  added_by: z.string().uuid(),
  created_at: z.string(),
});
export type ProjectMember = z.infer<typeof ProjectMember>;
export const ProjectAccessView = z.object({
  visibility: z.enum(["tenant", "members"]),
  my_role: ProjectRole.nullable(),
  can_manage: z.boolean(),
  members: z.array(ProjectMember),
});
export type ProjectAccessView = z.infer<typeof ProjectAccessView>;

export const ClassificationView = z.object({
  table: DatasetTable,
  suggested_sensitivity: z.enum([
    "public",
    "internal",
    "confidential",
    "sensitive",
    "restricted",
  ]),
  suggested_sensitive_columns: z.array(z.string()),
  columns: z.array(z.string()),
  can_classify: z.boolean(),
});
export type ClassificationView = z.infer<typeof ClassificationView>;

export const TenantQuotas = z.object({
  queries_per_day: z.number().nullable(),
  max_concurrent_queries: z.number().nullable(),
  max_interactive_rows: z.number().nullable(),
  max_job_rows: z.number().nullable(),
  query_memory_mb: z.number().nullable(),
  allow_export: z.boolean(),
  archive_retention_days: z.number().nullable().catch(null),
});
export type TenantQuotas = z.infer<typeof TenantQuotas>;

export const SsoRole = z.enum([
  "tenant_admin",
  "workspace_owner",
  "project_owner",
  "researcher",
  "data_steward",
  "collaborator",
  "auditor",
  "read_only",
]);
export type SsoRole = z.infer<typeof SsoRole>;

/** Organisation roles (TD-050); the same set an SSO mapping may grant (never platform_admin). */
export const TenantRole = SsoRole;
export type TenantRole = SsoRole;

export const CreatedTenant = z.object({
  id: z.string().uuid(),
  kind: z.enum(["personal", "organization"]),
  name: z.string(),
});
export type CreatedTenant = z.infer<typeof CreatedTenant>;

export const TenantMembers = z.object({
  members: z.array(
    z.object({
      user_id: z.string().uuid(),
      email: z.string().nullable(),
      display_name: z.string().nullable(),
      role: TenantRole,
      source: z.enum(["manual", "invitation", "sso", "support"]),
      joined_at: z.string(),
      is_owner: z.boolean().optional(),
      valid_until: z.string().nullish(),
      is_guest: z.boolean().optional(),
    }),
  ),
  invitations: z.array(
    z.object({
      email: z.string(),
      role: TenantRole,
      invited_at: z.string(),
      expires_at: z.string(),
    }),
  ),
});
export type TenantMembers = z.infer<typeof TenantMembers>;
export const SsoMapping = z.object({
  enabled: z.boolean(),
  group_claim: z.string(),
  group_roles: z.array(z.object({ group: z.string(), role: SsoRole })),
  email_domains: z.array(z.string()),
  domain_role: SsoRole.nullable(),
  deprovision: z.boolean(),
});
export type SsoMapping = z.infer<typeof SsoMapping>;

/** The workspace brand colour (TD-048); null is the product default. */
export const Branding = z.object({
  brand_color: z
    .string()
    .regex(/^#[0-9a-f]{6}$/)
    .nullable(),
  default_theme: z
    .enum(["ledger", "console", "atlas", "blueprint", "monolith"])
    .nullable()
    .optional(),
});
export type Branding = z.infer<typeof Branding>;

/** Database connections and imports (EN-1.1, TD-051). Passwords are write-only. */
export const ConnectionKind = z.enum([
  "postgres",
  "mysql",
  "sqlserver",
  "oracle",
  "redshift",
  "iceberg_rest",
  "s3_files",
  "azure_files",
  "gcs_files",
  "snowflake",
  "databricks",
  "bigquery",
]);
export type ConnectionKind = z.infer<typeof ConnectionKind>;
export const TlsMode = z.enum(["verify_full", "require", "disable"]);
export type TlsMode = z.infer<typeof TlsMode>;
export const DataConnection = z.object({
  id: z.string().uuid(),
  name: z.string(),
  kind: ConnectionKind,
  host: z.string(),
  port: z.number().int(),
  database_name: z.string(),
  username: z.string(),
  path: z.string(),
  oauth_scope: z.string(),
  warehouse: z.string().default(""),
  role_name: z.string().default(""),
  tls: TlsMode,
  /** EN-1.4: read through this on-premises agent; host and credentials are in its configuration. */
  agent_id: z.string().uuid().nullable().default(null),
  agent_tables_at: z.string().nullable().default(null),
  last_tested_at: z.string().nullable(),
  last_test_error: z.string().nullable(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type DataConnection = z.infer<typeof DataConnection>;
export interface ConnectionInput {
  name: string;
  kind: ConnectionKind;
  host: string;
  port: number;
  database_name: string;
  username: string;
  path: string;
  oauth_scope: string;
  warehouse?: string;
  role_name?: string;
  password?: string;
  tls: TlsMode;
  agent_id?: string | null;
}
export const ConnectionTest = z.object({
  ok: z.boolean(),
  error: z.string().nullable(),
  tables: z.number().int(),
});
export type ConnectionTest = z.infer<typeof ConnectionTest>;
export const SourceTable = z.object({
  schema: z.string(),
  name: z.string(),
  columns: z.array(
    z.object({
      name: z.string(),
      source_type: z.string(),
      cursor: z.boolean(),
    }),
  ),
});
export type SourceTable = z.infer<typeof SourceTable>;
export const DataImport = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  connection_id: z.string().uuid(),
  source_schema: z.string(),
  source_table: z.string(),
  mode: z.enum(["full", "incremental"]),
  cursor_column: z.string().nullable(),
  cursor_value: z.string().nullable(),
  refresh_hours: z.number().int().nullable(),
  next_run_at: z.string().nullable(),
  table_id: z.string().uuid().nullable(),
  last_status: z.enum(["pending", "running", "succeeded", "failed"]),
  last_error: z.string().nullable(),
  last_run_at: z.string().nullable(),
  last_row_count: z.number().int().nullable(),
  created_by: z.string().uuid(),
  created_at: z.string(),
});
export type DataImport = z.infer<typeof DataImport>;
export interface NewImport {
  connection_id: string;
  schema: string;
  table: string;
  mode: "full" | "incremental";
  cursor_column?: string;
  refresh_hours?: number | null;
}
export const ScimToken = z.object({
  id: z.string(),
  name: z.string(),
  created_by: z.string(),
  created_at: z.string(),
  last_used_at: z.string().nullable(),
});
export type ScimToken = z.infer<typeof ScimToken>;
export const CreatedScimToken = ScimToken.extend({ secret: z.string() });
export type CreatedScimToken = z.infer<typeof CreatedScimToken>;

/** EN-1.4: an on-premises agent; its token is shown once, at creation. */
export const ConnectionAgent = z.object({
  id: z.string(),
  name: z.string(),
  created_by: z.string(),
  created_at: z.string(),
  last_seen_at: z.string().nullable(),
  version: z.string().nullable(),
});
export type ConnectionAgent = z.infer<typeof ConnectionAgent>;
export const CreatedAgent = ConnectionAgent.extend({ token: z.string() });
export type CreatedAgent = z.infer<typeof CreatedAgent>;
export const PlanResult = z.object({
  schema: z.string(),
  table: z.string(),
  ok: z.boolean(),
  error: z.string().nullable(),
  import_id: z.string().nullable(),
});
export type PlanResult = z.infer<typeof PlanResult>;
export const Reconciliation = z.object({
  source_rows: z.number().nullable(),
  imported_rows: z.number(),
  last_run_rows: z.number().nullable(),
  columns: z.array(
    z.object({
      name: z.string(),
      source_non_null: z.number().nullable(),
      imported_non_null: z.number(),
      matches: z.boolean().nullable(),
    }),
  ),
  matches: z.boolean(),
});
export type Reconciliation = z.infer<typeof Reconciliation>;
export const ImportStarted = z.object({
  import: DataImport,
  job_id: z.string().uuid(),
});

export const Features = z.object({
  lakehouse: z.boolean(),
  copilot: z.boolean(),
  statistics: z.boolean(),
  /** US-2.2: invited people get an email. */
  invitation_emails: z.boolean().default(false),
  /** TD-067: final reports can be shared with anyone who has the link. */
  public_report_links: z.boolean().default(false),
  /** TD-068: dataset search can also match by meaning. */
  meaning_search: z.boolean().default(false),
});
export type Features = z.infer<typeof Features>;

/** A project export archive (US-10.3). */
export const ProjectExport = z.object({
  id: z.string().uuid(),
  status: z.enum(["queued", "running", "succeeded", "failed", "cancelled"]),
  created_at: z.string(),
  finished_at: z.string().nullable(),
  bytes: z.number().nullable(),
  sha256: z.string().nullable(),
  data_included: z.boolean().nullable(),
  notes: z.array(z.string()),
  error: z.string().nullable(),
});
export type ProjectExport = z.infer<typeof ProjectExport>;

/** A project's research design (US-3.2). */
export const DesignKind = z.enum([
  "hypothesis",
  "variable",
  "note",
  "milestone",
]);
export type DesignKind = z.infer<typeof DesignKind>;
export const DesignItem = z.object({
  id: z.string().uuid(),
  project_id: z.string().uuid(),
  kind: DesignKind,
  title: z.string(),
  body: z.string(),
  details: z.record(z.string(), z.unknown()),
  position: z.number(),
  created_by: z.string().uuid(),
  updated_by: z.string().uuid(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type DesignItem = z.infer<typeof DesignItem>;
export type DesignInput = {
  kind: DesignKind;
  title: string;
  body?: string;
  details?: Record<string, unknown>;
  position?: number;
};

/** What was done in a project (US-3.4). */
export const ActivityEvent = z.object({
  kind: z.enum([
    "upload",
    "query",
    "analysis",
    "copilot",
    "report",
    "design",
    "export",
  ]),
  id: z.string().uuid(),
  title: z.string(),
  status: z.string().nullable(),
  actor_id: z.string().uuid(),
  actor: z.string().nullable(),
  at: z.string(),
});
export type ActivityEvent = z.infer<typeof ActivityEvent>;
export const ActivityPage = z.object({
  events: z.array(ActivityEvent),
  next_before: z.string().nullable(),
});
export type ActivityPage = z.infer<typeof ActivityPage>;

// Teams (AM-3) and the platform console (AM-1).
export const Team = z.object({
  id: z.string().uuid(),
  name: z.string(),
  source: z.enum(["local", "idp"]),
  external_group: z.string().nullish(),
  member_count: z.number(),
});
export type Team = z.infer<typeof Team>;
export const TeamMemberRow = z.object({
  user_id: z.string().uuid(),
  email: z.string().nullish(),
  display_name: z.string().nullish(),
  source: z.enum(["manual", "idp"]),
});
export type TeamMemberRow = z.infer<typeof TeamMemberRow>;
export const TeamSource = z.object({ team_source: z.enum(["idp", "local", "both"]) });
export type TeamSource = z.infer<typeof TeamSource>;
export const PlatformMe = z.object({ role: z.string().nullish() });
export type PlatformMe = z.infer<typeof PlatformMe>;
export const PlatformTenant = z.object({
  id: z.string().uuid(),
  name: z.string(),
  plan: z.string(),
  status: z.enum(["active", "suspended", "pending_deletion", "erased"]),
  status_reason: z.string().nullish(),
  created_at: z.string(),
  status_changed_at: z.string(),
  deletion_scheduled_at: z.string().nullish(),
  deletion_requested_at: z.string().nullish(),
  members: z.number(),
  workspaces: z.number(),
});
export type PlatformTenant = z.infer<typeof PlatformTenant>;

export const PlatformUsage = z.object({
  tenant_id: z.string(),
  queries_today: z.number(),
  queries_7d: z.number(),
  last_query_at: z.string().nullish(),
  active_users_7d: z.number(),
});
export type PlatformUsage = z.infer<typeof PlatformUsage>;
export const PlatformAuditEntry = z.object({
  id: z.string(),
  actor_id: z.string().nullish(),
  action: z.string(),
  tenant_id: z.string().nullish(),
  outcome: z.string(),
  occurred_at: z.string(),
});
export type PlatformAuditEntry = z.infer<typeof PlatformAuditEntry>;

export const WorkspaceOwner = z.object({
  user_id: z.string(),
  email: z.string().nullish(),
  display_name: z.string().nullish(),
});
export type WorkspaceOwner = z.infer<typeof WorkspaceOwner>;

export const OwnerRequest = z.object({
  user_id: z.string(),
  email: z.string().nullish(),
  proposed_by_email: z.string().nullish(),
  created_at: z.string(),
  expires_at: z.string(),
});
export type OwnerRequest = z.infer<typeof OwnerRequest>;

export const SupportSwitch = z.object({ enabled: z.boolean() });
export type SupportSwitch = z.infer<typeof SupportSwitch>;
export const SupportRequest = z.object({
  id: z.string(),
  requested_by: z.string(),
  requester_email: z.string().nullish(),
  reason: z.string(),
  minutes: z.number(),
  status: z.enum(["pending", "approved", "denied", "revoked", "expired"]),
  created_at: z.string(),
  expires_at: z.string().nullish(),
});
export type SupportRequest = z.infer<typeof SupportRequest>;
export const MySupportRequest = z.object({
  id: z.string(),
  tenant_id: z.string(),
  tenant_name: z.string(),
  status: z.enum(["pending", "approved", "denied", "revoked", "expired"]),
  reason: z.string(),
  minutes: z.number(),
  created_at: z.string(),
  expires_at: z.string().nullish(),
});
export type MySupportRequest = z.infer<typeof MySupportRequest>;
export const ReviewItem = z.object({
  user_id: z.string(),
  email: z.string().nullish(),
  role: z.string(),
  is_owner: z.boolean(),
  is_guest: z.boolean(),
  decision: z.enum(["keep", "remove"]).nullish(),
  decided_at: z.string().nullish(),
});
export const AccessReview = z.object({
  id: z.string(),
  created_at: z.string(),
  closed_at: z.string().nullish(),
  items: z.array(ReviewItem),
});
export type AccessReview = z.infer<typeof AccessReview>;
export const TenantDomain = z.object({
  domain: z.string(),
  txt_name: z.string(),
  txt_value: z.string(),
  verified_at: z.string().nullish(),
});
export type TenantDomain = z.infer<typeof TenantDomain>;
export const UsageLine = z.object({
  id: z.string(),
  name: z.string(),
  queries: z.number(),
  limit: z.number().nullish(),
  percent: z.number().nullish(),
  alert: z.boolean(),
});
export const Usage = z.object({
  queries: z.number(),
  limit: z.number().nullish(),
  percent: z.number().nullish(),
  alert: z.boolean(),
  per_user_limit: z.number().nullish(),
  users: z.array(UsageLine),
  projects: z.array(UsageLine),
});
export type Usage = z.infer<typeof Usage>;
export const DailyLimit = z.object({ queries_per_day: z.number().nullable() });
export type DailyLimit = z.infer<typeof DailyLimit>;
const PolicyBool = z.object({ effective: z.boolean(), locked_by_platform: z.boolean() });
export const EffectivePolicy = z.object({
  export_allowed: PolicyBool,
  ai_allowed: PolicyBool,
  mfa_required: PolicyBool,
  retention_days: z.number().nullish(),
  retention_max_days: z.number().nullish(),
});
export type EffectivePolicy = z.infer<typeof EffectivePolicy>;
export const PlatformPolicy = z.object({
  export: z.boolean().nullish(),
  ai: z.boolean().nullish(),
  mfa: z.boolean().nullish(),
  retention_max_days: z.number().nullish(),
});
export type PlatformPolicy = z.infer<typeof PlatformPolicy>;
