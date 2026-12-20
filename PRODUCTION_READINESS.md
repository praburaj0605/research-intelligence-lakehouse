# Production Readiness
_Last updated: 2026-11-28 (Session 6)_

**Overall: feature-complete for the MVP and Phase I; NOT yet production-ready.** Every MVP story (M0–M8) and every Phase I item (including EN-3.4 Terraform reference deployments, TD-071) is built and tested locally: 201 Rust and 65+ web tests. Phase I features that talk to outside services (clouds, warehouses, identity providers, AI providers, Oracle) are tested against stand-ins, not the real services (KI-038 to KI-046). What remains: (1) real-cloud smoke test of EN-3.4 Terraform modules on actual AWS/Azure/GCP accounts; (2) the external penetration test (DG-7); (3) a pilot with real users, and an evaluation of the copilot against a real model provider; (4) one run of each Phase I integration against the real service. KI-034 is resolved. CI is green.

| Area | Status | Evidence / gap |
|------|--------|----------------|
| Requirements | ✅ | `docs/specs/` |
| Tenant isolation (metadata) | 🟢 Strong | RLS + explicit filters + startup guard; 12 isolation tests; mutation-tested |
| Authorization (RBAC) | 🟢 | Tenant roles, plus project-level membership and roles for restricted projects, enforced by RLS and write triggers (TD-030); SSO group→role mapping (TD-033); no ABAC |
| Authentication | 🟢 | OIDC/JWKS + PKCE + optional MFA + invitations with verified emails; verified against real Keycloak in CI. Organisations' IdPs (OIDC, SAML, LDAP) brokered through Keycloak, with sign-in routed by email domain (TD-055, TD-056); SCIM provisioning of people (TD-062). Guides for eight IdPs not yet run with real tenants (KI-042) |
| Audit | 🟢 | Append-only, tenant-isolated, same-transaction; data access, queries, exports, downloads, AI runs, decisions and admin changes covered (TD-037) |
| Ingestion / storage | 🟢 Core done | Resumable upload, validation, malware scan, 5 data formats → Parquet, documents kept as uploaded (TD-043), immutable raw + manifest, profiling with column meanings (TD-044), retention; bulk upload tool (TD-061). Storage on S3, Azure Blob / ADLS Gen2 or GCS, with workload identity instead of keys (TD-053; Azure and GCS not yet run on the clouds, KI-040). **Open:** DG-6 RustFS lifecycle rules, per-tenant credentials, backup/restore drill |
| Lakehouse / query | 🟢 Built and CI-verified to M6 | Iceberg via Lakekeeper, DataFusion with scoped read-only contexts, quotas, snapshot-pinned queries (TD-018–TD-025) |
| Database connectors | 🟡 Built, off by default | TD-051: admin-managed connections, sealed passwords, public-address policy with allow-lists, TLS, read-only sessions, caps, audit; tested end to end against PostgreSQL; Iceberg REST catalogs copied in with untrusted-catalog safeguards (TD-052); Parquet/Delta folders, Snowflake, Databricks, BigQuery, Redshift (TD-057, TD-063, TD-065); on-premises agent, outbound only, with Oracle (TD-064). MySQL, SQL Server and the real-catalog copy need CI (KI-038, KI-039); the warehouses, Oracle and the clouds need real accounts (KI-043 to KI-046). Migration assistant with dry run and count reconciliation (TD-058). Covered by threat model v2 (T27–T36) |
| Background jobs | 🟢 | Durable queue, leases, fencing, retries, cancellation, scope re-validation |
| AI copilot | 🟡 Built and tested with a scripted model; off by default; needs a provider and an evaluation against a real model before use | M4. Providers: OpenAI-compatible (incl. local Ollama, TD-060), AWS Bedrock, Azure OpenAI, Google Vertex AI (TD-054, TD-056), tested against stand-ins (KI-041); admin test button and usage table |
| Statistics | 🟡 Built and tested against published reference results; reproducible reruns; engine confined by Landlock (TD-040) and hash-pinned (KI-028). To confirm in the container image once CI runs | M5 |
| Reports | ✅ Frozen final documents with SHA-256, escaped HTML, PDF/A-2b, reproducibility bundle. Sharing with the organisation or, where allowed, anyone with a link (TD-067) | M6 |
| Frontend | 🟢 | Design system, routing, OIDC login; projects, files, query, copilot, analysis, reports, research design, activity, data suggestions, search, settings; route-level code splitting; five switchable white-label themes, light/dark (TD-047) |
| CI/CD | 🟢 CI + release pipeline | CI (fmt, clippy, tests vs Postgres, audits, compose smoke test with web, manifest validation). Release workflow publishes signed images with SBOM and provenance on tags (TD-034); first tag not yet cut; images pinned by digest, distroless, Trivy-gated, actions SHA-pinned (TD-046) |
| Deployment | 🟡 Packaged, not yet applied | Kustomize overlays (staging/production/dedicated/small), validated in CI; Helm chart (TD-060); Terraform modules for AWS/Azure/GCP with up.sh/down.sh (TD-071); migration Job; runbook (`deploy/k8s/README.md`). Needs the user's cluster or a real-cloud run with the new Terraform modules |
| Observability | 🟢 | OTLP traces + metrics for the API and jobs (`rdl.job.duration`, `rdl.job.queue_wait`), W3C propagation |
| Secrets | 🟡 | Mounted files (`*_FILE`), redacted in logs; connection secrets sealed with AES-256-GCM; the connector key can be wrapped by AWS KMS, Google Cloud KMS or Azure Key Vault (TD-059, not yet run against real KMS, KI-040). Cloud secret managers fill the mounted files through the CSI driver or External Secrets (documented, not built) |
| Backups / DR | 🔴 | No backup, restore or failover drilled (R2, R3) |
| Threat model / pentest | 🟡 Threat model v2 done; pentest open | `docs/security/threat-model.md`, updated for Phase I (T27–T40); KI-027, KI-028 and KI-033 are mitigated or resolved, KI-039 (a) fixed. The external pentest (DG-7) needs a tester |

## Threat model (DG-7), 2026-11-27
`docs/security/threat-model.md` reviews the built system. Its three pre-production items are done: KI-027 (Landlock sandbox for the statistics engine, TD-040; still to be confirmed in the container image once CI runs), KI-028 (hash-pinned Python lock) and KI-033 (per-caller rate limit; also configure one at the ingress).

**Version 2, 2026-11-28** adds the Phase I boundaries (B9–B12): outbound connections, the on-premises agent, SCIM, brokered IdPs, cloud AI providers and KMS, with threats T27–T40, residual risks and two more pentest priorities. On the way, KI-039 (a) was fixed: a plain-http storage endpoint from a catalog is now sent to the address the policy checked.

Next, run the external penetration test from the plan in §6 of the threat model.

See PRODUCTION_GAP_ANALYSIS.md (2026-12-20, full) for the current gap list; blockers: D1 (CI down, billing), R1, R2, S1.

## 2026-12-20
Access model complete for pilot: see PRODUCTION_GAP_ANALYSIS.md update. Blockers unchanged: pen test, drills, real-cloud runs.
