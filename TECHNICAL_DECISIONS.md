# Technical Decisions
_Last updated: 2026-11-25 (Session 1). Format: decision, rationale, status._

**TD-001: Execution state as Markdown at the repo root.** 9 state files committed every session. Rationale: survives sessions; diffable. Accepted.

**TD-002: Modular monolith.** Cargo workspace: `rdl-core` (pure domain, no I/O), `rdl-db` (Postgres control plane), `rdl-api` (Axum). Split into services only for scale or ownership (doc 02 §1, doc 05). Accepted.

**TD-003: Tenant isolation in layers.**
1. API resolves the tenant from a server-side membership lookup. URL tenant ids are never trusted.
2. `authorize()` is default-deny.
3. Every repository query filters by tenant_id.
4. PostgreSQL RLS is ENABLED and FORCED, keyed on transaction-local `app.tenant_id` / `app.user_id` set with `set_config(..., true)`.
5. The app connects as a non-superuser `rdl_app` member; the API refuses to start otherwise.
6. Composite FKs `(tenant_id, x_id)` stop cross-tenant references.

Rationale: doc 04 §2 ("enforced by the platform, not by prompts"); defence in depth. Accepted.

**TD-004: Non-members get 404, not 403.** Doesn't reveal that other tenants or resources exist. 403 only when the caller is a member but the role is insufficient. Accepted.

**TD-005: UUIDv7 newtype IDs** (`TenantId`, `WorkspaceId`, …). Time-ordered for index locality; distinct types prevent id mix-ups. Accepted.

**TD-006: SQLx runtime-checked queries** (`query_as` + `FromRow`) instead of compile-time macros. Builds without a live DB. Revisit with `sqlx prepare` offline mode if query volume grows. Accepted.

**TD-007: Auth = bearer JWT; HS256 in dev, OIDC JWKS in production.** Don't hand-build identity protocols (doc 02, doc 04 §4). The dev secret must be at least 32 bytes and `dev-token` needs `RDL_ENV=dev`. Production path is ID-004. Accepted (dev), pending (prod).

**TD-008: Platform admin has no implicit tenant-data access.** Privacy by design (doc 01 §3). Support access will need an explicit, audited break-glass flow. Accepted.

**TD-009: Frontend stack.** React 19.3, TypeScript 7 (`strict`, `noUncheckedIndexedAccess`, `erasableSyntaxOnly`), Vite 8, TanStack Query 5, Zod 4 runtime-validated responses, Vitest 5 + Testing Library, oxlint (scaffold default). Zustand, router and Radix added when needed (FE-1). Accepted.

**TD-010: Toolchain pin.** Rust 1.97.0 pinned in CI (`dtolnay/rust-toolchain`) with `rust-version = "1.97"` in Cargo. No `rust-toolchain.toml`, because the cloud workspace can't download toolchains (KI-007). Accepted.

**TD-011: Repo persistence and sync (revised Session 1).** Source of truth: **GitHub `praburaj0605/research-intelligence-lakehouse` (private), branch `main`**. Sessions clone from GitHub, build and test in the cloud workspace, and push back. The local copy `D:\researchDataLake\platform` tracks the same remote (`git pull` to refresh it). The original bundle sync is kept below as a fallback if GitHub is unreachable:
- **Start:** on the device, `git bundle create ../_sync/platform.bundle --all` → stage → `git clone` in the cloud.
- **End:** in the cloud, `git bundle create` → commit the file to `D:\researchDataLake\_sync\` → on the device, `git pull ../_sync/platform.bundle main` (fast-forward only).

Rationale: the device VM is too small to build Rust, and the cloud workspace is ephemeral. Superseded by GitHub as primary; bundle is the fallback only.

**TD-012: Migrations run through a separate owner connection** (`RDL_MIGRATE_DATABASE_URL`), never the request pool. Accepted.

**TD-013: RisingWave excluded from MVP** unless a pilot domain needs streaming (doc 02 §9, DG-3). Accepted.

**TD-014: Validation in the repository layer.** Name and length limits are checked before the DB, with DB CHECK constraints as backstop. DB errors map to domain errors (`23505`→Conflict, `23503`/`42501`→NotFound, `23514`→Invalid), so SQL text never reaches clients. Accepted.

**TD-015: API contract from code.** utoipa generates OpenAPI 3.1 from the Rust handlers; the spec is committed and drift-tested. TypeScript types are generated from it. The web app keeps Zod for runtime validation, and type-level assertions (`apps/web/src/api/contract.ts`) prove the Zod schemas agree with the server contract. Codegen lives in `tools/api-codegen` because openapi-typescript needs the TypeScript 5 compiler API, which TypeScript 7 does not have. Accepted.

**TD-016: Container-level verification runs in CI.** The cloud workspace can start Docker but can't pull images, so the compose stack, the API image and the RustFS S3-compatibility suite (DG-6) run as GitHub Actions jobs, with pinned image versions. Locally, storage code is tested against `object_store`'s in-memory and local-filesystem backends. Accepted.

**TD-017: Object storage via `object_store`, gated by DG-6.** `rdl-storage` wraps `object_store` 0.14 (S3 path-style for RustFS, plus local FS and memory). Keys are only built from a `TenantScope` (`tenants/{t}/projects/{p}/{zone}/{name}`) with strict segment validation. Quarantine and raw are immutable (conditional create; multipart keys contain server-generated ids).
DG-6 matrix for RustFS 1.0.6 (digest `ee717072…`), verified in CI:

| Capability | Result |
|---|---|
| put/get/head/delete, SHA-256 integrity | ✅ |
| Conditional create (`If-None-Match: *`) | ✅ |
| Multipart upload > 1 part, abort on error/limit | ✅ |
| Range reads inside a multipart object | ✅ |
| Prefix listing (tenant/project/zone) | ✅ |
| Lifecycle, IAM-scoped credentials, backup/restore | ⏳ not yet tested |

Accepted for the data path; the open rows must pass before the pilot (M7).

**TD-018: Iceberg-Rust is the table writer for silver/gold (DG-1 passed).** Spike: `spikes/dg1-iceberg` (9 capability tests; CI workflow `dg1-spike.yml` runs them on every catalog × storage pair).
Pinned: `iceberg`, `iceberg-catalog-sql`, `iceberg-datafusion`, `iceberg-storage-opendal` (feature `opendal-s3`) all `=0.11.0`; these bring Arrow/Parquet 58.4, DataFusion 54.2, sqlx 0.8.6.

| # | Capability | Memory catalog + local FS | SQL catalog (Postgres 16) + local FS | S3 (RustFS 1.0.6), both catalogs, CI run 45671708240 |
|---|---|---|---|---|
| C1 | Namespace per tenant/project (flat `t_{id}__p_{tag}`), create table, list | ✅ | ✅ | ✅ |
| C2 | Append via DataFusion `INSERT INTO`, read back with SQL filters | ✅ | ✅ | ✅ |
| C3 | Snapshot list, time travel by snapshot id (scan API and snapshot-pinned DataFusion provider) | ✅ | ✅ | ✅ |
| C4 | Schema evolution (add optional column); old rows read as NULL | ✅ | ✅ | ✅ |
| C5 | Identity-partitioned write, one file per partition, partition pruning in planning | ✅ | ✅ | ✅ |
| C6 | Expire snapshots (retain last N); current data intact | ✅ | ✅ | ✅ |
| C7 | Two concurrent DataFusion appends: both land, no lost or duplicated rows | ✅ | ✅ | ✅ |
| C8 | Catalog survives restart (new catalog instance sees table + snapshots) | n/a | ✅ | ✅ (SQL catalog) |
| C9 | Commit from a stale base rebases; the earlier writer's change is kept | ✅ | ✅ | ✅ |

Mutation checks: removing the snapshot pin (C3) and the expiry policy (C6) both fail their tests.

Findings that shape the design:
1. **SQL catalog bootstrap isn't concurrency-safe.** It runs `CREATE TABLE IF NOT EXISTS` when it loads, and parallel first loads hit a `pg_type` unique violation. The product must create the catalog tables in a migration and never at runtime.
2. **There's no public "add existing Parquet files" API** (`parquet_files_to_data_files` is `pub(crate)`). Data reaches Iceberg tables through iceberg's own writer: DataFusion `INSERT` or the `ParquetWriter` → `fast_append` path.
3. **Version split.** The product uses Arrow/Parquet 60 and iceberg needs 58. Both resolve in one workspace, and so do sqlx 0.8 and 0.9 (verified with a resolve-only check; there's no `links` conflict). Decision: confine all iceberg, Arrow 58 and DataFusion 54 code to one new crate, `rdl-lake`. Bronze stays plain immutable Parquet written by `rdl-ingest` (Arrow 60). The two crates exchange object-store paths, never Arrow types. Converge on one Arrow version when iceberg-rust upgrades (KI-019).
4. **The catalog isn't a tenant boundary.** The SQL catalog has no RLS and no per-namespace auth. Tenant isolation stays in the API: namespaces are derived from `TenantScope` only, and the query layer registers only the caller's tables (DG-5). DG-4 decides whether a REST catalog with credential vending replaces this.

Fallback (versioned Parquet with our own snapshot manifest) is **not needed**. Accepted.

**TD-019: Iceberg catalog is Lakekeeper (DG-4 passed).** Lakekeeper 0.15.1 (`quay.io/lakekeeper/catalog@sha256:22dcb604…`), the Iceberg REST catalog, runs as a platform service with its own Postgres database. The API and the worker reach it through `iceberg-catalog-rest` 0.11.
Why: architecture §8 rules out an embedded catalog that blocks interoperability, and asks for catalog-mediated, scoped storage credentials and future external engines. The SQL catalog (TD-018) meets none of these.

| Option | Evidence | Result |
|---|---|---|
| iceberg-rust SQL catalog (in-process, product Postgres) | DG-1 matrix 9/9 | Works, but has no authz and no credential vending, can't serve external engines, and its bootstrap races (KI-020). **Kept for tests and as the fallback** |
| **Lakekeeper 0.15.1** (Rust, Apache-2.0, built on iceberg-rust) | CI run 45727396689: full matrix through REST with client-held keys **9/9**, and with **vended credentials only (client holds no storage keys) 9/9**, on RustFS 1.0.6 STS | **Chosen.** OpenFGA authz; projects/warehouses; per-table STS credentials (scoped to the table's location prefix, with expiry); single binary |
| Apache Polaris (Java; ASF top-level project since Feb 2026, monthly releases) | Docs only, not run | Strong alternative; heavier JVM footprint, nothing gained for a Rust stack |
| Apache Gravitino (Java; broad metadata platform with an Iceberg REST server) | Docs only, not run | Scope much wider than needed |

Rules that came out of the tests:
1. **Clients must request vending and hold no static lake keys.** Send `X-Iceberg-Access-Delegation: vended-credentials` and pass no `s3.*` keys. An STS warehouse used by a client holding its own static keys fails with RustFS `InvalidRequest: invalid token2`. Reproduced in CI as an expected-failure step.
2. **No credential refresh in iceberg-rust 0.11.** Vended credentials are fixed when the table is loaded. Jobs reload the table per unit of work, and the STS lifetime (`sts-token-validity-seconds`, default 3600) must exceed the longest job step (KI-023).
3. **Commit conflicts are retried server-side**: Lakekeeper logged a retried `CatalogCommitConflicts` during C7, and both appends landed.
4. **Tenancy layout:** one warehouse per tenant (storage prefix `tenants/{t}/lake/`) and one namespace per project. The API calls Lakekeeper with a service identity and never exposes it to browsers. External-engine access (user tokens and OpenFGA grants mirrored from our RBAC) is a later story.

Risks: Lakekeeper is pre-1.0 and vendor-led (KI-021). Mitigated by pinning by digest and keeping all access behind iceberg-rust's `Catalog` trait: the SQL catalog is a proven, configuration-only fallback. Accepted.

**TD-020: Query path design (DG-5 passed).** Spike tests: `spikes/dg1-iceberg/tests/dg5_query_controls.rs`, 6/6 locally and in CI.
- **Isolation.** The query path never registers `IcebergCatalogProvider`. That provider exposes every namespace: with it registered, d01 read the other tenant's row (mutation check). Each request builds a fresh `SessionContext` holding only the caller's authorized tables, as `IcebergStaticTableProvider` (read-only, snapshot-pinned), with information_schema off.
- **Read-only.** `SQLOptions` with DDL, DML and statements disabled rejects INSERT, UPDATE, DELETE, CTAS, DROP, `CREATE EXTERNAL TABLE` over local files, `COPY TO`, `SET`, `read_csv(...)` and bare file paths. The static provider also refuses writes on its own (defence in depth).
- **Memory.** Each request gets a `GreedyMemoryPool` and the disk manager is disabled (no spill files). Over budget, the query fails with `Resources exhausted` and reservations return to 0 within about 20 ms. Without the limit, the test fails (mutation check).
- **Deadline and cancellation.** `tokio::time::timeout`, or aborting the request task, stops execution within 1 s and frees memory.
- **Consistency.** Reads are pinned to the snapshot current at request start; concurrent commits are not visible mid-request.
Accepted. Production limits (pool size, deadline, row cap) go into configuration in US-6.3.

**TD-021: Silver tables from ingested files (US-6.2).**
- **`crates/rdl-lake`** is the only crate on iceberg 0.11, Arrow 58 and Parquet 58. It contains:
  - `LakeSettings` (`RDL_LAKE__CATALOG=disabled|memory|rest`). Staging and production refuse anything but `rest`, which always sends `X-Iceberg-Access-Delegation: vended-credentials` and holds no static storage keys (TD-019 rule 1).
  - `Lake::write_file_table`.
  - The `lake.table` job.
- **Isolation.** The namespace is `t_{tenant}__p_{project}`; the table is `ds_{file}`, located at `{table_root}/tenants/{t}/projects/{p}/silver/tables/{name}`. All three come only from `TenantScope` and the file row; request input is never used. Warehouse: one per deployment on the bucket root. A warehouse per tenant is reserved for the Enhanced and Dedicated tiers (doc 04).
- **Types.** Bronze types are mapped to Iceberg v2 without loss:
  - unsigned integers widen (u64 becomes decimal(20,0));
  - timestamps become microseconds, zoned values in UTC;
  - large and view strings become plain strings, dictionaries become their value type;
  - nested values, intervals and unions are rendered as text.
- **Idempotency.** The snapshot summary carries `rdl.dataset-file-id` and `rdl.job-id`. A retry finds the committed snapshot instead of appending again.
- **Flow.** Ingestion queues `lake.table` (key `table:{file}`) only when the lake is enabled. The job records the table in `dataset_tables` (migration 0009: RLS, composite FKs, `dataset_table.create`/`update` audit).
- **API.** `GET /v1/tenants/{t}/files/{f}/table` and `/projects/{p}/tables`. The storage location is never returned. `snapshot_id` is sent as a decimal string, because 64-bit Iceberg ids lose precision as JSON numbers in browsers.
- **The SQL-catalog fallback is not built into the product.** As an optional feature it put sqlx 0.8 into the lockfile, which forced the vulnerable `libsqlite3-sys` 0.30 on the whole workspace (KI-024). The fallback stays proven in `spikes/dg1-iceberg` and would come back as a dependency only if Lakekeeper is abandoned. Accepted.
