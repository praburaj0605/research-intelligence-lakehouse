# Production Readiness
_Last updated: 2026-11-25 (Session 1)_

**Overall: NOT READY.** M0 (foundation) is done; M1–M8 haven't started. Rough MVP backlog completion is about 15%.

| Area | Status | Evidence / gap |
|------|--------|----------------|
| Requirements | ✅ | `docs/specs/` |
| Tenant isolation (metadata) | 🟢 Strong | RLS + explicit filters + startup guard; 12 isolation tests; mutation-tested |
| Authorization (RBAC) | 🟡 Partial | Tenant-level roles enforced; no project-level permissions, no ABAC |
| Authentication | 🟡 Implemented | OIDC/JWKS + PKCE + optional MFA; tested with a mock IdP only (KI-006) |
| Audit | 🟡 Foundation | Append-only, tenant-isolated, same-transaction; data-access/query/export events come with those features |
| Ingestion / storage / lakehouse / query | 🔴 Not started | M1–M3 |
| AI copilot / statistics / reports | 🔴 Not started | M4–M6 |
| Frontend | 🟡 Foundation | Design system, routing, OIDC login, projects + audit pages; bundle size (KI-014) |
| CI/CD | 🟡 CI green; no CD | CI on GitHub Actions (fmt, clippy, tests vs Postgres, audits). No deploy pipeline yet |
| Deployment | 🟡 Dev only | Compose stack verified in CI; no staging/prod, no image publishing |
| Observability | 🟢 API | OTLP traces + metrics, W3C propagation; jobs/workers pending |
| Secrets | 🟡 | Env-based, redacted; no secret manager |
| Backups / DR | 🔴 | Not started |
| Threat model / pentest | 🔴 | DG-7 |
