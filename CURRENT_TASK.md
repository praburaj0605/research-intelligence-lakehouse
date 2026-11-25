# Current Task
_Last updated: 2026-11-25 (Session 2)_

## Next: STO-1 + DG-6, object storage layer and RustFS compatibility gate
**Why next:** upload (US-4.1) and immutable originals (US-4.5) need tenant-scoped object storage. DG-6 must pass before relying on RustFS.

**Scope**
1. `rdl-storage` crate on `object_store` (S3 backend with path-style addressing for RustFS; in-memory and local-filesystem backends for tests and dev).
2. `TenantStore`: every key is built as `tenants/{tenant_id}/projects/{project_id}/{zone}/…` from a verified `TenantScope`. Callers never pass raw paths; zone enum per doc 02 §5 (raw, bronze, silver, gold, features, documents, artifacts); key-component validation (no `..`, no separators).
3. Put/get/head/delete, multipart upload with SHA-256 computed while streaming, immutable writes for `raw/` (`PutMode::Create`).
4. DG-6 suite (`crates/rdl-storage/tests/s3_compat.rs`), run against RustFS in a CI job when `RDL_TEST_S3_ENDPOINT` is set: put/get/head/list, multipart over 5 MiB, conditional create (immutability), range reads, delete, large-object checksum, prefix isolation. Same suite against in-memory and local backends everywhere.
5. Record the DG-6 capability matrix in TECHNICAL_DECISIONS.

**Then:** US-4.1–4.7 upload sessions → ingestion job (CSV/XLSX/JSON/Parquet → Arrow → Parquet) using JOB-1 → US-5.1/5.2 profiling.
