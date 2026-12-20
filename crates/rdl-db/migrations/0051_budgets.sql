-- AM-4.2 / TD-083: fair share per person and a daily budget per project,
-- both counted from query_runs (the same count the organisation quota uses).
ALTER TABLE tenant_quotas ADD COLUMN per_user_queries_per_day integer CHECK (per_user_queries_per_day > 0);
ALTER TABLE projects ADD COLUMN queries_per_day integer CHECK (queries_per_day > 0);
CREATE INDEX query_runs_daily_actor ON query_runs (tenant_id, actor_id, created_at);
CREATE INDEX query_runs_daily_project ON query_runs (tenant_id, project_id, created_at);
