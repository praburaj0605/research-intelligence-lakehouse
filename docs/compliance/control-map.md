# Control map: where each security control lives and how it is proved

DRAFT for the SOC 2 and ISO 27001 evidence pack (gap C7). It maps what the product does to the code that does it, the automated test that proves it, and the evidence an auditor can ask for. It describes the software only. Company policies, people controls, vendor reviews and the monitoring of the real environment are not in this repository and are marked **Outside the code**.

Status words: **Built and tested** (a test fails if it breaks), **Built, not yet proved in a real environment**, **Open** (nothing exists yet).

| Area | Control | Where | Proof | Status |
|---|---|---|---|---|
| Tenant isolation | Every tenant table forces row-level security with a policy | migrations, `rdl-db` | `rls_catalogue.rs` reads the live catalogue; `isolation.rs`; `route_sweep.rs` tries every route as an outsider | Built and tested |
| Tenant isolation | Database roles have least privilege (app, worker, policy, eraser, reader) | migrations 0001, 0045 and later | `rls_catalogue.rs`, `tenant_erasure.rs` | Built and tested |
| Access control | Roles and permissions per action | `rdl-core` (`authorize`) | `api.rs`, `project_access.rs`, `guests.rs` | Built and tested |
| Access control | Second owner confirms new owners once there are two | `tenant_members.rs`, migration 0058 | `owners.rs` | Built and tested |
| Access control | Quarterly access review with recorded decisions | `access_reviews.rs` | `access_reviews.rs` test | Built and tested; the reviews themselves are **Outside the code** |
| Access control | Leavers: offboarding removes access and reassigns work | `tenant_members.rs` | `offboarding.rs` | Built and tested |
| Authentication | OIDC sign-in, issuer, audience, signature and expiry checked | `auth/` | `oidc.rs` | Built and tested |
| Authentication | Multi-factor required by platform or organisation | `auth/`, `policy.rs` | `oidc.rs`, `owners.rs` | Built and tested |
| Authentication | Recent sign-in for sensitive changes | `auth/mod.rs` (`require_fresh`) | `step_up.rs` | Built, off by default until the web re-sign-in screen exists |
| Authentication | Automatic provisioning and removal (SCIM), SSO role mapping | `scim.rs`, `sso` | `scim.rs`, `sso.rs` | Built and tested |
| Platform operations | Platform roles cannot read research data; no runtime way to become first owner | migrations 0041, 0057 | `platform.rs`, `support_access.rs` | Built and tested |
| Support access | Break-glass is opt-in, owner-approved, time-boxed, read-only, visible | `support.rs` | `support_access.rs` | Built and tested |
| Logging | Append-only audit log, hash-chained, verifiable and exportable | migration 0047, `audit_chain.rs` | `audit_chain.rs` | Built and tested |
| Logging | Retention and archive of the audit log | not built | none | **Open** (C4) |
| Logging | Alerts and dashboards | `deploy/observability/` | `observability_defs.rs` checks names against code | Built, not yet loaded into a real monitoring stack |
| Data protection | Uploads scanned, size and type limited | `uploads.rs`, scanner settings | `uploads.rs`, `documents.rs` | Built and tested |
| Data protection | Secrets (connector passwords, tokens) encrypted at rest with a key from the environment | `rdl-db/src/secretbox.rs` | `connectors.rs` | Built and tested; key management is **Outside the code** |
| Data protection | Sensitivity labels and download rules | `sensitivity.rs`, `export.rs` | `sensitivity.rs`, `export.rs` | Built and tested |
| Data lifecycle | Retention rules, project deletion, organisation erasure with grace period | `retention.rs`, `tenant_erasure.rs` | `retention.rs`, `tenant_erasure.rs` | Built and tested |
| Data lifecycle | A person's own data export | `my_data.rs`, migration 0059 | `my_data.rs` | Built and tested; self-service removal is **Open** (C2) |
| Data lifecycle | Backup and restore | `deploy/drills/storage-drill.sh` | CI job `storage-drill` (object store only) | Database backup and restore drill is **Open** (R2) |
| Change management | CI runs formatting, lint, tests, contract drift, container build, supply-chain scan | `.github/workflows/ci.yml` | the workflow itself | Built; branch protection and required reviews are **Open** (D4) |
| Change management | API contract is generated and checked for drift; operation ids unique | `openapi.rs` | `openapi.rs` | Built and tested |
| Vulnerability management | Dependency and image scanning, pinned actions | CI `supply-chain` job | CI | Built; external penetration test is **Open** (S1) |
| Availability | Health checks, graceful shutdown, resource limits in manifests | `deploy/k8s`, `deploy/helm` | CI `manifests` job | Built, not yet proved in a real environment (R1) |
| Accessibility | Automated scan of nine pages | `apps/web/src/features/a11y.test.tsx` | the test | Partly built; manual review **Open** |
| Privacy | Data-processing record, subprocessor list, notice, terms | `docs/compliance/processing-annex.md` (technical facts only) | none | **Outside the code**; legal text is **Open** (C1) |

## What an auditor will ask for that this repository cannot give

- Evidence that reviews, drills and approvals happened on a date, by a named person (tickets, signed records).
- Company policies: information security, incident response, vendor management, acceptable use, HR screening and training.
- Proof of how production is run: who has cloud access, how keys are rotated, how backups were restored.
- An independent penetration test report.
