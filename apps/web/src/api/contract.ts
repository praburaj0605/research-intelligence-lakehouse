// Compile-time contract checks (US-1.1). `pnpm typecheck` fails if the
// server's OpenAPI contract (generated/openapi.ts) and the client's runtime
// schemas (schemas.ts) disagree. This file emits no runtime code.
import type { components } from "./generated/openapi";
import type { ApiClient } from "./client";
import type {
  AuditPage,
  AuditRecord,
  CompletedUpload,
  DatasetFile,
  DatasetProfile,
  DatasetTable,
  QueryResponse,
  QueryRun,
  DatasetSearchHit,
  AiPolicy,
  AiProviderOption,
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
  ProjectExport,
  DesignItem,
  Suggestion,
  SuggestionDecision,
  ActivityPage,
  SsoMapping,
  ResultPage,
  ExplainResponse,
  Job,
  Me,
  Project,
  TenantWithRole,
  UploadSessionResponse,
  Workspace,
} from "./schemas";

type S = components["schemas"];

/** True when every server response of type `Server` passes the client parser for `Client`. */
type Satisfies<Server, Client> = Server extends Client ? true : false;
type Assert<T extends true> = T;

export type ContractChecks = [
  Assert<Satisfies<S["MeResponse"], Me>>,
  Assert<Satisfies<S["TenantWithRole"], TenantWithRole>>,
  Assert<Satisfies<S["Workspace"], Workspace>>,
  Assert<Satisfies<S["Project"], Project>>,
  Assert<Satisfies<S["AuditPage"], AuditPage>>,
  Assert<Satisfies<S["AuditRecord"], AuditRecord>>,
  Assert<Satisfies<S["Job"], Job>>,
  Assert<Satisfies<S["DatasetFile"], DatasetFile>>,
  Assert<Satisfies<S["UploadSessionResponse"], UploadSessionResponse>>,
  Assert<Satisfies<S["CompletedUpload"], CompletedUpload>>,
  Assert<Satisfies<Omit<S["DatasetProfile"], "columns">, Omit<DatasetProfile, "columns">>>,
  // sensitivity is narrowed to its CHECK values.
  Assert<Satisfies<Omit<S["DatasetTable"], "sensitivity">, Omit<DatasetTable, "sensitivity">>>,
  // Server rows are `unknown[][]`; the client narrows cell values at runtime.
  Assert<Satisfies<Omit<S["QueryResponse"], "rows">, Omit<QueryResponse, "rows">>>,
  Assert<Satisfies<Omit<S["ResultPage"], "rows">, Omit<ResultPage, "rows">>>,
  Assert<Satisfies<S["ExplainResponse"], ExplainResponse>>,
  Assert<Satisfies<S["DatasetSearchHit"], DatasetSearchHit>>,
  // mode/status are documented as strings; the client narrows them to their CHECK-constrained values.
  Assert<Satisfies<Omit<S["QueryRun"], "mode" | "status" | "columns" | "snapshots">, Omit<QueryRun, "mode" | "status" | "snapshots">>>,
  Assert<Satisfies<S["AiPolicy"], AiPolicy>>,
  Assert<Satisfies<S["AiProviderOption"], AiProviderOption>>,
  // plan/answer are model-shaped JSON objects; the client parses them leniently at runtime.
  Assert<Satisfies<Omit<S["AiRun"], "status" | "plan" | "answer">, Omit<AiRun, "status" | "plan" | "answer">>>,
  Assert<Satisfies<S["AiStep"], AiStep>>,
  Assert<Satisfies<AiPolicy, S["AiPolicy"]>>,
  // The result is engine-shaped JSON parsed leniently; analysis/status are narrowed to their CHECK values.
  Assert<Satisfies<Omit<S["StatsRun"], "analysis" | "status" | "params" | "result" | "engine">, Omit<StatsRun, "analysis" | "status" | "params" | "result" | "engine">>>,
  Assert<Satisfies<Parameters<ApiClient["createStatsRun"]>[2], Omit<S["CreateStatsRun"], "params"> & { params: object }>>,
  // Blocks and template are narrowed to their validated shapes.
  Assert<Satisfies<Omit<S["Report"], "template" | "status" | "blocks">, Omit<Report, "template" | "status" | "blocks">>>,
  Assert<Satisfies<Parameters<ApiClient["createReport"]>[2], S["CreateReport"]>>,
  Assert<Satisfies<Omit<S["ProjectAccessView"], "visibility" | "my_role" | "members">, Omit<ProjectAccessView, "visibility" | "my_role" | "members">>>,
  Assert<Satisfies<Omit<S["ProjectMember"], "role">, Omit<ProjectAccessView["members"][number], "role">>>,
  Assert<Satisfies<Omit<S["ClassificationView"], "table" | "suggested_sensitivity">, Omit<ClassificationView, "table" | "suggested_sensitivity">>>,
  Assert<Satisfies<Parameters<ApiClient["setClassification"]>[2], S["SetClassification"]>>,
  Assert<Satisfies<Omit<S["TenantQuotas"], "allow_export">, Omit<TenantQuotas, "allow_export">>>,
  Assert<Satisfies<TenantQuotas, S["TenantQuotas"]>>,
  // Roles are narrowed to the grantable set.
  Assert<Satisfies<Omit<S["SsoMapping"], "group_roles" | "domain_role">, Omit<SsoMapping, "group_roles" | "domain_role">>>,
  Assert<Satisfies<SsoMapping, S["SsoMapping"]>>,
  Assert<Satisfies<S["Features"], Features>>,
  Assert<Satisfies<Omit<S["ReportShare"], "audience">, Omit<ReportShare, "audience">>>,
  Assert<Satisfies<Omit<S["CreatedShare"], "audience">, Omit<CreatedShare, "audience">>>,
  Assert<Satisfies<Omit<S["ProjectExport"], "status">, Omit<ProjectExport, "status">>>,
  Assert<Satisfies<Omit<S["DesignItem"], "kind" | "details">, Omit<DesignItem, "kind" | "details">>>,
  // kind/status are narrowed to their CHECK values; proposal and decision are validated JSON objects.
  Assert<Satisfies<Omit<S["Suggestion"], "kind" | "status" | "proposal" | "decision">, Omit<Suggestion, "kind" | "status" | "proposal" | "decision">>>,
  Assert<Satisfies<SuggestionDecision, S["SuggestionDecision"]>>,
  Assert<Satisfies<Omit<S["ActivityEvent"], "kind">, Omit<ActivityPage["events"][number], "kind">>>,
  // Request bodies the client sends must be accepted by the server.
  Assert<Satisfies<Parameters<ApiClient["createProject"]>[2], S["CreateProject"]>>,
];
