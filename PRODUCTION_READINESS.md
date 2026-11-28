# Production Readiness
_Last updated: 2026-11-27 (Session 5)_

**Overall: feature-complete for the MVP; NOT yet production-ready.** Every MVP story (M0–M8) is built and tested locally: 201 Rust and 65 web tests, mutation-checked guarantees, and separate UI checks. What remains: (1) CI verification of commits from 7a130e3 on, blocked by GitHub Actions billing (KI-034), including the container smoke test and the statistics engine sandbox in its image; (2) DG-6 storage drills on RustFS (lifecycle rules, per-tenant credentials, backup and restore), which need containers; (3) the external penetration test (DG-7); (4) a pilot with real users, and an evaluation of the copilot against a real model provider.

| Area | Status | Evidence / gap |
|------|--------|----------------|
| Requirements | ✅ | `docs/specs/` |
| Tenant isolation (metadata) | 🟢 Strong | RLS + explicit filters + startup guard; 12 isolation tests; mutation-tested |
| Authorization (RBAC) | 🟢 | Tenant roles, plus project-level membership and roles for restricted projects, enforced by RLS and write triggers (TD-030); SSO group→role mapping (TD-033); no ABAC |
| Authentication | 🟢 | OIDC/JWKS + PKCE + optional MFA + invitations with verified emails; verified against real Keycloak in CI. Pilot IdP still to test |
| Audit | 🟢 | Append-only, tenant-isolated, same-transaction; data access, queries, exports, downloads, AI runs, decisions and admin changes covered (TD-037) |
| Ingestion / storage | 🟢 Core done | Resumable upload, validation, malware scan, 5 data formats → Parquet, documents kept as uploaded (TD-043), immutable raw + manifest, profiling with column meanings (TD-044), retention. **Open:** DG-6 RustFS lifecycle rules, per-tenant credentials, backup/restore drill |
| Lakehouse / query | 🟢 Built and CI-verified to M6 | Iceberg via Lakekeeper, DataFusion with scoped read-only contexts, quotas, snapshot-pinned queries (TD-018–TD-025) |
| Database connectors | 🟡 Built, off by default | TD-051: admin-managed connections, sealed passwords, public-address policy with allow-lists, TLS, read-only sessions, caps, audit; tested end to end against PostgreSQL; Iceberg REST catalogs copied in with untrusted-catalog safeguards (TD-052); Parquet/Delta folders, Snowflake, Databricks, BigQuery, Redshift (TD-057, TD-063, TD-065); on-premises agent, outbound only, with Oracle (TD-064). MySQL, SQL Server and the real-catalog copy need CI (KI-038, KI-039); the warehouses, Oracle and the clouds need real accounts (KI-044 to KI-046); the threat model should add the connector and agent paths before the pentest |
| Background jobs | 🟢 | Durable queue, leases, fencing, retries, cancellation, scope re-validation |
| AI copilot | 🟡 Built and tested with a scripted model; off by default; needs a provider key and an evaluation against a real model before use | M4 |
| Statistics | 🟡 Built and tested against published reference results; reproducible reruns; engine confined by Landlock (TD-040) and hash-pinned (KI-028). To confirm in the container image once CI runs | M5 |
| Reports | 🟡 Built and tested: frozen final documents with SHA-256, escaped HTML, reproducibility bundle. Sharing beyond project members and PDF are not built | M6 |
| Frontend | 🟢 | Design system, routing, OIDC login; projects, files, query, copilot, analysis, reports, research design, activity, data suggestions, search, settings; route-level code splitting; five switchable white-label themes, light/dark (TD-047) |
| CI/CD | 🟢 CI + release pipeline | CI (fmt, clippy, tests vs Postgres, audits, compose smoke test with web, manifest validation). Release workflow publishes signed images with SBOM and provenance on tags (TD-034); first tag not yet cut; images pinned by digest, distroless, Trivy-gated, actions SHA-pinned (TD-046) |
| Deployment | 🟡 Packaged, not yet applied | Kustomize staging, production and dedicated overlays, validated against Kubernetes 1.31 in CI; migration Job; runbook with rollback (`deploy/k8s/README.md`). Needs the user's cluster, database, storage, IdP and a backup-restore drill |
| Observability | 🟢 | OTLP traces + metrics for the API and jobs (`rdl.job.duration`, `rdl.job.queue_wait`), W3C propagation |
| Secrets | 🟡 | Env-based, redacted; no secret manager |
| Backups / DR | 🔴 | Not started |
| Threat model / pentest | 🟡 Threat model done; pentest open | `docs/security/threat-model.md`; KI-027, KI-028 and KI-033 are mitigated or resolved. The external pentest (DG-7) needs a tester |

## Threat model (DG-7), 2026-11-27
`docs/security/threat-model.md` reviews the built system. Its three pre-production items are done: KI-027 (Landlock sandbox for the statistics engine, TD-040; still to be confirmed in the container image once CI runs), KI-028 (hash-pinned Python lock) and KI-033 (per-caller rate limit; also configure one at the ingress).

Next, run the external penetration test from the plan in §6 of the threat model.
