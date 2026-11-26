# Project Status: Research Intelligence Lakehouse
_Last updated: 2026-11-26 (Session 4)_

**Phase:** M0 done; M1 done apart from dataset search (US-5.6); M2 (lakehouse tables + SQL) next.
**Last verified implementation:** JOB-1 durable jobs, STO-1 tenant-scoped storage (DG-6 data path on RustFS 1.0.6), resumable uploads, ingest.file job (CSV/JSON/NDJSON/Parquet/XLSX → bronze Parquet + immutable raw + manifest), rdl-worker. 78 Rust + 17 web tests; CI green incl. a containers job that uploads and ingests a CSV through API + worker + RustFS (run 45641300555).
**Next task:** US-6.3: SQL API over project tables (see CURRENT_TASK.md). Done: M2 decision gates (TD-018/019/020) and US-6.2: every ingested file becomes a silver Iceberg table via Lakekeeper (TD-021).
**Blockers:** none. Open known issues: none (KI-022 resolved in CI; KI-023 accepted with mitigation).
**Repository:** https://github.com/praburaj0605/research-intelligence-lakehouse (private); local copy `D:\researchDataLake\platform`.

## State files
[IMPLEMENTATION_PLAN](IMPLEMENTATION_PLAN.md) · [BACKLOG_TRACKER](BACKLOG_TRACKER.md) · [CURRENT_TASK](CURRENT_TASK.md) · [COMPLETED_WORK](COMPLETED_WORK.md) · [KNOWN_ISSUES](KNOWN_ISSUES.md) · [TECHNICAL_DECISIONS](TECHNICAL_DECISIONS.md) · [TEST_RESULTS](TEST_RESULTS.md) · [PRODUCTION_READINESS](PRODUCTION_READINESS.md)

## Session log
| # | Date | Outcome |
|---|------|---------|
| 4b | 2026-11-26 | US-6.2: `rdl-lake` crate, `lake.table` job, `dataset_tables` (0009), table API and web card, Lakekeeper in compose and CI; KI-022 proven (cross-tenant vended credentials denied); fixed a snapshot-id precision bug and an audit regression (KI-024) |
| 4 | 2026-11-25/26 | DG-4 passed: Lakekeeper 0.15.1, full matrix through REST incl. vended-credentials-only on RustFS STS. DG-5 passed: scoped read-only DataFusion context with memory, deadline and cancellation (6 tests, 3 mutation checks). DG-1 passed: Iceberg-Rust 0.11 capability matrix (9 tests × memory/SQL catalog × FS/S3, spike CI workflow); TD-018 adopts it with an isolated `rdl-lake` crate; found the SQL-catalog bootstrap race (KI-020) |
| 3 | 2026-11-25 | US-4.4 web upload/files/profile UI, US-5.1/5.2 profiling done (verified in CI). Fixed all 9 open known issues (KI-006/008/009/012/013/014/016/017/018); US-2.2 and US-4.2 done; real ClamAV and Keycloak checks in CI; fixed an email-squatting lockout |
| 2 | 2026-11-25 | (continued) JOB-1 + US-2.4 jobs, STO-1 + DG-6 storage on RustFS, US-4.1/4.5 resumable uploads, US-4.2/4.3/4.6/4.7 ingestion + worker; compose stack ingests end to end in CI. Fixed: axum 2 MB body cap on parts (caught by test), disk exhaustion from test DBs and debug info |
| 2a | 2026-11-25 | US-10.2a audit, ID-004 OIDC (API + web), US-1.4 OTel, US-1.1 OpenAPI contract, FE-1 design system + routing, compose verified in CI (KI-003/004). M0 exit criteria met. 2 real bugs found and fixed (missing provision audit, RustFS volume perms) |
| 1 | 2026-11-25 | Bootstrap; specs imported; M0 tenancy foundation (US-1.3, 2.1, 2.3, 3.1 done; 1.1, 1.4, 1.5, 2.2, 2.5 partial); GitHub private repo + green CI |
