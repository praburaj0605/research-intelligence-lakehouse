# Current Task
_Last updated: 2026-11-25 (end of Session 1)_

## Next: US-10.2a, audit event foundation
**Why next:** the Definition of Done (doc 05) needs audit for every data-bearing feature. Building it before M1 means upload and ingestion get audit coverage from day one. It has no blockers.

**Scope**
1. Migration `0002_audit.sql`: an append-only `audit_events` table (tenant_id, actor_id, action, resource type and id, outcome, request_id, ts, minimal metadata JSON). It needs row-level security: INSERT for `rdl_app`, SELECT only within tenant scope, no UPDATE or DELETE grants.
2. `Db::record_audit(scope, event)`, called inside the same transaction as the change it records.
3. Emit events for tenant create, member add, workspace create and project create, plus denied authorization attempts.
4. `GET /v1/tenants/{id}/audit`, gated by `Action::AuditRead` (tenant_admin, auditor).
5. Tests: events written atomically with their change, cross-tenant audit reads return 404, `rdl_app` can't update or delete audit rows, and no sensitive values reach the metadata.

**After that (M0 closure, in order):** ID-004 OIDC/JWKS → US-1.4 OTLP export → US-1.1 OpenAPI-generated TS client → push to GitHub and run CI (KI-005) → run the compose stack (KI-003). Then M1 starts with JOB-1 and STO-1.
