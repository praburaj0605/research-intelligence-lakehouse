-- US-6.4 / US-6.6: query history and background query runs. Every query
-- (interactive or as a job) is recorded with its SQL, the exact snapshots it
-- read, its outcome and, for jobs, its result artifact.
CREATE TABLE query_runs (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id    uuid NOT NULL,
    actor_id      uuid NOT NULL REFERENCES users (id),
    mode          text NOT NULL CHECK (mode IN ('interactive', 'job')),
    sql_text      text NOT NULL CHECK (octet_length(sql_text) <= 65536),
    sql_sha256    text NOT NULL CHECK (sql_sha256 ~ '^[0-9a-f]{64}$'),
    snapshots     jsonb NOT NULL DEFAULT '{}',
    status        text NOT NULL CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    error_code    text,
    error_message text CHECK (char_length(error_message) <= 1000),
    row_count     bigint,
    truncated     boolean,
    elapsed_ms    bigint,
    columns       jsonb,
    result_key    text,
    result_bytes  bigint,
    job_id        uuid,
    created_at    timestamptz NOT NULL DEFAULT now(),
    finished_at   timestamptz,
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE
);
CREATE INDEX query_runs_project ON query_runs (tenant_id, project_id, created_at DESC, id DESC);

ALTER TABLE query_runs ENABLE ROW LEVEL SECURITY;
ALTER TABLE query_runs FORCE  ROW LEVEL SECURITY;
CREATE POLICY query_runs_tenant ON query_runs
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON query_runs TO rdl_app;
