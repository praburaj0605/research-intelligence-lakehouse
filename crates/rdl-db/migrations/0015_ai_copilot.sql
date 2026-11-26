-- M4: AI copilot (US-7.x, US-10.6, DG-8). AI proposes, deterministic tools
-- execute, validators check, the researcher approves (doc 03 §1).

-- Tenant AI policy: off until a tenant admin turns it on.
CREATE TABLE tenant_ai_policy (
    tenant_id           uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    enabled             boolean NOT NULL DEFAULT false,
    -- Send example values (top values) to the model; schema and aggregate
    -- statistics only when false (data minimisation, doc 03 §7).
    allow_sample_values boolean NOT NULL DEFAULT false,
    runs_per_day        integer CHECK (runs_per_day > 0),
    updated_by          uuid REFERENCES users (id),
    updated_at          timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE ai_runs (
    id            uuid PRIMARY KEY,
    tenant_id     uuid NOT NULL REFERENCES tenants (id) ON DELETE CASCADE,
    project_id    uuid NOT NULL,
    actor_id      uuid NOT NULL REFERENCES users (id),
    question      text NOT NULL CHECK (char_length(question) BETWEEN 1 AND 2000),
    status        text NOT NULL CHECK (status IN ('planning', 'awaiting_approval', 'executing', 'succeeded', 'failed', 'rejected', 'cancelled')),
    category      text,
    plan          jsonb,
    sql_text      text CHECK (octet_length(sql_text) <= 65536),
    query_run_id  uuid,
    answer        jsonb,
    error_message text CHECK (char_length(error_message) <= 1000),
    job_id        uuid,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, id),
    FOREIGN KEY (tenant_id, project_id) REFERENCES projects (tenant_id, id) ON DELETE CASCADE,
    FOREIGN KEY (tenant_id, query_run_id) REFERENCES query_runs (tenant_id, id) ON DELETE SET NULL (query_run_id)
);
CREATE INDEX ai_runs_project ON ai_runs (tenant_id, project_id, created_at DESC);

-- Execution trace (US-7.8): every model call, validation and tool use.
CREATE TABLE ai_steps (
    id             uuid PRIMARY KEY,
    tenant_id      uuid NOT NULL,
    run_id         uuid NOT NULL,
    seq            integer NOT NULL,
    kind           text NOT NULL CHECK (kind IN ('llm', 'validation', 'tool')),
    name           text NOT NULL CHECK (char_length(name) <= 100),
    ok             boolean NOT NULL,
    model          text,
    input_tokens   integer,
    output_tokens  integer,
    latency_ms     integer,
    prompt_sha256  text,
    detail         jsonb NOT NULL DEFAULT '{}' CHECK (pg_column_size(detail) <= 65536),
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (tenant_id, run_id, seq),
    FOREIGN KEY (tenant_id, run_id) REFERENCES ai_runs (tenant_id, id) ON DELETE CASCADE
);

DO $$ DECLARE t text; BEGIN
  FOREACH t IN ARRAY ARRAY['tenant_ai_policy', 'ai_runs', 'ai_steps'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY %I ON %I USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id())', t || '_tenant', t);
  END LOOP;
END $$;
GRANT SELECT, INSERT, UPDATE ON tenant_ai_policy, ai_runs TO rdl_app;
GRANT SELECT, INSERT ON ai_steps TO rdl_app;
