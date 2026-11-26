# Production Readiness
_Last updated: 2026-11-25 (Session 1)_

**Overall: NOT READY.** M0 is done; M1 is about 80% (profiling and malware scan open); M2–M8 haven't started. Rough MVP backlog completion is about 25%.

| Area | Status | Evidence / gap |
|------|--------|----------------|
| Requirements | ✅ | `docs/specs/` |
| Tenant isolation (metadata) | 🟢 Strong | RLS + explicit filters + startup guard; 12 isolation tests; mutation-tested |
| Authorization (RBAC) | 🟡 Partial | Tenant-level roles enforced; no project-level permissions, no ABAC |
| Authentication | 🟢 | OIDC/JWKS + PKCE + optional MFA + invitations with verified emails; verified against real Keycloak in CI. Pilot IdP still to test |
| Audit | 🟡 Foundation | Append-only, tenant-isolated, same-transaction; data-access/query/export events come with those features |
| Ingestion / storage | 🟡 Core done | Resumable upload, validation, 5 formats → Parquet, immutable raw + manifest, RustFS verified. Malware scan (ClamAV) done. **Missing: profiling, retention** |
| Lakehouse / query | 🔴 Not started | M2–M3 (Iceberg, DataFusion) |
| Background jobs | 🟢 | Durable queue, leases, fencing, retries, cancellation, scope re-validation |
| AI copilot | 🟡 Built and tested with a scripted model; off by default; needs a provider key and an evaluation against a real model before use | M4 |
| Statistics | 🟡 Built and tested against published reference results; reproducible reruns. Engine sandbox hardening (KI-027) and hash-pinned Python deps (KI-028) are open | M5 |
| Reports | 🟡 Built and tested: frozen final documents with SHA-256, escaped HTML, reproducibility bundle. Sharing beyond project members and PDF are not built | M6 |
| Frontend | 🟡 Foundation | Design system, routing, OIDC login, projects + audit pages; bundle size (KI-014) |
| CI/CD | 🟡 CI green; no CD | CI on GitHub Actions (fmt, clippy, tests vs Postgres, audits). No deploy pipeline yet |
| Deployment | 🟡 Dev only | Compose stack verified in CI; no staging/prod, no image publishing |
| Observability | 🟢 API | OTLP traces + metrics, W3C propagation; jobs/workers pending |
| Secrets | 🟡 | Env-based, redacted; no secret manager |
| Backups / DR | 🔴 | Not started |
| Threat model / pentest | 🔴 | DG-7 |
