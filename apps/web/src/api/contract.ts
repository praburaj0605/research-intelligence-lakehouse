// Compile-time contract checks (US-1.1). `pnpm typecheck` fails if the
// server's OpenAPI contract (generated/openapi.ts) and the client's runtime
// schemas (schemas.ts) disagree. This file emits no runtime code.
import type { components } from "./generated/openapi";
import type { ApiClient } from "./client";
import type { AuditPage, AuditRecord, Me, Project, TenantWithRole, Workspace } from "./schemas";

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
  // Request bodies the client sends must be accepted by the server.
  Assert<Satisfies<Parameters<ApiClient["createProject"]>[2], S["CreateProject"]>>,
];
