-- The copilot may propose one statistical analysis next to its SQL query
-- (TD-035). The approved analysis runs as an ordinary statistics run, pinned
-- to the snapshots the query read; the answer cites it as evidence E2.
ALTER TABLE ai_runs
    ADD COLUMN stats_run_id uuid,
    -- Evidence E1 kept between the query and the interpretation, which waits
    -- for the statistics run. Cleared once the answer is saved.
    ADD COLUMN draft jsonb CHECK (pg_column_size(draft) <= 1048576),
    ADD FOREIGN KEY (tenant_id, stats_run_id) REFERENCES stats_runs (tenant_id, id) ON DELETE SET NULL (stats_run_id);
