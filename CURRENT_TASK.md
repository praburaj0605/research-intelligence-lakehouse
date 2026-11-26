# Current Task
_Last updated: 2026-11-26 (Session 4)_

## Done this session: the M2 decision gates
- DG-1: Iceberg-Rust 0.11 (TD-018)
- DG-4: Lakekeeper 0.15.1 with vended credentials (TD-019)
- DG-5: per-request scoped, read-only DataFusion context (TD-020)

Evidence: `spikes/dg1-iceberg` (9 capability tests and 6 query-control tests) and `.github/workflows/dg1-spike.yml` (7 catalog × storage configurations, latest green run 45727396689).

## Next: US-6.2 (Iceberg tables from ingested files)
1. **New crate `crates/rdl-lake`.** It alone depends on iceberg 0.11, Arrow 58 and DataFusion 54 (TD-018).
   - `LakeCatalog` config: `rest` (Lakekeeper; vended credentials, no static keys) | `sql` | `memory`.
   - Namespaces and warehouses derived only from `TenantScope`: warehouse per tenant, namespace per project.
2. **Dev and CI stack.** Add Lakekeeper to `deploy/dev/compose.yaml`: migrate, bootstrap, and a tenant-warehouse provisioning step through the management API. Wire the CI containers job and the smoke test to it.
3. **`lake.table` job.** After `profile.file`, read the bronze Parquet and create or append the silver table (`ds_{file_id}`), all through iceberg's writer. Record table ident and snapshot id in a new `dataset_tables` table (RLS, composite FK), and audit `table.create`/`table.append`.
4. **Close KI-022.** In CI, prove that vended credentials for table A are denied on table B's objects in RustFS.
5. **Handle KI-023.** Reload the table per job attempt.
6. **API.** `GET /v1/projects/{p}/tables`; the file detail view shows the table.

**Then:** US-6.3 (SQL API on TD-020: limits in config, row cap, audit of queries), US-5.6 search.
