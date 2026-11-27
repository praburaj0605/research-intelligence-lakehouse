# Project Status: Research Intelligence Lakehouse
_Last updated: 2026-11-27 (Session 5)_

**Phase:** M0–M6 done and CI-verified. M8 (institutional readiness) complete locally: restricted projects, sensitivity labels, audit coverage, export/archive/erasure, SSO role mapping, deployment packaging, per-tenant AI provider. M7 pilot needs users and an external pentest.
**Last verified implementation:** everything through M6, plus M8 governance and deployment packaging (Kubernetes overlays, release pipeline, feature flags, file secrets). The copilot proposes statistical analyses (TD-035). Project export archive (TD-036). Audit coverage (TD-037). Per-tenant AI provider (TD-038). Threat model written (DG-7). 173 Rust + 18 Python + 55 web tests passing locally.
**Next task:** confirm CI; KI-027/028/033 from the threat model; DG-7 threat model; KI-027/KI-028. See CURRENT_TASK.md.
**Blockers:** none for building. Real copilot use needs a model provider key from the user; M7 pilot needs users. Open: KI-027 (engine sandbox), KI-028 (hash-pinned Python lock).
**Repository:** https://github.com/praburaj0605/research-intelligence-lakehouse (private); local copy `D:\researchDataLake\platform`.

## State files
[IMPLEMENTATION_PLAN](IMPLEMENTATION_PLAN.md) · [BACKLOG_TRACKER](BACKLOG_TRACKER.md) · [CURRENT_TASK](CURRENT_TASK.md) · [COMPLETED_WORK](COMPLETED_WORK.md) · [KNOWN_ISSUES](KNOWN_ISSUES.md) · [TECHNICAL_DECISIONS](TECHNICAL_DECISIONS.md) · [TEST_RESULTS](TEST_RESULTS.md) · [PRODUCTION_READINESS](PRODUCTION_READINESS.md)

## Session log
| # | Date | Outcome |
|---|------|---------|
| 5 | 2026-11-26/27 | Per-tenant AI provider (TD-038). Audit coverage (TD-037). Project export archive (TD-036). Copilot statistics tools (TD-035). Deployment packaging (TD-034: k8s overlays, release workflow, feature flags, file secrets, web image, runbook). M8 governance: sensitivity labels, archive/erasure/retention, SSO role mapping. ID-005/US-3.5 restricted projects (RLS visibility, trigger write checks, Access card). M6: Report Studio (`rdl-reports`: resolve, Markdown/HTML with SVG charts, bundle with manifest; migration 0017; API; Reports pages). M5: `services/stats` engine (6 analyses, diagnostics, R-matched tests), `rdl-stats` (sandboxed child, pinned input, output hash), migration 0016, stats API (rerun pinned/latest, code, input CSV), statistics worker image, Analyze page. M4 CI green. M3 CI-verified (US-6.4/6.5/6.6, US-5.6 search). M4 AI copilot: `rdl-ai` (provider adapters, plan/execute jobs, SQL validation + repair, claim verification, trace), migration 0015, API (policy, ask, approve with re-validation, reject, steps), web page. 145 Rust + 36 web tests |
| 4b | 2026-11-26 | US-6.2: `rdl-lake` crate, `lake.table` job, `dataset_tables` (0009), table API and web card, Lakekeeper in compose and CI; KI-022 proven (cross-tenant vended credentials denied); fixed a snapshot-id precision bug and an audit regression (KI-024) |
| 4 | 2026-11-25/26 | DG-4 passed: Lakekeeper 0.15.1, full matrix through REST incl. vended-credentials-only on RustFS STS. DG-5 passed: scoped read-only DataFusion context with memory, deadline and cancellation (6 tests, 3 mutation checks). DG-1 passed: Iceberg-Rust 0.11 capability matrix (9 tests × memory/SQL catalog × FS/S3, spike CI workflow); TD-018 adopts it with an isolated `rdl-lake` crate; found the SQL-catalog bootstrap race (KI-020) |
| 3 | 2026-11-25 | US-4.4 web upload/files/profile UI, US-5.1/5.2 profiling done (verified in CI). Fixed all 9 open known issues (KI-006/008/009/012/013/014/016/017/018); US-2.2 and US-4.2 done; real ClamAV and Keycloak checks in CI; fixed an email-squatting lockout |
| 2 | 2026-11-25 | (continued) JOB-1 + US-2.4 jobs, STO-1 + DG-6 storage on RustFS, US-4.1/4.5 resumable uploads, US-4.2/4.3/4.6/4.7 ingestion + worker; compose stack ingests end to end in CI. Fixed: axum 2 MB body cap on parts (caught by test), disk exhaustion from test DBs and debug info |
| 2a | 2026-11-25 | US-10.2a audit, ID-004 OIDC (API + web), US-1.4 OTel, US-1.1 OpenAPI contract, FE-1 design system + routing, compose verified in CI (KI-003/004). M0 exit criteria met. 2 real bugs found and fixed (missing provision audit, RustFS volume perms) |
| 1 | 2026-11-25 | Bootstrap; specs imported; M0 tenancy foundation (US-1.3, 2.1, 2.3, 3.1 done; 1.1, 1.4, 1.5, 2.2, 2.5 partial); GitHub private repo + green CI |
