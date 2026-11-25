import type { ApiClient } from "../api/client";
import { ApiError } from "../api/client";
import type { AuditRecord, Me, Project, Workspace } from "../api/schemas";

export const T1 = "11111111-1111-4111-8111-111111111111";
export const T2 = "33333333-3333-4333-8333-333333333333";
export const W1 = "22222222-2222-4222-8222-222222222222";

/** In-memory API with the same tenant scoping rules as the server. */
export function fakeApi(opts: { auditForbidden?: boolean; auditEvents?: number } = {}): ApiClient & { projects: Project[] } {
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
  return {
    projects,
    me: async () => me,
    listWorkspaces: async (t) => workspaces.filter((w) => w.tenant_id === t),
    listProjects: async (t, w) => projects.filter((p) => p.tenant_id === t && p.workspace_id === w),
    getProject: async (t, id) => {
      const p = projects.find((x) => x.id === id && x.tenant_id === t);
      if (!p) throw new ApiError(404, "not_found", "Resource not found.");
      return p;
    },
    listAudit: async (_t, before) => {
      if (opts.auditForbidden) throw new ApiError(403, "forbidden", "Your role does not allow this action.");
      const start = before ? Number(before) : 0;
      const page = audit.slice(start, start + 2);
      return { events: page, next_before: start + 2 < audit.length ? String(start + 2) : null };
    },
    createProject: async (t, w, body) => {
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
      };
      projects.push(p);
      return p;
    },
  };
}
