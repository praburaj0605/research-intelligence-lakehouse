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
  Assert<Satisfies<S["DatasetTable"], DatasetTable>>,
  // Server rows are `unknown[][]`; the client narrows cell values at runtime.
  Assert<Satisfies<Omit<S["QueryResponse"], "rows">, Omit<QueryResponse, "rows">>>,
  Assert<Satisfies<Omit<S["ResultPage"], "rows">, Omit<ResultPage, "rows">>>,
  Assert<Satisfies<S["ExplainResponse"], ExplainResponse>>,
  Assert<Satisfies<S["DatasetSearchHit"], DatasetSearchHit>>,
  // mode/status are documented as strings; the client narrows them to their CHECK-constrained values.
  Assert<Satisfies<Omit<S["QueryRun"], "mode" | "status" | "columns" | "snapshots">, Omit<QueryRun, "mode" | "status" | "snapshots">>>,
  // Request bodies the client sends must be accepted by the server.
  Assert<Satisfies<Parameters<ApiClient["createProject"]>[2], S["CreateProject"]>>,
];
