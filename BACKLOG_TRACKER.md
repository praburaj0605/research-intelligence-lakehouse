# Backlog Tracker
_Last updated: 2026-11-28 (Session 6; Phase I added). Source: docs/specs/05_Implementation_Roadmap_Backlog.md, plus decision gates from 02 §13._

**Statuses:** `TODO` · `IN_PROGRESS` · `BLOCKED` · `DONE-V` (done, verified by tests in this repo) · `DONE-U` (done, not yet verified; see the notes)
Verify `DONE-*` items again when touching related code. Never trust this file alone.

## Milestones (doc 05)
| M | Goal | Exit criteria | Status |
|---|------|---------------|--------|
| M0 | Foundation: repo, CI/CD, design system, auth, tenancy, observability | Secure skeleton deployed; tenant isolation tests pass | DONE-V (exit criteria met in CI run 45629627704; leftovers: US-1.2 staging/prod, US-1.5 flags, US-2.2 invites) |
| M1 | Data upload: quarantine, parsing, profiling, catalog | CSV/XLSX/JSON/Parquet profiled and queryable | DONE-V (US-5.6 keyword search added; semantic search follows with M4) |
| M2 | Lakehouse: RustFS, Iceberg, Parquet, catalog, DataFusion | Versioned tables; query and snapshot tests | DONE-V (DG-1/4/5, US-6.2/6.3/6.7; CI-verified incl. Lakekeeper smoke) |
| M3 | Research query: SQL studio, query jobs, artifacts, viz | Query large datasets with quotas and cancel | DONE-V (US-6.4/6.5/6.6, SQL studio with background runs, cancel, paging, CSV, explain, history, charts) |
| M4 | AI copilot: discovery, plan, SQL gen, evidence | NL question → validated analysis | DONE-V (CI 45761195183): plan → approve → execute → verified answer with scripted model (TD-027). Real-model evaluation needs a provider key |
| M5 | Research analytics: statistics, methodology, reproducibility | Common analyses deterministic and rerunnable | DONE-V (CI 45765106076): six allow-listed analyses with diagnostics, pinned reruns reproduce the output hash, reruns on new data compared (TD-028). The copilot proposes allow-listed analyses, approved with the SQL and cited as evidence E2 (TD-035) |
| M6 | Reports: templates, evidence, export | Report traceable to data versions and artifacts | DONE-V (CI 45767330325): templates, evidence blocks, generated methods/data versions/caveats, frozen final document with SHA-256, Markdown/HTML/bundle exports (TD-029) |
| PI | **Phase I – Enhancements** (before M7): data connectors, lakehouse migration, cloud portability, AI providers, identity providers | Every P1 item DONE-V; a database import and an Iceberg registration verified end to end; at least one real-cloud reference deployment smoke-tested | TODO |
| M7 | Pilot: education research pilot | Pilot users complete real workflows | PREPARED: plan, onboarding runbook, success criteria and synthetic rehearsal data in `docs/pilot/`. **Starting needs real-cloud deployment, the pen test, real-service checks and the pilot groups (entry checklist)** |
| M8 | Institutional: SSO, collaboration, policy, packaging | Institution-ready controls and deployment | DONE (local): US-3.5, 10.1–10.6 |

## Epic 0: Project bootstrap
| ID | Item | Status | Depends | Notes |
|----|------|--------|---------|-------|
| BL-000 | Repo and state files | DONE-V | — | |
| BL-001 | Requirements captured | DONE-V | — | Specs converted to `docs/specs/*.md` |
| BL-002 | Persistent repo location | DONE-V | — | GitHub private repo (primary) + `D:\researchDataLake\platform` (TD-011) |

## Epic 1: Platform foundation (M0)
| ID | Item | Status | Depends | Notes |
|----|------|--------|---------|-------|
| US-1.1 | Monorepo with shared contracts | DONE-V | — | utoipa OpenAPI 3.1 (`/openapi.json`, committed `docs/api/openapi.json`, drift test) → openapi-typescript types → compile-time contract checks against the Zod runtime schemas; CI fails on drift |
| US-1.2 | dev/test/staging/prod environments, automated deploy | DONE | US-1.3 | Compose (dev, CI-verified with the web container); Kustomize base + staging/production overlays, validated in CI (`manifests` job); release workflow publishes api/stats/web images with SBOM and provenance; migration Job; deploy and rollback runbook `deploy/k8s/README.md` (TD-034). Applying it to a real cluster needs the user's infrastructure; images hardened, pinned and Trivy-gated (TD-046) |
| US-1.3 | CI: fmt, lint, tests, security scans, reproducible builds | DONE-V | — | `.github/workflows/ci.yml`; green on GitHub Actions (run 45618681720) |
| US-1.4 | OpenTelemetry across API and jobs | DONE | — | **API DONE-V:** OTLP/HTTP traces + metrics, W3C traceparent continuation, route-template span names, `http.server.request.duration`. **Jobs:** a `job` span (kind, tenant id, attempt) that the handler's own spans belong to; `rdl.job.duration` (kind, outcome) and `rdl.job.queue_wait` (kind), with no tenant or user labels (`tests/telemetry_jobs.rs`, mutation-checked). Per-tenant cost is reported from the usage counters (quotas), not metric labels. Database statements are client spans in the request or job trace, with parameterised SQL only (TD-069, `tests/telemetry_db.rs`) |
| US-1.5 | Config, secrets, feature flags | DONE | — | Layered config + env, secret redaction; `RDL_*_FILE` secrets (mounted Secret, External Secrets or Vault); deployment feature flags `GET /v1/features`, which the web uses to hide routes; web runtime config `/config.js` (TD-034) |
| FE-1 | Design system, accessible primitives, routing | DONE-V | — | CSS tokens (light/dark, 4 px scale, reduced motion), primitives (Button, TextField, SelectField, PageHeader, Card, Alert, EmptyState, Loading, Badge), React Router 8 shell with tenant switcher; pages: projects, project detail, audit log, not found. Checked in a real browser (light, dark, 375 px). Radix deferred until a component needs it (menus, dialogs); five switchable themes with brand colour, browser-tested (TD-047) |

## Epic 2: Identity and tenant isolation (M0)
| ID | Item | Status | Depends | Notes |
|----|------|--------|---------|-------|
| US-2.1 | Sign in and create personal workspace | DONE-V | — | `GET /v1/me` idempotent provisioning (dev HS256 tokens) |
| US-2.2 | Create org tenant and invite members | DONE-V | — | Invitations for any email, accepted on sign-in with a verified email (KI-009). Invitation emails over SMTP when configured (TD-066) |
| US-2.3 | Roles and membership enforced on every API op | DONE-V | — | `authorize()` default-deny + `scope_for`; mutation-tested |
| US-2.4 | Background jobs retain tenant/actor/project scope | DONE-V | — | Job row stores tenant/actor/project; worker rebuilds scope via `resolve_scope` at run time (revoked actors fail the job); mutation-tested |
| US-2.5 | Isolation tests: metadata, storage, search, query, cache, AI memory | DONE | — | Metadata: DONE-V (11 DB + 1 API cross-route test; forced RLS on every tenant table). Other layers: `tests/isolation.rs` (another tenant, knowing every id, reaches nothing through 49 data routes: storage results, inputs, bundles and exports, search, query and statistics by alias, reports, copilot runs and traces; no response carries the other tenant's data). No shared result cache exists. Found and fixed: rejecting a hidden copilot run answered 409, now 404 |
| ID-004 | Production OIDC: JWKS validation, key rotation, MFA via IdP | DONE-V | — | **Web DONE-V:** PKCE login via oidc-client-ts (sessionStorage, silent renew, callback, sign-out). **API DONE-V:** `auth.mode=oidc`, discovery, JWKS cache (TTL, rate-limited refresh, stale-key fallback), alg pinning per key, iss/aud/exp/nbf, `require_mfa` via amr; dev tokens refused outside dev/test. Validation against a real IdP is tracked in KI-006 |
| ID-005 | Project-level membership and permissions | DONE-V | US-3.5 | TD-030: restricted projects invisible by RLS; project roles narrow tenant roles; writes checked by trigger |

## Epic 3: Research projects
| ID | Item | Status | Depends | Notes |
|----|------|--------|---------|-------|
| US-3.1 | Create project: title, description, domain, questions, tags | DONE-V | — | API + UI. Details editable (`PUT …/projects/{p}`, migration 0038: a writing role, read-only while archived, audited with the changed fields); deletion through erasure (TD-032) |
| US-3.2 | Hypotheses, variables, methodology notes, milestones | DONE | US-3.1 | TD-041: `project_design_items` (migration 0025) with per-kind validated details; hypothesis evidence limited to the project's own runs and reports; archived and read-only rules, including deletes; audited; included in project exports; the copilot plans with hypotheses and variables as context (never sensitive columns); "Research design" card on the project page. Editing titles in place: later |
| US-3.3 | Attach datasets, analyses, reports, documents | DONE | US-4.x | Datasets, analyses, queries, copilot answers and reports live in the project; documents (PDF, Word, PNG, JPEG, Markdown) kept as uploaded and downloadable (TD-043) |
| US-3.4 | Project activity and analysis history | DONE | US-10.2 | Query, copilot and analysis histories per project; tenant audit log. TD-042: project activity feed (uploads, queries, analyses, copilot questions, reports, research design, exports; newest first, paged, with who did it; built from the project's own records so RLS and project visibility apply; reads are not activity) on the project page |
| US-3.5 | Share project with controlled permissions | DONE-V | ID-005 | Access card: restrict to members, add by workspace email, change role, remove; audited |

## Epic 4: Upload and ingestion (M1)
| ID | Item | Status | Depends |
|----|------|--------|---------|
| US-4.1 | Resumable multipart upload | DONE-V | — | Session → numbered checksummed parts (re-sendable, ≤ 16 MiB) → complete |
| US-4.2 | Validate type, size, checksum, parseability (+ malware scan) | DONE-V | — | Incl. ClamAV scan before promotion (KI-016) |
| US-4.3 | Ingest CSV, Excel, JSON, Parquet | DONE-V | — | CSV/TSV/semicolon, JSON array/object, NDJSON, Parquet, XLSX (first sheet) |
| US-4.4 | Ingestion progress, errors, retry status | DONE-V | — | API + web: resumable client upload (per-part retry, progress bar), status badges with polling, rejection reasons, file page with schema/profile |
| US-4.5 | Original file immutable | DONE-V | — | Assembled into immutable quarantine (conditional create) |
| US-4.6 | Standardized Parquet representation | DONE-V | — | Bronze zstd Parquet, normalised column names |
| US-4.7 | Ingestion manifest and provenance | DONE-V | — | `raw/files/{id}/manifest.json` (checksum, uploader, times, job, keys, schema, tool version) |
| STO-1 | RustFS integration, tenant-scoped prefixes, S3 compatibility tests | DONE-V | — | `rdl-storage`; suite green on memory, local FS and RustFS 1.0.6 (CI run 45633422040) |
| JOB-1 | Durable job/workflow state machine (Postgres-backed), idempotency keys | DONE-V | — |

## Epic 5: Profiling and catalog (M1)
| ID | Item | Status | Depends |
|----|------|--------|---------|
| US-5.1 | Rows, columns, types, nulls, duplicates, cardinality | DONE-V | — | `profile.file` job; exact distinct ≤ 100k then flagged; duplicate rows |
| US-5.2 | Numeric, categorical, temporal, text profiles | DONE-V | — | Stats + sampled quartiles/IQR outliers; top values only for non-identifier categories |
| US-5.3 | Detect identifiers, dates, units, semantic meaning | DONE | US-5.2 | Rule-based meanings with unit, confidence and evidence in every profile (TD-044) |
| US-5.4 | Suggest joins with confidence and evidence | DONE | US-5.3 | `project.suggest` job measures key overlap in the lake; coverage, cardinality, confidence (TD-044) |
| US-5.5 | Accept, reject or edit AI suggestions | DONE | US-5.4 | Accept, reject, correct, undo; audited; refresh keeps decisions; copilot sees only accepted ones (TD-044) |
| US-5.6 | Dataset search: name, tags, description, semantic | DONE | US-5.3 | Postgres full-text over title, SQL name, description, tags, column names and column meanings (role, unit; rejected ones excluded, corrections applied; TD-026, TD-044), blended with embedding similarity from the tenant's AI provider when it has an embedding model (TD-068) |

## Epic 6: Lakehouse and query (M2–M3)
| ID | Item | Status | Depends |
|----|------|--------|---------|
| US-6.1 | Raw files in tenant-scoped RustFS paths | DONE-V | — | Via `rdl-storage` `ObjectKey` (tenant/project/zone prefixes) |
| US-6.2 | Iceberg tables and catalog entries | DONE-V: `rdl-lake`, `lake.table` job, `dataset_tables`, API + web; verified through Lakekeeper in CI (TD-021) | DG-1, DG-4 |
| US-6.3 | SQL via DataFusion with controlled table access | DONE-V: `POST …/projects/{p}/query`, web Query page (TD-022) | US-6.2, DG-5 |
| US-6.4 | Preview, pagination, cancellation, explain, job status | DONE-V: background `query.run` jobs, paged Parquet results, cancel, explain, table preview, SQL studio UI (TD-024) | US-6.3 |
| US-6.5 | Tenant/project policies and resource quotas | DONE-V: `tenant_quotas` (queries/day, concurrency, row caps, memory, export switch), enforced in API and worker (TD-025) | US-6.3 |
| US-6.6 | Query metadata, result artifacts, metrics | DONE-V: `query_runs` history, result artifacts in the artifacts zone, CSV export (audited), `rdl.query.duration` (TD-024) | US-6.3 |
| US-6.7 | Schema evolution and snapshot reproducibility | DONE-V: append versions with schema evolution, version history, snapshot-pinned queries, snapshots in every query audit (TD-023). Web UI for appending/pinning follows in M3 SQL studio | US-6.2 |

## Epic 7: AI research copilot (M4)
US-7.1 NL question in project context · US-7.2 dataset/field discovery · US-7.3 analysis plan + assumptions · US-7.4 SQL plan + explanation · US-7.5 SQL policy validation · US-7.6 evidence-linked interpretation · US-7.7 limitations/missingness/uncertainty · US-7.8 inspect tool runs and rerun. **US-7.1–7.7 DONE** (TD-027: question per project; registry/profile discovery; plan with assumptions and limitations; SQL plan validated by the read-only policy with one repair; researcher approval with editable, re-validated SQL; evidence-linked claims with numeric verification; deterministic missingness limitations). **US-7.8 PARTIAL**: full trace (`/copilot/{run}/steps`) and the query run recorded in history; one-click rerun TODO. Skill registry beyond SQL is M5 (DG-2). **Statistics tools DONE** (TD-035): one allow-listed analysis per plan, checked by the same AI policy, approved with the SQL, pinned to the query snapshot, cited as E2 with numbers checked against the evidence each claim cites.

## Epic 8: Statistics and visualization (M5)
US-8.1 descriptive stats · US-8.2 correlation · US-8.3 hypothesis tests + diagnostics · US-8.4 regression · US-8.5 interactive charts with source links · US-8.6 export figures/tables · US-8.7 save code and parameters. **US-8.1–8.4 DONE** (describe; correlation with method choice and caveats; t-tests, chi-square/Fisher, ANOVA with Welch/Kruskal-Wallis/Tukey, all with assumption checks and effect sizes; OLS with VIF, heteroskedasticity, normality, independence, influence and HC3). **US-8.5 PARTIAL** (histogram, bar and scatter charts with hover, keyboard focus and a source line naming the table version; box summaries as tables; no click-through to rows yet). **US-8.6 DONE** (input CSV; result tables and SVG figures in HTML/Markdown report exports and the bundle). **US-8.7 DONE** (parameters, seed and engine versions stored; downloadable reproduction script). TD-028.

## Epic 9: Reproducibility and reports (M5–M6)
US-9.1 save run with snapshots/query/code/params · US-9.2 rerun pinned · US-9.3 rerun on newer data and compare · US-9.4 report with methodology and evidence · US-9.5 reproducibility bundle export. **US-9.1 DONE** (stats run: snapshots, SQL, params, seed, engine versions, output hash, stored input). **US-9.2 DONE** (pinned rerun; tests and smoke test assert an identical output hash). **US-9.3 DONE** (rerun on the latest version; side-by-side comparison in the UI). **US-9.4 DONE** (Report Studio, TD-029: methodology, results, figures, caveats and numbered evidence; final reports frozen). **US-9.5 DONE** (bundle.zip: report, document JSON, per-run results, inputs when exports are allowed, reproduction scripts, SQL, manifest with SHA-256 of every file). **Report PDF and sharing DONE** (TD-067: PDF/A-2b export; links for the organisation, or for anyone where the deployment allows it; revocable, expiring, audited).

## Epic 10: Governance and institutional readiness (M6–M8)
| ID | Item | Status | Depends |
|----|------|--------|---------|
| US-10.1 | Sensitivity labels, steward review | DONE-V | US-5.x | TD-031: five labels, steward/admin review with note, suggestion from column names, export blocks, AI exclusions |
| US-10.2 | Audit events: access, query, export, sharing, AI execution | DONE | — | **10.2a DONE-V** (append-only `audit_events`, tenant RLS, same transaction as each change, denied actions, request ids, cursor API). Coverage (TD-037): access (`table.preview`, `dataset_file.profile_read`, `query.run`), outcomes of background work (`query.complete`, `stats.complete`), exports (`query.export`, `stats.export`, `report.export`, `project.export`, `project.export_download`), sharing (`project_member.*`, `project.visibility`, `invitation.create`, `membership.*` incl. SSO), AI (`ai.ask`, `ai.plan`, `ai.approve`, `ai.reject`, `ai.answer`, `ai.run` failure). Non-member probes go to the security log (KI-013) |
| US-10.3 | Retention, archive, deletion, export workflows | DONE | US-6.x | TD-032: archive (read-only)/restore, title-confirmed erasure, retention sweep. TD-036: project export archive (tables, originals, full history, reports, checksummed manifest; download rules apply; archived projects exportable; audited) |
| US-10.4 | Institutional SSO and role mapping | DONE-V | ID-004 | TD-033: per-tenant group→role and verified-domain mapping applied at sign-in (join, role change, deprovision); only SSO-created memberships change; Workspace settings page |
| US-10.5 | Dedicated deployment configuration | DONE | US-1.2 | `deploy/k8s/overlays/dedicated`: own namespace, IdP, bucket, warehouse, egress CIDR, AI off by default; runbook section (TD-034) |
| US-10.6 | Tenant AI policy and model-provider configuration | DONE | M4 | Policy: on/off, example values, daily limit (M4). Provider (TD-038): named providers in the deployment (keys stay deployment secrets), tenant picks one on the settings page, each run keeps its provider, removed provider fails the run with a clear message |

## Phase I – Enhancements (before M7)
_Added 2026-11-28 (Session 6), confirmed by the product owner. Runs before the M7 pilot. **Pri:** P1 first, then P2, then P3. **Size:** S days · M 1–2 weeks · L several weeks._
Starting point: data comes in by file upload only (CSV/TSV, Excel, JSON/NDJSON, Parquet, ≤ 2 GB); storage speaks only the S3 API; AI providers are Anthropic and OpenAI-compatible; sign-in is one OIDC provider per deployment with SSO group-to-role mapping per organisation.

### I-1 · Data connectors
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-1.1 | Import from a relational database (PostgreSQL, MySQL/MariaDB, SQL Server, Oracle): read-only connection, credentials in the secrets store, pick tables or views, snapshot imported as Iceberg tables with provenance | P1 | L | DONE-V | EN-1.5 | TD-051; Oracle through the agent (TD-064, KI-045); MySQL/SQL Server CI pending (KI-038) |
| EN-1.2 | Re-import on demand or on a schedule; each refresh is a new versioned snapshot so earlier analyses still reproduce | P1 | M | DONE-V | EN-1.1 | TD-051 |
| EN-1.3 | Incremental import by key or timestamp; full change-data-capture is a stretch goal | P2 | M | DONE-V | EN-1.2 | TD-051: cursor by key or timestamp; CDC not done |
| EN-1.4 | On-premises connector agent for databases behind an institution's firewall | P2 | L | DONE-V | EN-1.1 | TD-064: `rdl-agent`, outbound HTTPS only, credentials stay inside; Oracle built in, not yet run against Oracle (KI-045) |
| EN-1.5 | Connector safety: outbound allow-list, no connections to internal addresses, per-organisation limits, audit trail of every import | P1 | S | DONE-V | — | TD-051 |
| EN-1.6 | Bulk upload command-line tool (folders, resumable, scriptable) | P3 | S | DONE-V | — | TD-061: scripts/rdl-upload.py |

### I-2 · Migrating from other lakehouses
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-2.1 | Register existing Iceberg tables from S3-compatible storage or another Iceberg REST catalog (Snowflake Open Catalog/Polaris, Unity Catalog, Glue); zero-copy or copy-in | P1 | L | DONE-V | — | TD-052: REST catalogs over S3-compatible storage, copy-in; zero-copy not built (governance, TD-052); Glue needs SigV4 (not in iceberg-rust 0.11) |
| EN-2.2 | Import Parquet and Delta Lake folders from object storage | P2 | M | DONE-V | EN-2.1 | TD-057: S3, Azure, GCS; Delta without deletion vectors / column mapping; cloud run pending (KI-043) |
| EN-2.3 | Snowflake connector: map databases and schemas to projects, import tables | P2 | L | DONE-V | EN-1.5 | TD-063: SQL API, key pair or access token; real account pending (KI-044) |
| EN-2.4 | Databricks, BigQuery and Redshift importers | P3 | L | DONE-V | EN-2.2 | TD-065: Redshift (PostgreSQL protocol), Databricks SQL API, BigQuery REST; real accounts pending (KI-046) |
| EN-2.5 | Migration assistant: plan, dry run, reconciliation report (row counts and checksums) | P2 | M | DONE-V | EN-2.1 | TD-058: per-column non-null counts instead of row checksums (types are converted on import) |

### I-3 · Cloud portability
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-3.1 | Native Azure Blob Storage / ADLS Gen2 | P1 | M | DONE-U | — | TD-053; cloud run pending (KI-040) |
| EN-3.2 | Native Google Cloud Storage | P1 | M | DONE-U | — | TD-053; cloud run pending (KI-040) |
| EN-3.3 | Cloud workload identity for storage instead of static keys (AWS IRSA, Azure Workload Identity, GCP Workload Identity) | P2 | M | DONE-U | EN-3.1, EN-3.2 | TD-053: storage uses the pod identity when no keys are set; cloud run pending (KI-040) |
| EN-3.4 | Reference deployments, each smoke-tested: AWS (EKS, RDS, S3), Azure (AKS, Azure Database, Blob), GCP (GKE, Cloud SQL, GCS), on-premises (Kubernetes, RustFS) | P1 | L | DONE-U | EN-3.1, EN-3.2 | TD-071: single-VM Terraform modules for AWS/Azure/GCP with k3s, system-identity Lakekeeper, sslip.io TLS, up.sh/down.sh, CI terraform job. Real-cloud smoke test pending (needs accounts). |
| EN-3.5 | Cloud key management (AWS KMS, Azure Key Vault, GCP KMS) for secrets and encryption keys | P2 | M | DONE-U | EN-3.4 | TD-059: connector key wrapped by AWS KMS / Key Vault / Cloud KMS; other secrets via CSI or External Secrets; real unwrap pending (KI-040) |
| EN-3.6 | Helm chart alongside the Kustomize overlays | P3 | S | DONE-U | — | TD-060: generated from the base; helm lint/template in CI (KI-034) |

### I-4 · AI model providers
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-4.1 | AWS Bedrock (Claude, Llama, Mistral, Titan) | P1 | M | DONE-U | — | TD-054: Converse API, API key or IAM role; real call pending (KI-041) |
| EN-4.2 | Google Vertex AI (Gemini, Claude on Vertex) | P2 | M | DONE-U | — | TD-056; real call pending (KI-041) |
| EN-4.3 | Azure OpenAI: deployment-based addresses, key or Entra ID sign-in | P1 | S | DONE-U | — | TD-054: key or workload identity; real call pending (KI-041) |
| EN-4.4 | Admin screen for AI providers: choose provider and model, test the connection, see usage | P2 | M | DONE-V | — | TD-056: model stays a deployment setting (keys are deployment secrets) |
| EN-4.5 | Local-model quick start (Ollama option in the local setup) for on-premises and offline use | P3 | S | DONE-U | — | TD-060: compose.ollama.yaml; not run (no Docker in the build workspace) |

### I-5 · Identity providers
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-5.1 | Tested setup guides for Microsoft Entra ID, Okta, Google Workspace, Auth0, Ping Identity, AWS Cognito, OneLogin and Keycloak (group claims, MFA, verified email), with an automated sign-in test where a test account is available | P1 | M | DONE-U | — | TD-055: `docs/identity/README.md`; real tenants pending (KI-042) |
| EN-5.2 | An identity provider per organisation; people routed to it by email domain | P1 | L | DONE-V | — | TD-055: Keycloak broker + `RDL_OIDC_IDP_DOMAINS`; tested in the web app |
| EN-5.3 | SAML 2.0 for universities (Shibboleth, ADFS, InCommon and eduGAIN federations) through Keycloak | P1 | M | DONE-U | EN-5.2 | TD-055: guide; whole federations need a SAML proxy; real IdP pending (KI-042) |
| EN-5.4 | SCIM 2.0 provisioning from Entra and Okta; removal revokes access immediately | P2 | L | DONE-V | EN-5.2 | TD-062: users only (roles from the group claim); a real Entra/Okta run pending (KI-042) |
| EN-5.5 | LDAP / Active Directory for on-premises installs through Keycloak federation | P2 | M | DONE-U | — | TD-056: guide; real directory pending (KI-042) |
| EN-5.6 | Provider-specific group handling: Entra group overage (> 200 groups), Okta group filters, Google Groups through the Directory API | P2 | S | DONE-U | EN-5.1 | TD-056: by provider configuration; no Graph/Directory API calls |

### I-6 · Carry-overs
| ID | Item | Pri | Size | Status | Depends | Notes |
|----|------|-----|------|--------|---------|-------|
| EN-6.1 | Light local setup without the virus scanner and statistics worker | P3 | S | DONE-U | — | TD-060: compose.light.yaml; config checked with docker compose, not run |
| EN-6.2 | Workspace-wide default theme set by an admin, alongside the brand colour | P3 | S | DONE-V | — | TD-060 |

## Phase A – Access management (platform, organisation, members; proposal 2026-12-20)
Decisions (user, 2026-12-20): organisations are created by platform operators (`closed` is the default in staging and production, `open` stays for dev and single-institution use, no request/approval queue); support break-glass exists only when the organisation switches it on and an owner approves each request; teams come from the IdP, are local, or both, set per organisation, one source per team.

| ID | Item | Pri | Size | Status | Notes |
|----|------|-----|------|--------|-------|
| AM-1.1 | Organisation lifecycle: status (active, suspended, pending_deletion, erased), plan, reason, 30-day deletion grace | P1 | M | DONE-V | TD-072, migration 0041 |
| AM-1.2 | Platform roles in their own table (owner, operator, auditor, support); no research-data access; bootstrap of the first owner from config | P1 | M | DONE-V | `platform_members`; mutation-checked |
| AM-1.3 | Provisioning: create organisation, plan, first-admin invitation, one call | P1 | M | DONE-V | `POST /v1/platform/tenants` |
| AM-1.4 | Platform audit log (append-only) and the same event in the organisation's own log | P1 | S | DONE-V | `GET /v1/platform/audit` |
| AM-1.5 | Creation mode `open` / `closed`, default closed in staging and production | P1 | S | DONE-V | `RDL_PLATFORM__ORG_CREATION` |
| AM-1.6 | Suspended and pending-deletion organisations are read-only for people | P1 | S | DONE-V | `tenant_suspended` 403; queries count as writes |
| AM-1.7 | Suspended organisations: stop workers claiming their jobs | P1 | S | DONE-V | KI-047 |
| AM-1.8 | Erasure after the grace period (data, keys, then `erased` + tombstone) | P1 | L | DONE-V | TD-076; encryption keys: see KI-051 |
| AM-1.9 | Email the first admin when an organisation is provisioned | P2 | S | DONE-V | TD-077 |
| AM-2.1 | Organisation owner (an admin with `is_owner`): SSO mapping, SCIM tokens, ownership, deletion request; at least one, last owner locked (TD-073) | P1 | M | DONE-V | |
| AM-2.2 | Ownership transfer: grant a second owner, then step down (no second-owner confirmation step: see GAP-A) | P1 | S | DONE-V | |
| AM-2.3 | Bulk invitations (CSV) with per-invitation expiry | P2 | S | DONE-V | |
| AM-2.4 | Grant expiry (`valid_until`) on memberships and project grants | P1 | M | DONE-V | |
| AM-2.5 | Verified domains (DNS TXT) feeding sign-in routing | P2 | M | DONE | TD-086; DNS TXT proof; unverified domains ignored at sign-in; UI in AM-6.2 |
| AM-3.1 | Teams: tables, source (`idp`/`local`), per-organisation `team_source`, one source per team | P1 | L | DONE-V | TD-074 |
| AM-3.2 | Team grants on projects, capped by organisation role | P1 | L | DONE-V | workspace-level grants not built: projects only (TD-074) |
| AM-3.3 | IdP group sync into teams (SSO claim) and SCIM Groups | P2 | M | DONE | SSO claim sync and SCIM Groups DONE-V (TD-085) |
| AM-3.4 | Delegated member management for workspace owners | P2 | M | DONE | TD-087; migration 0056; test `workspace_owners`; Access page card; 7 of 7 mutants killed |
| AM-4.1 | Plan ceilings; organisation quotas set within the plan | P1 | M | DONE-V | TD-075; null stays platform default |
| AM-4.2 | Workspace and project budgets; per-user fair share | P2 | M | DONE | TD-083; per-person share and per-project budget (workspace budgets deferred, KI-056) |
| AM-4.3 | Usage metering and 80 percent alerts | P2 | M | DONE | TD-083; `GET /usage` with 80% flag, no new storage; push alerts deferred, KI-056 |
| AM-4.4 | Layered policy (MFA, export, AI, retention) with inheritance and locks | P2 | M | DONE | TD-084; export, AI, MFA, retention; per-key inheritance; no UI yet |
| AM-5.1 | Support break-glass: per-organisation switch, request, owner approval, time-box, read-only, revocable, visible | P2 | M | DONE | TD-081; test `support_access`; UI is part of AM-6.2 |
| AM-5.2 | Access reviews (certify or remove admins, guests, project grants) | P2 | M | DONE | TD-082; test `access_reviews`; UI is part of AM-6.2 |
| AM-5.3 | Guests (external collaborators) with mandatory expiry | P2 | S | DONE-V | TD-079 |
| AM-5.4 | Offboarding: reassign owned projects and reports | P2 | M | DONE-V | TD-080; projects only (reports keep their author) |
| AM-5.5 | Audit export and sink; hash chain for tamper evidence | P2 | M | DONE-V | TD-078; export pull API done, push sink is deployment work (KI-053) |
| AM-6.1 | Platform console (organisations, lifecycle, usage, audit) | P1 | M | DONE | organisations, provisioning, lifecycle, rules, support, per-organisation usage (`/v1/platform/usage`, migration 0055) and the platform audit log, all with UI; tests in `query.rs` and `access.test.tsx`, mutation-checked |
| AM-6.2 | Organisation console additions (teams, reviews, quotas and usage, effective access) | P2 | L | DONE | Teams page, Access page (usage, fair share, MFA, reviews, support, domains), member guest/owner/expiry/offboard controls; tests `access.test.tsx`, mutation-checked |

## Decision gates (doc 02 §13): must pass before dependent work
| ID | Gate | Status |
|----|------|--------|
| DG-1 | Iceberg Rust capability matrix (write, commit, schema evolution, maintenance, catalog), version pin | DONE: passed, Iceberg-Rust 0.11 adopted (TD-018) |
| DG-2 | Python/R statistical worker contract (Arrow/Parquet) | PASSED (TD-028): Parquet in, canonical JSON out; allow-listed analyses only; child process with clean env, empty cwd, rlimits and a deadline; separate statistics-only worker image. R deferred (no R-only analysis needed yet) |
| DG-3 | RisingWave excluded from MVP unless a pilot needs it | DONE-V (decision recorded, TD-013) |
| DG-4 | Iceberg REST catalog selection | DONE: Lakekeeper 0.15.1, vended credentials proven on RustFS (TD-019) |
| DG-5 | DataFusion: Iceberg scans, tenant filters, cancellation, memory limits | DONE: per-request scoped context, read-only, memory/deadline/cancel (TD-020) |
| DG-6 | RustFS S3 compatibility: multipart, lifecycle, IAM, consistency, backup | PASS: data path (TD-017); lifecycle rules, tenant-scoped STS credentials and a backup/restore drill in CI (TD-070, `deploy/drills/storage-drill.sh`) |
| DG-7 | Multi-tenant threat model and penetration test | PARTIAL | Threat model done and extended to the access-management features (T43 to T49); standing route sweep (`route_sweep.rs`: every route, anonymous and foreign member, no leak or server error); tester brief written (`docs/security/pentest-brief.md`). **The external penetration test itself still needs a third-party tester** |
| DG-8 | AI execution safety: allow-listed tools, sandbox, SQL policy, budgets | PASSED for SQL (TD-027): the model can only propose SQL; the same 3-layer read-only policy, tenant-scoped snapshot-pinned context and limits apply; human approval before execution; token and daily budgets; tests include a prompt-injection-style unsafe proposal. Python/R sandbox is DG-2 |
