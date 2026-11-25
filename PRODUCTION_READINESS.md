# Production Readiness
_Last updated: 2026-11-25 (Session 1)_

**Overall: NOT READY.** Milestone M0 (foundation) is partly done; M1–M8 haven't started. Rough completion of the MVP backlog is about 7% (8 of ~75 items done or partial).

| Area | Status | Evidence / gap |
|------|--------|----------------|
| Requirements | ✅ | `docs/specs/` |
| Tenant isolation (metadata) | 🟢 Strong | RLS + explicit filters + startup guard; 12 isolation tests; mutation-tested |
| Authorization (RBAC) | 🟡 Partial | Tenant-level roles enforced; no project-level permissions, no ABAC |
| Authentication | 🔴 Dev only | HS256 dev tokens; OIDC/JWKS and MFA missing (KI-006) |
| Audit | 🔴 None | US-10.2 is next |
| Ingestion / storage / lakehouse / query | 🔴 Not started | M1–M3 |
| AI copilot / statistics / reports | 🔴 Not started | M4–M6 |
| Frontend | 🟡 Skeleton | One page; no design system, routing or OIDC login |
| CI/CD | 🟡 CI green; no CD | CI on GitHub Actions (fmt, clippy, tests vs Postgres, audits). No deploy pipeline yet |
| Deployment | 🔴 | Compose unverified (KI-003); no staging or prod |
| Observability | 🟡 | Structured logs + request id; no OTLP traces or metrics |
| Secrets | 🟡 | Env-based, redacted; no secret manager |
| Backups / DR | 🔴 | Not started |
| Threat model / pentest | 🔴 | DG-7 |
