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
| Lifecycle, IAM-scoped credentials, backup/restore | ✅ since 2026-12-04 (TD-070, `deploy/drills/storage-drill.sh`) |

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

**TD-022: Read-only SQL API (US-6.3), built on TD-020.**
- **Endpoint.** `POST /v1/tenants/{t}/projects/{p}/query` with body `{sql, snapshots?}`.
- **Who may query.** `Action::QueryRun` is granted to every role with data access. Auditors and platform admins don't get it.
- **What a query can see.** Exactly the project's tables, read from the RLS-protected registry. Each is a snapshot-pinned `IcebergStaticTableProvider` named by its alias (migration 0010: unique per project, derived from the file name, reserved words avoided). The catalog is never registered.
- **Three layers stop writes:**
  1. AST policy: exactly one statement, and it must be a query.
  2. `SQLOptions`: DDL, DML and statements are disabled.
  3. Read-only providers.
  Mutation checks: without layer 1, `EXPLAIN` becomes a 500 error; without layers 1 and 2, the provider still refuses the write. DataFusion's `recursive_protection` guards the planner against deeply nested SQL.
- **Limits.** `RDL_QUERY__*`: memory 256 MB, deadline 20 s (it must be shorter than the request timeout), 10,000 rows with a `truncated` flag, 4 concurrent queries per tenant (429 beyond that). Closing the client connection drops the query future, which cancels execution.
- **Results.** JSON rows. 64-bit integers, decimals, dates and timestamps are strings, and non-finite floats are strings.
- **Errors.** `query_rejected` (400), `query_forbidden` (403), `query_memory_limit` and `query_timeout` (422), `query_concurrency` (429), `query_unavailable` (503).
- **Audit.** Every run is audited as `query.run`, success or failure, with the SQL's SHA-256 and the snapshots used, never the SQL text or the results. If the audit write fails, the result is not returned. Policy violations are also recorded as `query.policy_violation` security events.
- **Known limitation.** Queries run on the API's Tokio runtime. Long or heavy queries move to query jobs in US-6.4.
Accepted.

**TD-023: Versioned tables (US-6.7).**
- **Appends only.** iceberg-rust 0.11 has no overwrite or delete (KI-025), so a version is an append. An upload may carry `append_to_table_id`, which must be a table of the same project.
- **What the job does.**
  - Adds the file's new columns as optional (schema evolution).
  - Fills columns the file lacks with NULL.
  - Casts values to the existing column types **strictly**: a value that doesn't fit fails the append and leaves the table unchanged (mutation-checked).
  - Commits one snapshot tagged with the file id, so a retry never appends twice.
- **Version history.** `dataset_table_versions` (migration 0011) records version, snapshot, rows added, total rows and added columns, and is listed at `GET /v1/tenants/{t}/tables/{id}/versions`.
- **Reproducibility.** A query can pin `snapshots: {alias: id}`, validated against the recorded versions. Every response and every `query.run` audit entry names the exact snapshot of each table, so any result can be re-run.
Accepted.

**TD-024: Background query runs, history and result artifacts (US-6.4, 6.6).**
- **History.** `query_runs` (migration 0012, RLS) records every query, interactive or background: SQL, its SHA-256, the snapshots read, status, rows, timing and columns.
- **Background runs.** A run and its `query.run` job are created in one transaction. The job runs on a worker with `RDL_QUERY__JOB_*` limits (defaults 1 GB, 900 s, 1 M rows), which resolves KI-026. It writes the result as Parquet to `tenants/{t}/projects/{p}/artifacts/query-runs/{id}/result.parquet`, then pages it back (`results?offset&limit`, at most 5,000 rows a page) or exports it (`results.csv`, audited as `query.export`).
- **Where results are read from.** The storage key is rebuilt from the caller's scope and must equal the stored one, so a run row can never point at another tenant's object.
- **Cancellation.** Cancelling reuses job cancellation: the worker aborts the task, which drops the DataFusion stream. A run whose job was cancelled or failed for good reports that status, derived from the job.
- **Validation.** Forbidden SQL is refused at submission; it is never queued.
- **Also added:** `query/explain` (logical and physical plans), `tables/{id}/preview` (audited) and a `rdl.query.duration` histogram whose only attributes are mode and outcome.
Accepted.

**TD-025: Tenant query policy and quotas (US-6.5).**
- **What a tenant can set.** `tenant_quotas` (migration 0013): queries per UTC day, concurrency, interactive and background row caps, memory, and whether CSV export is allowed. Members can read them (`GET /v1/tenants/{t}/quotas`); only tenant admins can change them (`PUT`, new `Action::TenantManageSettings`, audited).
- **Enforcement.** The API and the worker apply the stricter of the platform's and the tenant's limits through one shared function, `rdl_lake::runs::apply_quotas`. Errors: `quota_exceeded` (429) and `export_disabled` (403, audited as a failed export).
- **Audit size.** Audit metadata is capped at 4 KB, so a large snapshot map is recorded as a count plus hash; the full map stays in the query history. Without this, every query in a project with about 80 or more tables failed closed (mutation-checked).
Accepted.

**TD-026: Dataset search and metadata (US-5.6).**
- **What's searchable.** Migration 0014 adds `title` (defaults to the file name), `description`, `tags` and `column_names` to `dataset_tables`. A generated, weighted `tsvector` (GIN index) covers them: title, SQL name and tags weigh most, then the description, then column names. It uses the `simple` configuration, because the data is multilingual and has no stemming assumptions. `array_to_string` is wrapped as `rdl_tags_text`, because Postgres treats it as stable and a generated column needs an immutable function.
- **The query.** `GET /v1/tenants/{t}/datasets/search?q=` builds a prefix query (`word:*` joined with `&`) from letters and digits only, so operators and quotes can never reach `to_tsquery`. Results are ranked, scoped by RLS to the tenant, can be filtered to one project, and report which columns matched.
- **Editing.** `PATCH /v1/tenants/{t}/tables/{id}` (ProjectUpdate, audited) edits title, description, tags (normalized and deduplicated, at most 20) and the SQL name (validated; a duplicate returns 409).
- **Semantic search** waits for M4's embedding model.
Accepted.

## TD-027: AI copilot architecture (M4, DG-8 for SQL)
_2026-11-26_
- **Model.** Doc 03: the model proposes, deterministic tools execute, validators check, the researcher approves. New crate `rdl-ai` behind an `LlmProvider` trait with Anthropic (`/v1/messages`) and OpenAI-compatible (`/v1/chat/completions`) adapters; `Scripted` for tests. Provider and model are deployment config (`RDL_AI__PROVIDER=disabled|anthropic|openai_compatible`, `RDL_AI__API_KEY`, `RDL_AI__MODEL`, `RDL_AI__BASE_URL`); default **disabled**. Keys are redacted from Debug.
- **Flow.** `POST …/copilot` creates an `ai_run` and enqueues `copilot.plan` atomically. The plan job builds context from the table registry and profiles (names, types, counts, nulls; top values only when the tenant allows sample values), asks for a JSON plan, validates the SQL with `check_sql` + project tables + `explain` (one repair attempt), then stores a cleaned plan → `awaiting_approval`. Approve (optionally with edited SQL, re-validated in the API) enqueues `copilot.execute`: run the query (recorded as an interactive query run), ask for an interpretation, verify claims, add missingness limitations, attach evidence E1 (query run, snapshots, SQL and output hashes).
- **Safety.** Untrusted text (question, names, values) is fenced in `<data>` with `</data>` escaped. Model output is treated as data: only the SQL field can execute, and only after the same read-only policy as user queries (TD-020/022) and human approval. Result claims must cite E1 and every number must match a result value (rounding, ×100 for percentages) or appear in the question; otherwise the claim is marked unverified.
- **Policy and limits.** `tenant_ai_policy` (off by default; TenantManageSettings; audited `ai_policy.update`); daily run limit (429); 2000 output tokens per call; 30 tables/60 columns/200 evidence rows in context. API returns 503 `ai_unavailable` without a provider, 403 `ai_disabled` when the policy is off.
- **Trace.** Every model call (model, tokens, latency, prompt hash) and validation/tool step is an `ai_steps` row, readable at `/copilot/{run}/steps`.
- **Not yet.** Semantic search (embeddings), per-tenant provider choice, rerun button, evaluation against a real model.
Accepted.

## TD-028: Statistics engine contract (DG-2, M5)
_2026-11-26_
- **Python, pinned.** Statistics use NumPy 2.5.5, SciPy 1.18.1, statsmodels 0.15.0, pandas 3.1.1 and pyarrow 26.0.1 (`services/stats/requirements.lock`), wrapped as the package `rdl_stats` with `ENGINE_VERSION`. Rust has no mature equivalent for diagnostics like Breusch-Pagan, Tukey HSD or HC3 (blueprint §13). R is deferred until an analysis needs it.
- **No code execution.** A request names one of six allow-listed analyses (`describe`, `correlation`, `ttest`, `chisquare`, `anova`, `regression`) plus JSON parameters. The engine never evaluates code, formulas or expressions from a request, a user or a model. Design matrices are built in code, so no formula strings are involved. Future copilot use passes parameters to these tools (doc 03 §7).
- **Contract.** stdin: `{analysis, params, input, seed}`. stdout: canonical JSON (`sort_keys`, no NaN), either `{ok: true, result, engine}` or `{ok: false, error: {code, message}, engine}`. Error codes are `unknown_analysis`, `invalid_params`, `insufficient_data` and `analysis_failed`; tracebacks go to stderr only. Floats are rounded to 12 significant digits. `output_sha256` is SHA-256 of the canonical result.
- **Result shape** (doc 03 "Statistical result"): method, n, statistic (name, value, df), p-value, effect size (value, CI, conventional magnitude), CI of the estimate, assumption checks (test, statistic, p, met or not, note), alternative methods, caveats, tables, figures (histogram, bar, scatter, box), and a one-line summary.
- **Input.** The `stats.run` job builds the input with the read-only, snapshot-pinned query path (TD-020), using a generated `SELECT "col", … FROM "table"` with quoted identifiers. Inputs over `max_input_rows` (default 1M) are refused, never truncated. The input Parquet is kept in the artifacts zone (`stats-runs/{id}/input.parquet`) for CSV export (export policy applies, audited `stats.export`).
- **Isolation.** The engine is a child process (`python -I -m rdl_stats`) with:
  - an empty environment except thread counts (1, for determinism), `PYTHONHASHSEED=0` and its limits;
  - an empty temporary working directory;
  - `RLIMIT_AS`, `RLIMIT_CPU`, `RLIMIT_NOFILE` and no core dumps, applied by the engine before any library loads;
  - a wall-clock kill (`kill_on_drop`);
  - a 32 MB output cap.

  It runs in a dedicated statistics-only worker container (`RDL_STATS__DEDICATED`; compose: read-only root filesystem, tmpfs `/tmp`, 2 GB, 2 CPUs). See KI-027 for what is not isolated yet.
- **Reproducibility.** A run stores the analysis, parameters, table, SQL and hash, requested pins, snapshots read, seed, engine versions, input rows and output hash. A rerun is either `pinned` (same snapshots; tests and the smoke test require an identical output hash) or `latest` (current version; the UI compares n, statistic, p and effect size). `GET …/code` returns a script that reproduces the run from its input.
Accepted.

## TD-029: Reports (M6, US-9.4/9.5)
_2026-11-26_
- **Model.** A report (migration 0017) is a draft with an ordered list of blocks: `text` (heading, body) or a reference to a `stats_run`, `query_run` or `copilot` answer, each with an optional note. Blocks are strictly validated (`deny_unknown_fields`, sizes, ≤ 200). Templates: `research_report` (question, data, results, discussion, conclusion) and `blank`.
- **Resolution.** `rdl_reports::resolve` fetches each referenced run within the tenant scope (a run from another project or tenant becomes a `missing` block, never its data), inlines it, and numbers the evidence S1…, Q1…, C1… (a run cited twice is one item). It derives:
  - methods: the method, table and snapshot, n, the assumptions checked, and the engine version;
  - data versions: every table and snapshot read;
  - caveats: engine warnings, truncation, unchecked copilot claims, missing blocks;
  - evidence: run id, snapshots, SQL and output hashes, engine, and time.
- **Finalize.** Finalizing refuses while any block is missing. It stores the resolved document (`frozen`) and its SHA-256 (canonical JSON). A final report cannot be edited (409), and its document and exports come from the frozen copy, so later data versions change nothing (tested).
- **Exports.** `report.md`; `report.html`, which is self-contained, escapes everything, carries a CSP meta (`default-src 'none'`), has no scripts, and draws SVG charts server-side; and `bundle.zip`, the reproducibility bundle with the report in both formats, `document.json`, per stats run `result.json`, `reproduce.py` and `input.csv` (only when the tenant allows exports), per query its `.sql`, and a `manifest.json` listing every file's SHA-256. All exports are audited `report.export`. The API serves exports with a sandboxing CSP, and the web preview shows the server HTML in a `sandbox=""` iframe, so one renderer serves both preview and export.
- **Not yet.** Report sharing beyond project members (US-3.x), citations of literature, and PDF (print from HTML).
Accepted.

## TD-030: Project-level access (ID-005, US-3.5)
_2026-11-27_
- **Visibility.** `projects.visibility` is either `tenant` (the default and previous behaviour) or `members`. A members-only project is visible to its `project_members`, to tenant admins and to data stewards. Row-level security enforces this on the project and on every row that belongs to it (uploads, files, profiles, tables and versions, jobs, query/copilot/statistical runs and steps, reports, members). To everyone else the project and its data read as nonexistent (404) through every endpoint, including tenant-wide search, without per-handler code.
- **Roles.** Project roles are `project_owner`, `researcher`, `collaborator` and `read_only`. **A project role narrows, never widens, the tenant role**: the API still authorizes with the tenant role, and the database refuses content writes by read-only members. Writes are checked in a `BEFORE INSERT OR UPDATE` trigger instead of `WITH CHECK`, so the two refusals stay distinct: a hidden project raises `P0002` (not found, the same as another tenant's project via its foreign key) and a visible read-only project raises `42501` (403). Content tables (uploads, files, tables, reports) need a writing role. Activity tables (jobs, query/copilot/statistical runs) need only visibility, because read-only users may run queries. Data stewards see but do not write. System tasks without a user context fall under their worker roles' policies.
- **Policy helpers.** `app_project_member`, `app_project_visible`, `app_project_writable` and `app_project_manageable` read projects, members and memberships. Run as the caller, they re-entered their own policies (infinite recursion, found in testing). They are owned by a NOLOGIN `BYPASSRLS` role `rdl_policy`, use `SECURITY DEFINER` with a fixed `search_path`, read the caller only from the session context, and return booleans. `app_project_visible(p)` means "p is not one of this tenant's projects hidden from me", so `INSERT … RETURNING` with a foreign project id still reaches the foreign key and reports not found.
- **Management.** Tenant admins, project owners, and the creator of a tenant-visible project may change visibility and members. Restricting a project makes the caller a project owner first. Members are added by workspace email (non-members get 422: invite them first). All changes are audited (`project.visibility`, `project_member.set`, `project_member.remove`). Leaving the tenant removes project memberships (foreign key cascade).
Accepted.

## TD-031: Sensitivity labels and their enforcement (US-10.1)
_2026-11-27_
- **Labels** (doc 04 §6): `public`, `internal` (default), `confidential`, `sensitive` and `restricted`, set per table, plus a list of sensitive columns and a review note (migration 0019). Only tenant admins and data stewards classify, through a new `DatasetClassify` action. Every change is audited `dataset.classify` with the old and new label; refused attempts are audited as denied.
- **Suggestion.** Column names that usually hold personal data (email, phone, name, date of birth, address, ids, health, ethnicity, income, …) produce a suggested `sensitive` label and column list. A person decides; nothing is applied automatically.
- **Enforcement, server-side:**
  - *Downloads:* query result CSV and statistical input CSV are refused (`403 export_blocked`, audited) when any table read is `sensitive` or `restricted`. Report bundles withhold such inputs with a note in the manifest. Permitted exports record the strictest label read in their audit metadata, so `confidential` downloads are traceable. Viewing and analysing in the platform remain allowed.
  - *AI:* `restricted` tables are left out of the copilot context and of the tables its SQL can plan or run against. `sensitive` tables never contribute example values, even when the tenant allows samples. Flagged sensitive columns are withheld from the context, and copilot SQL that names one, or uses `*` while one exists, is refused both at plan validation and at approval. So their values cannot reach the model through results either (`rdl_ai::policy`, applied in plan, approve and execute).
- **Limits.** The SQL column check is lexical and conservative: identifiers are matched case-insensitively, string literals and comments are skipped, and false positives are possible. Masking or pseudonymization of values (doc 04 §7) is not built; flagged columns are excluded instead.
Accepted.

## TD-032: Archive, retention and erasure (US-10.3)
_2026-11-27_
- **Archive.** Project owners and tenant admins can archive a project (migration 0020: `archived_at`, `archived_by`). It stays fully readable. The project write trigger then refuses new rows of any kind and changes to content (`55000`, reported as 409 "archived and read-only"). Runs already in flight could still record their outcome, but archiving is refused while the project has queued or running jobs, so none are in flight. **Restore** clears the archive unless deletion was requested.
- **Erasure.** Deletion requires an archived project and the exact title retyped (422 otherwise). It records `deletion_requested_at`, an audit event with the reason, and queues `project.delete`. The job has no project id, so it outlives the project. In order, the job:
  1. purges each registered Iceberg table through the catalog (`purge_table`: metadata and data files) and drops the namespace;
  2. deletes every stored object of the project in every zone (`Storage::delete_project`), immutable zones included;
  3. deletes the project row, and by cascade every row of the project.

  Each step is idempotent, so a retried job finishes the work. The audit trail is kept, since audit events do not reference projects, and the job's result records the counts. Tested: lake files, objects and rows are gone. A drop without a purge leaves files and fails the test.
- **Retention.** `tenant_quotas.archive_retention_days` (1–36,500; null = keep) is set with the existing quotas endpoint. A worker sweep every 6 hours calls `app_projects_due_for_deletion` and queues deletion in the name of whoever archived each project. That function is SECURITY DEFINER under `rdl_policy`, executable only by the worker role, and returns ids only. If that user has left the tenant, the project is skipped with a warning and an admin must delete it.
- **Deletion lag.** On the REST catalog (Lakekeeper), a purge may be soft-deleted per warehouse settings before files go (KI-029). Object-store versioning and backups keep copies for their own retention. Document both in the institutional runbook.
Accepted.

## TD-033: Institutional SSO role mapping (US-10.4)
_2026-11-27_
- **Scope.** A deployment trusts one OIDC issuer (ID-004). Institutions that need their own IdP get a dedicated deployment (US-10.5). Within that issuer, each tenant maps identity to membership (migration 0021, `tenant_sso`): the claim holding groups (a dotted path, e.g. `realm_access.roles` for Keycloak; an array or a single string), group→role rules, verified email domains with a default non-admin role, and whether to deprovision. Only tenant admins (`TenantManageSettings`) read or change it; changes are audited `tenant_sso.update`.
- **At sign-in** (`GET /v1/me`), every enabled mapping is applied to the user's claims, which are now kept beyond the standard ones:
  - the most privileged matching group decides the role; otherwise a verified email domain, never an unverified one;
  - a match with no membership joins (`source = 'sso'`); a changed match updates an SSO membership; no match with deprovisioning removes an SSO membership.

  Memberships made by hand or by invitation (`source` manual or invitation) are never changed or removed, and the last tenant admin is never demoted or removed. Every change is audited in that tenant (`membership.sso_join`, `membership.sso_role` and `membership.sso_remove`). Mappings are read through a SECURITY DEFINER function (`app_sso_configs`) under `rdl_policy`, because the user is not yet a member.
- **Limits.** Changes apply at the next sign-in, not mid-session (SCIM is not built). `platform_admin` cannot be granted, and a whole email domain cannot be made admin.
- **Web.** A Workspace settings page for admins covers the AI copilot policy, downloads and archive retention, and the SSO mapping.
Accepted.

## TD-034: Deployment packaging, feature flags and file secrets (US-1.2, US-1.5, US-10.5)
_2026-11-27_
- **Kubernetes with Kustomize** (`deploy/k8s`):
  - **Base:** the API, the general worker, the statistics worker, the web app, a migration Job (`rdl-api migrate`), Services and an Ingress.
  - **NetworkPolicies:** default deny; DNS; web from the ingress controller only; the API from web only; the statistics worker gets no ingress and reaches no identity or AI provider.
  - **PDBs and pod security:** non-root, a read-only root filesystem, dropped capabilities, RuntimeDefault seccomp and no service-account token.
  - **Overlays:** staging (`RDL_ENV=staging`, images `:main`), production (pinned tags, autoscaling) and dedicated (one institution: its own namespace, issuer, bucket, warehouse and egress range).

  Compose stays for development. Helm was not chosen: overlays cover the three topologies without a templating language, and `kubectl` applies them directly.
- **Secrets.** Every `RDL_X` setting can be read from the file named in `RDL_X_FILE`, with the trailing newline trimmed. A Kubernetes Secret (or an External Secrets or Vault sync) is mounted as files, so secrets never appear in the pod's environment. A unit test checks that the base ConfigMap passes the production checks.
- **Releases.** On a version tag, `.github/workflows/release.yml` publishes the api, stats and web images to GHCR with an SBOM and a signed provenance attestation. A push to main publishes `:main` for staging. An environment is promoted by a reviewed change to its overlay's tags. CI builds and validates every overlay with kubeconform (Kubernetes 1.31) and refuses floating tags in production and dedicated. The runbook is `deploy/k8s/README.md`.
- **Migrations.** Migrations run before the rollout as a Job, never from the API pods (`RDL_RUN_MIGRATIONS=false`). They are additive, so a rollback changes only the images; the schema is never rolled back.
- **Feature flags.** Flags are deployment capabilities, not per-user toggles. `GET /v1/features` reports `lakehouse`, `copilot` and `statistics` from the configuration, and the web app hides the routes a deployment does not offer.
- **Web runtime configuration.** The web image is built once. At start, its entrypoint writes `/config.js` (API base, OIDC authority, client and scope, upload limit) and the nginx server block with the CSP and security headers, and proxies `/api/` to the API. The same image serves every environment.
Accepted.

## TD-035: The copilot proposes statistical analyses (doc 03)
_2026-11-27_
- **What the model may propose.** When statistics are enabled, a plan may add one analysis next to its SQL: `{"type", "table", "params"}`. The type comes from the engine's allow-list (describe, correlation, ttest, chisquare, anova, regression). The model never writes code, and the parameters are column names and options only.
- **Checks.** The analysis is checked twice, when the plan is made and again before it runs. The checks are:
  - the type is on the allow-list;
  - the parameters have the shape the engine expects (`rdl_stats::input_columns`) and are at most 8 KB;
  - its input query passes the same AI policy and planning checks as the SQL: only tables the AI may see, no sensitive columns, and known names.

  A refused proposal is left out of the plan, with a limitation saying why, and the SQL still goes to approval.
- **Approval and execution.** The researcher approves the analysis together with the SQL. It then runs as an ordinary statistics run, pinned to the snapshot the query read, so E1 and E2 come from the same version of the table. The run is listed on the Analyze page and can be rerun there.
- **Waiting without blocking a worker.** `copilot.execute` runs the query, submits the statistics run, keeps evidence E1 in `ai_runs.draft` (migration 0022) and queues `copilot.interpret`. That job waits up to 20 s per attempt, then retries with backoff, 12 attempts or about 40 minutes in all. On its last attempt it answers from E1 alone and says so.
- **Verification.** Claims cite E1, E2 or both. A result claim's numbers must appear in the evidence it cites; a number from E2 does not verify a claim that cites only E1. A statistics result is checked through its numeric fields (`Evidence::from_result`).
- **Limits.** One analysis per question. An analysis that failed, or did not finish in time, becomes a limitation of the answer. The researcher can approve the SQL without the analysis (`skip_analysis`, "Also run the statistical analysis" on the copilot page). The analysis is then removed from the plan and never runs, and the approval's audit event records `analysis_skipped`.
Accepted.

## TD-036: Project export archive (US-10.3)
_2026-11-27_
- **What it holds.** A project export is one zip:
  - `project.json`: the project, its members, tables (labels, versions, schema) and files;
  - `tables/<alias>/data.parquet`: the current version of each table, up to 50 million rows, with a note if a table is cut off;
  - `originals/<file id>/<name>`: each file exactly as uploaded;
  - `history/*.json`: the complete query, statistics, copilot and report history (`project_export_records`, with no page limit; copilot drafts are left out);
  - `reports/<id>/report.md|html`: each final report;
  - `stats/<id>/reproduce.py`: each statistics run;
  - `manifest.json`: every file with its size and SHA-256, plus notes on what was withheld.
- **Download rules.** The same rules as every other download apply:
  - when the workspace turns downloads off, only metadata and history are included;
  - the data and originals of tables labelled sensitive or restricted are always withheld, each with a note.
- **Who and how.**
  - Only people who manage the project can export or download (`ProjectUpdate` plus project manage), and there is one export at a time per project.
  - The archive is built by the `project.export` job: it is streamed to a temporary directory, zipped in a blocking task, and stored at `artifacts/exports/<id>.zip`, so erasing the project erases its exports too.
  - The API lists exports and streams the download.
  - Both the export and each download are audited (`project.export` with counts and the checksum, and `project.export_download`).
- **Archived projects.** An archived project can still be exported: migration 0023 lets exactly the `project.export` job be inserted into an archived project, and every other insert is still refused.
- **Limits.** The archive size is bounded only by the table row limit and the worker's temporary disk (20 Gi in Kubernetes). Exports are not deleted automatically before the project is erased; a cleanup sweep could come later.
Accepted.

## TD-037: Audit coverage of outcomes and data access (US-10.2)
_2026-11-27_
- **What was missing.** Requests were audited, but not the outcomes of background work, and not every data read. The following are now audited:
  - `query.complete` and `stats.complete`: written by `finish_query_run` and `finish_stats_run`, with the status, rows, error code, and the statistics run's output hash and snapshots;
  - `ai.plan`, `ai.answer` (whether it is verified, how many claims are unverified, the evidence ids), `ai.reject`, and `ai.run` with outcome failure;
  - `dataset_file.profile_read`: a profile holds example values, so reading one is a data access, like `table.preview`.
- **Same transaction.** Each event is written in the same transaction as the change it records (`ai_update` takes the event). An outcome is never recorded without its event, or the other way round.
- **Not audited.** Reading metadata (lists, schemas, versions) and keyword search are not audited, because they show no data values. Search results show table titles and descriptions, which follow the project's visibility.
Accepted.

## TD-038: Per-tenant choice of AI provider (US-10.6)
_2026-11-27_
- **Named providers, keys in the deployment.** The deployment keeps its default provider (`RDL_AI__*`) and may add named ones (`RDL_AI_PROVIDERS__<NAME>__PROVIDER`, `…__BASE_URL`, `…__MODEL`, `…__API_KEY` or `…__API_KEY_FILE`), for example an in-house OpenAI-compatible model for restricted data. Names are lowercase letters, digits and dashes, and a named provider cannot be `disabled`. Keys stay deployment secrets: tenants never send keys, and the platform never stores them in the database.
- **Tenant choice.** A tenant admin picks a provider on the workspace settings page (`tenant_ai_policy.provider`, migration 0024). An empty choice means the deployment default. The API refuses names the deployment does not offer. `GET /v1/ai/providers` lists the default first, then the named providers, as name and label (`kind:model`), and never shows keys.
- **Fixed per run.** A run copies the tenant's choice when it is asked (`ai_runs.provider`), so a plan and its interpretation always use the same model, even if the policy changes in between. If the deployment later removes that provider, the run fails with a message that names it. No other provider is called instead, because that could send data where the tenant did not choose.
- **Why not tenant-supplied keys.** Storing third-party keys per tenant would need envelope encryption, rotation and a disclosure story. Named providers meet the need (data residency, in-house models) without that. A later decision can add keys when a customer needs one.
Accepted.

## TD-039: Request rate limiting and hash-pinned engine dependencies (KI-033, KI-028)
_2026-11-27_
- **Rate limits.** A token bucket per caller runs in each API process (`RDL_RATE_LIMIT__REQUESTS_PER_MINUTE`, default 600, and `__BURST`, default 120; 0 turns it off). A caller is the bearer token, hashed, or else the client address from the first `X-Forwarded-For` entry, which the ingress sets. Health and metrics are exempt. Refused requests get 429 with `Retry-After`. The ingress adds limits per client address in front. Buckets are not shared across replicas; the per-tenant quotas remain the hard limits on expensive work. A shared store (Redis) was rejected for now: it adds a dependency for little gain at pilot scale.
- **Engine dependencies.** `requirements.in` holds the direct pins (they define the engine version). `requirements.lock` is compiled from it with `pip-compile --generate-hashes` and installed with `--require-hashes --only-binary=:all:`, so every package is a known wheel. CI fails if the lock does not match `requirements.in`.
Accepted.

## TD-040: Landlock sandbox for the statistics engine (KI-027)
_2026-11-27_
- **The problem.** A separate UID or network namespace needs privileges (setuid, CAP_SYS_ADMIN or user namespaces) that the hardened, non-root container does not have and should not get. Landlock works unprivileged: a process can restrict itself and its children.
- **The rules.** The worker builds a ruleset for each run. The child (`no_new_privs`, then `landlock_restrict_self`, between fork and exec) may:
  - read and execute under `/usr`, `/lib`, `/lib64`, `/bin`, `/etc`, `/proc`, `/sys`, `/dev` and the interpreter's prefix (`/usr/local`, or the venv);
  - read the run's input file only.

  Everything else is denied, including `/run/secrets` and all writes. With ABI 4 or later, TCP bind and connect are denied; with ABI 6 or later, signals and abstract UNIX sockets outside the domain are denied. Landlock also prevents ptrace of the worker.
- **Fail closed.** `stats.sandbox=required` (the default) refuses to run the engine if the ruleset cannot be built. `off` is accepted only in dev and test. The applied level (`landlock-abi7: fs, tcp, scope`) is stored in each run's engine metadata, and the CI smoke test checks it inside the container.
- **The child is kept minimal.** After fork, the child makes only two raw system calls and allocates nothing, which is safe in a multithreaded runtime. The ruleset is built in the parent.
Accepted.

## TD-041: Research design items (US-3.2)
_2026-11-27_
- **One table for all four kinds.** `project_design_items` holds hypotheses, variables, methodology notes and milestones. A kind's fields live in `details`, checked and normalised by `DesignInput::validate`, which keeps only known fields:
  - hypothesis: status unverified, supported, refuted or inconclusive; rationale; proposed test; evidence;
  - variable: role, table, column, definition, unit;
  - milestone: due date, done.

  Four tables would add little at this size, and the kinds share their lifecycle and their permissions.
- **Evidence stays in the project.** A hypothesis may cite only query runs, statistics runs, copilot runs and reports of the same project; the API checks each one exists there.
- **Permissions.** These items are project content: the project write trigger applies (a writing role is needed, and archived projects are read-only). A delete trigger applies the same checks, except to cascades from erasing the whole project. Every change is audited (`design_item.create`, `design_item.update`, `design_item.delete`), and exports include the items (`history/research_design.json`).
- **Research memory.** When the copilot plans, it gets up to 20 hypotheses (status, statement, proposed test) and 30 variables (role, column, definition, unit), as data. A variable on a restricted table or a sensitive column is left out entirely, so the context never names what the policy hides. Notes and milestones are not sent.
Accepted.

## TD-070: Storage drill (DG-6 closed)
_2026-12-04_
- **What.** `deploy/drills/storage-drill.sh` checks what the platform expects of its object store beyond the data path. The same script runs against RustFS in CI (job `storage-drill`) and, before go-live, against an institution's own S3-compatible store.
- **Lifecycle.** Versioning is on. Rules that expire noncurrent versions (30 days), abort stale multipart uploads (1 day) and expire quarantine objects (7 days) are accepted and read back. A deleted object is recovered from its earlier version (the erasure note, KI-029, relies on this). Expiry itself takes days and is not timed by the drill.
- **Tenant-scoped credentials.** STS AssumeRole with a session policy for one tenant's prefix can read, write and list there. It is refused for another tenant's prefix and for another bucket. A control session with a wider policy reads the other tenant's object, which shows that the session policy, not an error, is what refuses. This is the mechanism behind the catalog's vended credentials (KI-022). Dedicated-tier tenants also get their own bucket (overlay `dedicated`).
- **Backup and restore.** The bucket is copied to a backup bucket, the originals are deleted, then restored, and every object's SHA-256 matches the manifest taken before.
- **Result.** It passed on RustFS 1.0.6 in CI. DG-6 is closed.
Accepted.

## TD-069: Small items: design renames, encrypted Snowflake keys, database spans
_2026-12-04_
- **Research design (US-3.2).** Hypotheses, variables, notes and milestones can be renamed in place ("Rename …", Save name / Cancel). Their details are kept. The same write rules apply as for every change to the design (TD-041).
- **Encrypted Snowflake keys (KI-044).** A connection can be given an encrypted PKCS#8 key (`BEGIN ENCRYPTED PRIVATE KEY`, as `openssl pkcs8 -topk8 -v2 aes-256-cbc` writes) with `key_passphrase`. The API decrypts it once, and the key is then sealed like every connection secret (TD-051). The passphrase is never stored. A wrong passphrase is a 422. A passphrase for another kind of connection is refused. This needs no new crate: `pkcs8`'s encryption feature uses crates already in the build.
- **Database spans (US-1.4).** sqlx reports each finished statement as an event. A `DbSpans` tracing layer turns it into an OpenTelemetry client span under the current request or job span, started as long ago as the statement took (`db.system.name`, `db.query.summary`, `db.query.text` with `$n` placeholders, rows). Values are never recorded, and nor are statements outside any span (migrations, pool housekeeping). The layer has its own filter, so statements are not printed as logs.
- **Tested.** `design.test.tsx` (rename keeps details; cancel changes nothing), `key_pair_tokens` (OpenSSL-style encrypted key decrypted and usable, wrong passphrase, plain key refused), `connectors.rs` (create with an encrypted key; wrong passphrase 422; passphrase on Postgres 422; nothing echoed), `telemetry_db.rs` (spans in the caller's trace, under the request, parameterised). Fault caught: without the "inside a span" check, setup statements became traces of their own.
Accepted.

## TD-068: Dataset search by meaning (embeddings)
_2026-12-04_
- **What.** When the tenant has the AI copilot on and its provider has an embedding model, dataset search also ranks tables by how close their description is in meaning to the search: "pupils" finds an enrolment table with a `learner_id` column. Word matches (TD-026, TD-044) and meaning matches are blended by reciprocal rank fusion. Hits carry `similarity` (cosine), and the search page marks them "Close in meaning". `GET /v1/features` reports `meaning_search`.
- **Providers.** The embedding model comes from the provider already configured (`RDL_AI__EMBEDDING_MODEL`, or `…__EMBEDDING_DEPLOYMENT` for Azure): OpenAI-compatible `/v1/embeddings` (OpenAI, vLLM, Ollama, LiteLLM), Azure OpenAI, Bedrock (Titan one text per call; Cohere batched with query/document types), and Vertex `predict` (with retrieval task types). Anthropic has no embeddings API, so search there stays by words. Named providers (TD-038) work the same way, and the tenant's chosen provider is used.
- **What is sent.** Table metadata only: title, SQL name, description, tags, column names and column meanings. Values are never sent. Restricted tables and sensitive columns are left out, as for the copilot (TD-031). Nothing is sent unless the tenant turned AI on. Each batch of tables sent is audited (`ai.embed_tables`, with the model and a count, never the text). The search words themselves are sent to embed the query.
- **Storage.** One vector per table (`dataset_table_embeddings`, migration 0040), with the model name and the SHA-256 of the text it was made from. A table whose metadata changed, or a different model, is embedded again the next time someone searches (at most 128 tables per search, 64 per request). Row-level security is the same as for the tables. Vectors are compared in the API over at most 2000 tables per tenant, newest first. That is enough for the pilot, and pgvector can replace it later without changing the API.
- **Never in the way.** If the provider fails, is slow (15-second budget) or is not configured, the search returns its word matches as before.
- **Tested.** `meaning_search.rs` with a stand-in embedding server: AI off → nothing sent and words only; AI on → found by meaning with no shared word; the restricted table, the sensitive column and data values are never sent; blended ranking keeps word matches; unrelated searches find nothing; unchanged tables are not re-sent and an edited one is; provider down → words only; audit by count. `cloud.rs`: request shapes for Bedrock (Titan, Cohere), Vertex and Azure. Faults caught: sensitive columns sent; the AI policy ignored; response order ignored.
Accepted.

## TD-067: Report PDF and sharing beyond the project
_2026-12-04_
- **PDF.** `report.pdf` is rendered in Rust with `krilla` (PDF/A-2b, checked by its archival validator) from the same frozen document as the HTML, so the two cannot disagree. Fonts are IBM Plex Sans (SIL OFL, embedded and subset; Latin, Greek and Cyrillic). Charts go through `usvg`. Long tables repeat their header on each page; no column is narrower than its longest word. Each page footer carries the title, the page number and the first 16 characters of the document SHA-256. No JavaScript, no external fetches. Chosen over headless Chrome (a browser in the API image) and Typst (a second layout language) because it is one small dependency with no runtime.
- **Two audiences.** `organisation`: any signed-in member of the report's organisation opens `/v1/shared/reports/{token}`, even if the project is restricted; each view is audited (`report.view_shared`). `link`: anyone opens `/public/reports/{token}` without signing in, only where the deployment sets `RDL_REPORTS__PUBLIC_LINKS=true` (off by default), only made by organisation admins and data stewards, and never for a report that read a sensitive or restricted table. That last rule is checked when the link is made and again at every view, so labelling a table later closes its public links at once.
- **Links.** Only final reports are shared: the frozen version, never the project, its data or later edits. The token is 32 random bytes, shown once, stored as SHA-256. Links expire after 1–365 days and are revoked at once. Creating and revoking are audited (`report.share`, `report.unshare`) and need a writing role in the project. Shared pages are served with `sandbox` CSP, `no-store`, `no-referrer` and `noindex`. A database function (`app_open_report_share`, security definer) is the only way in by token, and returns nothing but the frozen document.
- **Found on the way.** Query evidence did not add its table snapshots to the report's "Data versions" section (only statistics and copilot evidence did). That hid the tables a report read from the sensitivity check, so it is fixed at the source. Separately, a frozen document that fails to parse is now an error instead of "reads no tables".
- **Tested.** `report_shares.rs`: drafts refused; bad audience and expiry refused; an organisation member outside a restricted project opens it as HTML and PDF, and both views are audited; outsiders and anonymous callers get nothing; public links are off by default, admin-only when on, and organisation links never open publicly; revoke and expiry close links; the audit trail. `reports.rs`: the PDF export, a public link refused after a table is labelled sensitive, and an existing public link closed by that label. Unit tests cover wrapping and the PDF (pages, PDF/A, embedded text). Faults caught: steward/admin rule removed; view-time sensitivity check removed.
Accepted.

## TD-066: Invitation emails over SMTP
_2026-12-04_
- **What.** When `email.smtp_url` is set, inviting someone queues an `email.invitation` job, and the worker sends a plain-text email through SMTP (`lettre`, rustls on aws-lc-rs). Plain SMTP works with every provider an institution is likely to have (Amazon SES, SendGrid, Azure Communication Services, Microsoft 365, a university relay), so no provider-specific API is needed. Settings: `RDL_EMAIL__SMTP_URL` (normally `…_FILE`; redacted in logs), `RDL_EMAIL__FROM`, `RDL_EMAIL__PUBLIC_URL`.
- **What the email says.** The organisation, who invited them, the role, the sign-in address, the email address to use and the expiry date. It carries no link or token that grants anything: accepting still needs a sign-in with that verified address (KI-009 unchanged). Names are reduced to one line without control characters, so they cannot add headers or fake text blocks.
- **Limits.** At most one email per invitation per hour (job idempotency key), however often an admin re-sends it. The job checks the invitation again when it runs, so nothing is sent once it was accepted, revoked or expired. A mail-server failure is retried (5 attempts) and never delays the request. SCIM-provisioned people get no email: their IdP manages that.
- **Fail closed.** Outside dev and test the connection must be encrypted (`smtps://`, or `smtp://…?tls=required` for STARTTLS) unless the relay is on the same machine, and the sign-in address must be https. `GET /v1/features` reports `invitation_emails`, and the members page says whether an email went out.
- **Tested** with a stand-in SMTP server: the message, its recipient and subject; one email for two invites within the hour; none after acceptance; no job when email is off. Fault caught: removing the hourly limit sends two emails.
Accepted.

## TD-065: Databricks, BigQuery and Redshift
_2026-11-28_
- **Redshift** is a connection kind on the PostgreSQL reader. The session is one read-only transaction (`BEGIN READ ONLY`) instead of PostgreSQL's session setting. Redshift's own schemas are left out of listings. SUPER is imported as JSON text, GEOMETRY and GEOGRAPHY as EWKT, VARBYTE as hex. Port 5439.
- **Databricks** goes through the SQL Statement Execution API, like Snowflake (TD-063): no driver. The catalog goes in the database field, the SQL warehouse id in the existing `warehouse` column. The secret is a personal access token, or, with a client id as the user, a service principal's secret (OAuth M2M, `/oidc/v1/token`). Statements are polled to the end. Listing and counts are inline (chunks followed). Exports use `EXTERNAL_LINKS`, because inline results stop at 25 MiB. Each chunk is fetched from cloud storage without the Databricks token, at an address the connector policy checks, with only the headers Databricks names. `row_limit` is one past the import's row limit, so an oversized table is refused rather than cut short. Cursor values are typed named parameters.
- **BigQuery** goes through the REST API with no client library. The service account key signs a JWT for a `bigquery.readonly` token. The key's `token_uri` must be Google's, so the assertion is never sent elsewhere, and both Google hosts pass the connector policy. The host is fixed to `bigquery.googleapis.com` (a database constraint for the kind and a check in the client). Listing runs one region `INFORMATION_SCHEMA.COLUMNS` query per dataset location, not one per dataset. An export reads the schema with `tables.get` (free), then runs a standard SQL query with typed named parameters and `useInt64Timestamp`, reading every page. Every query sets `maximumBytesBilled` (ten times the import byte limit, at least 1 GiB), so a mistaken import fails instead of running up a bill.
- **One shared helper** builds the pinned HTTPS client (the checked address, the certificate verified, no redirects) for the new connectors. Migration 0037 adds the kinds; Databricks and BigQuery need no user.
- **Tested.** Redshift: through the PostgreSQL test server as a stand-in (the kind's listing and test), plus its type expressions. Databricks and BigQuery: against stand-in APIs that exercise polling, inline chunks, external links (no token sent, Databricks' headers kept), pages, location routing, the exact SQL with parameters and caps, and the written Parquet types. Also unit tests for each type's values and for key checks before any request. Faults caught: chunks or pages not followed, Redshift not dispatched, the Role field shown for Databricks.
Accepted.

## TD-064: On-premises connector agent
_2026-11-28_
- **What.** `rdl-agent`, a small binary (crate `crates/rdl-agent`) that runs inside an institution's network and reads PostgreSQL, MySQL/MariaDB, SQL Server and Oracle with the platform's own connectors. Admins create an agent on Workspace settings (token `rdl_agent_` plus 32 random bytes, shown once, stored as SHA-256) and add connections "through" it with only a name and a type. The agent's configuration file has the host, user and password for each source, under the connection's name. Passwords come from a file or an environment variable, never from the configuration itself. Guide: `docs/connectors/agent.md`.
- **Outbound only, pull model.** The agent calls the platform; nothing connects in. It reports each source's tables (`PUT /agent/v1/sources`, at start and hourly; stored on the connection), claims export tasks (`POST /agent/v1/tasks/claim`), uploads the Parquet file in 16 MiB parts (the API's 30-second request timeout rules out one large upload), then calls `complete` or `fail`. The import job queues a task for an agent connection instead of connecting (migration 0036: `connection_agents`, `agent_tasks`, one open task per import). A new worker job `connector.agent_finish` assembles the parts into quarantine and records the run through the same code as a direct export (`finish_export` / `record_export`), so lineage, versions, cursors and audit are unchanged. The file's lineage names the agent.
- **Who acts.** Agent requests act as the admin who created the agent, only while that person can still manage settings (as for SCIM, TD-062). The result is recorded as the person who started the import, as the worker does. Tasks carry everything the agent needs (table, cursor, limits), so the agent never reads imports or projects.
- **Expiry.** A sweep in the worker (every 5 minutes, a definer function across tenants) fails tasks still queued after a day, or claimed and unfinished after 6 hours, and their imports, with a plain message.
- **Oracle** is reachable only through an agent (a database constraint). It is behind the `oracle` feature of `rdl-ingest` and `rdl-agent` (the `oracle` crate, which loads Oracle Instant Client at run time), so the platform's own images do not change. Whole-number NUMBERs become integers, other NUMBERs exact text, DATE a timestamp (it has a time of day), TIMESTAMP WITH (LOCAL) TIME ZONE UTC through `SYS_EXTRACT_UTC`.
- **Not through agents (yet).** Reconciliation counts (the platform cannot query the source) and the migration assistant's dry run, which checks the reported table list instead of reading the table.
- **Tested** end to end: the real API on a socket, the real agent, a PostgreSQL source the platform's own policy refuses, the worker and the lakehouse. The test covers reporting, an incremental import and its next run from the agent's cursor, a source failure reported on the import, expiry, the rules (password refused on an agent connection, Oracle only with an agent, delete refused while connections use the agent) and tokens. Four faults are caught: the cursor not sent to the agent, failures not recorded, passwords accepted, the wrong expiry window.
Accepted.

## TD-063: Snowflake connector
_2026-11-28_
- **What.** Connection kind `snowflake`: account host, database, user, warehouse (required) and role (optional; a read-only role is advised), with the same imports, schedules, versions, reconciliation and audit as other databases. Schemas and tables are listed from the database's `INFORMATION_SCHEMA`; each table imports into the project the import belongs to. Incremental imports by a number, date or timestamp column work as for other databases, with the saved position sent as a typed bind parameter.
- **Through the SQL API, no driver.** Statements go to `/api/v2/statements` over HTTPS. A long statement (202) is polled, results are read partition by partition, and gzip-compressed partitions are unpacked. Types come from the result metadata: numbers with scale 0 become integers (text if they overflow 64 bits), other numbers stay exact as text, dates and timestamps are parsed from Snowflake's epoch encoding (TZ and LTZ to UTC), binary from hex. Semi-structured values (VARIANT, OBJECT, ARRAY) arrive as JSON text.
- **Sign-in.** Key pair: the secret is an unencrypted PKCS#8 private key, and each request carries a JWT (RS256, issuer `ACCOUNT.USER.SHA256:<public key fingerprint>`, valid 50 minutes). Or a programmatic access token. Both are sealed like other connection secrets. The host must pass the connector policy, the client connects only to the checked address (by name, so the certificate is verified), TLS is always on, and no redirects are followed. No new crates: reqwest, jsonwebtoken, rsa and flate2 were already in the build.
- **Tested** against a stand-in SQL API (listing, a 202 then a two-partition result with a gzip partition, the request's warehouse, role, database and binding, and the written types) and with a real key pair for the JWT. A real Snowflake account is not used (KI-044).
Accepted.

## TD-062: SCIM 2.0 provisioning
_2026-11-28_
- **Scope.** Users only, the RFC 7644 subset Entra ID and Okta use: `ServiceProviderConfig`, `ResourceTypes`, Users list with `userName eq` and paging, create, get, replace, patch (`active`, `userName`, `displayName`, `externalId`, by path or as a value object, `"True"`/`"False"` strings accepted) and delete. SCIM errors and `application/scim+json` throughout. Groups are not provisioned: roles already come from the group claim at sign-in (TD-033), and keeping one source avoids two systems disagreeing about a role.
- **Lifecycle.** A provisioned user is an email in `scim_users` (migration 0034). Active means invited: they join on first sign-in with the SSO mapping's domain role, or read-only, never admin. Inactive or deleted means the open invitation is withdrawn and the membership removed in the same request, so the next request from that person is refused. Renaming a user removes access under the old address. The last admin cannot be removed this way either.
- **Tokens.** Organisation admins create up to 10 (`rdl_scim_` plus 32 random bytes); only the SHA-256 is stored. A request finds its token's organisation through a narrow SECURITY DEFINER function, which also records the last use, and then acts as the creating admin, only while that person is still an admin of the organisation. Revoking a token takes effect at once. Audit: `scim_token.create/delete`, `scim_user.create/update/delete` (ids and `active` only, never the email), and the usual `invitation.*` and `membership.remove`.
Accepted.

## TD-061: Bulk upload command-line tool
_2026-11-28_
- `scripts/rdl-upload.py` (Python 3.9+, standard library only, so nothing to install on a researcher's machine) uploads files and folders through the same resumable upload API as the web app. Each file is one upload named after its path below the folder (`visits/2024.csv` becomes `visits__2024.csv`), and two files that would get the same name are refused. Hidden files are skipped.
- **Resumable.** A state file records each file's session and the parts sent, written atomically after every part. Running the command again skips finished files and resumes a file from its first missing part. An expired or unknown session (404/409/410) is forgotten, so the next run starts that file again. Network errors, 429 and 5xx are retried with backoff.
- **Scriptable.** The token comes from `RDL_TOKEN`, which keeps it out of shell history. Exit status 1 if any file failed; `--json` prints one result per file; `--dry-run` lists what would be uploaded.
- Tested against a fake API: names, contents, resume without re-sending, retries, a fresh session after expiry, name clashes. A fault where re-running re-sends all parts is caught. Checking the real API showed that the completion reply nests the file id (`file.id`); the tool and its fake were fixed to match. CI runs the tests.
Accepted.

## TD-060: Small Phase I items: light and offline local stacks, workspace default theme, Helm chart
_2026-11-28_
- **Light local stack (EN-6.1).** `deploy/dev/compose.light.yaml` drops the virus scanner and the statistics worker (compose profiles; the worker's dependencies are replaced with `!override`): two fewer images to build and about 1.5 GB less memory. Uploads are not scanned, which the API allows only with `RDL_ENV=dev/test`, and statistics are switched off.
- **Local model (EN-4.5).** `deploy/dev/compose.ollama.yaml` adds Ollama and pulls a model once (default `qwen2.5:7b`), wired through the existing OpenAI-compatible provider, so the copilot runs offline. The image-pin check now covers every dev compose file. Ollama is a listed dev-only exception until the pin workflow runs (KI-035).
- **Workspace default theme (EN-6.2).** Admins pick a default theme next to the brand colour (`tenant_branding.default_theme`, migration 0033, same API and audit). People who have not chosen a theme themselves see it. A personal choice in Appearance always wins and is now stored only when the person makes it: preference updates save just the keys they change, so the automatic brand update no longer records a theme. The default is cached (`rdl.workspaceTheme`) so the first paint already uses it. The boot script follows the same rule, checked by the existing parity test.
- **Helm chart (EN-3.6).** `deploy/helm/rdl` is generated from the Kustomize base by `scripts/helm-chart.py`. Only images, host, replica counts and the ConfigMap become values, so there is one source of truth. CI checks that the chart matches the base, then lints and renders it through kubeconform. Helm itself cannot run in the build workspace (its download host is blocked), so the chart is checked here by validating an equivalent render (18 resources valid). The real `helm lint`/`template` runs in CI (KI-034).
Accepted.

## TD-059: Cloud key management for the connector key
_2026-11-28_
- **What is wrapped.** The platform has one application-level encryption key, the connector key that seals database and storage passwords (TD-051). It may now be given as a `kms:` reference: AWS KMS (`kms:aws:<ARN>:<base64>`), Google Cloud KMS (`kms:gcp:<key name>:<base64>`) or Azure Key Vault (`kms:azure:<key URL>:<base64url>`, RSA-OAEP-256). The API and the worker unwrap it once at start-up with their pod identity (IRSA, GKE or Azure workload identity) and keep it only in memory. Settings validation checks the reference's form, and refuses an AWS key that is not an ARN, a Google key name that is not one, and Azure keys outside `*.vault.azure.net`.
- **Everything else** (database URLs, storage keys, the catalog credential, AI keys) is already read from mounted files (`RDL_*_FILE`). The Secrets Store CSI driver or External Secrets fills those from AWS Secrets Manager, Azure Key Vault or Google Secret Manager with no platform change. That is documented rather than built.
- **No cloud SDKs.** AWS requests are signed with object_store's SigV4 signer; Google and Azure tokens come from the same credential code as the AI providers (TD-054, TD-056).
- **Tested** against stand-in servers: the signed KMS `Decrypt` request (scope, session token, body), Cloud KMS `decrypt` and Key Vault `unwrapkey` paths and bodies, and reference parsing. A real unwrap needs the cloud accounts (KI-040).
Accepted.

## TD-058: Migration assistant: plan, dry run, reconciliation
_2026-11-28_
- **Plan and dry run.** `POST /v1/tenants/{id}/projects/{id}/imports/plan` takes up to 50 tables of one connection. With `dry_run` it reads the first 100 rows of each (nothing is written; a table larger than that counts as readable) and reports per table whether it can be read and why not. Without it, it creates one whole-table import per table, with an optional schedule, and starts them. A table already imported into the project is reported, not duplicated. A table that does not exist still gets an import, whose first run fails with the usual message; the dry run is there to catch that first. On the project page, "Several tables at once" ticks tables, checks them, then imports them.
- **Reconciliation.** `GET /v1/tenants/{id}/imports/{id}/reconcile` compares the source with the project table's current version: row count and, per column, the number of non-null values (one `COUNT(*)`, `COUNT(col)`… query on each side: PostgreSQL, MySQL or SQL Server at the source, the lakehouse at ours). It reports `matches` and the columns that differ, and is audited (`import.reconcile`). The import list has a "Check … against the source" button.
- **Why counts, not row checksums.** Imports convert types on the way (time zones to UTC, unsigned integers, decimals, `NaN`), so a hash of each row would differ between the two sides even when the data is the same. Row and non-null counts survive those conversions and catch the usual migration faults: lost or duplicated rows, and columns emptied by a type problem. Value-level comparison (min/max, sums) is a possible follow-up. For catalogs and file folders the row count is what the copy read, so only the imported side is shown.
Accepted.

## TD-057: Importing Parquet and Delta Lake folders from object storage
_2026-11-28_
- **What.** Three connection kinds, `s3_files` (any S3-compatible endpoint), `azure_files` (Blob Storage / ADLS Gen2) and `gcs_files`, use the same admin screen, imports, schedules, versions and audit as databases (TD-051). Fields: bucket or container, an optional folder prefix, and the access key and secret, storage account and key, or service account key JSON. Each folder under the prefix is a table: `parquet.<folder>` when it holds `.parquet` files, `delta.<folder>` when it has a `_delta_log`. A table is copied in whole into one Parquet file and then follows the normal pipeline. Each refresh is a new version.
- **Parquet folders.** Every `.parquet` file below the folder is read, except hidden (`_`, `.`) files and folders. `key=value` folders become text columns. Columns are the union across files; a column missing from a file is null; the same column with two types is refused.
- **Delta tables.** The log is replayed: the newest single-file checkpoint, then the JSON commits after it, adding and removing files, with partition values as text columns. A gap in the log is an error. Anything this reader does not implement is refused with a message, not read wrongly: reader features other than `timestampNtz` and `vacuumProtocolCheck` (deletion vectors, for example), column mapping (reader version 2), reader versions above 3, multi-part and V2 checkpoints, and file paths outside the table folder (absolute URIs or `..`). The table's own schema in the log is not used: columns come from the files, so renamed or dropped columns appear as they are in the data.
- **Safety.** The storage host must pass the connector policy before connecting, and object_store resolves every host through the policy (its DNS hook). Plain HTTP needs `allow_plaintext`. Folder names cannot leave the prefix. Imports stop at the row limit, and both the bytes downloaded and the output are capped.
- **Tested** with real Parquet files and real Delta logs (including a checkpoint) in an in-memory store. Reading from real S3, Azure and GCS is not yet tested (KI-043).
Accepted.

## TD-056: Vertex AI, the AI provider admin screen, directories and group handling
_2026-11-28_
- **Vertex AI (EN-4.2).** Provider kind `vertex` (project, location, model; optional endpoint). Gemini models use `generateContent` with a JSON response type; `claude-…` models use Anthropic's Messages format through `rawPredict` (`anthropic_version: vertex-2023-10-16`). Tokens come from the Google credential chain (GKE workload identity, a service account key, the metadata server) through object_store's GCP support, which is already in the build; no Google SDK was added. Project, location and model are checked so they cannot change the URL. Tested against a stand-in server (KI-041).
- **Admin screen (EN-4.4).** On Workspace settings, the AI card now tests the chosen provider (`POST /v1/tenants/{id}/ai/providers/test`: one tiny prompt with no workspace data; audited `ai.provider_test`; never shows keys) and shows the last 30 days' use per provider and model (`GET /v1/tenants/{id}/ai/usage`: questions, failures, model calls, tokens in and out, average reply time, from the existing run trace). Both need `tenant.manage_settings`. Runs in projects the admin cannot see are not counted. Choosing the provider was already there (TD-038). Changing a provider's model stays a deployment setting, because keys stay deployment secrets.
- **LDAP / Active Directory (EN-5.5)** and **provider group handling (EN-5.6)** are Keycloak and provider configuration, documented in `docs/identity/README.md`: read-only LDAPS federation with periodic sync; Entra *groups assigned to the application* to avoid the 200-group overage; Okta group filters; for Google Workspace, roles per person or Keycloak groups until SCIM (EN-5.4). The platform does not call Microsoft Graph or the Google Directory API.
Accepted.

## TD-055: Organisations' identity providers through the Keycloak broker
_2026-11-28_
- **Decision.** The API keeps trusting one issuer: the deployment's Keycloak realm. Each organisation's provider (OIDC or SAML) is an identity provider inside that realm. The alternative, the API trusting many issuers, was rejected: it needs per-issuer keys, users keyed by issuer and subject, and guards against one organisation's issuer vouching for another's people. SAML (EN-5.3) needs a broker anyway.
- **Routing by email domain (EN-5.2).** The web container's `RDL_OIDC_IDP_DOMAINS` (`uni.edu=uni-saml,...`) maps domains to Keycloak aliases. The sign-in page asks for the email and redirects with `kc_idp_hint` and `login_hint`. Sub-domains match their parent domain label by label, so `evil-uni.edu` never matches `uni.edu`. Only operators set the list, so an organisation cannot claim another's domain. The entrypoint accepts only letters, digits and `.,=_- `. Routing is a convenience, not a boundary: what a person can do still comes from the SSO role mapping (TD-033).
- **Guides (EN-5.1, EN-5.3).** `docs/identity/README.md` covers Entra ID, Okta, Google Workspace, Auth0, Ping, Cognito, OneLogin and Keycloak, plus SAML for Shibboleth, ADFS, InCommon and eduGAIN. Each provider section explains how to get groups, MFA (`amr`) and verified email into the Keycloak token. Whole federations (eduGAIN) need a SAML proxy such as SATOSA; none ships here.
- **Tested.** Domain parsing, matching and the redirect hints are unit-tested; the entrypoint refuses injection. The provider steps have not been run against real tenants (KI-042).
Accepted.

## TD-054: AWS Bedrock and Azure OpenAI as model providers
_2026-11-28_
- **What.** Two more provider kinds, for the deployment default (`RDL_AI__*`) and for named providers a workspace can choose (TD-038): `bedrock` (region, model or inference-profile id) and `azure_openai` (endpoint, deployment, API version, default `2024-10-21`). Labels shown in traces and the UI: `bedrock:<model>`, `azure-openai:<deployment>`.
- **Bedrock** uses the Converse API, so Claude, Llama, Mistral, Titan and other Bedrock models need no per-family code. It signs in with a Bedrock API key (bearer) or, with no key, SigV4 using the AWS credential chain (EKS IRSA, container or instance role, environment). Signing and credential discovery reuse object_store's AWS support, already in the build for storage, so no AWS SDK was added. The model id is sent as one percent-encoded path segment (ids contain `:` and ARNs `/`), and SigV4's double encoding for non-S3 services applies.
- **Azure OpenAI** reuses the chat-completions adapter with Azure's deployment URL and either an `api-key` header or, with no key, an Entra ID token through Azure Workload Identity: the pod's federated token is exchanged at the Entra token endpoint (scope `https://cognitiveservices.azure.com/.default`) and cached until five minutes before it expires. The endpoint must be `https`; deployment and API version are checked so they cannot change the URL.
- **Tested against stand-in servers**, not the real services: request paths, signature scope (`…/<region>/bedrock/aws4_request`), that the signed body hash matches the bytes sent, response parsing, error messages, the token exchange and its cache. A real call needs the institution's AWS or Azure account (KI-041).
Accepted.

## TD-053: Azure Blob Storage, Google Cloud Storage and workload identity
_2026-11-28_
- **What.** `RDL_STORAGE__BACKEND` is now `s3`, `azure` (Blob Storage or ADLS Gen2: `…__AZURE_ACCOUNT`, `…__AZURE_CONTAINER`) or `gcs` (`…__GCS_BUCKET`), through object_store's own Azure and GCP stores. Zones, keys, streaming, multipart and the write-once rule for immutable zones are unchanged: object_store maps a conditional create to `If-None-Match: *` on Azure and `ifGenerationMatch=0` on GCS. Production accepts any of the three; local and memory stay dev/test only.
- **No static keys needed (EN-3.3).** With no key configured, each store uses the platform identity: EKS IRSA or instance roles for S3, Azure Workload Identity or managed identity, GKE Workload Identity or default credentials. Keys, when used, are mounted files (`…_ACCESS_KEY_FILE`, `…_SERVICE_ACCOUNT_KEY_FILE`) and redacted in logs. An S3 access key without its secret is refused at start-up, as is a malformed GCS key.
- **Lake tables.** The lake picks its Iceberg storage from `RDL_LAKE__TABLE_ROOT`'s scheme: `s3://`, `abfss://` (ADLS) or `gs://`; anything else (`file://`, say) is refused at start-up. Credentials still come only from the catalog (vended per table, TD-019).
- **Not yet run against the clouds.** Building each store and every configuration rule is unit-tested; real reads and writes on Azure and GCS, and vended ADLS/GCS credentials through Lakekeeper, are part of the reference deployments (EN-3.4), which need cloud accounts (KI-040).
Accepted.

## TD-052: Copying tables in from another Iceberg catalog
_2026-11-28_
- **What.** An Iceberg REST catalog (Apache Polaris / Snowflake Open Catalog, Unity Catalog, Lakekeeper, Nessie and others that speak the REST spec over S3-compatible storage) is a fourth connection kind, `iceberg_rest`, with the same admin screens, imports, schedules, versions and audit as databases (TD-051). The connection has the catalog's host, port and URL path; the warehouse; an OAuth2 client id and secret (or, with no client id, a bearer token); and an optional OAuth2 scope (Polaris needs `PRINCIPAL_ROLE:…`). A table's current snapshot is copied in whole; each refresh is a new version. Namespaces are listed up to 200, tables up to 200, and "new rows only" is not offered for catalog tables.
- **Copy in, not zero-copy.** A copied table falls under this platform's retention, erasure, sensitivity labels, audit and reproducible pins. Querying the other catalog in place would leave all of these to the other organisation, and its snapshots can expire under a pinned analysis. Zero-copy stays a backlog option (EN-2.1 note), not built.
- **The catalog is untrusted.** Its answers can change the address we talk to (`/v1/config` can override `uri`) and name storage endpoints and credentials. So: (1) the catalog client resolves every host name through the connector policy, and URLs with an IP address go through a per-request check that sends refused ones to an unresolvable proxy, so nothing outside the policy is ever contacted; no redirects; https only unless plaintext is allowed. (2) Storage endpoints in table configs must pass the policy too; role assumption keys are dropped, and the worker's own cloud credentials (environment, files, instance metadata) are never loaded, so only credentials the catalog vended are used. (3) Only S3-compatible storage is read; a catalog pointing at local files, or at other schemes, gets an error. (4) The same row and size caps and the run timeout as database imports. Remaining risk: a storage host name is checked when the storage is set up, not on every connection (KI-039).
- **Fixed on the way.** iceberg-catalog-rest 0.11 uses reqwest 0.12, which was built with no TLS, so the lake could not have reached an `https://` catalog in production (the Kubernetes config uses one). `rdl-lake` now enables rustls with the system roots for that reqwest line. No new crates were added.
- **Library limit.** iceberg-rust 0.11 reads vended credentials from a table's `config`, not the newer `storage-credentials` field. Polaris, Unity Catalog and Lakekeeper send them in `config`; a catalog that only uses the newer field cannot be read yet (KI-039).
Accepted.

## TD-051: Importing tables from relational databases
_2026-11-28_
- **What.** Organisation admins add database connections under Workspace settings (PostgreSQL, MySQL/MariaDB, SQL Server). Researchers who can edit a project pick a table or view from a connection and import it; the copy becomes an ordinary project file and Iceberg table, run through the same pipeline as an upload (type check, raw copy, profile, table). Each imported file records where it came from (`dataset_files.source`: connection, schema, table, mode, cursor range, row count). Oracle goes through the on-premises agent (EN-1.4), so its native client stays out of the server images.
- **Secrets.** Passwords are sealed with AES-256-GCM (`RDL_CONNECTORS__SECRET_KEY`, 32 bytes, a mounted file in production); the associated data binds each ciphertext to its organisation and connection, so a sealed value copied to another row does not open. The API never returns a password; leaving it blank on edit keeps the stored one. The audit log records `connection.create/update/delete/test` and `import.create/run/schedule/delete`, never the password.
- **Connector safety (EN-1.5).** Before connecting, the host name is resolved and every address must be public (loopback, private, link-local, cloud metadata, carrier-grade NAT, ULA, documentation and mapped/NAT64 forms are refused) unless it falls in `RDL_CONNECTORS__ALLOWED_NETWORKS`; `ALLOWED_HOSTS` (with `*.domain`) can narrow further. The connection goes to the checked address, so a second DNS answer cannot redirect it; only `verify_full` connects by name, for the certificate check. TLS is required unless `ALLOW_PLAINTEXT` (refused in production). Sessions are read-only with a statement timeout, and an export stops at `MAX_ROWS` (50 M) or `MAX_MB` (2 GB). Limits: 50 connections per organisation, 200 imports per project.
- **Refresh (EN-1.2).** "Each time it runs" is either *the whole table again* or *new rows only* by a cursor column (integer, date or timestamp; EN-1.3 without change data capture). Imports run on demand or every hour/day/week; the worker claims due imports every 5 minutes through `app_claim_due_imports` (SECURITY DEFINER, `SKIP LOCKED`, runs as the import's creator). An incremental cursor moves forward only after the previous file has become a table, so a failed ingest is re-read, not lost.
- **Full refresh keeps history.** iceberg-rust 0.11 can only append, so a full refresh writes a new Iceberg table and records it on the new version row (`dataset_table_versions.catalog_namespace/table_name`); the table's current pointer moves to it. Analyses pinned to an earlier version still read that version's own Iceberg table, and retention purges every table a project ever used.
- **Off unless configured.** With `RDL_CONNECTORS__ENABLED=false` the routes answer 503 `connectors_unavailable` and the worker registers no import job. The dev stack turns it on with a public dev-only key; Kubernetes leaves it off until `connector-key` is in `rdl-secrets`.
Accepted.

## TD-050: Organisations and members in the web app
_2026-11-28_
- **Gap.** The API could create organisations and send invitations, but nothing could list members, change a role, remove someone or withdraw an invitation, and the web app had no screen for any of it.
- **API.** `GET /v1/tenants/{id}/members` returns members (email, name, role, source, joined) and pending invitations. `PUT` and `DELETE /v1/tenants/{id}/members/{user_id}` change a role or remove a member. `POST /v1/tenants/{id}/invitations/revoke` withdraws an invitation; the email travels in the body, not the URL. All of these need `membership.manage` (organisation admins). Non-members get 404.
- **Safeguards.** An organisation always keeps at least one admin: the admin rows are locked, so two admins cannot demote each other at the same moment. `platform_admin` is never assignable. A withdrawn invitation stays as history, marked expired, and can no longer be accepted. Members from the SSO mapping are flagged, because sign-in may set their role again. The audit log records `membership.update`, `membership.remove` and `invitation.revoke` with ids and roles only, never an email.
- **Web.** A header button ("New organisation", next to the switcher) opens a form. The creator becomes Admin and switches straight to the new organisation. A new **Members** page lets admins invite (email and role), change roles inline, remove a member after a confirmation step, and withdraw invitations. A personal workspace explains that it has no members and links to creating an organisation. Non-admins see their role and who can manage members. Role names are shared with Settings (`src/api/roles.ts`); `tenant_admin` is now called "Admin".
- **Faster server rebuilds (KI-037).** BuildKit cache mounts keep downloaded crates and compiled dependencies between image builds. After one full build, a server code change recompiles only this workspace's crates.
- **Local demo.** `scripts/seed-demo-org.ps1` creates "Demo University" on the local stack: alice is Admin, bob is a Researcher (he joins on sign-in), and mallory is invited as Read only but cannot join until his test account's email is verified.
Accepted.

## TD-049: Docker build context allow-list
_2026-11-27_
- **Fault.** There was no `.dockerignore`, so every image build sent the entire repository folder to Docker. That included Rust build output (`target/`), `node_modules`, `dist` and any local `.env`. On a development copy this measured 11.5 GB across 45,919 files per build, and the dev stack runs four builds. On Windows, Docker Desktop copies that context from the host drive into its Linux VM, which is slow and memory-hungry. It was a major cause of a local bring-up that ran for over 30 minutes and froze the laptop. It also meant `web.Dockerfile`'s `COPY apps/web ./` copied the host's `node_modules` (Windows packages) over the Linux ones it had just installed, and that a local `.env` could end up in a build layer.
- **Fix.** `.dockerignore` is an allow-list: only the paths the Dockerfiles copy are sent, and build output, dependencies, caches, keys and `.env` files are always excluded. The context is now 2.7 MB (298 files). `scripts/check-docker-context.mjs` applies Docker's own matching rules (@balena/dockerignore 1.0.2) to check three things: every `COPY` source is present, nothing forbidden is sent, and the context stays under 50 MB. It runs in CI's supply-chain job. A deliberate fault (dropping `services/stats`) fails the check.
- **Measured build cost.** A clean release build of `rdl-api` and `rdl-worker` compiles 620 crates (DataFusion, Arrow/Parquet, Iceberg, AWS signing, OpenTelemetry). With 3 jobs it took 37 minutes on 2 cores, and the compiler peaked at 2.7 GB of memory. This is normal for this stack but too heavy to repeat on a laptop. Next steps: cache dependencies between builds (BuildKit cache mounts), and pull the published release images for day-to-day local use.
Accepted.

## TD-048: Workspace-wide brand colour
_2026-11-27_
- The brand colour belongs to the workspace, not the browser. A workspace admin sets it under Workspace settings → Workspace policies; every member sees it in all five themes and both modes. Theme and light/dark stay personal (TD-047).
- Stored in `tenant_branding` (row-level security by tenant; no row = product default). `GET /v1/tenants/{id}/branding` is open to every member (`tenant.read`), and `PUT` needs `tenant.manage_settings`. The colour is checked as `#rrggbb` and lower-cased, both in the API and by a database CHECK constraint. Every change is audited as `tenant_branding.update`. Sending `null` restores the default.
- The web app fetches the current workspace's brand at the shell and applies it. It also keeps a copy in the browser so the next first paint (`theme-init.js`) is already in brand. Switching workspace switches brand.
- Local sign-in: `deploy/dev/compose.sso.yaml` adds Keycloak (start-dev, test realm, loopback only) so the local stack has username/password sign-in. The web container now accepts an `http://localhost` / `http://127.0.0.1` identity provider for local development. Any other identity provider must still use `https`. Look-alike hosts are refused.
Accepted.

## TD-047: Five switchable themes in the web app
_2026-11-27_
- **What.** All five directions from `mockups/` (Ledger, Console, Atlas, Blueprint, Monolith) ship as themes, each in light and dark, with the organisation's brand colour applied in all of them. People switch from the header (theme, light/dark) or the new Appearance card on Settings (theme, light/dark/match device, brand colour). Default: Ledger, matching the device.
- **How.** Preferences live on the root element (`data-theme`, `data-mode`, `--brand`). `src/theme/themes.css` gives every theme the same ten neutral roles in light and dark, its fonts, and its shell layout from 48rem up (Ledger side rail, Console icon bar with panels, Atlas masthead and reading column, Blueprint drafting grid, Monolith brand plane). Below 48rem every theme uses the stacked top bar. Brand roles (fill, text on fill, links, tint, focus, chart series) are derived from `--brand` in `tokens.css`, with text on the fill chosen on WCAG luminance, so any colour stays readable. Pages are unchanged: they already used only the shared tokens and classes. All corners are square.
- **No flash, no inline script.** `public/theme-init.js` applies the stored choice before the first paint. It is a separate file because the content security policy forbids inline scripts. A unit test runs it against the app's own logic for seven stored states, including invalid values and blocked storage.
- **Fonts self-hosted.** Eight OFL families (latin subset) are bundled from @fontsource; the browser downloads only the faces the active theme uses. No third-party requests.
- **Per browser, not per tenant.** Preferences are personal and kept in this browser. A workspace-wide default brand set by admins would need a server setting; that is a follow-up, not part of this change.
Accepted.

## TD-046: Hardened, pinned and scanned container images
_2026-11-27_
- **Pinned by digest.** Every production base image (`rust:1.97.0-trixie`, `debian:trixie-slim`, `python:3.13-slim-trixie`, `node:24-trixie-slim`, `nginx:1.30-alpine-slim`) and Postgres in dev and CI carries a digest taken from Docker's own records (`docker-library/repo-info`, 27 Nov 2026). The Rust image matches CI's 1.97.0 exactly. `scripts/check-image-pins.sh` fails CI on any unpinned image and on an exception used in a production Dockerfile; this was checked with three deliberate breakages. Four dev/CI-only images are listed exceptions until the `pin-images` workflow pins them (KI-035). Dependabot keeps digests and action SHAs current.
- **Distroless by construction.** The API, worker and stats runtimes are `FROM scratch` plus `deploy/docker/assemble-rootfs.sh`: the binaries, their shared-library closure (as resolved by `ldd`), the loader, CA certificates, a loader cache, passwd and group for uid 10001, and `/tmp`. No shell or package manager, and the script refuses to finish if one slips in. This is chosen over Google distroless or Chainguard bases so that every byte comes from an official image we can pin (those registries are unreachable from the build workspace) and the image holds only what the binaries load. It was verified in a chroot: `rdl-api` runs, and the real engine (`python -I -m rdl_stats`) returns a Welch t-test from a Parquet file as uid 10001 with numpy, SciPy, statsmodels and pyarrow. Debugging uses `kubectl debug` (runbook).
- **Current bases.** Debian 13 (trixie) replaces Debian 12, whose regular support ended on 12 July 2026. Node 24 LTS (24.22.3) replaces Node 22 for the web build, and the web suite, typecheck, lint and production build pass on 24.22.3. The official nginx 1.30 stable replaces nginx-unprivileged 1.29; it runs as uid 101 with the package manager removed.
- **Scanned.** Trivy is installed from a fixed release verified by SHA-256 (`scripts/install-trivy.sh`), not via `aquasecurity/trivy-action`, whose tags were hijacked in March 2026 (GHSA-69fq-xp46-6x23). CI fails on HIGH/CRITICAL fixable vulnerabilities in the built images and on HIGH/CRITICAL misconfigurations in the Dockerfiles and rendered overlays. The release workflow builds, scans and keeps a CycloneDX SBOM before pushing. Accepted findings are listed with reasons in `.trivyignore`. Today both Dockerfiles and all three rendered overlays scan with 0 findings.
- **Actions pinned by commit SHA.** Every `uses:` in the workflows references a full commit SHA with the version as a comment; actionlint passes.
Accepted.

## TD-045: UI redesign directions and white-label brand contract (proposal)
_2026-11-27_
- **Why.** The audit (`mockups/AUDIT.md`) scores the current UI 46/100. It has no brand layer, no icons, one long-page layout, too few components for a data product, and regular-weight rounded styling where the brief asks for thin and sharp.
- **What.** Five complete clickable directions in `mockups/` (Ledger, Console, Atlas, Blueprint, Monolith). Each covers the same six screens, and all share one brand contract, one custom icon set (Facet, 62 icons) and one set of component rules (`mockups/DESIGN-SYSTEM.md`).
- **White-label.** An organisation sets one colour, a name, a logo, a typeface, a body weight and a density (`mockups/tokens/brand.tokens.json`, W3C Design Tokens 2025.10). Every colour role is derived in CSS. Text on brand fills switches between white and black on WCAG relative luminance (Y = 0.179), so it is at least 4.58:1 for any colour; brand text is clamped in OKLCH. This was measured over 1,200 random colours with no failures. An earlier lightness-only rule failed for two presets, which is why the switch uses luminance.
- **Thin type, safely.** Weights 200 and 300 for display and body, with body weight as a brand token (300 or 400) and near-black or near-white ink. Fonts are self-hosted (no third-party requests).
- **Status.** Proposal only; `apps/web` is unchanged. The next step is choosing a direction, then rebuilding `apps/web/src/design-system` from it screen by screen behind the existing tests.
Proposed.

## TD-044: Column meanings and join suggestions, reviewed by researchers (US-5.3–5.5)
_2026-11-27_
- **Meanings are rules, not a model (US-5.3).** Profiling gives each column a `semantic` block: a role (identifier, date, measure, category, yes/no flag, contact detail, free text, other), a unit when one is found, a confidence and the evidence in words. The rules use the column name (tokens such as `_id`, `_kg`, `pct`, `year`), the type, the statistics, and pattern shares over the first 5 000 text values (dates, email addresses, a number followed by a unit). The rules are deterministic, need no provider key, and the evidence never contains a value. A model can improve the wording later; the review step stays the same.
- **Joins are measured, not guessed (US-5.4).** The `project.suggest` job pairs identifier columns of different tables, best-named first, up to 30 pairs. For each pair it runs one read-only query over the lake: distinct keys on each side, how many match, and the row counts. A join is suggested when at least half the distinct values of one side appear in the other. The suggestion records both coverages, the cardinality (one-to-one, many-to-one with the unique side on the right, or many-to-many, which warns that a join multiplies rows) and a confidence: 0.3 × name match + 0.5 × best coverage + 0.2 unless many-to-many. It stores counts and shares only. A pair whose query fails is skipped and counted in the job result (`pairs_failed`).
- **Review (US-5.5).** Suggestions live in `data_suggestions`, one row per subject, with RLS, the project write trigger and an audited decision. Researchers can accept, reject, correct the role and unit of a meaning (which accepts it), or undo. A refresh replaces only proposed rows and removes proposed rows whose subject is gone; a decided row, including the proposal that was accepted, never changes. A database test covers this, and removing the guard makes that test fail.
- **What the copilot sees.** Only accepted joins and meanings, with the researcher's corrections, and never anything on a table the AI may not see or on a sensitive column. A copilot test covers this, and removing the sensitive-column filter makes it fail.
- **Search by meaning (US-5.6).** Each table keeps the roles and units of its column meanings that were not rejected, with the researchers' corrections (`meaning_terms`, migration 0028). They are kept up to date in the same transaction as every refresh and decision, and searched at the lowest weight. So "date", "contact" or "kg" finds tables. This works without an embedding model; similarity search by embeddings is still deferred.
- **Not done.** Composite keys, and fuzzy matches (case and leading zeros).
Accepted.

## TD-043: Documents in a project (US-3.3)
_2026-11-27_
- **What counts as a document.** PDF, Word (.docx), PNG, JPEG and Markdown, recognised by their magic bytes (and for Markdown and .docx, the extension together with the content). They go through the same upload, size limit and malware scan as data files. A file that fails the scan is rejected and stays in quarantine.
- **Kept as uploaded.** A document is promoted to the immutable raw area with its manifest and marked ready as `kind = 'document'`. It never becomes a table, so it has no bronze copy, no profile and no lake table. A CHECK (`dataset_files_ready_shape`) holds this: a ready dataset has a bronze key and rows, and a ready document has neither.
- **Downloading the original.** `GET /files/{id}/download` returns the raw bytes of any ready file, dataset or document, with its content type and `nosniff`. It needs read access to the project. It is refused (403) when the tenant turned exports off, or when the dataset's table is export-blocked by its sensitivity label, so a download cannot get around those rules. The server checks that the raw key is the one recomputed from the file's identity. Each success or refusal is audited.
- **Not done.** Text extraction and search inside documents, previews, and Office formats other than .docx.
Accepted.

## TD-042: Project activity feed (US-3.4)
_2026-11-27_
- **What it reads.** The feed is a union of the project's own records: uploads, query runs, statistics runs, copilot questions, reports, research design items and export jobs. It shows the title, status, who did it and when, newest first, and is paged with `before`.
- **Why not the audit log.** Not every audit event carries its project. The audit log also records reads (previews, profile reads), and project members should not see other members' reads; those stay in the audit log for admins.
- **Security.** Every table it reads has RLS and the project-visibility policy, so the feed shows exactly what the caller may see. Names come from `users` (display name, else email), as on the members list.
Accepted.


## TD-071: Terraform reference deployments — small single-VM (EN-3.4)
_2026-12-19_
- **One VM, three clouds.** A single k3s node runs the whole stack, with Postgres in-cluster (StatefulSet, local-path). VM sizes: AWS t3.large, Azure Standard_B2ms, GCP e2-standard-2 (all 2 vCPU / 8 GB RAM, 50 GB disk). Free-tier micro VMs (1 GB) cannot run ClamAV alongside the stack.
- **Cloud-native storage, build and secrets.** Each cloud provides: an encrypted bucket (S3/ADLS Gen2 with HNS/GCS) with a KMS/Key Vault/CMEK key; a registry (ECR/ACR/Artifact Registry); a secret store (Secrets Manager/Key Vault/Secret Manager) written by the VM at first boot. Credentials are never in Terraform state or user-data.
- **System identity for Lakekeeper.** Pods use the VM's metadata-service identity (IMDSv2 hop-limit 2 on AWS so k3s pods traverse the extra NAT hop). Warehouse credential type: `aws-system-identity` with `assume-role-arn`; `azure-system-identity`; `gcs-system-identity`. Env vars: `LAKEKEEPER__ENABLE_{AWS,AZURE,GCP}_SYSTEM_CREDENTIALS=true`. Egress to the metadata service is permitted only for the api/worker/stats-worker pods; Keycloak and Postgres have no such egress. Recorded in threat-model.md (T43).
- **sslip.io TLS.** No domain needed: the public IP is encoded as `1-2-3-4.sslip.io`, Traefik fetches a Let's Encrypt certificate. This satisfies the OIDC issuer HTTPS requirement.
- **Deployment flow.** `deploy/terraform/up.sh <cloud>`: terraform apply → source tarball uploaded to the cloud → cloud-side image build (CodeBuild / ACR Tasks / Cloud Build) → systemd timer on the VM picks up images and applies the k8s manifests every 2 minutes. `deploy/terraform/down.sh <cloud>` empties the versioned bucket, then destroys.
- **Small overlay.** `deploy/k8s/overlays/small` patches the base: removes `RDL_LAKE__CREDENTIAL_FILE` and static key env vars; sets the Lakekeeper URI to in-cluster; sets the Keycloak issuer; uses the cloud registry images; single replicas; Traefik ingress class with sslip.io host (placeholder rendered by up.sh).
- **CI.** New `terraform` job: `hashicorp/setup-terraform@v3.2.0` at 1.9.8; `terraform fmt -check -recursive`; `terraform init -backend=false && terraform validate` per cloud; `docker build` for the tools image. The small overlay is included in the existing supply-chain Trivy scan and manifests kubeconform runs.
- **Tools image.** `deploy/terraform/tools/Dockerfile`: debian:bookworm-slim, Terraform 1.9.8, kubectl v1.31.3, AWS CLI v2, Azure CLI, gcloud CLI, jq.
Accepted.

## TD-072: Platform roles, organisation lifecycle and provisioning (AM-1)
_2026-12-20_
- **Platform roles are separate.** `platform_owner`, `platform_operator`, `platform_auditor` and `support` live in `platform_members`, never in `memberships`, so they cannot reach tenant role checks. None reads research data: a platform owner who is not a member gets 404 on a tenant's data and log (tested).
- **Every platform operation is a SECURITY DEFINER function** owned by `rdl_policy` (migration 0041). Each checks the caller's platform role itself and writes the platform audit event and, for one organisation, that organisation's own event, in the same transaction. The API role has no grant on `platform_audit_events` and no way to call the internal log function, so audit events cannot be forged. The API repeats nothing: a bug there cannot grant a privilege.
- **Lifecycle.** `active`, `suspended`, `pending_deletion` (30-day grace) and `erased` (set only by the erasure job, AM-1.8). Allowed: active to suspended or pending_deletion, suspended to active or pending_deletion, pending_deletion back to active. A reason is required to suspend or schedule deletion and is shown to the organisation's admins.
- **Suspension is read-only for people.** `scope_for` refuses every action that is not a plain read (tenant, workspace, project, audit and job reads), queries included, with 403 `tenant_suspended`. Workers still run existing jobs (KI-047).
- **Creation modes.** `RDL_PLATFORM__ORG_CREATION=open|closed`; unset means `closed` in staging and production and `open` in dev and test. There is no request queue: an operator runs `POST /v1/platform/tenants` (name, plan, first admin email). The first admin joins when they sign in with that verified email, like any invitation. Personal tenants are unaffected.
- **Bootstrap (changed by TD-088: now `rdl-api platform-owner <email>`, run by an operator; the text that follows is the original design).** The first owner claimed the role with `POST /v1/platform/bootstrap`, allowed only for a verified email listed in `RDL_PLATFORM__BOOTSTRAP_OWNER_EMAILS` and only while no owner exists. The last owner can be neither demoted nor removed (locked, tested). The bootstrap function itself trusts the API's check (KI-048).
- **Mutation checks.** Removing the suspension gate, the last-owner guard, the closed-creation check, or giving operators audit read, each fails a test.
Accepted.

## TD-073: Organisation owners, bulk invitations and time-boxed access (AM-2)
_2026-12-20_
- **An owner is an admin with a flag, not a new role.** `memberships.is_owner` (only with role `tenant_admin`, never with an end date; two CHECKs). The role enum, the row-level-security policies and every existing role check are unchanged, so nothing else moved. This replaces the proposal's separate `tenant_owner` role, which would have touched 19 places including the policies.
- **What owners alone can do.** Read or change the single sign-on mapping, create/list/revoke SCIM tokens, give or take ownership, and ask the platform to delete the organisation (`tenant_request_deletion`, which checks ownership inside the database too). Other admin actions are unchanged. Existing organisations were backfilled: the creator, else the earliest admin, became an owner. Personal tenants: the person.
- **Always at least one owner.** The last owner can neither give up ownership nor be demoted or removed (rows locked, tested). An owner must first give up ownership before being demoted or removed; granting ownership pins the membership to `manual`, so SSO sync never changes it. Operator-provisioned organisations invite their first admin as an owner.
- **Transfer** is: grant a second owner, then step down. There is no second-owner confirmation (GAP-A in the gap analysis).
- **Bulk invitations** (`POST …/members/bulk`, up to 200): valid entries are invited, the rest listed by position; one invitation lifetime (1 to 90 days) and one end date for all. Single invitations accept the same two options.
- **Time-boxed access.** `memberships.valid_until`, set on a member or carried by an invitation. An expired member is refused at once (the scope lookup and "my organisations" ignore them) and the worker removes the row every minute, auditing `membership.expire`. Owners never expire, so an organisation cannot lose its last admin this way.
- **Mutation checks.** Removing the SSO owner gate, the last-owner guard, the owner-before-removal rule, the expiry filter, or the database-side owner check on deletion requests each fails a test.
- **Not done here.** Verified domains by DNS (AM-2.5): it needs a DNS client and a policy for who may claim a domain; sign-in routing stays an operator setting.
Accepted.

## TD-074: Teams, grants and the team source (AM-3)
- **Teams** (`teams`, `team_members`, `team_grants`, migration 0044). Each team has exactly one source: `local` (managed here) or `idp` (mirrors a group claim; read-only here, 409 on manual change). `tenants.team_source` (`idp`, `local` or `both`, default `both`) says which kinds may be created; an owner sets it.
- **Grants** are per project with roles researcher, collaborator or read_only (never owner). Seeing a restricted project and writing to it now also follow team grants (`app_project_member`, `app_project_writable`). The grant is **capped by the member's organisation role**: read_only and auditor members never write through a team. The cap is enforced in SQL, not only by the API gate.
- **Sync.** At sign-in, `sso_sync` mirrors the user's group claim into `idp` teams of each organisation whose `team_source` allows it; only `idp` memberships change. IdP teams are created by an admin naming the group, so a claim cannot create teams without limit.
- **Management.** Teams and their members need `membership.manage`; project grants need project-manage rights (admins, project owners).
- **Mutation checks.** Dropping the organisation-role cap, the team clause of visibility, the IdP read-only rule, the sync removal, the `team_source` gate on creation, and the `team_source` gate on sync each fail a test.
- **Not done.** Workspace-level grants and SCIM Groups (KI-050).

## TD-075: Plan ceilings on organisation quotas (AM-4.1)
`standard` and `research` plans cap what an organisation may set (queries per day, concurrency, rows, memory); `enterprise` and unknown plans set no ceiling of their own. Only explicit values are checked: null still means the platform default, so existing behaviour is unchanged. Refusal is 422 naming the quota. Mutation check: reversing the comparison fails `quotas_cannot_exceed_the_plan`. Not done: workspace/project budgets, metering and alerts, layered policy (AM-4.2 to 4.4).

## TD-076: Organisation erasure (AM-1.8)
The worker's 6-hourly sweep finds organisations in `pending_deletion` past `deletion_scheduled_at`, erases each project with the TD-032 steps (lake tables, objects, rows), then calls `tenant_erase_rows()`. That function (owner `rdl_eraser`, NOLOGIN BYPASSRLS, DELETE only on tables that reference tenants) refuses unless the organisation is due and has no projects left, deletes every remaining row, and leaves a tombstone (`status = erased`, name `[erased]`) plus a `tenant.erase` platform audit event; tenant and platform audit logs are kept. A failure leaves the organisation due, so the next sweep retries. A test asserts `rdl_eraser` can delete from every table referencing tenants, so a new tenant table cannot silently block erasure. Mutation checks killed: grace ignored, tombstone not set, rows not deleted. Surviving mutant: removing the tenant filter from the project list is masked by row-level security (equivalent).

## TD-077: First-admin email on provisioning (AM-1.9)
When the deployment sends mail, provisioning queues the usual invitation email. The operator is not a member of the new organisation, so three narrow definer functions (migration 0046) cover what row-level security would otherwise hide: `platform_pending_invitation` (operators only, one invitation), `app_invitation_mail` (worker reads one invitation of one organisation) and `app_job_platform_actor` (worker asks whether the job's actor is current platform staff). A job flagged `platform` and queued by current staff runs with read-only rights in that organisation; any other actor still fails with "no longer has access". A mail problem never undoes provisioning. Mutation checks: ignoring the flag and treating everyone as staff each fail a test.

## TD-078: Hash-chained audit log (AM-5.5)
Each tenant audit event and each platform audit event carries `seq`, `prev_hash` and `row_hash = sha256(prev_hash || canonical content)`, set by a BEFORE INSERT trigger that serialises writers per organisation with an advisory lock (the platform log has one chain). Existing rows were backfilled in migration 0047. `GET /v1/tenants/{t}/audit/export?after_seq=` pages events with hashes for an external archive or SIEM; `GET .../audit/verify` recomputes the chain in the database and returns the first broken position. The test edits an event behind the append-only trigger (replica mode) and verification reports that position. Mutation checks: not chaining to the previous hash, skipping the content hash in verify, and hashing a different action each fail the test. Cost: audit inserts for one organisation take a short lock; revisit if one organisation writes thousands of events per second.

## TD-079: Guests (AM-5.3)
An invitation with `guest: true` needs `valid_until` within 90 days and a role of collaborator or read_only (checked in the API layer and by CHECK constraints on invitations and memberships; guests cannot be owners). A guest does not see organisation-wide projects: `app_is_guest()` removes the "visibility = tenant" branch from the projects policy, `app_project_visible`, `app_project_writable` and `app_project_manageable`, so only explicit project membership or a team grant shows a project. The existing expiry sweep ends guest access. Mutation checks: dropping the guest condition from the policy and dropping the 90-day limit each fail the test; the role rule is held twice (code and constraint), so removing the code check alone is not visible.

## TD-080: Offboarding with hand-over (AM-5.4)
`POST /v1/tenants/{t}/members/{user}/offboard {transfer_to}` (admins) gives the successor ownership of every project the member owns, then removes the member, in one transaction, audited `membership.offboard` with the count. A member who owns projects cannot be offboarded without a successor (409); the successor must be a current, non-guest member and not the same person (422). The plain remove route is unchanged. Reports keep their author; only project ownership moves. Mutation checks: skipping the hand-over, ignoring an existing lower role, accepting guests as successors.

## TD-081: Support break-glass (AM-5.1)
`tenants.support_access` (default off, owner-only to change). Platform `support`/operator staff call `POST /v1/platform/support-requests` with a reason (10-500 chars) and 15-240 minutes; it is refused (404) unless the organisation switched access on. An owner approves, denies or revokes each request. Approval inserts a membership with `source='support'`, role `read_only`, an end time, never owner or guest (CHECK constraint), so existing read-only rules and expiry apply with no new access path. It shows in the member list. Switching the setting off deletes the grants and revokes open requests. Every step is audited in the organisation log; the request is also in the platform log. One open request per person per organisation. Migration 0049, `rdl-db/src/support.rs`, `rdl-api/src/support.rs`, test `support_access` (6 mutants: 5 killed; the sixth, approve-when-off, is unreachable because switching off already revokes pending requests).

## TD-082: Access reviews (AM-5.2)
`POST /v1/tenants/{t}/access-reviews` (owners) snapshots owners, admins, workspace owners, data stewards and guests. `POST .../{id}/items/{user}` decides keep or remove. Nobody decides their own item, so a lone owner cannot close a review that lists them; a second owner is needed. Remove goes through `remove_tenant_member` (last-admin and owner rules hold) and leaves the item undecided if refused. One open review per organisation; it closes when every item is decided. Project grants are not in the snapshot yet (KI-055). Migration 0050 also re-runs `grant_eraser_on_tenant_tables()` so erasure reaches 0049 and 0050 tables; any future migration that adds a tenant-referencing table must call it too (the erasure test catches a miss). Mutants: 6 of 7 killed; the seventh was a dead clause, removed.

## TD-083: Fair share, project budgets, usage (AM-4.2, AM-4.3)
Migration 0051 adds `tenant_quotas.per_user_queries_per_day` and `projects.queries_per_day`. Both are counted from `query_runs` since 00:00 UTC, the same source as the organisation quota, so no counters can drift. `check_daily_quota` now also calls `budget_breach` (person, then project) for interactive and background runs; the answer is 429 `quota_exceeded` with a message naming which limit. A person's limit cannot exceed the organisation's. Project owners and admins set budgets; admins set the share. `GET /usage` returns today's totals with per-person and per-project lines and `alert` at 80 percent. Kept apart from `TenantQuotas` so the existing quota form and tests do not change. Mutants: 8 of 8 killed after adding a second person and project to the test.

## TD-084: Layered policy (AM-4.4)
Platform rules live in `platform_policy` (keys export, ai, mfa, retention), written only through `platform_policy_set` (platform owners and operators; audited `policy.set`) and read through `app_platform_policy()`. A rule is a lock: it applies to every organisation, which may be stricter but never looser. Export off and AI off override the organisation's switch; MFA is required if the platform or the organisation asks (new `tenants.mfa_required`, owners only), checked in `scope_for` from the token's `amr`; retention caps `archive_retention_days` when an organisation saves quotas and rejects "kept forever". `GET /v1/tenants/{t}/policy` shows what applies and what is locked. Cost: `scope_for` now makes two small extra reads per request (platform rules, organisation MFA flag); cache them if profiling shows it matters. `AuthUser` gained `mfa`. Mutants: 9 of 9 killed.

## TD-085: SCIM Groups (AM-3.3)
`/scim/v2/Groups` (list with `displayName eq`, get, create, replace, patch for displayName and members add/remove/replace, delete) maps each group to an `idp` team named after it. SCIM people exist as `scim_users` before they sign in, so a group's members are kept in `scim_group_members` by SCIM user id and turned into `team_members` rows with source `scim` for people who have a membership (matched on email), after every group change and when someone accepts an invitation or signs in through SSO. The sign-in claim sync only touches source `idp`, so the two never undo each other. Deactivating a SCIM user already removes their membership, which takes them off the team. Unknown members are refused (400). Mutants: 7 of 7 killed or equivalent (`su.active` is equivalent because deactivation removes the membership).

## TD-086: Verified domains (AM-2.5)
An organisation's SSO `email_domains` used to route anyone with that email domain into it, with no proof it owned the domain. Now: owners claim a domain (`POST /domains`), publish `_rdl-verify.<domain>` TXT `rdl-verify=<token>`, and call `/verify`; the check goes through a `TxtResolver` held in `AppState` (default DNS-over-HTTPS to dns.google, 5 s timeout; tests inject a fixed answer). One organisation per verified domain (partial unique index, 409 for the second). `PUT /sso` refuses unverified domains, and `app_sso_configs()` returns only verified ones, so old mappings with unverified domains stop routing at once and removing a domain stops routing immediately. Each claim has its own token. Mutants: 8 of 8 killed after adding a legacy-mapping case and a non-owner admin.

## TD-087: Workspace owners (AM-3.4), 2026-12-20
A `workspace_owners` table (tenant, workspace, user), set only by organisation admins, audited (`workspace.owner_add` and `workspace.owner_remove`). `app_workspace_owner_of(project)` is true for a named owner who is still a non-guest, non-read-only, non-auditor member; it is added to `app_project_manageable` and `app_project_member`, so RLS and the API agree. Chosen over a full workspace-membership model because the organisation, project and team layers already cover the other cases.

## TD-088: No runtime claim of the first platform owner (S3), 2026-12-20
The route, the config list and the SQL function `platform_bootstrap_owner()` are removed (migration 0057). An operator runs `rdl-api platform-owner <email>` with the database owner connection. Chosen over a seeded migration because the person must exist first and the grant must be repeatable and audited.

## TD-089: Owner grants need a second owner once an organisation has two or more owners (S2), 2026-12-20
- `PUT .../members/{user}/owner` grants directly while the organisation has fewer than 2 owners. With 2 or more it returns 202 and stores a row in `owner_requests` (migration 0058, forced RLS, eraser grant).
- A different owner confirms (`POST /v1/tenants/{t}/owner-requests/{user}/confirm`) or anyone who is an owner cancels (`DELETE`). The proposer cannot confirm their own request (409). Requests lapse after 7 days. Removing an owner stays direct.
- Both steps are audited (`membership.owner_requested`, cancel, grant). Web: Owner requests card on the Access page, shown to owners only when requests exist.
- Not covered: platform membership grants (separate follow-up).
- Tests: `owners.rs::with_two_owners_a_new_owner_needs_a_second_owner_to_confirm` (4 mutants killed), `access.test.tsx` Owner requests.

## TD-090: Catalogue-driven isolation test and unique operation ids (S7, S10), 2026-12-20
- `tests/rls_catalogue.rs` reads `pg_catalog`: every public table with a `tenant_id` column or a foreign key to `tenants` must have forced RLS and a policy; tables with a direct tenants FK must also be granted to `rdl_eraser`. Cascade-only children need no grant. One documented exemption: `platform_audit_events`.
- `openapi.rs::operation_ids_are_unique_and_present` fails on a missing or duplicated operation id. Mutants killed (duplicate id; dropped FORCE).

## TD-091: Recent sign-in (step-up) for sensitive organisation changes (S4), 2026-12-20
- `auth.step_up_max_age_secs` (0 = off). `AuthUser::require_fresh` compares the OIDC `auth_time` claim with now; missing or future-dated counts as not recent. Error: 403 `step_up_required`.
- Applied to: SSO mapping change, SCIM token creation, owner grant, owner-request confirmation, organisation deletion request. Data export routes are not covered yet (no organisation-wide export exists; see C2).
- Off by default in all manifests: the web app has no "sign in again" screen yet, so turning it on would strand users with old sessions. Remaining work: web re-authentication flow (OIDC `prompt=login&max_age=0`).
- Tests: `tests/step_up.rs` (old, missing, future-dated, fresh, default-off; 3 mutants killed).

## TD-092: Automated accessibility scan in the web tests (U1), 2026-12-20
- `apps/web/src/features/a11y.test.tsx` renders nine pages with the fake API and runs axe-core on each (dev dependency `axe-core`). Colour contrast and landmark-region rules are off (jsdom has no layout); contrast stays a manual review item. A planted unlabelled button and an image without alt text failed all nine tests.
- Not covered: pages that need seeded data (query results, reports, copilot), keyboard flows, screen-reader checks. Those stay in the manual accessibility review.

## TD-093: Alert and dashboard definitions with a consistency test (R5), 2026-12-20
- `deploy/observability/alerts.yaml` (8 Prometheus rules), `dashboard.json` (6 Grafana panels), `docs/runbooks/operations.md` (first-response notes per alert).
- `tests/observability_defs.rs` fails if a rule or panel names a metric the API does not emit, or an alert's runbook link has no matching heading (2 mutants killed).
- Not done: loading the rules into a real Prometheus/Grafana, and routing alerts to a pager (needs the real environment, gap R1/I1). Thresholds are starting points.

## TD-094: A person's own data export (C2, first half), 2026-12-20
- `GET /v1/me/export` (migration 0059, `app_user_export()`) returns the caller's profile, organisations with role and ownership, project and team memberships, their last 1000 queries (own SQL text) and last 2000 audit events they caused. The function reads `app.user_id` from the session, so it cannot describe anyone else. Each export is recorded as a security event `me.export`. Web: "Your data" card on the Settings page.
- Not included on purpose: research data (it belongs to the organisation) and other people's data.
- **Removal is not automated.** A person asks an owner of their organisation, who uses offboarding. A self-service removal request with owner approval is still to build (C2 second half). Account anonymisation after the last membership is also open.
- Tests: `tests/my_data.rs` (2 SQL mutants killed: audit filter, membership filter; the queries filter is not mutation-checked), web test (1 mutant killed).

## TD-095: Draft compliance annexes (C1, C7 technical parts), 2026-12-20
- `docs/compliance/control-map.md`: control to code to test to status map for SOC 2 / ISO 27001 evidence, with what the repository cannot prove listed separately.
- `docs/compliance/processing-annex.md`: personal-data inventory, candidate subprocessors, retention as the code behaves today, individual rights status. Technical facts only; legal documents still need a lawyer or privacy officer.
