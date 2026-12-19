# Implementation Plan
_Last updated: 2026-11-28 (Session 6)_

Strategy (doc 05): build a modular monolith with a few scalable workers. Secure tenant boundaries, durable ingestion, reproducible queries and a narrow AI workflow come before more connectors or domains. The pilot domain is education research (doc 06).

## Critical path
Foundation/CI/contracts → identity + tenancy + policy → object storage + upload + ingestion jobs → catalog + profiling → Iceberg + Parquet + DataFusion query → query UI + artifacts → AI discovery, planning, SQL → validation, evidence, statistics → reproducibility + reports → pilot → institutional controls.

## Sequenced plan
| Order | Work | Milestone | Gate |
|-------|------|-----------|------|
| ✅ 1 | Repo, workspace, tenancy schema + RLS, RBAC, API skeleton, web skeleton, CI file | M0 | |
| ✅ 2 | US-10.2a audit foundation | M0 | |
| ✅ 3 | ID-004 OIDC/JWKS auth (Keycloak or Zitadel for dev compose) + web OIDC login | M0 | |
| ✅ 4 | US-1.4 OTLP traces and metrics; US-1.1 OpenAPI (utoipa) → generated TS client | M0 | |
| ✅ 5 | KI-005 GitHub + CI; KI-003 run compose; FE-1 design system + router | M0 exit | M0 exit criteria |
| ✅ 6 | JOB-1 Postgres-backed durable job state machine with tenant scope (US-2.4) | M1 | |
| ✅ 7 | DG-6 RustFS S3 compatibility suite → STO-1 storage abstraction (`object_store` crate), tenant prefixes | M1 | DG-6 |
| ✅ 8 | US-4.1–4.7 upload sessions, quarantine, checksum, validation, parsers (CSV/XLSX/JSON/Parquet → Arrow → Parquet) | M1 | |
| ✅ 9 | US-5.1–5.2 Polars profiling, catalog tables, US-5.6 search | M1 exit | |
| ✅ 10 | DG-1, DG-4 Iceberg Rust capability matrix + REST catalog choice → US-6.1, 6.2, 6.7 | M2 | DG-1, DG-4 |
| ✅ 11 | DG-5 → US-6.3–6.6 DataFusion query service, quotas, cancel, artifacts | M2–M3 | DG-5 |
| ✅ 12 | Query Studio UI (Monaco, TanStack Table, ECharts) | M3 | |
| ✅ 13 | DG-8 → skill registry + orchestrator, Epic 7 | M4 | DG-8 |
| ✅ 14 | DG-2 → Epic 8 statistics workers + charts | M5 | DG-2 |
| ✅ 15 | Epic 9 reproducibility + reports | M5–M6 | |
| ▶ 16 | **Phase I – Enhancements** (BACKLOG_TRACKER.md), P1 first: EN-1.5 → EN-1.1 → EN-1.2 database import; EN-2.1 Iceberg registration; EN-3.1/3.2 Azure and GCS storage → EN-3.4 reference deployments; EN-4.1 Bedrock, EN-4.3 Azure OpenAI; EN-5.1 IdP guides, EN-5.2 per-organisation IdP → EN-5.3 SAML. Then P2, then P3. **All Phase I items done including EN-3.4 (TD-071, 2026-12-19). Real-cloud smoke test of EN-3.4 pending user accounts.** | PI | |
| 17 | Pilot hardening, DG-7 threat model + pentest (needs pilot users and an external pentest) | M7 | DG-7 |
| ✅ 18 | Epic 10 institutional: US-3.5, 10.1, 10.3 (including the project export archive, TD-036), 10.4, 10.5 and deployment packaging (US-1.2/1.5) done | M8 | |

## Session protocol
**Start**
1. Clone `https://github.com/praburaj0605/research-intelligence-lakehouse` in the cloud workspace (fallback: the bundle in `D:\researchDataLake\_sync`, TD-011). Check the latest CI run (`gh run list`).
2. Read all 9 state files.
3. `git status`, `git log --oneline -15`, review the latest diffs.
4. Start Postgres (`initdb` and `pg_ctl` on :5432) and run the full suite: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test --workspace`, `pnpm lint typecheck test build` in `apps/web`.
5. Confirm the last verified item, then continue from CURRENT_TASK.md.

**End**
1. Run the full suite and record the actual results in TEST_RESULTS.md.
2. Update all state files: completed items with file references, remaining work, next task with its dependencies, and blockers.
3. Commit and `git push origin main`, confirm CI is green, then `git pull --ff-only` in `D:\researchDataLake\platform` so the local copy matches.
