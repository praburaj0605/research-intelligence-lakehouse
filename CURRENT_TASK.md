# Current Task
_Last updated: 2026-11-25 (Session 2)_

## Next: JOB-1, durable job state machine (M1 foundation)
**Why next:** ingestion (Epic 4), profiling (Epic 5) and query jobs (Epic 6) all run asynchronously, and US-2.4 requires jobs to keep tenant, actor and project scope. Doc 02 §10 says to start with a database-backed state machine before adopting a workflow engine.

**Scope**
1. Migration `0003_jobs.sql`: `jobs` table (tenant_id, project_id, actor_id, kind, idempotency_key UNIQUE per tenant, status queued → running → succeeded | failed | cancelled, attempts, max_attempts, run_after, lease_owner, lease_expires_at, payload/result JSONB, error, timestamps). Forced RLS; a worker role that can claim jobs across tenants **only** through a SECURITY DEFINER claim function returning the job's scope.
2. `rdl-jobs` crate: enqueue (idempotent), claim with `FOR UPDATE SKIP LOCKED` + lease, heartbeat, complete or fail with exponential backoff, cancel, lease-expiry recovery. Workers run handlers inside a `TenantScope` rebuilt from the job row.
3. Audit events for enqueue, cancel and terminal failure.
4. API: `GET /v1/tenants/{id}/jobs/{job_id}` (status and progress), `POST …/cancel`.
5. Tests: idempotency, concurrent claim (no double execution), lease expiry and retry, backoff, tenant isolation of job rows, scope propagation to handlers, cancellation.

**Then:** STO-1 + DG-6 (object_store S3 backend; compatibility suite against RustFS in CI) → US-4.1–4.7 upload and ingestion → US-5.x profiling.
