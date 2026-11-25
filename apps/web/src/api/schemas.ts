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
