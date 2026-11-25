# Current Task
_Last updated: 2026-11-25 (end of Session 2)_

## Next: US-5.1 / US-5.2, dataset profiling (M1 exit)
**Why next:** M1's exit criterion is "CSV/XLSX/JSON/Parquet assets become profiled/queryable". Upload and ingestion are done and verified on RustFS; profiling is the missing half.

**Scope**
1. `profile.file` job, enqueued by `ingest.file` on success (same tenant scope, idempotency key `profile:{file_id}`).
2. Read bronze Parquet in batches; per column: type, count, nulls, null %, distinct (exact up to 100k, then HyperLogLog), min/max, mean/stddev (numeric), length stats (text), min/max date (temporal), top-k categories with counts. Row-level duplicates via row hashes.
3. Store as `dataset_profiles` (versioned per file and ingest; JSONB, size-capped). **Profiles must not store raw identifier-like values:** top-k only for low-cardinality columns, and never for columns flagged as likely identifiers (unique ratio > 0.9).
4. API `GET /v1/tenants/{t}/files/{id}/profile`; contract + web types.
5. Tests: exact numbers on known fixtures, null/duplicate edge cases, a large-file streaming bound, tenant isolation, profile versioning.
6. TD: Polars (spec) vs Arrow compute kernels. Building Polars on 2 CPUs is very slow; start with arrow-compute and revisit when DataFusion lands (DG-5).

**After that:** web upload + file status UI (US-4.4 UI) → KI-016 malware scan (ClamAV) → M2: DG-1 Iceberg capability matrix, DG-4 catalog choice, DG-5 DataFusion.

## Session start checklist (see IMPLEMENTATION_PLAN.md)
`git clone https://github.com/praburaj0605/research-intelligence-lakehouse` → read the state files → start Postgres → `CARGO_INCREMENTAL=0 cargo test --workspace` + `pnpm -C apps/web test` → check the latest CI run.
