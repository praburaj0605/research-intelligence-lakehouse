-- US-6.5: per-tenant query policy and quotas, set by tenant admins. NULL
-- means "the platform default"; the effective limit is always the stricter
-- of the platform setting and the tenant's own.
CREATE TABLE tenant_quotas (
    tenant_id              uuid PRIMARY KEY REFERENCES tenants (id) ON DELETE CASCADE,
    queries_per_day        integer CHECK (queries_per_day > 0),
    max_concurrent_queries integer CHECK (max_concurrent_queries BETWEEN 1 AND 64),
    max_interactive_rows   integer CHECK (max_interactive_rows > 0),
    max_job_rows           bigint  CHECK (max_job_rows > 0),
    query_memory_mb        integer CHECK (query_memory_mb > 0),
    allow_export           boolean NOT NULL DEFAULT true,
    updated_by             uuid REFERENCES users (id),
    updated_at             timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE tenant_quotas ENABLE ROW LEVEL SECURITY;
ALTER TABLE tenant_quotas FORCE  ROW LEVEL SECURITY;
CREATE POLICY tenant_quotas_tenant ON tenant_quotas
    USING (tenant_id = app_tenant_id()) WITH CHECK (tenant_id = app_tenant_id());
GRANT SELECT, INSERT, UPDATE ON tenant_quotas TO rdl_app;
CREATE INDEX query_runs_daily ON query_runs (tenant_id, created_at);
