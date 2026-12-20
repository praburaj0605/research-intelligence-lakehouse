# Production-standard gap analysis

Date: 2026-12-20. Scope: the whole platform (API, worker, statistics engine, web app, lakehouse, connectors, identity, deployment, operations, compliance), not only the access-management work. Evidence is the repository at commit `6b4e2eb`, the test results in `TEST_RESULTS.md`, `KNOWN_ISSUES.md`, and probes run for this report.

Severity: **B** blocks any production use. **H** fix before the first customer. **M** fix within the first quarter. **L** track.
Who can close it: **Me** (code and documents I can write), **You** (accounts, decisions, people), **3rd** (a third party).

## 1. Verdict

The product is feature-complete for the MVP, Phase I and the access-management backlog, and it is strong on the things we could test ourselves: tenant isolation, authorization, audit, and the query and statistics paths. **It is not ready for production.** Four things stand between today and a first pilot, and none of them is code I can finish alone:

1. **CI is not running (new, B).** GitHub Actions has failed every run since the last push with "recent account payments have failed or your spending limit needs to be increased" (all seven jobs, 5 to 9 seconds each). Every commit made today has no CI result, including the container smoke test and the image scans. KI-034 was marked fixed on 2026-12-19; it is not fixed.
2. **Nothing has run on a real cloud (B).** The AWS, Azure and GCP Terraform modules, key services, storage, workload identity and the AI providers are verified only against stand-ins.
3. **No backup, restore or failover has ever been done (B).** The readiness table has said "Not started" since November.
4. **No external penetration test (B).** The threat model, a standing route sweep and a tester brief are ready.

## 2. Scorecard

| Area | Rating | One line |
|---|---|---|
| Tenant isolation and authorization | Strong | Forced row-level security on every tenant table, 42 backend test files, a route sweep over the whole contract, mutation-checked rules |
| Identity and access management | Strong | OIDC and brokered IdPs, SSO and SCIM (users and groups), verified domains, guests with expiry, owners, workspace owners, access reviews, support break-glass, layered platform policy |
| Audit and accountability | Good | Append-only, hash-chained, same-transaction; no external sink, no retention policy for the audit log itself |
| Data protection | Good, gaps | Malware scan, sensitivity labels, erasure with certificate; keys and backups not covered; no data-subject request flow |
| Application security | Good | CSP and security headers, rate limit, body limit, request timeout, sandboxed query and statistics engines; no external test |
| Supply chain | Good, unproven now | `cargo audit`, `pip-audit`, `pnpm audit`, Trivy on images, signed images with SBOM; none ran since billing failed |
| Reliability and DR | Weak | No backup or restore drill, single database, single-VM reference deployments, no load test, no SLOs |
| Observability | Fair | OTLP traces and metrics exist; no dashboards, alerts, paging or log shipping defined |
| Frontend quality | Fair | 133 tests, five themes; no automated accessibility checks, no translation layer |
| Delivery and process | Weak right now | CI down; release pipeline never exercised on a tag since billing failed |
| Compliance paperwork | Weak | No processing records, subprocessor list, retention schedule or privacy notice |

## 3. What is verified (and how)

- Backend: 42 integration test files pass one at a time on a fresh Postgres; clippy with warnings denied and `cargo fmt` are clean. About 65 000 lines of Rust, 56 migrations.
- Web: 133 tests pass; typecheck and lint clean. About 25 000 lines of TypeScript.
- Rules were weakened on purpose ("mutants") for every access feature and for the route sweep; each mutant failed a test, except cases proven to be equivalent or unreachable and recorded.
- Contract: `docs/api/openapi.json` has a drift test; generated web types compile.
- Backlog: 96 items done or verified, 1 prepared (M7), 1 open for outside reasons (DG-7 external test).

What this does **not** prove: behaviour on real clouds, real identity providers, real AI providers, real load, or a real attacker. Section 4 is that list.

## 4. Gaps

### 4.1 Delivery and process
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| D1 | CI fails to start every job: account billing (KI-034 reopened). Today's 20+ commits have no CI result | B | You | Fix billing or spending limit in GitHub settings, re-run the latest `ci` run, then read the result |
| D2 | Release pipeline (signed images, SBOM, provenance) not exercised since billing failed; image pinning workflow (KI-035) never run | H | Me, after D1 | Tag a release candidate, verify signatures and SBOM, run `pin-images` |
| D3 | Container smoke test and Landlock confirmation inside the real image (TD-040) not seen after billing failed | H | Me, after D1 | Read the `containers` job result; fix whatever it shows |
| D4 | No branch protection or required checks recorded; main takes direct pushes | M | You | Require CI and one review on `main` |
| D5 | CI does not test an upgrade path (migrate an older database to head, then run suites) | M | Me | Add an upgrade job using the previous release's schema |

### 4.2 Reliability, recovery and operations
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| R1 | Terraform references never applied to a real account in any cloud (EN-3.4; KI-040) | B | You, then Me | Throwaway account per cloud; `up.sh`, smoke suite, `down.sh` |
| R2 | No backup, restore or point-in-time recovery drill; no recorded RTO or RPO. Backup copies also hold erased data until they expire (KI-051) | B | You, then Me | Managed Postgres backups; restore drill into a clean environment with the time recorded; document the backup window |
| R3 | Reference deployment is one VM with Postgres on it; Azure storage is LRS; no failover | H | Me | Managed HA Postgres option in each module; zone-redundant storage; failover test |
| R4 | No load, soak or capacity test; plan limits are not tuned from data | H | Me | Load profile per plan (uploads, queries, stats, copilot); tune quotas and pool sizes |
| R5 | **PARTLY DONE (TD-093): rules, dashboard, runbook, consistency test; not loaded into a real monitoring stack** No SLOs, dashboards, alert rules or on-call runbook; traces and metrics are emitted but nothing consumes them | H | Me | Define SLIs (latency, error rate, job lag, queue depth), dashboards and alerts for each cloud |
| R6 | Log shipping, retention and access are not defined (stdout only) | M | Me | Ship to the cloud logging service; set retention; redaction test |
| R7 | Forward-only migrations; no rollback plan for the 56 migrations; no expand and contract policy | M | Me | Written policy and one rehearsed release with a rollback |
| R8 | Kubernetes overlays and Helm chart validated in CI only, never on a cluster | M | You, then Me | Apply to a test cluster; check HPA, disruption budgets and network policies |
| R9 | Build is heavy (37 minutes cold, KI-037) | L | Me | Remote build cache in CI |

### 4.3 Security
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| S1 | No external penetration test (DG-7). Brief and accounts list ready | B | 3rd | Engage a tester; fix findings; add a regression test per finding |
| S2 | **DONE for organisation owners (TD-089).** Platform membership grants still direct | H | Me | Pending grant confirmed by a second owner or by the grantee with fresh MFA |
| S3 | First platform owner is claimed by an API allow-list (KI-048) | H | Me | Seed through a one-time operator command; remove the runtime route |
| S4 | **PARTLY DONE (TD-091): API side built and tested, off by default; web re-sign-in screen still to build** No fresh-MFA step-up for sensitive actions (SSO and SCIM changes, ownership, deletion request, exports). MFA is a coarse organisation or platform switch | H | Me | Require a recent `auth_time` or `acr` claim on those routes |
| S5 | Audit chain has no external sink; someone controlling the database and the verifier could rewrite it (KI-053) | M | Me, then You | Worker job shipping pages and the head hash to object-locked storage or a SIEM |
| S6 | Secrets come from mounted files and environment; no tested rotation procedure for signing, connector and SCIM keys | M | Me | Secret manager integration and a rotation drill |
| S7 | **DONE (TD-090)** Row-level security proof relies on suites we wrote; no generated check that every tenant table has forced RLS and a policy | M | Me | Catalogue-driven test (every table in the tenant catalogue has FORCE RLS, a tenant policy, an erasure grant) |
| S8 | Route sweep covers authorization on empty bodies only; business-logic abuse (races, mass assignment, injection in file names and names) is not fuzzed | M | Me, 3rd | Add property tests for names and JSON fields; leave logic abuse to the tester |
| S9 | Support break-glass: an owner approves without proof of identity of the requester beyond platform role; no notification to the organisation | M | Me | Notify all owners on request and approval; show requester's platform role |
| S10 | **DONE (TD-090)** Duplicate API operation ids were only caught by the web typecheck (KI-052) | L | Me | Add a Rust test that fails on duplicate ids |
| S11 | Four dev and CI images not pinned by digest (KI-035) | L | Me, after D1 | Run `pin-images` |

### 4.4 Data protection and compliance
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| C1 | **TECHNICAL ANNEX DRAFTED (TD-095); legal documents still needed** No data-processing record, subprocessor list, retention schedule, privacy notice or terms | H | You | Legal and privacy deliverables; I can draft the technical annexes from the code |
| C2 | **HALF DONE (TD-094): own-data export built; self-service removal request still open** No data-subject request flow (a person asking for their own data or deletion); only organisation-level erasure | H | Me | Per-user export and removal, with owner approval where research data is involved |
| C3 | Erasure does not cover per-organisation keys or backups (KI-051); object-store versioning and catalog soft-delete lag outside our control (KI-029) | M | Me, You | Per-tenant keys when introduced; documented backup window; warehouse settings |
| C4 | Audit log has no retention or archival policy | M | Me | Archive by month into the object-locked store, keep the chain head |
| C5 | Data residency is a deployment choice; no per-organisation region setting or documentation | M | You, Me | Decide the model (one deployment per region), document it |
| C6 | Guests still see workspace names (KI-054); access reviews cover organisation roles and guests only, not project or team grants (KI-055) | M | Me | Hide names from guests; extend reviews to project grants |
| C7 | **DRAFT DONE (TD-095): control map written; evidence collection still needs you** No SOC 2, ISO 27001 or institutional security questionnaire evidence pack | M | You, Me | Map controls to evidence (audit, reviews, drills, pen test); I can build the map |

### 4.5 Product, UX and accessibility
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| U1 | **PARTLY DONE (TD-092): axe scan of 9 pages in CI; manual keyboard and screen-reader review still open** No automated accessibility checks and no audit against WCAG 2.2 AA | H | Me | Add axe checks to the web tests; keyboard and screen-reader pass on core workflows |
| U2 | English only; no translation layer | M | Me, You | Decide target languages before pilot groups outside English |
| U3 | AI copilot never evaluated against a real model on real tasks (KI-041); the pilot success criteria depend on it | H | You, Me | Evaluation set from the education domain; measure plan quality and claim accuracy |
| U4 | Statistics engine runs only where Python libraries are installed; the engine test is skipped here | M | Me | Run the engine tests in CI in the image; record the result |
| U5 | No in-product feedback form (pilot feedback is collected by hand) | L | Me | Small form writing to a table |
| U6 | Budgets are per project and person, alerts are pull-only; no email or push alerts (KI-056, KI-057) | M | Me | Notifications through the existing email path |
| U7 | Workspace owners are narrow by design (KI-059): no workspace quotas or roles beyond owner | L | Me | Revisit on demand |

### 4.6 Integrations that have not met reality
| ID | Gap | Sev | Close | Fix |
|---|---|---|---|---|
| I1 | Cloud storage, key services and workload identity untested on AWS, Azure and GCP (KI-040) | H | You, then Me | Same run as R1 |
| I2 | Connectors tested on stand-ins: MySQL and SQL Server (KI-038), Snowflake (KI-044), Oracle (KI-045), Databricks and BigQuery (KI-046), Delta and Parquet on S3 or Azure or GCS (KI-043) | M | You, then Me | One import against each with a test account; MySQL and SQL Server as CI services |
| I3 | Identity providers not tested with real tenants: Entra, Okta, Google, Auth0 and others (KI-042) | H | You | One test tenant for the providers pilot groups use |
| I4 | Cloud AI providers tested against stand-ins (KI-041) | H | You, then Me | One real run per provider |
| I5 | Lakekeeper is pre-1.0 (KI-021); Iceberg library has no overwrite or delete (KI-025) and does not refresh vended credentials (KI-023) | M | Me | Track releases; plan upgrade; keep the SQL catalog fallback tested |

## 5. Closing order

1. **This week (you):** D1 billing. Everything else in this list assumes CI works. Then read the failing jobs, if any, and I fix them (D2, D3, S11, D5).
2. **Before any real data:** R1 and I1 (real-cloud runs), R2 (backup and restore drill), S1 (pen test, booked in parallel), I3 (one identity provider), U3 (copilot evaluation).
3. **Before the first customer:** S2, S3, S4, R3, R4, R5, C1, C2, U1.
4. **First quarter:** S5 to S10, R6 to R9, C3 to C7, U2, U4 to U6, I2, I4, I5.

What I can do now without waiting for you: S2, S3, S4, S7, S10, C2, C4, U1, R5 (alert and dashboard definitions), the catalogue-driven row-level security test, and the draft technical annexes for C1 and C7. Say "proceed" and I will take them in the order above.

## 6. Changes since the 2026-12-20 morning analysis

Closed: erasure after grace period (C1 then), access reviews, guests and offboarding, verified domains, SCIM Groups, budgets and fair share, layered platform policy with MFA, support break-glass, workspace owners, platform console with usage and audit view, hash-chained audit, route sweep, threat model T43 to T49, pen-test brief, pilot plan and rehearsal. New: D1 (CI down again), D2 to D5, R3 to R9, C2, C4, U1 to U4, S7 to S10, I2 to I5 broken out from earlier notes.
