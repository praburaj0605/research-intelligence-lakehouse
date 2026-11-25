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
