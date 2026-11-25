import { z } from "zod";
import { ApiErrorBody, Me, Project, Workspace } from "./schemas";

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
  createProject(
    tenantId: string,
    workspaceId: string,
    body: { title: string; domain?: string; questions?: string[] },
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
    createProject: (t, w, body) =>
      request(Project, `/v1/tenants/${t}/workspaces/${w}/projects`, {
        method: "POST",
        body: JSON.stringify(body),
      }),
  };
}
