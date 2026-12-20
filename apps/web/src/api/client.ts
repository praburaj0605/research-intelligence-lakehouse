import { z } from "zod";
import {
  ApiErrorBody,
  AuditPage,
  CompletedUpload,
  DatasetFile,
  DatasetProfile,
  DatasetTable,
  QueryResponse,
  QueryRun,
  DatasetSearchHit,
  AiPolicy,
  AiProviderOption,
  AiUsage,
  PlanResult,
  ScimToken,
  CreatedScimToken,
  ConnectionAgent,
  CreatedAgent,
  Reconciliation,
  ProviderTest,
  AiRun,
  AiStep,
  StatsRun,
  Report,
  ReportShare,
  CreatedShare,
  ProjectAccessView,
  ClassificationView,
  TenantQuotas,
  Features,
  SsoMapping,
  Branding,
  CreatedTenant,
  TenantMembers,
  Team,
  SupportSwitch,
  SupportRequest,
  MySupportRequest,
  AccessReview,
  TenantDomain,
  Usage,
  DailyLimit,
  EffectivePolicy,
  PlatformPolicy,
  TeamMemberRow,
  TeamSource,
  PlatformMe,
  PlatformTenant,
  PlatformUsage,
  OwnerRequest,
  WorkspaceOwner,
  PlatformAuditEntry,
  DataConnection,
  ConnectionTest,
  SourceTable,
  DataImport,
  ImportStarted,
  type ConnectionInput,
  type NewImport,
  type TenantRole,
  type Sensitivity,
  type ReportBlock,
  type ReportExport,
  ResultPage,
  ExplainResponse,
  Me,
  Project,
  ProjectExport,
  DesignItem,
  type DesignInput,
  Job,
  Suggestion,
  type SuggestionDecision,
  ActivityPage,
  UploadSessionResponse,
  Workspace,
} from "./schemas";

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string, message: string) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

export interface ApiClient {
  me(): Promise<Me>;
  listWorkspaces(tenantId: string): Promise<Workspace[]>;
  listProjects(tenantId: string, workspaceId: string): Promise<Project[]>;
  getProject(tenantId: string, projectId: string): Promise<Project>;
  listAudit(tenantId: string, before?: string | null): Promise<AuditPage>;
  createUpload(tenantId: string, projectId: string, body: { file_name: string; size: number }): Promise<UploadSessionResponse>;
  putPart(tenantId: string, uploadId: string, partNumber: number, data: Blob): Promise<void>;
  completeUpload(tenantId: string, uploadId: string): Promise<CompletedUpload>;
  listFiles(tenantId: string, projectId: string): Promise<DatasetFile[]>;
  getFile(tenantId: string, fileId: string): Promise<DatasetFile>;
  downloadFile(tenantId: string, fileId: string): Promise<Blob>;
  getProfile(tenantId: string, fileId: string): Promise<DatasetProfile>;
  getFileTable(tenantId: string, fileId: string): Promise<DatasetTable>;
  listTables(tenantId: string, projectId: string): Promise<DatasetTable[]>;
  searchDatasets(tenantId: string, q: string): Promise<DatasetSearchHit[]>;
  getAiPolicy(tenantId: string): Promise<AiPolicy>;
  listAiProviders(): Promise<AiProviderOption[]>;
  testAiProvider(tenantId: string, provider: string | null): Promise<ProviderTest>;
  aiUsage(tenantId: string, days: number): Promise<AiUsage[]>;
  getFeatures(): Promise<Features>;
  getQuotas(tenantId: string): Promise<TenantQuotas>;
  setQuotas(tenantId: string, q: TenantQuotas): Promise<TenantQuotas>;
  getSso(tenantId: string): Promise<SsoMapping>;
  setSso(tenantId: string, m: SsoMapping): Promise<SsoMapping>;
  getBranding(tenantId: string): Promise<Branding>;
  createTenant(name: string): Promise<CreatedTenant>;
  listTenantMembers(tenantId: string): Promise<TenantMembers>;
  inviteMember(tenantId: string, email: string, role: TenantRole): Promise<void>;
  setTenantMemberRole(tenantId: string, userId: string, role: TenantRole): Promise<void>;
  removeTenantMember(tenantId: string, userId: string): Promise<void>;
  revokeInvitation(tenantId: string, email: string): Promise<void>;
  listTeams(tenantId: string): Promise<Team[]>;
  createTeam(tenantId: string, name: string): Promise<Team>;
  deleteTeam(tenantId: string, teamId: string): Promise<void>;
  listTeamMembers(tenantId: string, teamId: string): Promise<TeamMemberRow[]>;
  addTeamMember(tenantId: string, teamId: string, userId: string): Promise<void>;
  removeTeamMember(tenantId: string, teamId: string, userId: string): Promise<void>;
  getTeamSource(tenantId: string): Promise<TeamSource>;
  inviteGuest(tenantId: string, email: string, role: TenantRole, validUntil: string): Promise<void>;
  setMemberOwner(tenantId: string, userId: string, owner: boolean): Promise<void>;
  listOwnerRequests(tenantId: string): Promise<OwnerRequest[]>;
  confirmOwnerRequest(tenantId: string, userId: string): Promise<void>;
  cancelOwnerRequest(tenantId: string, userId: string): Promise<void>;
  setMemberExpiry(tenantId: string, userId: string, validUntil: string | null): Promise<void>;
  offboardMember(tenantId: string, userId: string, transferTo: string | null): Promise<void>;
  getSupportSwitch(tenantId: string): Promise<SupportSwitch>;
  setSupportSwitch(tenantId: string, enabled: boolean): Promise<void>;
  listSupportRequests(tenantId: string): Promise<SupportRequest[]>;
  decideSupportRequest(tenantId: string, id: string, decision: "approve" | "deny" | "revoke"): Promise<void>;
  latestAccessReview(tenantId: string): Promise<AccessReview | null>;
  startAccessReview(tenantId: string): Promise<AccessReview>;
  decideReviewItem(tenantId: string, reviewId: string, userId: string, decision: "keep" | "remove"): Promise<AccessReview>;
  listDomains(tenantId: string): Promise<TenantDomain[]>;
  addDomain(tenantId: string, domain: string): Promise<TenantDomain>;
  verifyDomain(tenantId: string, domain: string): Promise<TenantDomain>;
  removeDomain(tenantId: string, domain: string): Promise<void>;
  getUsage(tenantId: string): Promise<Usage>;
  getFairShare(tenantId: string): Promise<DailyLimit>;
  setFairShare(tenantId: string, limit: number | null): Promise<void>;
  getPolicy(tenantId: string): Promise<EffectivePolicy>;
  setOrgMfa(tenantId: string, required: boolean): Promise<EffectivePolicy>;
  platformPolicy(): Promise<PlatformPolicy>;
  setPlatformPolicy(key: "export" | "ai" | "mfa" | "retention", value: boolean | null, days: number | null): Promise<void>;
  platformSupportRequests(): Promise<MySupportRequest[]>;
  platformRequestSupport(tenantId: string, reason: string, minutes: number): Promise<void>;
  listWorkspaceOwners(tenantId: string, workspaceId: string): Promise<WorkspaceOwner[]>;
  addWorkspaceOwner(tenantId: string, workspaceId: string, userId: string): Promise<void>;
  removeWorkspaceOwner(tenantId: string, workspaceId: string, userId: string): Promise<void>;
  platformMe(): Promise<PlatformMe>;
  exportMyData(): Promise<unknown>;
  platformUsage(): Promise<PlatformUsage[]>;
  platformAudit(before?: string): Promise<PlatformAuditEntry[]>;
  platformTenants(): Promise<PlatformTenant[]>;
  platformCreateTenant(name: string, plan: string, ownerEmail: string): Promise<void>;
  platformSetStatus(tenantId: string, status: string, reason: string | null): Promise<void>;
  listConnections(tenantId: string): Promise<DataConnection[]>;
  createConnection(tenantId: string, c: ConnectionInput): Promise<DataConnection>;
  updateConnection(tenantId: string, id: string, c: ConnectionInput): Promise<DataConnection>;
  deleteConnection(tenantId: string, id: string): Promise<void>;
  testConnection(tenantId: string, id: string): Promise<ConnectionTest>;
  connectionTables(tenantId: string, id: string): Promise<SourceTable[]>;
  planImports(tenantId: string, projectId: string, plan: { connection_id: string; dry_run: boolean; tables: { schema: string; table: string }[] }): Promise<PlanResult[]>;
  reconcileImport(tenantId: string, importId: string): Promise<Reconciliation>;
  listScimTokens(tenantId: string): Promise<ScimToken[]>;
  createScimToken(tenantId: string, name: string): Promise<CreatedScimToken>;
  deleteScimToken(tenantId: string, id: string): Promise<void>;
  listAgents(tenantId: string): Promise<ConnectionAgent[]>;
  createAgent(tenantId: string, name: string): Promise<CreatedAgent>;
  deleteAgent(tenantId: string, id: string): Promise<void>;
  listImports(tenantId: string, projectId: string): Promise<DataImport[]>;
  createImport(tenantId: string, projectId: string, i: NewImport): Promise<DataImport>;
  runImport(tenantId: string, importId: string): Promise<void>;
  scheduleImport(tenantId: string, importId: string, refreshHours: number | null): Promise<DataImport>;
  deleteImport(tenantId: string, importId: string): Promise<void>;
  setBranding(tenantId: string, b: Branding): Promise<Branding>;
  archiveProject(tenantId: string, projectId: string): Promise<Project>;
  restoreProject(tenantId: string, projectId: string): Promise<Project>;
  listExports(tenantId: string, projectId: string): Promise<ProjectExport[]>;
  listDesign(tenantId: string, projectId: string): Promise<DesignItem[]>;
  projectActivity(tenantId: string, projectId: string, before?: string): Promise<ActivityPage>;
  createDesignItem(tenantId: string, projectId: string, input: DesignInput): Promise<DesignItem>;
  updateDesignItem(tenantId: string, itemId: string, input: DesignInput): Promise<DesignItem>;
  deleteDesignItem(tenantId: string, itemId: string): Promise<void>;
  getJob(tenantId: string, jobId: string): Promise<Job>;
  listSuggestions(tenantId: string, projectId: string): Promise<Suggestion[]>;
  refreshSuggestions(tenantId: string, projectId: string): Promise<Job>;
  decideSuggestion(tenantId: string, suggestionId: string, decision: SuggestionDecision): Promise<Suggestion>;
  createExport(tenantId: string, projectId: string): Promise<ProjectExport>;
  downloadExport(tenantId: string, projectId: string, exportId: string): Promise<Blob>;
  deleteProject(tenantId: string, projectId: string, confirmTitle: string, reason: string): Promise<{ job_id: string }>;
  getClassification(tenantId: string, tableId: string): Promise<ClassificationView>;
  setClassification(tenantId: string, tableId: string, body: { sensitivity: Sensitivity; sensitive_columns: string[]; note: string }): Promise<ClassificationView>;
  getProjectAccess(tenantId: string, projectId: string): Promise<ProjectAccessView>;
  setProjectMember(tenantId: string, projectId: string, email: string, role: ProjectAccessView["members"][number]["role"]): Promise<ProjectAccessView>;
  removeProjectMember(tenantId: string, projectId: string, userId: string): Promise<ProjectAccessView>;
  setProjectVisibility(tenantId: string, projectId: string, visibility: ProjectAccessView["visibility"]): Promise<ProjectAccessView>;
  listReports(tenantId: string, projectId: string): Promise<Report[]>;
  createReport(tenantId: string, projectId: string, body: { title: string; template: Report["template"] }): Promise<Report>;
  getReport(tenantId: string, reportId: string): Promise<Report>;
  updateReport(tenantId: string, reportId: string, body: { title: string; blocks: ReportBlock[] }): Promise<Report>;
  finalizeReport(tenantId: string, reportId: string): Promise<Report>;
  exportReport(tenantId: string, reportId: string, format: ReportExport): Promise<Blob>;
  listReportShares(tenantId: string, reportId: string): Promise<ReportShare[]>;
  createReportShare(tenantId: string, reportId: string, body: { audience: ReportShare["audience"]; expires_in_days: number }): Promise<CreatedShare>;
  revokeReportShare(tenantId: string, reportId: string, shareId: string): Promise<void>;
  /** A report shared with the organisation, as HTML or PDF (signed in). */
  openSharedReport(token: string, format: "html" | "pdf"): Promise<Blob>;
  /** The address of a link anyone can open (served by the API, no sign-in). */
  publicReportUrl(token: string): string;
  createStatsRun(
    tenantId: string,
    projectId: string,
    body: { analysis: StatsRun["analysis"]; table: string; params: Record<string, unknown>; snapshot_id?: string },
  ): Promise<StatsRun>;
  listStatsRuns(tenantId: string, projectId: string): Promise<StatsRun[]>;
  getStatsRun(tenantId: string, runId: string): Promise<StatsRun>;
  rerunStatsRun(tenantId: string, runId: string, data: "pinned" | "latest"): Promise<StatsRun>;
  downloadStatsFile(tenantId: string, runId: string, file: "input.csv" | "code"): Promise<Blob>;
  setAiPolicy(tenantId: string, policy: AiPolicy): Promise<AiPolicy>;
  askCopilot(tenantId: string, projectId: string, question: string): Promise<AiRun>;
  listCopilotRuns(tenantId: string, projectId: string): Promise<AiRun[]>;
  getCopilotRun(tenantId: string, runId: string): Promise<AiRun>;
  listCopilotSteps(tenantId: string, runId: string): Promise<AiStep[]>;
  approveCopilotRun(tenantId: string, runId: string, sql?: string, skipAnalysis?: boolean): Promise<AiRun>;
  rejectCopilotRun(tenantId: string, runId: string): Promise<AiRun>;
  runQuery(tenantId: string, projectId: string, sql: string): Promise<QueryResponse>;
  explainQuery(tenantId: string, projectId: string, sql: string): Promise<ExplainResponse>;
  createQueryRun(tenantId: string, projectId: string, sql: string): Promise<QueryRun>;
  listQueryRuns(tenantId: string, projectId: string): Promise<QueryRun[]>;
  getQueryRun(tenantId: string, runId: string): Promise<QueryRun>;
  cancelQueryRun(tenantId: string, runId: string): Promise<QueryRun>;
  getRunResults(tenantId: string, runId: string, offset: number, limit: number): Promise<ResultPage>;
  /** The full result as CSV (the browser saves it). */
  downloadRunCsv(tenantId: string, runId: string): Promise<Blob>;
  createProject(
    tenantId: string,
    workspaceId: string,
    body: { title: string; description?: string; domain?: string; questions?: string[]; tags?: string[] },
  ): Promise<Project>;
  /** US-3.1: replace a project's details. */
  updateProject(
    tenantId: string,
    projectId: string,
    body: { title: string; description: string; domain: string; questions: string[]; tags: string[] },
  ): Promise<Project>;
}

export function createApiClient(
  baseUrl: string,
  getToken: () => string | null,
  fetchImpl: typeof fetch = fetch,
): ApiClient {
  async function request<T>(schema: z.ZodType<T>, path: string, init?: RequestInit): Promise<T> {
    const token = getToken();
    const res = await fetchImpl(`${baseUrl}${path}`, {
      ...init,
      headers: {
        "content-type": "application/json",
        ...(token ? { authorization: `Bearer ${token}` } : {}),
        ...init?.headers,
      },
    });
    const body: unknown = await res.json().catch(() => null);
    if (!res.ok) {
      const parsed = ApiErrorBody.safeParse(body);
      throw parsed.success
        ? new ApiError(res.status, parsed.data.error.code, parsed.data.error.message)
        : new ApiError(res.status, "unknown", "Request failed. Try again.");
    }
    return schema.parse(body);
  }

  return {
    me: () => request(Me, "/v1/me"),
    listWorkspaces: (t) => request(z.array(Workspace), `/v1/tenants/${t}/workspaces`),
    listProjects: (t, w) => request(z.array(Project), `/v1/tenants/${t}/workspaces/${w}/projects`),
    getProject: (t, p) => request(Project, `/v1/tenants/${t}/projects/${p}`),
    listAudit: (t, before) =>
      request(AuditPage, `/v1/tenants/${t}/audit?limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}`),
    createUpload: (t, p, body) =>
      request(UploadSessionResponse, `/v1/tenants/${t}/projects/${p}/uploads`, { method: "POST", body: JSON.stringify(body) }),
    putPart: async (t, u, n, data) => {
      await request(z.unknown(), `/v1/tenants/${t}/uploads/${u}/parts/${n}`, {
        method: "PUT",
        body: data,
        headers: { "content-type": "application/octet-stream" },
      });
    },
    completeUpload: (t, u) => request(CompletedUpload, `/v1/tenants/${t}/uploads/${u}/complete`, { method: "POST" }),
    listFiles: (t, p) => request(z.array(DatasetFile), `/v1/tenants/${t}/projects/${p}/files`),
    getFile: (t, f) => request(DatasetFile, `/v1/tenants/${t}/files/${f}`),
    async downloadFile(t, f) {
      const token = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/tenants/${t}/files/${f}/download`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) {
        const body = ApiErrorBody.safeParse(await res.json().catch(() => null));
        throw body.success
          ? new ApiError(res.status, body.data.error.code, body.data.error.message)
          : new ApiError(res.status, "download_failed", "Could not download the file.");
      }
      return res.blob();
    },
    getProfile: (t, f) => request(DatasetProfile, `/v1/tenants/${t}/files/${f}/profile`),
    getFileTable: (t, f) => request(DatasetTable, `/v1/tenants/${t}/files/${f}/table`),
    createStatsRun: (t, p, body) =>
      request(StatsRun, `/v1/tenants/${t}/projects/${p}/stats-runs`, { method: "POST", body: JSON.stringify(body) }),
    listStatsRuns: (t, p) => request(z.array(StatsRun), `/v1/tenants/${t}/projects/${p}/stats-runs`),
    getStatsRun: (t, r) => request(StatsRun, `/v1/tenants/${t}/stats-runs/${r}`),
    rerunStatsRun: (t, r, data) =>
      request(StatsRun, `/v1/tenants/${t}/stats-runs/${r}/rerun`, { method: "POST", body: JSON.stringify({ data }) }),
    async downloadStatsFile(t, r, file) {
      const token = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/tenants/${t}/stats-runs/${r}/${file}`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) {
        const parsed = ApiErrorBody.safeParse(await res.json().catch(() => null));
        throw parsed.success
          ? new ApiError(res.status, parsed.data.error.code, parsed.data.error.message)
          : new ApiError(res.status, "download_failed", "Could not download the file.");
      }
      return res.blob();
    },
    listReports: (t, p) => request(z.array(Report), `/v1/tenants/${t}/projects/${p}/reports`),
    createReport: (t, p, body) => request(Report, `/v1/tenants/${t}/projects/${p}/reports`, { method: "POST", body: JSON.stringify(body) }),
    getReport: (t, r) => request(Report, `/v1/tenants/${t}/reports/${r}`),
    updateReport: (t, r, body) => request(Report, `/v1/tenants/${t}/reports/${r}`, { method: "PUT", body: JSON.stringify(body) }),
    finalizeReport: (t, r) => request(Report, `/v1/tenants/${t}/reports/${r}/finalize`, { method: "POST" }),
    async exportReport(t, r, format) {
      const token = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/tenants/${t}/reports/${r}/export/${format}`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) throw new ApiError(res.status, "download_failed", "Could not export the report.");
      return res.blob();
    },
    listReportShares: (t, r) => request(z.array(ReportShare), `/v1/tenants/${t}/reports/${r}/shares`),
    createReportShare: (t, r, body) => request(CreatedShare, `/v1/tenants/${t}/reports/${r}/shares`, { method: "POST", body: JSON.stringify(body) }),
    revokeReportShare: async (t, r, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/reports/${r}/shares/${id}`, { method: "DELETE" });
    },
    publicReportUrl: (token) => new URL(`${baseUrl}/public/reports/${encodeURIComponent(token)}`, window.location.origin).toString(),
    async openSharedReport(token, format) {
      const auth = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/shared/reports/${encodeURIComponent(token)}?format=${format}`, {
        headers: auth ? { authorization: `Bearer ${auth}` } : {},
      });
      if (!res.ok)
        throw new ApiError(res.status, "not_found", res.status === 404 ? "This link does not exist, has expired or was revoked." : "Could not open the report.");
      return res.blob();
    },
    getProjectAccess: (t, p) => request(ProjectAccessView, `/v1/tenants/${t}/projects/${p}/members`),
    setProjectMember: (t, p, email, role) =>
      request(ProjectAccessView, `/v1/tenants/${t}/projects/${p}/members`, { method: "PUT", body: JSON.stringify({ email, role }) }),
    removeProjectMember: (t, p, u) => request(ProjectAccessView, `/v1/tenants/${t}/projects/${p}/members/${u}`, { method: "DELETE" }),
    setProjectVisibility: (t, p, visibility) =>
      request(ProjectAccessView, `/v1/tenants/${t}/projects/${p}/visibility`, { method: "PUT", body: JSON.stringify({ visibility }) }),
    getClassification: (t, id) => request(ClassificationView, `/v1/tenants/${t}/tables/${id}/classification`),
    setClassification: (t, id, body) =>
      request(ClassificationView, `/v1/tenants/${t}/tables/${id}/classification`, { method: "PUT", body: JSON.stringify(body) }),
    archiveProject: (t, p) => request(Project, `/v1/tenants/${t}/projects/${p}/archive`, { method: "POST" }),
    restoreProject: (t, p) => request(Project, `/v1/tenants/${t}/projects/${p}/restore`, { method: "POST" }),
    listExports: (t, p) => request(z.array(ProjectExport), `/v1/tenants/${t}/projects/${p}/exports`),
    listDesign: (t, p) => request(z.array(DesignItem), `/v1/tenants/${t}/projects/${p}/design`),
    projectActivity: (t, p, before) =>
      request(ActivityPage, `/v1/tenants/${t}/projects/${p}/activity?limit=20${before ? `&before=${encodeURIComponent(before)}` : ""}`),
    createDesignItem: (t, p, input) =>
      request(DesignItem, `/v1/tenants/${t}/projects/${p}/design`, { method: "POST", body: JSON.stringify(input) }),
    updateDesignItem: (t, id, input) => request(DesignItem, `/v1/tenants/${t}/design/${id}`, { method: "PUT", body: JSON.stringify(input) }),
    getJob: (t, id) => request(Job, `/v1/tenants/${t}/jobs/${id}`),
    listSuggestions: (t, p) => request(z.array(Suggestion), `/v1/tenants/${t}/projects/${p}/suggestions`),
    refreshSuggestions: (t, p) => request(Job, `/v1/tenants/${t}/projects/${p}/suggestions/refresh`, { method: "POST" }),
    decideSuggestion: (t, id, decision) =>
      request(Suggestion, `/v1/tenants/${t}/suggestions/${id}`, { method: "PUT", body: JSON.stringify(decision) }),
    async deleteDesignItem(t, id) {
      await request(z.unknown(), `/v1/tenants/${t}/design/${id}`, { method: "DELETE" });
    },
    createExport: (t, p) => request(ProjectExport, `/v1/tenants/${t}/projects/${p}/exports`, { method: "POST" }),
    async downloadExport(t, p, e) {
      const token = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/tenants/${t}/projects/${p}/exports/${e}/download`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) throw new ApiError(res.status, "download_failed", "Could not download the export.");
      return res.blob();
    },
    deleteProject: (t, p, confirm_title, reason) =>
      request(z.object({ job_id: z.string().uuid() }), `/v1/tenants/${t}/projects/${p}/deletion`, {
        method: "POST",
        body: JSON.stringify({ confirm_title, reason }),
      }),
    getQuotas: (t) => request(TenantQuotas, `/v1/tenants/${t}/quotas`),
    setQuotas: (t, q) => request(TenantQuotas, `/v1/tenants/${t}/quotas`, { method: "PUT", body: JSON.stringify(q) }),
    getSso: (t) => request(SsoMapping, `/v1/tenants/${t}/sso`),
    setSso: (t, m) => request(SsoMapping, `/v1/tenants/${t}/sso`, { method: "PUT", body: JSON.stringify(m) }),
    getBranding: (t) => request(Branding, `/v1/tenants/${t}/branding`),
    createTenant: (name) => request(CreatedTenant, "/v1/tenants", { method: "POST", body: JSON.stringify({ name }) }),
    listTenantMembers: (t) => request(TenantMembers, `/v1/tenants/${t}/members`),
    inviteMember: async (t, email, role) => {
      await request(z.unknown(), `/v1/tenants/${t}/members`, { method: "POST", body: JSON.stringify({ email, role }) });
    },
    setTenantMemberRole: async (t, u, role) => {
      await request(z.unknown(), `/v1/tenants/${t}/members/${u}`, { method: "PUT", body: JSON.stringify({ role }) });
    },
    removeTenantMember: async (t, u) => {
      await request(z.unknown(), `/v1/tenants/${t}/members/${u}`, { method: "DELETE" });
    },
    listTeams: (t) => request(z.array(Team), `/v1/tenants/${t}/teams`),
    createTeam: (t, name) => request(Team, `/v1/tenants/${t}/teams`, { method: "POST", body: JSON.stringify({ name }) }),
    deleteTeam: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/teams/${id}`, { method: "DELETE" });
    },
    listTeamMembers: (t, id) => request(z.array(TeamMemberRow), `/v1/tenants/${t}/teams/${id}/members`),
    addTeamMember: async (t, id, user_id) => {
      await request(z.unknown(), `/v1/tenants/${t}/teams/${id}/members`, { method: "POST", body: JSON.stringify({ user_id }) });
    },
    removeTeamMember: async (t, id, u) => {
      await request(z.unknown(), `/v1/tenants/${t}/teams/${id}/members/${u}`, { method: "DELETE" });
    },
    getTeamSource: (t) => request(TeamSource, `/v1/tenants/${t}/team-source`),
    inviteGuest: async (t, email, role, validUntil) => {
      await request(z.unknown(), `/v1/tenants/${t}/members`, { method: "POST", body: JSON.stringify({ email, role, guest: true, valid_until: validUntil }) });
    },
    setMemberOwner: async (t, u, owner) => {
      await request(z.unknown(), `/v1/tenants/${t}/members/${u}/owner`, { method: "PUT", body: JSON.stringify({ owner }) });
    },
    listOwnerRequests: (t) => request(z.array(OwnerRequest), `/v1/tenants/${t}/owner-requests`),
    confirmOwnerRequest: async (t, u) => {
      await request(z.unknown(), `/v1/tenants/${t}/owner-requests/${u}/confirm`, { method: "POST" });
    },
    cancelOwnerRequest: async (t, u) => {
      await request(z.unknown(), `/v1/tenants/${t}/owner-requests/${u}`, { method: "DELETE" });
    },
    setMemberExpiry: async (t, u, validUntil) => {
      await request(z.unknown(), `/v1/tenants/${t}/members/${u}/expiry`, { method: "PUT", body: JSON.stringify({ valid_until: validUntil }) });
    },
    offboardMember: async (t, u, transferTo) => {
      await request(z.unknown(), `/v1/tenants/${t}/members/${u}/offboard`, { method: "POST", body: JSON.stringify({ transfer_to: transferTo }) });
    },
    getSupportSwitch: (t) => request(SupportSwitch, `/v1/tenants/${t}/support-access`),
    setSupportSwitch: async (t, enabled) => {
      await request(z.unknown(), `/v1/tenants/${t}/support-access`, { method: "PUT", body: JSON.stringify({ enabled }) });
    },
    listSupportRequests: (t) => request(z.array(SupportRequest), `/v1/tenants/${t}/support-requests`),
    decideSupportRequest: async (t, id, decision) => {
      await request(z.unknown(), `/v1/tenants/${t}/support-requests/${id}/${decision}`, { method: "POST" });
    },
    latestAccessReview: (t) => request(AccessReview.nullable(), `/v1/tenants/${t}/access-reviews`),
    startAccessReview: (t) => request(AccessReview, `/v1/tenants/${t}/access-reviews`, { method: "POST" }),
    decideReviewItem: (t, id, u, decision) => request(AccessReview, `/v1/tenants/${t}/access-reviews/${id}/items/${u}`, { method: "POST", body: JSON.stringify({ decision }) }),
    listDomains: (t) => request(z.array(TenantDomain), `/v1/tenants/${t}/domains`),
    addDomain: (t, domain) => request(TenantDomain, `/v1/tenants/${t}/domains`, { method: "POST", body: JSON.stringify({ domain }) }),
    verifyDomain: (t, domain) => request(TenantDomain, `/v1/tenants/${t}/domains/${encodeURIComponent(domain)}/verify`, { method: "POST" }),
    removeDomain: async (t, domain) => {
      await request(z.unknown(), `/v1/tenants/${t}/domains/${encodeURIComponent(domain)}`, { method: "DELETE" });
    },
    getUsage: (t) => request(Usage, `/v1/tenants/${t}/usage`),
    getFairShare: (t) => request(DailyLimit, `/v1/tenants/${t}/fair-share`),
    setFairShare: async (t, limit) => {
      await request(z.unknown(), `/v1/tenants/${t}/fair-share`, { method: "PUT", body: JSON.stringify({ queries_per_day: limit }) });
    },
    getPolicy: (t) => request(EffectivePolicy, `/v1/tenants/${t}/policy`),
    setOrgMfa: (t, required) => request(EffectivePolicy, `/v1/tenants/${t}/policy/mfa`, { method: "PUT", body: JSON.stringify({ required }) }),
    platformPolicy: () => request(PlatformPolicy, "/v1/platform/policy"),
    setPlatformPolicy: async (key, value, days) => {
      await request(z.unknown(), `/v1/platform/policy/${key}`, { method: "PUT", body: JSON.stringify({ value, days }) });
    },
    platformSupportRequests: () => request(z.array(MySupportRequest), "/v1/platform/support-requests"),
    platformRequestSupport: async (tenantId, reason, minutes) => {
      await request(z.unknown(), "/v1/platform/support-requests", { method: "POST", body: JSON.stringify({ tenant_id: tenantId, reason, minutes }) });
    },
    platformMe: () => request(PlatformMe, "/v1/platform/me"),
    listWorkspaceOwners: (t, w) => request(z.array(WorkspaceOwner), `/v1/tenants/${t}/workspaces/${w}/owners`),
    addWorkspaceOwner: async (t, w, user_id) => {
      await request(z.unknown(), `/v1/tenants/${t}/workspaces/${w}/owners`, { method: "POST", body: JSON.stringify({ user_id }) });
    },
    removeWorkspaceOwner: async (t, w, u) => {
      await request(z.unknown(), `/v1/tenants/${t}/workspaces/${w}/owners/${u}`, { method: "DELETE" });
    },
    exportMyData: () => request(z.unknown(), "/v1/me/export"),
    platformUsage: () => request(z.array(PlatformUsage), "/v1/platform/usage"),
    platformAudit: (before) =>
      request(z.array(PlatformAuditEntry), `/v1/platform/audit?limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}`),
    platformTenants: () => request(z.array(PlatformTenant), "/v1/platform/tenants"),
    platformCreateTenant: async (name, plan, owner_email) => {
      await request(z.unknown(), "/v1/platform/tenants", { method: "POST", body: JSON.stringify({ name, plan, owner_email }) });
    },
    platformSetStatus: async (t, status, reason) => {
      await request(z.unknown(), `/v1/platform/tenants/${t}/status`, { method: "POST", body: JSON.stringify({ status, reason }) });
    },
    listConnections: (t) => request(z.array(DataConnection), `/v1/tenants/${t}/connections`),
    createConnection: (t, c) => request(DataConnection, `/v1/tenants/${t}/connections`, { method: "POST", body: JSON.stringify(c) }),
    updateConnection: (t, id, c) => request(DataConnection, `/v1/tenants/${t}/connections/${id}`, { method: "PUT", body: JSON.stringify(c) }),
    deleteConnection: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/connections/${id}`, { method: "DELETE" });
    },
    testConnection: (t, id) => request(ConnectionTest, `/v1/tenants/${t}/connections/${id}/test`, { method: "POST" }),
    connectionTables: (t, id) => request(z.array(SourceTable), `/v1/tenants/${t}/connections/${id}/tables`),
    planImports: (t, p, plan) => request(z.array(PlanResult), `/v1/tenants/${t}/projects/${p}/imports/plan`, { method: "POST", body: JSON.stringify(plan) }),
    reconcileImport: (t, id) => request(Reconciliation, `/v1/tenants/${t}/imports/${id}/reconcile`),
    listScimTokens: (t) => request(z.array(ScimToken), `/v1/tenants/${t}/scim/tokens`),
    listAgents: (t) => request(z.array(ConnectionAgent), `/v1/tenants/${t}/agents`),
    createAgent: (t, name) => request(CreatedAgent, `/v1/tenants/${t}/agents`, { method: "POST", body: JSON.stringify({ name }) }),
    deleteAgent: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/agents/${id}`, { method: "DELETE" });
    },
    createScimToken: (t, name) => request(CreatedScimToken, `/v1/tenants/${t}/scim/tokens`, { method: "POST", body: JSON.stringify({ name }) }),
    deleteScimToken: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/scim/tokens/${id}`, { method: "DELETE" });
    },
    listImports: (t, p) => request(z.array(DataImport), `/v1/tenants/${t}/projects/${p}/imports`),
    createImport: async (t, p, i) =>
      (await request(ImportStarted, `/v1/tenants/${t}/projects/${p}/imports`, { method: "POST", body: JSON.stringify(i) })).import,
    runImport: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/imports/${id}/run`, { method: "POST" });
    },
    scheduleImport: (t, id, h) => request(DataImport, `/v1/tenants/${t}/imports/${id}`, { method: "PUT", body: JSON.stringify({ refresh_hours: h }) }),
    deleteImport: async (t, id) => {
      await request(z.unknown(), `/v1/tenants/${t}/imports/${id}`, { method: "DELETE" });
    },
    // The email goes in the body, never the URL.
    revokeInvitation: async (t, email) => {
      await request(z.unknown(), `/v1/tenants/${t}/invitations/revoke`, { method: "POST", body: JSON.stringify({ email }) });
    },
    setBranding: (t, b) => request(Branding, `/v1/tenants/${t}/branding`, { method: "PUT", body: JSON.stringify(b) }),
    getFeatures: () => request(Features, "/v1/features"),
    getAiPolicy: (t) => request(AiPolicy, `/v1/tenants/${t}/ai/policy`),
    listAiProviders: () => request(z.array(AiProviderOption), "/v1/ai/providers"),
    testAiProvider: (t, provider) => request(ProviderTest, `/v1/tenants/${t}/ai/providers/test`, { method: "POST", body: JSON.stringify(provider ? { provider } : {}) }),
    aiUsage: (t, days) => request(z.array(AiUsage), `/v1/tenants/${t}/ai/usage?days=${days}`),
    setAiPolicy: (t, policy) => request(AiPolicy, `/v1/tenants/${t}/ai/policy`, { method: "PUT", body: JSON.stringify(policy) }),
    askCopilot: (t, p, question) =>
      request(AiRun, `/v1/tenants/${t}/projects/${p}/copilot`, { method: "POST", body: JSON.stringify({ question }) }),
    listCopilotRuns: (t, p) => request(z.array(AiRun), `/v1/tenants/${t}/projects/${p}/copilot`),
    getCopilotRun: (t, r) => request(AiRun, `/v1/tenants/${t}/copilot/${r}`),
    listCopilotSteps: (t, r) => request(z.array(AiStep), `/v1/tenants/${t}/copilot/${r}/steps`),
    approveCopilotRun: (t, r, sql, skipAnalysis) =>
      request(AiRun, `/v1/tenants/${t}/copilot/${r}/approve`, {
        method: "POST",
        body: JSON.stringify({ ...(sql ? { sql } : {}), ...(skipAnalysis ? { skip_analysis: true } : {}) }),
      }),
    rejectCopilotRun: (t, r) => request(AiRun, `/v1/tenants/${t}/copilot/${r}/reject`, { method: "POST" }),
    searchDatasets: (t, q) => request(z.array(DatasetSearchHit), `/v1/tenants/${t}/datasets/search?q=${encodeURIComponent(q)}`),
    listTables: (t, p) => request(z.array(DatasetTable), `/v1/tenants/${t}/projects/${p}/tables`),
    explainQuery: (t, p, sql) =>
      request(ExplainResponse, `/v1/tenants/${t}/projects/${p}/query/explain`, { method: "POST", body: JSON.stringify({ sql }) }),
    createQueryRun: (t, p, sql) =>
      request(QueryRun, `/v1/tenants/${t}/projects/${p}/query-runs`, { method: "POST", body: JSON.stringify({ sql }) }),
    listQueryRuns: (t, p) => request(z.array(QueryRun), `/v1/tenants/${t}/projects/${p}/query-runs?limit=20`),
    getQueryRun: (t, r) => request(QueryRun, `/v1/tenants/${t}/query-runs/${r}`),
    cancelQueryRun: (t, r) => request(QueryRun, `/v1/tenants/${t}/query-runs/${r}/cancel`, { method: "POST" }),
    getRunResults: (t, r, offset, limit) =>
      request(ResultPage, `/v1/tenants/${t}/query-runs/${r}/results?offset=${offset}&limit=${limit}`),
    async downloadRunCsv(t, r) {
      const token = getToken();
      const res = await fetchImpl(`${baseUrl}/v1/tenants/${t}/query-runs/${r}/results.csv`, {
        headers: token ? { authorization: `Bearer ${token}` } : {},
      });
      if (!res.ok) throw new ApiError(res.status, "download_failed", "Could not download the result.");
      return res.blob();
    },
    runQuery: (t, p, sql) =>
      request(QueryResponse, `/v1/tenants/${t}/projects/${p}/query`, { method: "POST", body: JSON.stringify({ sql }) }),
    createProject: (t, w, body) =>
      request(Project, `/v1/tenants/${t}/workspaces/${w}/projects`, {
        method: "POST",
        body: JSON.stringify(body),
      }),
    updateProject: (t, p, body) => request(Project, `/v1/tenants/${t}/projects/${p}`, { method: "PUT", body: JSON.stringify(body) }),
  };
}
