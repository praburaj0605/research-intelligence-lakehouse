import type { TenantRole } from "./schemas";

/** Names of organisation roles, most to least privileged (shared by Settings and Members). */
export const TENANT_ROLE_LABEL: Record<TenantRole, string> = {
  tenant_admin: "Admin",
  workspace_owner: "Workspace owner",
  project_owner: "Project owner",
  researcher: "Researcher",
  data_steward: "Data steward",
  collaborator: "Collaborator",
  auditor: "Auditor",
  read_only: "Read only",
};
export const TENANT_ROLES = Object.keys(TENANT_ROLE_LABEL) as TenantRole[];
