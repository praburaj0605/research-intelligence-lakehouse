-- M5 (US-8.x, US-9.1–9.3): reproducible statistical runs. A run records the
-- allow-listed analysis, its parameters, the input table and SQL, the exact
-- snapshots read, the seed and the engine versions, so it can be rerun on the
-- same data (expecting the same output hash) or on newer data and compared.
CREATE TABLE stats_runs (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id     uuid NOT NULL,
    actor_id       uuid NOT NULL REFERENCES users (id),
    analysis       text NOT NULL CHECK (analysis IN ('describe', 'correlation', 'ttest', 'chisquare', 'anova', 'regression')),
    params         jsonb NOT NULL CHECK (jsonb_typeof(params) = 'object' AND octet_length(params::text) <= 8192),
    table_alias    text NOT NULL CHECK (char_length(table_alias) <= 63),
    sql_text       text NOT NULL CHECK (octet_length(sql_text) <= 65536),
    sql_sha256     text NOT NULL CHECK (sql_sha256 ~ '^[0-9a-f]{64}$'),
    -- Requested pins (alias → snapshot id); empty = the current version.
    pins           jsonb NOT NULL DEFAULT '{}',
    -- Snapshots actually read, once the input was built.
    snapshots      jsonb,
    seed           integer NOT NULL DEFAULT 0 CHECK (seed >= 0),
    rerun_of       uuid,
    status         text NOT NULL CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    error_code     text,
    error_message  text CHECK (char_length(error_message) <= 1000),
    input_rows     bigint,
    input_key      text,
    result         jsonb,
    engine         jsonb,
    output_sha256  text CHECK (output_sha256 ~ '^[0-9a-f]{64}$'),
    elapsed_ms     bigint,
    job_id         uuid,
    created_at     timestamptz NOT NULL DEFAULT now(),
    finished_at    timestamptz,
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, rerun_of) REFERENCES stats_runs (tenant_id, id) ON DELETE SET NULL (rerun_of)
);
CREATE INDEX stats_runs_project ON stats_runs (tenant_id, project_id, created_at DESC, id DESC);

ALTER TABLE stats_runs ENABLE ROW LEVEL SECURITY;
ALTER TABLE stats_runs FORCE  ROW LEVEL SECURITY;
CREATE POLICY stats_runs_tenant ON stats_runs
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON stats_runs TO rdl_app;
