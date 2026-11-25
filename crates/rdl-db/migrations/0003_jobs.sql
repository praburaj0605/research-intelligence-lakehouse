-- Durable job queue (JOB-1, US-2.4). Postgres-backed state machine:
--   queued -> running -> succeeded | failed | cancelled
--   running -> queued (retry with backoff, or lease expired)
--
-- Access model:
-- * rdl_app (API): tenant-scoped like every other table.
-- * rdl_worker: may see and claim jobs of ALL tenants — the queue is the only
--   cross-tenant surface. Everything a handler touches afterwards goes
--   through a tenant-scoped transaction rebuilt from the job row.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'rdl_worker') THEN
        CREATE ROLE rdl_worker NOLOGIN NOBYPASSRLS;
    END IF;
END
$$;

-- Lets jobs (and later datasets) reference a project of their own tenant only.
ALTER TABLE projects ADD CONSTRAINT projects_tenant_id_id_key UNIQUE (tenant_id, id);

CREATE TABLE jobs (
    id               uuid PRIMARY KEY,
    tenant_id        uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id       uuid,
    actor_id         uuid NOT NULL REFERENCES users (id),
    kind             text NOT NULL CHECK (kind ~ '^[a-z][a-z_.]{1,62}$'),
    idempotency_key  text NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 200),
    status           text NOT NULL DEFAULT 'queued'
                     CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    attempts         integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts     integer NOT NULL DEFAULT 5 CHECK (max_attempts BETWEEN 1 AND 20),
    run_after        timestamptz NOT NULL DEFAULT now(),
    lease_owner      text,
    lease_expires_at timestamptz,
    cancel_requested boolean NOT NULL DEFAULT false,
    progress         real CHECK (progress BETWEEN 0 AND 1),
    payload          jsonb NOT NULL DEFAULT '{}'::jsonb CHECK (pg_column_size(payload) <= 65536),
    result           jsonb CHECK (pg_column_size(result) <= 65536),
    error            text CHECK (length(error) <= 2000),
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz,
    UNIQUE (tenant_id, idempotency_key),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    CHECK ((status = 'running') = (lease_owner IS NOT NULL AND lease_expires_at IS NOT NULL))
);
CREATE INDEX jobs_claimable ON jobs (run_after, id) WHERE status = 'queued';
CREATE INDEX jobs_expired_leases ON jobs (lease_expires_at) WHERE status = 'running';
CREATE INDEX jobs_tenant_recent ON jobs (tenant_id, created_at DESC);

ALTER TABLE jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE jobs FORCE  ROW LEVEL SECURITY;
CREATE POLICY jobs_tenant ON jobs
    USING (tenant_id = app_tenant_id())
    WITH CHECK (tenant_id = app_tenant_id());
CREATE POLICY jobs_worker_queue ON jobs TO rdl_worker
    USING (true)
    WITH CHECK (true);

GRANT SELECT, INSERT, UPDATE ON jobs TO rdl_app;
GRANT SELECT, UPDATE ON jobs TO rdl_worker;
