import type { ApiClient } from "../api/client";
import { ReportShare } from "../api/schemas";
import { ApiError } from "../api/client";
import type { ActivityEvent, Job, Suggestion, SuggestionDecision, AiPolicy, AiProviderOption, AiRun, AiUsage, ScimToken, ConnectionAgent, DesignInput, DesignItem, AiStep, ClassificationView, Features, SsoMapping, Branding, TenantMembers, Team, TeamMemberRow, SupportRequest, MySupportRequest, AccessReview, TenantDomain, Usage, EffectivePolicy, PlatformPolicy, PlatformTenant, PlatformUsage, PlatformAuditEntry, OwnerRequest, WorkspaceOwner, TenantRole, DataConnection, DataImport, SourceTable, ConnectionInput, NewImport, TenantQuotas, ProjectAccessView, Report, StatsRun, AuditRecord, DatasetFile, DatasetProfile, DatasetTable, Me, Project, ProjectExport, QueryResponse, QueryRun, ResultPage, Workspace } from "../api/schemas";

/** Governance fields of a table that nobody has classified yet. */
export const TABLE_GOVERNANCE = { sensitivity: "internal", sensitive_columns: [], classified_by: null, classified_at: null, classification_note: "" } as const;

export const T1 = "11111111-1111-4111-8111-111111111111";
export const T2 = "33333333-3333-4333-8333-333333333333";
export const W1 = "22222222-2222-4222-8222-222222222222";

/** In-memory API with the same tenant scoping rules as the server. */
export interface FakeExtras {
  teams: Team[];
  teamMembers: Record<string, TeamMemberRow[]>;
  platformRole: string | null;
  supportOn: boolean;
  dnsPublished: Set<string>;
  supportRequests: SupportRequest[];
  mySupport: MySupportRequest[];
  review: AccessReview | null;
  domains: TenantDomain[];
  usage: Usage;
  fairShare: number | null;
  orgMfa: boolean;
  platformRules: PlatformPolicy;
  platformOrgs: PlatformTenant[];
  ownerRequests: Map<string, (OwnerRequest & { proposed_by: string })[]>;
  workspaceOwners: Map<string, WorkspaceOwner[]>;
  platformUsageRows: PlatformUsage[];
  platformAuditRows: PlatformAuditEntry[];
  projects: Project[];
  files: DatasetFile[];
  profiles: Map<string, DatasetProfile>;
  tables: Map<string, DatasetTable>;
  queryResults: Map<string, QueryResponse>;
  queryRuns: QueryRun[];
  aiPolicy: AiPolicy;
  aiProviders: AiProviderOption[];
  /** Names of providers whose test fails. */
  aiProvidersDown: string[];
  aiUsageRows: AiUsage[];
  design: DesignItem[];
  /** Stored suggestions, and what the next refresh proposes. */
  suggestions: Suggestion[];
  suggestionSeed: Suggestion[];
  activity: ActivityEvent[];
  aiRuns: AiRun[];
  exports: (ProjectExport & { project_id: string })[];
  aiSteps: Map<string, AiStep[]>;
  approvals: { id: string; sql?: string; skipAnalysis?: boolean }[];
  statsRuns: StatsRun[];
  reports: Report[];
  reportShares: (ReportShare & { token: string })[];
  access: ProjectAccessView;
  canClassify: boolean;
  quotas: TenantQuotas;
  sso: SsoMapping;
  branding: Branding;
  /** Organisation members per tenant (TD-050). */
  orgMembers: Map<string, TenantMembers>;
  /** Database connections, their tables and imports (TD-051). */
  connections: (DataConnection & { password: string })[];
  sourceTables: SourceTable[];
  imports: DataImport[];
  /** Rows the source has now, for reconciliation (default: what was imported). */
  sourceRows?: number;
  scimTokens: ScimToken[];
  agents: ConnectionAgent[];
  connectorsDisabled: boolean;
  settingsForbidden: boolean;
  projectEditForbidden: boolean;
  features: Features;
  downloads: string[];
  runPages: Map<string, ResultPage>;
  parts: Map<string, Map<number, number>>;
  putCalls: number;
}

const exportView = (e: ProjectExport & { project_id: string }): ProjectExport => ({
  id: e.id, status: e.status, created_at: e.created_at, finished_at: e.finished_at, bytes: e.bytes,
  sha256: e.sha256, data_included: e.data_included, notes: [...e.notes], error: e.error,
});

/** The server's rules for a connection's catalog-only fields (TD-052). */
function checkConnection(c: ConnectionInput) {
  // EN-1.4: through an agent, only the name and kind are here; Oracle only that way.
  if (c.agent_id) {
    if (!["postgres", "mysql", "sqlserver", "oracle"].includes(c.kind)) throw new ApiError(422, "invalid", "invalid input: kind");
    if (c.host || c.database_name || c.username || c.password) throw new ApiError(422, "invalid", "invalid input: host");
    return;
  }
  if (c.kind === "oracle") throw new ApiError(422, "invalid", "invalid input: agent_id");
  const catalog = c.kind === "iceberg_rest";
  const files = c.kind.endsWith("_files");
  if ((!catalog && !files && c.path) || (!catalog && c.oauth_scope)) throw new ApiError(422, "invalid", "invalid input: path");
  if (!catalog && !["gcs_files", "databricks", "bigquery"].includes(c.kind) && !c.username) throw new ApiError(422, "invalid", "invalid input: username");
  if (["snowflake", "databricks"].includes(c.kind) !== Boolean(c.warehouse)) throw new ApiError(422, "invalid", "invalid input: warehouse");
  if (c.kind === "bigquery" && c.host !== "bigquery.googleapis.com") throw new ApiError(422, "invalid", "invalid input: host");
}

export function fakeApi(
  opts: { auditForbidden?: boolean; auditEvents?: number; failPartTimes?: number; aiAdmin?: boolean } = {},
): ApiClient & FakeExtras {
  const me: Me = {
    user_id: T1,
    subject: "alice",
    personal_tenant_id: T1,
    tenants: [
      { id: T1, kind: "personal", name: "Personal", role: "tenant_admin" },
      { id: T2, kind: "organization", name: "Learning Lab", role: "researcher" },
    ],
  };
  const workspaces: Workspace[] = [{ id: W1, tenant_id: T1, name: "Personal" }];
  // Organisation members (TD-050), per tenant; same rules as the API.
  const self = { user_id: T1, email: "alice@uni.example", display_name: "Alice", source: "manual" as const, joined_at: "2026-11-01T09:00:00Z" };
  const orgMembers = new Map<string, TenantMembers>([[T1, { members: [{ ...self, role: "tenant_admin" }], invitations: [] }]]);
  const membersOf = (t: string) => {
    const mine = me.tenants.find((x) => x.id === t);
    if (!mine) throw new ApiError(404, "not_found", "Not found.");
    if (mine.role !== "tenant_admin") throw new ApiError(403, "forbidden", "Your role does not allow this action.");
    return orgMembers.get(t) ?? { members: [], invitations: [] };
  };
  const LAST_ADMIN = "An organisation needs at least one admin. Make someone else an admin first.";
  const projects: Project[] = [];
  const audit: AuditRecord[] = Array.from({ length: opts.auditEvents ?? 3 }, (_, i) => ({
    id: crypto.randomUUID(),
    tenant_id: T1,
    actor_id: T1,
    action: i === 0 ? "project.create" : "workspace.create",
    resource_type: i === 0 ? "project" : "workspace",
    resource_id: crypto.randomUUID(),
    outcome: i === 1 ? "denied" : "success",
    request_id: null,
    metadata: {},
    occurred_at: new Date(Date.UTC(2026, 10, 25, 12, 0, 60 - i)).toISOString(),
  }));
  const uploads = new Map<string, { project: string; name: string; size: number }>();
  let failures = opts.failPartTimes ?? 0;
  const extras = {
    projects,
    files: [] as DatasetFile[],
    profiles: new Map<string, DatasetProfile>(),
    tables: new Map<string, DatasetTable>(),
    queryResults: new Map<string, QueryResponse>(),
    queryRuns: [] as QueryRun[],
    aiPolicy: { enabled: false, allow_sample_values: false, runs_per_day: null, provider: null } as AiPolicy,
    aiProviders: [{ name: null, label: "anthropic:claude-sonnet-5-5" }] as AiProviderOption[],
    aiProvidersDown: [] as string[],
    aiUsageRows: [] as AiUsage[],
    design: [] as DesignItem[],
    suggestions: [] as Suggestion[],
    suggestionSeed: [] as Suggestion[],
    activity: [] as ActivityEvent[],
    aiRuns: [] as AiRun[],
    exports: [] as (ProjectExport & { project_id: string })[],
    aiSteps: new Map<string, AiStep[]>(),
    approvals: [] as { id: string; sql?: string; skipAnalysis?: boolean }[],
    statsRuns: [] as StatsRun[],
    reports: [] as Report[],
    reportShares: [] as (ReportShare & { token: string })[],
    access: { visibility: "tenant", my_role: null, can_manage: true, members: [] } as ProjectAccessView,
    canClassify: true,
    quotas: { queries_per_day: null, max_concurrent_queries: null, max_interactive_rows: null, max_job_rows: null, query_memory_mb: null, allow_export: true, archive_retention_days: null } as TenantQuotas,
    teams: [] as Team[],
    teamMembers: {} as Record<string, TeamMemberRow[]>,
    platformRole: null as string | null,
    supportOn: false,
    dnsPublished: new Set<string>(),
    supportRequests: [] as SupportRequest[],
    mySupport: [] as MySupportRequest[],
    review: null as AccessReview | null,
    domains: [] as TenantDomain[],
    usage: { queries: 0, limit: null, percent: null, alert: false, per_user_limit: null, users: [], projects: [] } as Usage,
    fairShare: null as number | null,
    orgMfa: false,
    platformRules: {} as PlatformPolicy,
    platformOrgs: [] as PlatformTenant[],
    ownerRequests: new Map<string, (OwnerRequest & { proposed_by: string })[]>(),
    workspaceOwners: new Map<string, WorkspaceOwner[]>(),
    platformUsageRows: [] as PlatformUsage[],
    platformAuditRows: [] as PlatformAuditEntry[],
    sso: { enabled: false, group_claim: "groups", group_roles: [], email_domains: [], domain_role: null, deprovision: true } as SsoMapping,
    settingsForbidden: false,
    projectEditForbidden: false,
    branding: { brand_color: null } as Branding,
    orgMembers,
    connections: [] as (DataConnection & { password: string })[],
    sourceTables: [
      { schema: "public", name: "students", columns: [{ name: "id", source_type: "bigint", cursor: true }, { name: "name", source_type: "text", cursor: false }, { name: "updated_at", source_type: "timestamp with time zone", cursor: true }] },
      { schema: "public", name: "visits", columns: [{ name: "id", source_type: "bigint", cursor: true }] },
    ] as SourceTable[],
    imports: [] as DataImport[],
    sourceRows: undefined as number | undefined,
    scimTokens: [] as ScimToken[],
    agents: [] as ConnectionAgent[],
    connectorsDisabled: false,
    features: { lakehouse: true, copilot: true, statistics: true, invitation_emails: false, public_report_links: false, meaning_search: false } as Features,
    downloads: [] as string[],
    runPages: new Map<string, ResultPage>(),
    parts: new Map<string, Map<number, number>>(),
    putCalls: 0,
  };
  const client: ApiClient = {
    me: async () => me,
    listWorkspaces: async (t) => workspaces.filter((w) => w.tenant_id === t),
    listProjects: async (t, w) => projects.filter((p) => p.tenant_id === t && p.workspace_id === w),
    getProject: async (t, id) => {
      const p = projects.find((x) => x.id === id && x.tenant_id === t);
      if (!p) throw new ApiError(404, "not_found", "Resource not found.");
      return { ...p };
    },
    listAudit: async (_t, before) => {
      if (opts.auditForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      const start = before ? Number(before) : 0;
      const page = audit.slice(start, start + 2);
      return { events: page, next_before: start + 2 < audit.length ? String(start + 2) : null };
    },
    createUpload: async (_t: string, p: string, body: { file_name: string; size: number }) => {
      const id = crypto.randomUUID();
      uploads.set(id, { project: p, name: body.file_name, size: body.size });
      extras.parts.set(id, new Map());
      return {
        session: { id, file_name: body.file_name, declared_size: body.size },
        recommended_part_size: 8 * 1024 * 1024,
        max_part_size: 16 * 1024 * 1024,
        max_parts: 10000,
      };
    },
    putPart: async (_t: string, u: string, n: number, data: Blob) => {
      extras.putCalls++;
      if (failures > 0) {
        failures--;
        throw new ApiError(503, "unavailable", "Temporarily unavailable.");
      }
      extras.parts.get(u)!.set(n, data.size);
      return undefined;
    },
    completeUpload: async (_t: string, u: string) => {
      const up = uploads.get(u)!;
      const total = [...extras.parts.get(u)!.values()].reduce((a, b) => a + b, 0);
      if (total !== up.size) throw new ApiError(422, "invalid", "Invalid request: size mismatch.");
      const file: DatasetFile = {
        id: crypto.randomUUID(),
        project_id: up.project,
        original_name: up.name,
        format: null,
        size: up.size,
        sha256: "a".repeat(64),
        status: "quarantined",
        rejection_reason: null,
        row_count: null,
        column_count: null,
        ingest_job_id: crypto.randomUUID(),
        created_at: new Date().toISOString(),
        kind: /\.(pdf|docx|png|jpe?g|md)$/i.test(up.name) ? "document" : "dataset",
      };
      extras.files.unshift(file);
      return {
        file,
        job: { id: file.ingest_job_id!, kind: "ingest.file", status: "queued" as const, attempts: 0, progress: null, error: null },
      };
    },
    listFiles: async (_t: string, p: string) => extras.files.filter((f) => f.project_id === p).map((f) => ({ ...f })),
    getFile: async (_t: string, id: string) => {
      const f = extras.files.find((x) => x.id === id);
      if (!f) throw new ApiError(404, "not_found", "Resource not found.");
      return { ...f };
    },
    downloadFile: async () => new Blob(["%PDF-1.7"], { type: "application/pdf" }),
    getProfile: async (_t: string, id: string) => {
      const p = extras.profiles.get(id);
      if (!p) throw new ApiError(404, "not_found", "Resource not found.");
      return p;
    },
    explainQuery: async (_t: string, _p: string, sql: string) => ({ plan: `logical_plan:\nProjection for ${sql}` }),
    createQueryRun: async (_t: string, p: string, sql: string) => {
      const run: QueryRun = {
        id: crypto.randomUUID(), project_id: p, actor_id: "u1", mode: "job", sql_text: sql, snapshots: {}, status: "queued",
        error_code: null, error_message: null, row_count: null, truncated: null, elapsed_ms: null, result_bytes: null,
        job_id: crypto.randomUUID(), created_at: new Date().toISOString(), finished_at: null,
      };
      extras.queryRuns.unshift(run);
      return { ...run };
    },
    listQueryRuns: async (_t: string, p: string) => extras.queryRuns.filter((r) => r.project_id === p).map((r) => ({ ...r })),
    getQueryRun: async (_t: string, id: string) => {
      const r = extras.queryRuns.find((x) => x.id === id);
      if (!r) throw new ApiError(404, "not_found", "Resource not found.");
      return { ...r };
    },
    cancelQueryRun: async (_t: string, id: string) => {
      const r = extras.queryRuns.find((x) => x.id === id)!;
      if (r.status === "queued" || r.status === "running") r.status = "cancelled";
      return { ...r };
    },
    getRunResults: async (_t: string, id: string, offset: number) => {
      const page = extras.runPages.get(id);
      if (!page) throw new ApiError(409, "conflict", "Resource has no result.");
      return { ...page, offset };
    },
    createStatsRun: async (_t: string, p: string, body: { analysis: StatsRun["analysis"]; table: string; params: Record<string, unknown>; snapshot_id?: string }) => {
      if (!body.params.value && body.analysis === "ttest") throw new ApiError(422, "invalid", "value is required.");
      const now = new Date().toISOString();
      const run: StatsRun = {
        id: crypto.randomUUID(), project_id: p, actor_id: "u1", analysis: body.analysis, params: body.params, table_alias: body.table,
        sql_text: `SELECT * FROM "${body.table}"`, sql_sha256: "0".repeat(64), pins: body.snapshot_id ? { [body.table]: body.snapshot_id } : {},
        snapshots: null, seed: 0, rerun_of: null, status: "queued", error_code: null, error_message: null, input_rows: null, result: null,
        engine: null, output_sha256: null, elapsed_ms: null, job_id: crypto.randomUUID(), created_at: now, finished_at: null,
      };
      extras.statsRuns.unshift(run);
      return structuredClone(run);
    },
    listStatsRuns: async (_t: string, p: string) => extras.statsRuns.filter((r) => r.project_id === p).map((r) => structuredClone(r)),
    getStatsRun: async (_t: string, id: string) => {
      const r = extras.statsRuns.find((x) => x.id === id);
      if (!r) throw new ApiError(404, "not_found", "Resource not found.");
      return structuredClone(r);
    },
    rerunStatsRun: async (_t: string, id: string, data: "pinned" | "latest") => {
      const o = extras.statsRuns.find((x) => x.id === id)!;
      const run: StatsRun = {
        ...structuredClone(o), id: crypto.randomUUID(), rerun_of: o.id, pins: data === "pinned" ? { ...(o.snapshots ?? {}) } : {},
        status: "queued", result: null, output_sha256: null, snapshots: null, input_rows: null, created_at: new Date().toISOString(),
      };
      extras.statsRuns.unshift(run);
      return structuredClone(run);
    },
    downloadStatsFile: async (_t: string, id: string, file: "input.csv" | "code") => {
      extras.downloads.push(`${id}/${file}`);
      return new Blob([file === "code" ? "print(1)\n" : "a\n1\n"]);
    },
    listReports: async (_t: string, p: string) => extras.reports.filter((r) => r.project_id === p).map((r) => structuredClone(r)),
    createReport: async (_t: string, p: string, body: { title: string; template: Report["template"] }) => {
      const now = new Date().toISOString();
      const r: Report = {
        id: crypto.randomUUID(), project_id: p, created_by: "u1", title: body.title, template: body.template, status: "draft",
        blocks: body.template === "blank" ? [] : [{ type: "text", heading: "Research question", body: "" }, { type: "text", heading: "Results", body: "" }],
        document_sha256: null, created_at: now, updated_at: now, finalized_at: null,
      };
      extras.reports.unshift(r);
      return structuredClone(r);
    },
    getReport: async (_t: string, id: string) => {
      const r = extras.reports.find((x) => x.id === id);
      if (!r) throw new ApiError(404, "not_found", "Resource not found.");
      return structuredClone(r);
    },
    updateReport: async (_t: string, id: string, body: { title: string; blocks: Report["blocks"] }) => {
      const r = extras.reports.find((x) => x.id === id)!;
      if (r.status === "final") throw new ApiError(409, "conflict", "Report is final and cannot be changed.");
      Object.assign(r, { title: body.title, blocks: structuredClone(body.blocks), updated_at: new Date().toISOString() });
      return structuredClone(r);
    },
    finalizeReport: async (_t: string, id: string) => {
      const r = extras.reports.find((x) => x.id === id)!;
      Object.assign(r, { status: "final", document_sha256: "d".repeat(64), finalized_at: new Date().toISOString() });
      return structuredClone(r);
    },
    exportReport: async (_t: string, id: string, format: string) => {
      extras.downloads.push(`${id}/${format}`);
      const r = extras.reports.find((x) => x.id === id)!;
      return new Blob([`<!DOCTYPE html><h1>${r.title}</h1>${r.blocks.map((b) => (b.type === "text" ? `<h2>${b.heading}</h2>` : `<h3>${b.type}</h3>`)).join("")}`], { type: "text/html" });
    },
    listReportShares: async (_t: string, id: string) =>
      extras.reportShares.filter((s) => s.report_id === id).map((s) => ReportShare.parse(s)),
    createReportShare: async (_t: string, id: string, body: { audience: ReportShare["audience"]; expires_in_days: number }) => {
      const r = extras.reports.find((x) => x.id === id)!;
      if (r.status !== "final") throw new ApiError(409, "conflict", "Only a final report can be shared.");
      if (body.audience === "link" && !extras.features.public_report_links)
        throw new ApiError(403, "public_links_off", "Links that need no sign-in are turned off on this deployment.");
      const now = Date.now();
      const s = {
        id: crypto.randomUUID(),
        report_id: id,
        audience: body.audience,
        created_by: crypto.randomUUID(),
        created_at: new Date(now).toISOString(),
        expires_at: new Date(now + body.expires_in_days * 86400000).toISOString(),
        revoked_at: null,
        view_count: 0,
        last_viewed_at: null,
        token: "t".repeat(43),
      };
      extras.reportShares.unshift(s);
      return structuredClone(s);
    },
    revokeReportShare: async (_t: string, _r: string, id: string) => {
      extras.reportShares.find((s) => s.id === id)!.revoked_at = new Date().toISOString();
    },
    publicReportUrl: (token: string) => `https://research.example.test/api/public/reports/${token}`,
    openSharedReport: async (token: string, format: string) => {
      const s = extras.reportShares.find((x) => x.token === token && !x.revoked_at);
      if (!s) throw new ApiError(404, "not_found", "This link does not exist, has expired or was revoked.");
      extras.downloads.push(`shared/${format}`);
      const r = extras.reports.find((x) => x.id === s.report_id)!;
      return new Blob([`<!DOCTYPE html><h1>${r.title}</h1>`], { type: format === "pdf" ? "application/pdf" : "text/html" });
    },
    getProjectAccess: async () => structuredClone(extras.access),
    setProjectMember: async (_t: string, _p: string, email: string, role: ProjectAccessView["members"][number]["role"]) => {
      if (!email.endsWith("@example.org")) throw new ApiError(422, "invalid", "No workspace member has that email. Invite them to the workspace first.");
      const m = extras.access.members.find((x) => x.email === email);
      if (m) m.role = role;
      else extras.access.members.push({ user_id: crypto.randomUUID(), email, display_name: null, role, added_by: "u1", created_at: new Date().toISOString() });
      return structuredClone(extras.access);
    },
    removeProjectMember: async (_t: string, _p: string, u: string) => {
      extras.access.members = extras.access.members.filter((m) => m.user_id !== u);
      return structuredClone(extras.access);
    },
    setProjectVisibility: async (_t: string, _p: string, visibility: ProjectAccessView["visibility"]) => {
      extras.access.visibility = visibility;
      if (visibility === "members" && !extras.access.members.some((m) => m.email === "me@example.org"))
        extras.access.members.push({ user_id: crypto.randomUUID(), email: "me@example.org", display_name: null, role: "project_owner", added_by: "u1", created_at: new Date().toISOString() });
      return structuredClone(extras.access);
    },
    getClassification: async (_t: string, id: string) => {
      const table = [...extras.tables.values()].find((x) => x.id === id);
      if (!table) throw new ApiError(404, "not_found", "Resource not found.");
      const columns = ["school", "score", "email"];
      const view: ClassificationView = {
        table: structuredClone(table), suggested_sensitivity: "sensitive", suggested_sensitive_columns: ["email"], columns, can_classify: extras.canClassify,
      };
      return view;
    },
    setClassification: async (_t: string, id: string, body: { sensitivity: ClassificationView["table"]["sensitivity"]; sensitive_columns: string[]; note: string }) => {
      const table = [...extras.tables.values()].find((x) => x.id === id)!;
      Object.assign(table, { sensitivity: body.sensitivity, sensitive_columns: body.sensitive_columns, classification_note: body.note,
        classified_by: "u1", classified_at: new Date().toISOString() });
      return { table: structuredClone(table), suggested_sensitivity: "sensitive", suggested_sensitive_columns: ["email"], columns: ["school", "score", "email"], can_classify: extras.canClassify } as ClassificationView;
    },
    archiveProject: async (t: string, id: string) => {
      const p = projects.find((x) => x.id === id && x.tenant_id === t)!;
      p.archived_at = new Date().toISOString();
      return { ...p };
    },
    restoreProject: async (t: string, id: string) => {
      const p = projects.find((x) => x.id === id && x.tenant_id === t)!;
      p.archived_at = null;
      return { ...p };
    },
    projectActivity: async (_t: string, _p: string, before?: string) => {
      const sorted = [...extras.activity].sort((a, b) => b.at.localeCompare(a.at));
      const page = sorted.filter((e) => !before || e.at < before).slice(0, 20);
      return { events: page.map((e) => ({ ...e })), next_before: page.length === 20 ? page[19]!.at : null };
    },
    listDesign: async (_t: string, p: string) => {
      const order = ["hypothesis", "variable", "note", "milestone"];
      return extras.design
        .filter((d) => d.project_id === p)
        .sort((a, b) => order.indexOf(a.kind) - order.indexOf(b.kind))
        .map((d) => ({ ...d, details: { ...d.details } }));
    },
    createDesignItem: async (_t: string, p: string, input: DesignInput) => {
      if (!input.title.trim()) throw new ApiError(422, "invalid", "title must be 1 to 300 characters");
      const now = new Date().toISOString();
      const d: DesignItem = {
        id: crypto.randomUUID(), project_id: p, kind: input.kind, title: input.title.trim(), body: input.body ?? "",
        details: { ...(input.details ?? {}) }, position: input.position ?? 0, created_by: T1, updated_by: T1, created_at: now, updated_at: now,
      };
      extras.design.push(d);
      return { ...d };
    },
    updateDesignItem: async (_t: string, id: string, input: DesignInput) => {
      const d = extras.design.find((x) => x.id === id);
      if (!d) throw new ApiError(404, "not_found", "Resource not found.");
      Object.assign(d, { title: input.title, body: input.body ?? "", details: { ...(input.details ?? {}) }, updated_at: new Date().toISOString() });
      return { ...d };
    },
    deleteDesignItem: async (_t: string, id: string) => {
      extras.design = extras.design.filter((x) => x.id !== id);
    },
    getJob: async (_t: string, id: string): Promise<Job> => ({ id, kind: "project.suggest", status: "succeeded", attempts: 1, progress: null, error: null }),
    listSuggestions: async (_t: string, p: string) =>
      extras.suggestions.filter((s) => s.project_id === p).map((s) => ({ ...s, proposal: { ...s.proposal } })),
    refreshSuggestions: async (_t: string, p: string): Promise<Job> => {
      // Like the job: proposed ones are replaced, decided ones kept.
      const decided = extras.suggestions.filter((s) => s.project_id !== p || s.status !== "proposed");
      const fresh = extras.suggestionSeed.filter((s) => !decided.some((d) => d.subject_key === s.subject_key && d.kind === s.kind));
      extras.suggestions = [...decided, ...fresh.map((s) => ({ ...s, project_id: p }))];
      return { id: crypto.randomUUID(), kind: "project.suggest", status: "queued", attempts: 0, progress: null, error: null };
    },
    decideSuggestion: async (_t: string, id: string, d: SuggestionDecision) => {
      const s = extras.suggestions.find((x) => x.id === id);
      if (!s) throw new ApiError(404, "not_found", "Resource not found.");
      const edits = d.role !== undefined || d.unit !== undefined;
      if (edits && s.kind !== "column_meaning") throw new ApiError(422, "invalid", "Invalid request: only a column meaning has a role and a unit to edit.");
      const decision = d.status === "proposed" ? null : edits || d.note ? { role: d.role, unit: d.unit === "" ? null : d.unit, note: d.note } : null;
      Object.assign(s, {
        status: d.status,
        decision,
        decided_at: d.status === "proposed" ? null : new Date().toISOString(),
        decided_by: d.status === "proposed" ? null : T1,
      });
      return { ...s };
    },
    listExports: async (_t: string, p: string) => extras.exports.filter((e) => e.project_id === p).map(exportView),
    createExport: async (_t: string, p: string) => {
      const e = { id: crypto.randomUUID(), project_id: p, status: "queued" as ProjectExport["status"], created_at: new Date().toISOString(),
        finished_at: null as string | null, bytes: null as number | null, sha256: null as string | null, data_included: null as boolean | null,
        notes: [] as string[], error: null as string | null };
      extras.exports.unshift(e);
      return exportView(e);
    },
    downloadExport: async () => new Blob(["PK"], { type: "application/zip" }),
    deleteProject: async (t: string, id: string, confirm: string) => {
      const p = projects.find((x) => x.id === id && x.tenant_id === t)!;
      if (confirm !== p.title) throw new ApiError(422, "invalid", "Type the project's exact title to confirm deletion.");
      p.deletion_requested_at = new Date().toISOString();
      return { job_id: crypto.randomUUID() };
    },
    getQuotas: async () => ({ ...extras.quotas }),
    setQuotas: async (_t: string, q: TenantQuotas) => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      extras.quotas = { ...q };
      return { ...q };
    },
    getSso: async () => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      return structuredClone(extras.sso);
    },
    setSso: async (_t: string, m: SsoMapping) => {
      if (m.email_domains.length > 0 && !m.domain_role) throw new ApiError(422, "invalid", "set domain_role for the email domains");
      extras.sso = structuredClone(m);
      return structuredClone(m);
    },
    getBranding: async () => ({ ...extras.branding }),
    listConnections: async () => extras.connections.map(({ password: _p, ...c }) => ({ ...c })),
    createConnection: async (_t: string, c: ConnectionInput) => {
      if (extras.connectorsDisabled) throw new ApiError(503, "connectors_unavailable", "Database connections are not enabled on this deployment.");
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      if (!c.password && !c.agent_id) throw new ApiError(422, "invalid", "invalid input: password");
      checkConnection(c);
      const row = { ...c, warehouse: c.warehouse ?? "", role_name: c.role_name ?? "", agent_id: c.agent_id ?? null, agent_tables_at: null, password: c.password ?? "", id: `00000000-0000-4000-8000-${String(2000 + extras.connections.length).padStart(12, "0")}`, last_tested_at: null, last_test_error: null, created_at: "2026-11-28T00:00:00Z", updated_at: "2026-11-28T00:00:00Z" };
      extras.connections.push(row);
      const { password: _p, ...out } = row;
      return out;
    },
    updateConnection: async (_t: string, id: string, c: ConnectionInput) => {
      const row = extras.connections.find((x) => x.id === id);
      if (!row) throw new ApiError(404, "not_found", "Not found.");
      if (c.password === "") throw new ApiError(422, "invalid", "password is not valid.");
      checkConnection(c);
      Object.assign(row, { ...c, agent_id: c.agent_id ?? null, password: c.password ?? row.password, last_tested_at: null, last_test_error: null });
      const { password: _p, ...out } = row;
      return out;
    },
    listScimTokens: async () => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      return extras.scimTokens.map((x) => ({ ...x }));
    },
    createScimToken: async (_t: string, name: string) => {
      if (!name.trim()) throw new ApiError(422, "invalid", "invalid input: name");
      const row = { id: crypto.randomUUID(), name: name.trim(), created_by: "u1", created_at: "2026-11-28T00:00:00Z", last_used_at: null };
      extras.scimTokens.push(row);
      return { ...row, secret: "rdl_scim_SECRET-shown-once" };
    },
    deleteScimToken: async (_t: string, id: string) => {
      extras.scimTokens = extras.scimTokens.filter((x) => x.id !== id);
    },
    listAgents: async () => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      return extras.agents.map((x) => ({ ...x }));
    },
    createAgent: async (_t: string, name: string) => {
      if (!name.trim()) throw new ApiError(422, "invalid", "invalid input: name");
      const row = { id: crypto.randomUUID(), name: name.trim(), created_by: "u1", created_at: "2026-11-28T00:00:00Z", last_seen_at: null, version: null };
      extras.agents.push(row);
      return { ...row, token: "rdl_agent_TOKEN-shown-once" };
    },
    deleteAgent: async (_t: string, id: string) => {
      const used = extras.connections.filter((c) => c.agent_id === id).length;
      if (used) throw new ApiError(409, "conflict", `${used} connection(s) go through this agent. Delete them or move them to another agent first.`);
      extras.agents = extras.agents.filter((x) => x.id !== id);
    },
    deleteConnection: async (_t: string, id: string) => {
      extras.connections = extras.connections.filter((x) => x.id !== id);
      extras.imports = extras.imports.filter((i) => i.connection_id !== id);
    },
    testConnection: async (_t: string, id: string) => {
      const row = extras.connections.find((x) => x.id === id)!;
      const blocked = /^(127\.|10\.|169\.254\.|localhost)/.test(row.host);
      row.last_tested_at = "2026-11-28T01:00:00Z";
      row.last_test_error = blocked ? `${row.host} resolves to a private or reserved address, which is not allowed.` : null;
      return { ok: !blocked, error: row.last_test_error, tables: blocked ? 0 : extras.sourceTables.length };
    },
    connectionTables: async () => structuredClone(extras.sourceTables),
    planImports: async (_t: string, p: string, plan: { connection_id: string; dry_run: boolean; tables: { schema: string; table: string }[] }) =>
      plan.tables.map((t) => {
        const known = extras.sourceTables.some((x) => x.schema === t.schema && x.name === t.table);
        const dup = extras.imports.some((i) => i.project_id === p && i.source_schema === t.schema && i.source_table === t.table);
        if (!known) return { ...t, ok: false, error: `${t.schema}.${t.table} was not found, or this connection cannot read it.`, import_id: null };
        if (plan.dry_run) return { ...t, ok: true, error: null, import_id: null };
        if (dup) return { ...t, ok: false, error: "This table is already imported into this project.", import_id: null };
        const id = crypto.randomUUID();
        extras.imports.push({ id, project_id: p, connection_id: plan.connection_id, source_schema: t.schema, source_table: t.table, mode: "full", cursor_column: null, cursor_value: null, refresh_hours: null, next_run_at: null, table_id: null, last_status: "pending", last_error: null, last_run_at: null, last_row_count: null, created_by: "u1", created_at: "2026-11-28T00:00:00Z" });
        return { ...t, ok: true, error: null, import_id: id };
      }),
    reconcileImport: async (_t: string, id: string) => {
      const i = extras.imports.find((x) => x.id === id);
      if (!i?.table_id) throw new ApiError(409, "conflict", "Nothing has been imported yet.");
      const rows = i.last_row_count ?? 0;
      const source = extras.sourceRows ?? rows;
      return { source_rows: source, imported_rows: rows, last_run_rows: rows, columns: [{ name: "name", source_non_null: source, imported_non_null: rows, matches: source === rows }], matches: source === rows };
    },
    listImports: async (_t: string, p: string) => extras.imports.filter((i) => i.project_id === p).map((i) => ({ ...i })),
    createImport: async (_t: string, p: string, i: NewImport) => {
      if (i.mode === "incremental" && !i.cursor_column) throw new ApiError(422, "invalid", "invalid input: cursor_column");
      const row: DataImport = {
        id: `00000000-0000-4000-8000-${String(3000 + extras.imports.length).padStart(12, "0")}`, project_id: p, connection_id: i.connection_id,
        source_schema: i.schema, source_table: i.table, mode: i.mode, cursor_column: i.cursor_column ?? null, cursor_value: null,
        refresh_hours: i.refresh_hours ?? null, next_run_at: i.refresh_hours ? "2026-11-29T00:00:00Z" : null, table_id: null,
        last_status: "pending", last_error: null, last_run_at: null, last_row_count: null, created_by: T1, created_at: "2026-11-28T00:00:00Z",
      };
      extras.imports.push(row);
      return { ...row };
    },
    runImport: async (_t: string, id: string) => {
      const row = extras.imports.find((i) => i.id === id)!;
      if (row.last_status === "running") throw new ApiError(409, "conflict", "This import is already running.");
      Object.assign(row, { last_status: "running", last_run_at: "2026-11-28T02:00:00Z" });
    },
    scheduleImport: async (_t: string, id: string, h: number | null) => {
      const row = extras.imports.find((i) => i.id === id)!;
      Object.assign(row, { refresh_hours: h, next_run_at: h ? "2026-11-29T00:00:00Z" : null });
      return { ...row };
    },
    deleteImport: async (_t: string, id: string) => {
      extras.imports = extras.imports.filter((i) => i.id !== id);
    },
    createTenant: async (name: string) => {
      const id = `00000000-0000-4000-8000-${String(1000 + me.tenants.length).padStart(12, "0")}`;
      me.tenants = [...me.tenants, { id, kind: "organization", name, role: "tenant_admin" }];
      orgMembers.set(id, { members: [{ ...self, role: "tenant_admin" }], invitations: [] });
      workspaces.push({ id: crypto.randomUUID(), tenant_id: id, name: "Main" });
      return { id, kind: "organization" as const, name };
    },
    listTeams: async (_t: string) => structuredClone(extras.teams),
    createTeam: async (_t: string, name: string) => {
      if (extras.teams.some((x) => x.name.toLowerCase() === name.trim().toLowerCase())) throw new ApiError(409, "conflict", "a team with that name exists");
      const team = { id: crypto.randomUUID(), name: name.trim(), source: "local" as const, external_group: null, member_count: 0 };
      extras.teams.push(team);
      return structuredClone(team);
    },
    deleteTeam: async (_t: string, id: string) => {
      extras.teams = extras.teams.filter((x) => x.id !== id);
    },
    listTeamMembers: async (_t: string, id: string) => structuredClone(extras.teamMembers[id] ?? []),
    addTeamMember: async (_t: string, id: string, userId: string) => {
      extras.teamMembers[id] = [...(extras.teamMembers[id] ?? []), { user_id: userId, email: "member@example.org", display_name: null, source: "manual" as const }];
      const team = extras.teams.find((x) => x.id === id);
      if (team) team.member_count = extras.teamMembers[id].length;
    },
    removeTeamMember: async (_t: string, id: string, userId: string) => {
      extras.teamMembers[id] = (extras.teamMembers[id] ?? []).filter((m) => m.user_id !== userId);
      const team = extras.teams.find((x) => x.id === id);
      if (team) team.member_count = extras.teamMembers[id].length;
    },
    getTeamSource: async (_t: string) => ({ team_source: "both" as const }),
    inviteGuest: async (t: string, email: string, role: TenantRole, validUntil: string) => {
      const m = membersOf(t);
      if (!validUntil) throw new ApiError(422, "invalid", "a guest needs an end date");
      m.invitations = [...m.invitations, { email: email.trim().toLowerCase(), role, invited_at: "2026-11-28T00:00:00Z", expires_at: validUntil }];
      orgMembers.set(t, m);
    },
    setMemberOwner: async (t: string, u: string, owner: boolean) => {
      const target = membersOf(t).members.find((x) => x.user_id === u);
      if (!target) throw new ApiError(404, "not_found", "Not found.");
      if (target.role !== "tenant_admin") throw new ApiError(409, "conflict", "Only an admin can be an owner.");
      const owners = membersOf(t).members.filter((x) => x.is_owner);
      if (owner && owners.length >= 2 && !target.is_owner) {
        const l = extras.ownerRequests.get(t) ?? [];
        if (!l.some((r) => r.user_id === u))
          l.push({ user_id: u, email: target.email, proposed_by: me.user_id, proposed_by_email: "you@example.org", created_at: new Date().toISOString(), expires_at: new Date(Date.now() + 7 * 864e5).toISOString() });
        extras.ownerRequests.set(t, l);
        return;
      }
      target.is_owner = owner;
    },
    listOwnerRequests: async (t: string) => structuredClone((extras.ownerRequests.get(t) ?? []).map(({ proposed_by: _p, ...r }) => r)),
    confirmOwnerRequest: async (t: string, u: string) => {
      const l = extras.ownerRequests.get(t) ?? [];
      const r = l.find((x) => x.user_id === u);
      if (!r) throw new ApiError(404, "not_found", "Not found.");
      if (r.proposed_by === me.user_id) throw new ApiError(409, "conflict", "Another owner has to confirm this request.");
      const target = membersOf(t).members.find((x) => x.user_id === u);
      if (target) target.is_owner = true;
      extras.ownerRequests.set(t, l.filter((x) => x.user_id !== u));
    },
    cancelOwnerRequest: async (t: string, u: string) => {
      extras.ownerRequests.set(t, (extras.ownerRequests.get(t) ?? []).filter((x) => x.user_id !== u));
    },
    setMemberExpiry: async (t: string, u: string, validUntil: string | null) => {
      const target = membersOf(t).members.find((x) => x.user_id === u);
      if (!target) throw new ApiError(404, "not_found", "Not found.");
      target.valid_until = validUntil;
    },
    offboardMember: async (t: string, u: string, _to: string | null) => {
      const m = membersOf(t);
      if (!m.members.some((x) => x.user_id === u)) throw new ApiError(404, "not_found", "Not found.");
      m.members = m.members.filter((x) => x.user_id !== u);
    },
    getSupportSwitch: async (_t: string) => ({ enabled: extras.supportOn }),
    setSupportSwitch: async (_t: string, enabled: boolean) => {
      extras.supportOn = enabled;
      if (!enabled) extras.supportRequests = extras.supportRequests.map((r) => (r.status === "pending" || r.status === "approved" ? { ...r, status: "revoked" as const } : r));
    },
    listSupportRequests: async (_t: string) => structuredClone(extras.supportRequests),
    decideSupportRequest: async (_t: string, id: string, decision: "approve" | "deny" | "revoke") => {
      const r = extras.supportRequests.find((x) => x.id === id);
      if (!r) throw new ApiError(404, "not_found", "Not found.");
      const next = { approve: "approved", deny: "denied", revoke: "revoked" } as const;
      const from = decision === "revoke" ? "approved" : "pending";
      if (r.status !== from) throw new ApiError(409, "conflict", `the request is ${r.status}`);
      r.status = next[decision];
    },
    latestAccessReview: async (_t: string) => structuredClone(extras.review),
    startAccessReview: async (t: string) => {
      if (extras.review && !extras.review.closed_at) throw new ApiError(409, "conflict", "a review is already open; finish it first");
      const items = membersOf(t).members.filter((x) => x.is_owner || x.is_guest || ["tenant_admin", "workspace_owner", "data_steward"].includes(x.role)).map((x) => ({ user_id: x.user_id, email: x.email, role: x.role, is_owner: !!x.is_owner, is_guest: !!x.is_guest, decision: null, decided_at: null }));
      extras.review = { id: crypto.randomUUID(), created_at: "2026-12-20T00:00:00Z", closed_at: items.length ? null : "2026-12-20T00:00:00Z", items };
      return structuredClone(extras.review);
    },
    decideReviewItem: async (t: string, _id: string, u: string, decision: "keep" | "remove") => {
      if (u === me.user_id) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      const r = extras.review;
      const item = r?.items.find((x) => x.user_id === u);
      if (!r || !item) throw new ApiError(404, "not_found", "Not found.");
      if (item.decision) throw new ApiError(409, "conflict", "already decided");
      if (decision === "remove") membersOf(t).members = membersOf(t).members.filter((x) => x.user_id !== u);
      item.decision = decision;
      if (r.items.every((x) => x.decision)) r.closed_at = "2026-12-20T00:00:00Z";
      return structuredClone(r);
    },
    listDomains: async (_t: string) => structuredClone(extras.domains),
    addDomain: async (_t: string, domain: string) => {
      const d = domain.trim().replace(/^@/, "").toLowerCase();
      if (!d.includes(".")) throw new ApiError(422, "invalid", "enter a domain like example.edu");
      const row = { domain: d, txt_name: `_rdl-verify.${d}`, txt_value: "rdl-verify=abc123", verified_at: null as string | null };
      extras.domains.push(row);
      return structuredClone(row);
    },
    verifyDomain: async (_t: string, domain: string) => {
      const d = extras.domains.find((x) => x.domain === domain);
      if (!d) throw new ApiError(404, "not_found", "Not found.");
      if (!extras.dnsPublished.has(domain)) throw new ApiError(422, "invalid", `no TXT record ${d.txt_name} with the value ${d.txt_value} was found yet`);
      d.verified_at = "2026-12-20T00:00:00Z";
      return structuredClone(d);
    },
    removeDomain: async (_t: string, domain: string) => {
      extras.domains = extras.domains.filter((x) => x.domain !== domain);
    },
    getUsage: async (_t: string) => structuredClone(extras.usage),
    getFairShare: async (_t: string) => ({ queries_per_day: extras.fairShare }),
    setFairShare: async (_t: string, limit: number | null) => {
      if (limit !== null && limit < 1) throw new ApiError(422, "invalid", "the limit must be at least 1");
      extras.fairShare = limit;
    },
    getPolicy: async (_t: string): Promise<EffectivePolicy> => {
      const p = extras.platformRules;
      return {
        export_allowed: { effective: p.export !== false && extras.quotas.allow_export, locked_by_platform: p.export === false },
        ai_allowed: { effective: p.ai !== false, locked_by_platform: p.ai === false },
        mfa_required: { effective: p.mfa === true || extras.orgMfa, locked_by_platform: p.mfa === true },
        retention_days: extras.quotas.archive_retention_days,
        retention_max_days: p.retention_max_days ?? null,
      };
    },
    setOrgMfa: async (t: string, required: boolean) => {
      extras.orgMfa = required;
      return client.getPolicy(t);
    },
    platformPolicy: async () => structuredClone(extras.platformRules),
    setPlatformPolicy: async (key: "export" | "ai" | "mfa" | "retention", value: boolean | null, days: number | null) => {
      if (extras.platformRole !== "platform_owner" && extras.platformRole !== "platform_operator") throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      const p = extras.platformRules as Record<string, unknown>;
      if (key === "retention") p.retention_max_days = days;
      else p[key] = value;
    },
    platformSupportRequests: async () => structuredClone(extras.mySupport),
    platformRequestSupport: async (tenantId: string, reason: string, minutes: number) => {
      if (reason.trim().length < 10) throw new ApiError(422, "invalid", "invalid reason or duration");
      const org = extras.platformOrgs.find((x) => x.id === tenantId);
      if (!org || !extras.supportOn) throw new ApiError(404, "not_found", "Not found.");
      extras.mySupport.push({ id: crypto.randomUUID(), tenant_id: tenantId, tenant_name: org.name, status: "pending", reason, minutes, created_at: "2026-12-20T00:00:00Z", expires_at: null });
    },
    platformMe: async () => ({ role: extras.platformRole }),
    platformTenants: async () => structuredClone(extras.platformOrgs),
    listWorkspaceOwners: async (_t: string, w: string) => structuredClone(extras.workspaceOwners.get(w) ?? []),
    addWorkspaceOwner: async (t: string, w: string, u: string) => {
      const m = membersOf(t).members.find((x) => x.user_id === u);
      if (!m) throw new ApiError(422, "invalid", "That user is not a member of this organisation.");
      if (m.is_guest || m.role === "read_only" || m.role === "auditor") throw new ApiError(422, "invalid", "Guests and read-only or auditor members cannot own a workspace.");
      const l = extras.workspaceOwners.get(w) ?? [];
      if (!l.some((o) => o.user_id === u)) l.push({ user_id: u, email: m.email, display_name: m.display_name });
      extras.workspaceOwners.set(w, l);
    },
    removeWorkspaceOwner: async (_t: string, w: string, u: string) => {
      extras.workspaceOwners.set(w, (extras.workspaceOwners.get(w) ?? []).filter((o) => o.user_id !== u));
    },
    exportMyData: async () => ({ profile: { id: me.user_id, subject: me.subject }, organisations: [], queries: [], activity: [] }),
    platformUsage: async () => structuredClone(extras.platformUsageRows),
    platformAudit: async (before?: string) => {
      if (extras.platformRole !== "platform_owner" && extras.platformRole !== "platform_auditor") throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      return structuredClone(extras.platformAuditRows.filter((r) => !before || r.occurred_at < before));
    },
    platformCreateTenant: async (name: string, plan: string, _owner: string) => {
      extras.platformOrgs.push({ id: crypto.randomUUID(), name, plan, status: "active", status_reason: null, created_at: "2026-12-20T00:00:00Z", status_changed_at: "2026-12-20T00:00:00Z", deletion_scheduled_at: null, deletion_requested_at: null, members: 0, workspaces: 0 });
    },
    platformSetStatus: async (id: string, status: string, reason: string | null) => {
      const t = extras.platformOrgs.find((x) => x.id === id);
      if (!t) throw new ApiError(404, "not_found", "not found");
      if (status !== "active" && !reason) throw new ApiError(422, "invalid", "a reason is required");
      t.status = status as typeof t.status;
      t.status_reason = reason;
    },
    listTenantMembers: async (t: string) => structuredClone(membersOf(t)),
    inviteMember: async (t: string, email: string, role: TenantRole) => {
      const m = membersOf(t);
      if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email.trim())) throw new ApiError(422, "invalid", "invalid input: email");
      const e = email.trim().toLowerCase();
      m.invitations = [...m.invitations.filter((i) => i.email !== e), { email: e, role, invited_at: "2026-11-28T00:00:00Z", expires_at: "2026-12-12T00:00:00Z" }];
      orgMembers.set(t, m);
    },
    setTenantMemberRole: async (t: string, u: string, role: TenantRole) => {
      const m = membersOf(t);
      const target = m.members.find((x) => x.user_id === u);
      if (!target) throw new ApiError(404, "not_found", "Not found.");
      const admins = m.members.filter((x) => x.role === "tenant_admin").length;
      if (target.role === "tenant_admin" && role !== "tenant_admin" && admins <= 1) throw new ApiError(409, "conflict", LAST_ADMIN);
      target.role = role;
      if (u === me.user_id) me.tenants = me.tenants.map((x) => (x.id === t ? { ...x, role } : x));
    },
    removeTenantMember: async (t: string, u: string) => {
      const m = membersOf(t);
      const target = m.members.find((x) => x.user_id === u);
      if (!target) throw new ApiError(404, "not_found", "Not found.");
      if (target.role === "tenant_admin" && m.members.filter((x) => x.role === "tenant_admin").length <= 1) throw new ApiError(409, "conflict", LAST_ADMIN);
      m.members = m.members.filter((x) => x.user_id !== u);
    },
    revokeInvitation: async (t: string, email: string) => {
      const m = membersOf(t);
      const before = m.invitations.length;
      m.invitations = m.invitations.filter((i) => i.email !== email.trim().toLowerCase());
      if (m.invitations.length === before) throw new ApiError(404, "not_found", "Not found.");
    },
    setBranding: async (_t: string, b: Branding) => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      if (b.brand_color !== null && !/^#[0-9a-f]{6}$/.test(b.brand_color)) throw new ApiError(422, "invalid", "brand_color must be a colour like #2b59c3");
      const out = { brand_color: b.brand_color, default_theme: b.default_theme ?? null };
      extras.branding = out;
      return { ...out };
    },
    getFeatures: async () => ({ ...extras.features }),
    getAiPolicy: async () => ({ ...extras.aiPolicy }),
    listAiProviders: async () => extras.aiProviders.map((o) => ({ ...o })),
    testAiProvider: async (_t: string, provider: string | null) => {
      if (extras.settingsForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      const o = extras.aiProviders.find((x) => x.name === provider);
      if (!o) throw new ApiError(422, "invalid", `provider ${provider} is not available in this deployment`);
      const down = extras.aiProvidersDown.includes(provider ?? "");
      return { ok: !down, label: o.label, model: down ? null : o.label.split(":")[1] ?? null, latency_ms: 420, error: down ? "the AI provider failed: 503: overloaded" : null };
    },
    aiUsage: async () => extras.aiUsageRows.map((u) => ({ ...u })),
    setAiPolicy: async (_t: string, policy: AiPolicy) => {
      if (opts.aiAdmin === false) throw new ApiError(403, "forbidden", "You do not have permission to do this.");
      extras.aiPolicy = { ...policy };
      return { ...policy };
    },
    askCopilot: async (_t: string, p: string, question: string) => {
      if (!extras.aiPolicy.enabled) throw new ApiError(403, "ai_disabled", "The AI copilot is turned off for this workspace. A workspace admin can turn it on.");
      const now = new Date().toISOString();
      const run: AiRun = {
        id: crypto.randomUUID(), project_id: p, actor_id: "u1", question, status: "planning", category: null, plan: null, sql_text: null,
        query_run_id: null, answer: null, error_message: null, job_id: crypto.randomUUID(), stats_run_id: null, created_at: now, updated_at: now,
      };
      extras.aiRuns.unshift(run);
      return { ...run };
    },
    listCopilotRuns: async (_t: string, p: string) => extras.aiRuns.filter((r) => r.project_id === p).map((r) => ({ ...r })),
    getCopilotRun: async (_t: string, id: string) => {
      const r = extras.aiRuns.find((x) => x.id === id);
      if (!r) throw new ApiError(404, "not_found", "Resource not found.");
      return { ...r };
    },
    listCopilotSteps: async (_t: string, id: string) => extras.aiSteps.get(id) ?? [],
    approveCopilotRun: async (_t: string, id: string, sql?: string, skipAnalysis?: boolean) => {
      const r = extras.aiRuns.find((x) => x.id === id)!;
      if (sql?.trim().toUpperCase().startsWith("DELETE")) throw new ApiError(403, "query_forbidden", "Only SELECT queries are allowed.");
      extras.approvals.push(skipAnalysis ? { id, sql, skipAnalysis } : { id, sql });
      r.status = "executing";
      if (sql) r.sql_text = sql;
      return { ...r };
    },
    rejectCopilotRun: async (_t: string, id: string) => {
      const r = extras.aiRuns.find((x) => x.id === id)!;
      r.status = "rejected";
      return { ...r };
    },
    downloadRunCsv: async () => new Blob(["a\n1\n"], { type: "text/csv" }),
    searchDatasets: async (_t: string, q: string) =>
      [...extras.tables.values()]
        .filter((t) => q.trim() !== "" && t.alias.includes(q.trim().toLowerCase().split(/\s+/)[0]!))
        .map((t) => ({
          table_id: t.id, project_id: t.project_id, project_title: "Attendance study", dataset_file_id: t.dataset_file_id,
          alias: t.alias, title: t.title ?? t.alias, description: "", tags: [], row_count: t.row_count, column_count: t.column_count,
          matched_columns: [], rank: 1, similarity: null,
        })),
    listTables: async (_t: string, p: string) => [...extras.tables.values()].filter((t) => t.project_id === p),
    runQuery: async (_t: string, _p: string, sql: string) => {
      const r = extras.queryResults.get(sql.trim());
      if (!r) throw new ApiError(400, "query_rejected", "Table 'nope' not found");
      return r;
    },
    getFileTable: async (_t: string, id: string) => {
      const t = extras.tables.get(id);
      if (!t) throw new ApiError(404, "not_found", "Resource not found.");
      return t;
    },
    createProject: async (t: string, w: string, body: { title: string; description?: string; domain?: string; questions?: string[]; tags?: string[] }) => {
      const p: Project = {
        id: crypto.randomUUID(),
        tenant_id: t,
        workspace_id: w,
        title: body.title,
        description: body.description ?? "",
        domain: body.domain ?? "",
        questions: body.questions ?? [],
        tags: body.tags ?? [],
        created_at: new Date().toISOString(),
        archived_at: null,
        deletion_requested_at: null,
      };
      projects.push(p);
      return p;
    },
    updateProject: async (_t: string, id: string, body: { title: string; description: string; domain: string; questions: string[]; tags: string[] }) => {
      const p = projects.find((x) => x.id === id);
      if (!p) throw new ApiError(404, "not_found", "Resource not found.");
      if (extras.projectEditForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      if (p.archived_at) throw new ApiError(409, "conflict", "the project is archived and read-only");
      if (!body.title.trim()) throw new ApiError(422, "invalid", "invalid input: name length");
      Object.assign(p, { ...body, title: body.title.trim() });
      return { ...p };
    },
  };
  return Object.assign(extras, client);
}
