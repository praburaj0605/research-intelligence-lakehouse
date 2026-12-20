# Completed Work

## 2026-12-20: gap-analysis work (TD-087 to TD-095)
- Platform usage console, workspace owners, route sweep, pilot rehearsal, no runtime first-owner claim (S3), second-owner confirmation for owner grants (S2), recent-sign-in check on sensitive routes (S4, off by default), catalogue-driven isolation test (S7), unique operation ids (S10), per-person data export (C2 first half), accessibility scan (U1), alert rules, dashboard and runbook (R5), draft control map and processing annex (C1, C7).
- CI, run for real for the first time: found and fixed the `uuid` v4 feature (KI-062), two Terraform defects (KI-063), the engine sandbox in CI and an IPv6 loopback test (KI-064). Proof of the last two fixes waits on the running CI.


## Session 7, 2026-12-04
### Storage drill (DG-6, TD-070)
- A drill script checks lifecycle rules and versioned recovery, tenant-scoped credentials and backup/restore with checksums. It passes on RustFS in CI and can be run against any S3-compatible store before go-live.
### Small items (TD-069)
- Research design items can be renamed in place. Snowflake connections accept encrypted private keys with their passphrase (KI-044). Database statements show up as spans in request traces, without values.
### Dataset search by meaning (US-5.6, TD-068)
- With AI turned on and an embedding model configured (OpenAI-compatible, Azure OpenAI, Bedrock or Vertex), "Find datasets" also finds tables that are about the search, not only those that share its words. Only table metadata is sent, never values, restricted tables or sensitive columns. If the provider fails, search matches words as before.
### Report PDF and sharing (TD-067)
- Final reports download as PDF/A and can be shared by link with the organisation, even outside the project. Where the deployment allows it, admins and data stewards can make links for anyone, but never for reports that read sensitive or restricted tables. Links expire, can be revoked, and every view is audited. Fixed on the way: a query's table versions were missing from a report's "Data versions" section.
### Invitation emails (US-2.2, TD-066)
- Invited people get an email through any SMTP service when one is configured; once per invitation per hour at most, never after acceptance. The members page says whether an email went out.
### Project details can be edited (US-3.1)
- `PUT /v1/tenants/{t}/projects/{p}` and an "Edit details" form on the project page. The database enforces the same rules as for project content (migration 0038). Audited as `project.update` with the changed fields.

## Session 6, 2026-11-28
### CSP console warning (2026-11-29)
- Zod probed `new Function` on first use, which our `script-src 'self'` policy reports as a violation (harmless: zod catches it and parses without code generation). `src/zod-config.ts` sets `jitless` before any schema runs; a test proves no `Function` call is made. An inline-script report seen in Firefox ("sandbox eval code") comes from a browser extension: the app has no inline scripts.
### Threat model v2 and readiness review
- `docs/security/threat-model.md` covers Phase I: boundaries B9–B12, adversaries A8–A9, threats T27–T40, residual risks and pentest priorities 8–9. PRODUCTION_READINESS brought up to date. KI-039 (a) fixed: plain-http catalog storage endpoints are pinned to the checked address.
### Phase I: Databricks, BigQuery and Redshift (TD-065; EN-2.4)
- `redshift`, `databricks` and `bigquery` connections with the same imports, schedules, increments and reconciliation; BigQuery queries capped by bytes billed. Guide in `docs/connectors/README.md`.
### Phase I: on-premises connector agent (TD-064; EN-1.4)
- `rdl-agent` reads databases behind a firewall and only calls out; credentials stay in its configuration. Agents and "through an agent" connections on Workspace settings. Oracle through the agent. Guide in `docs/connectors/agent.md`.
### Phase I: Snowflake connector (TD-063; EN-2.3)
- `snowflake` connections through the SQL API (key pair or access token), full and incremental imports, reconciliation counts.
### Phase I: SCIM provisioning (TD-062; EN-5.4)
- `/api/scim/v2/Users` for Entra ID and Okta; deactivation removes access at once; tokens on Workspace settings.
### Phase I: bulk upload tool (TD-061; EN-1.6)
- `scripts/rdl-upload.py`: folders, resumable with a state file, retries, JSON output for scripts.
### Phase I: small items (TD-060; EN-3.6, EN-4.5, EN-6.1, EN-6.2)
- `compose.light.yaml` (no scanner, no statistics worker) and `compose.ollama.yaml` (local model).
- Workspace default theme next to the brand colour; personal choice wins and is stored only when made.
- Helm chart generated from the Kustomize base, checked in CI.
### Phase I: cloud key management (TD-059; EN-3.5)
- The connector key may be wrapped by AWS KMS, Azure Key Vault or Google Cloud KMS and is unwrapped at start-up with the pod identity.
### Phase I: migration assistant (TD-058; EN-2.5)
- Plan many tables at once with a dry run, then import them all; reconcile an import's row and per-column counts with its source.
### Phase I: Parquet and Delta folders (TD-057; EN-2.2)
- `s3_files`, `azure_files`, `gcs_files` connections; folders listed as `parquet.<folder>` / `delta.<folder>`; Hive partitions and Delta log replay (checkpoint plus commits) into one Parquet copy.
### Phase I: Vertex AI, AI admin screen, directories (TD-056; EN-4.2, EN-4.4, EN-5.5, EN-5.6)
- `vertex` provider (Gemini and Claude on Vertex) with Google workload identity.
- Workspace settings: test the chosen AI provider; 30-day use per provider and model.
- Guides for LDAP / Active Directory federation and provider group limits.
### Phase I: identity providers (TD-055; EN-5.1, EN-5.2, EN-5.3)
- Email-first sign-in: `RDL_OIDC_IDP_DOMAINS` routes people to their organisation's provider through Keycloak (`kc_idp_hint`).
- `docs/identity/README.md`: setup for eight workforce providers and SAML (Shibboleth, ADFS, InCommon, eduGAIN).
### Phase I: AWS Bedrock and Azure OpenAI (TD-054; EN-4.1, EN-4.3)
- `bedrock` (Converse API; API key or SigV4 with the AWS credential chain) and `azure_openai` (deployment URL; API key or Entra ID workload identity) providers, for the default and for named providers.
### Phase I: Azure and Google Cloud storage, workload identity (TD-053; EN-3.1, EN-3.2, EN-3.3)
- `azure` and `gcs` storage backends; static keys optional on all three clouds (pod identity); lake storage chosen from the table root's scheme.
- Kubernetes README: per-cloud settings and identity setup; NetworkPolicy note for database import ports.
### Phase I: tables from other Iceberg catalogs (TD-052; EN-2.1)
- `iceberg_rest` connection kind (Polaris / Snowflake Open Catalog, Unity Catalog, Lakekeeper, Nessie): list namespaces and tables, copy a table's current snapshot in, refresh on a schedule as new versions.
- Untrusted-catalog safeguards: policy-checked name resolution and IP gate on every catalog request, checked storage endpoints, vended credentials only, no local files.
- Fixed: the lake's REST catalog client had no TLS support.
### Phase I: importing from relational databases (TD-051; EN-1.1, EN-1.2, EN-1.3, EN-1.5)
- Database connections (PostgreSQL, MySQL/MariaDB, SQL Server) managed by organisation admins; passwords sealed with AES-256-GCM and never returned; connection test lists readable tables.
- Connector safety: public addresses only unless allow-listed, connect to the checked address, TLS by default, read-only sessions, statement timeout, row and size caps, per-organisation limits, audit of every connection and import.
- Project imports: whole table or new rows by a cursor column; on demand or hourly/daily/weekly; each file records its source; a full refresh is a new table version and earlier pinned analyses still read the old one.
- Web: Database connections card (Workspace settings) and Import a table card (project page).
### Organisations and members (TD-050)
- API to list members and invitations, change roles, remove members and withdraw invitations, with an organisation always keeping an admin; audited without emails.
- Web: "New organisation" from the header; Members page for admins; shared role names.
- Server image build caches dependencies (KI-037); `scripts/seed-demo-org.ps1` for a local demo organisation.

## Session 5 (cont.), 2026-11-27
### Workspace brand and local sign-in (TD-048)
- Brand colour is a workspace setting (admin-only, audited, row-level security); applied for every member; "Workspace settings" title kept.
- `compose.sso.yaml`: Keycloak username/password sign-in for the local container stack.
### Themes in the web app (TD-047)
- Ledger, Console, Atlas, Blueprint and Monolith from the mockups, each light and dark, with the brand colour; header quick switch and Settings Appearance card; saved per browser; applied before first paint; self-hosted thin fonts; Facet nav icons; square corners throughout.
- Tested in unit tests and in Chrome against the real API (all themes and modes, contrast, axe, phone width, reload parity, brand colours).
### Container hardening (TD-046)
- Production base images pinned by digest (trixie, Node 24, nginx 1.30, Rust 1.97.0); Postgres pinned in dev and CI; four dev/CI exceptions pinned by the new `pin-images` workflow (KI-035).
- API, worker and stats runtimes are distroless (`FROM scratch` + `assemble-rootfs.sh`), uid 10001, no shell or package manager; verified in a chroot including a real statistics run.
- Trivy installed from a SHA-256-verified release; CI and release fail on HIGH/CRITICAL image vulnerabilities and config findings; release keeps a CycloneDX SBOM.
- All GitHub Actions pinned by commit SHA; Dependabot for docker, compose and actions; `check-image-pins.sh` gate (mutation-tested); `kubectl debug` runbook section.
- Image builds verified only once CI runs (KI-036).
### US-5.3–5.5: column meanings, join suggestions, review (TD-044)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Meanings | `rdl-ingest/src/semantic.rs`; `semantic` in every column profile | unit tests; `tests/ingest.rs` |
| Data | `migrations/0027_data_suggestions.sql`; `rdl-db/src/suggestions.rs` | `rdl-db/tests/suggestions.rs`, mutation |
| Job | `rdl-lake/src/suggest.rs` (`project.suggest`), registered in the worker | unit tests; `rdl-api/tests/suggestions.rs` |
| API | `GET …/suggestions`, `POST …/suggestions/refresh`, `PUT /suggestions/{id}` | `rdl-api/tests/suggestions.rs` |
| Copilot | accepted joins and meanings in the plan context | `copilot.rs` test, mutation |
| Web | Data suggestions card; Meaning column in the column profile | `suggestions.test.tsx`, `files.test.tsx`, separate UI check |

### US-3.3: documents in a project (TD-043)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Detection | `rdl-ingest/src/detect.rs`: PDF, DOCX, PNG, JPEG, Markdown; `Format::is_document` | unit test |
| Data | `migrations/0026_documents.sql`: `kind`, format CHECK, ready-shape CHECK; `Db::mark_document_ready` | `tests/documents.rs` |
| Ingest | document branch: scan, promote raw, manifest, mark ready, drop quarantine copy | `tests/documents.rs` |
| API | `GET /files/{id}/download` (read access, export and sensitivity rules, audited) | `tests/documents.rs` |
| Web | Files list marks documents; file page "Download the original"; no table or profile for documents | `files.test.tsx`, mutation, separate UI check |

### US-10.6: per-tenant AI provider (TD-038), completing M8
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Config | `ai_providers` map, validation, `AiSettings::label`, `valid_provider_name` | unit test |
| Data | `migrations/0024_ai_providers.sql`; policy and run `provider` | copilot test |
| Copilot | `Copilot::alternatives`, `llm_for`; worker builds named providers | copilot test |
| API | `GET /v1/ai/providers`; policy validation | API test |
| Web | Settings → AI copilot: Model provider | `settings.test.tsx`, separate UI check |
| Runbook | dedicated deployments: named in-house provider | review |

### US-10.3: project export archive (TD-036)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Job | `rdl-reports/src/export.rs` (`project.export`); `Storage::put_file`; `Db::project_export_records`, `list_project_jobs` | `rdl-api/tests/export.rs`, mutation |
| Archived projects | `migrations/0023_export_archived.sql` | export + retention tests |
| API | `POST/GET /projects/{id}/exports`, `GET …/exports/{id}/download` | API test |
| Web | LifecycleCard: export, recent exports, download | `lifecycle.test.tsx`, separate UI check |
| Smoke | `deploy/dev/smoke_test.py` exports the archived project | CI containers job |

### Copilot statistics tools (TD-035)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data | `migrations/0022_copilot_statistics.sql` (`ai_runs.stats_run_id`, `draft`); `set_ai_draft`, `AI_INTERPRET_JOB`; `rdl-db/build.rs` rebuilds on new migrations | copilot tests |
| Workflow | `rdl-ai/src/copilot.rs`: `check_analysis`, plan proposal, execute submits a pinned stats run, `interpret` job, `finish` with E1/E2 | `rdl-ai/tests/copilot.rs` 2 new tests, mutation |
| Verification | `verify.rs`: evidence by id, `Evidence::from_result` | unit test |
| Web | CopilotPage: analysis in the plan, E2 line, link to Recent analyses | `copilot.test.tsx`, separate UI check |

### US-1.2, US-1.5, US-10.5: deployment packaging (TD-034)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Kubernetes | `deploy/k8s/base` + overlays staging, production (HPA), dedicated | kubeconform in CI `manifests` job |
| Release | `.github/workflows/release.yml` (GHCR, SBOM, provenance attestation) | workflow lint; first run on the next tag |
| Secrets | `config.rs` `file_secrets`, `Settings::load_from` | unit tests |
| Migrations | `rdl-api migrate` subcommand; migration Job | manifest validation |
| Flags | `GET /v1/features`; ProjectDetailPage hides unavailable routes | API + web tests |
| Web image | `deploy/docker/web.Dockerfile`, `web-entrypoint.sh`, `web-nginx.conf`; compose `web`; smoke test checks | dry run; CI containers job |
| Runbook | `deploy/k8s/README.md` (prerequisites, release, deploy, rollback, dedicated, erasure and backups) | review |

### US-10.4: SSO role mapping (TD-033)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data | `migrations/0021_sso_mapping.sql` (tenant_sso, memberships.source, `app_sso_configs`) | API test |
| Logic | `rdl-db/src/sso.rs` (validate, `role_for`, `groups_in`, `sso_sync`) | unit + API tests, mutation |
| API | claims kept in `AuthUser.extra_claims`; sync in `GET /v1/me`; `GET/PUT /v1/tenants/{id}/sso` (`settings.rs`) | API test |
| Web | `features/settings/SettingsPage.tsx` (AI policy, downloads and retention, SSO), nav link | `settings.test.tsx` 2 tests |

### US-10.3: archive, erasure, retention (TD-032)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data and trigger | `migrations/0020_retention.sql`; `rdl-db/src/retention.rs`; `archive_retention_days` in quotas | `rdl-api/tests/retention.rs` |
| Erasure | `rdl-lake/src/retention.rs` (`purge_project`, `project.delete` job, `sweep`); `Storage::delete_project`; worker registration + 6-hourly sweep | API test, mutation check, smoke test |
| API | `POST /projects/{id}/archive`, `/restore`, `/deletion` | API test |
| Web | `features/projects/LifecycleCard.tsx`; archived banner | `lifecycle.test.tsx` 2 tests |

### US-10.1: sensitivity labels (TD-031)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data and rules | `migrations/0019_sensitivity.sql`; `rdl-db/src/tables.rs` (`classify_table`, `strictest_label`, `suggest_sensitivity`, `export_blocked`); `Action::DatasetClassify` | `rdl-api/tests/sensitivity.rs`, authz unit test |
| AI exclusions | `crates/rdl-ai/src/policy.rs` (applied in copilot plan/execute and API approve) | unit + API test, mutation check |
| Exports | `rdl-api/src/query.rs` `sensitivity_guard` (query CSV, stats input CSV); report bundle withholding | API test |
| API | `GET/PUT /tables/{id}/classification` | API test |
| Web | `features/files/ClassificationCard.tsx`, `sensitivity.ts` | `classification.test.tsx` 2 tests |

### ID-005 / US-3.5: project-level access (TD-030)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data model and enforcement | `migrations/0018_project_members.sql` (visibility, project_members, `rdl_policy` helpers, read policies on all project rows, write trigger) | `rdl-api/tests/project_access.rs`, 2 mutation checks, existing isolation tests |
| DB | `rdl-db/src/project_members.rs`; `DbError::Forbidden`; `Project.visibility` | same |
| API | `crates/rdl-api/src/project_members.rs` (members GET/PUT/DELETE, visibility PUT) | same |
| Web | `features/projects/AccessCard.tsx` on the project page | `access.test.tsx` 2 tests |

## Session 5, 2026-11-26
### M6: Report Studio (TD-029)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Data model | `migrations/0017_reports.sql`, `rdl-db/src/reports.rs` (audited create/update/finalize) | API test |
| Resolution and rendering | `crates/rdl-reports` (`lib.rs`: blocks, templates, resolve, bundle; `render.rs`: Markdown, HTML with SVG) | unit tests + API test |
| API | `crates/rdl-api/src/reports.rs` | `rdl-api/tests/reports.rs` |
| Web | `features/reports/ReportsPage.tsx`, `ReportEditorPage.tsx`; project link | `reports.test.tsx` 2 tests |
| Smoke | report citing the background query and the statistical run, finalized, bundle exported | CI containers job |

### M5: reproducible statistics (TD-028, DG-2)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Engine | `services/stats` (`rdl_stats.analyses`: describe, correlation, ttest, chisquare, anova, regression; `__main__`: contract, limits, canonical JSON); `requirements.lock` | `tests/test_analyses.py` (R/Anscombe/Fisher references), `tests/test_cli.py` |
| Runner and job | `crates/rdl-stats`: `input_columns`, `input_sql` (quoted identifiers), `run_engine` (clean env, empty cwd, deadline, output cap), `stats.run` job, `output_hash`, `reproduction_script` | `crates/rdl-stats/tests/stats.rs`, unit tests, 2 mutation checks |
| Data model | `migrations/0016_stats_runs.sql`, `rdl-db/src/stats_runs.rs` (audited `stats.run`) | through the crate and API tests |
| API | `crates/rdl-api/src/stats.rs`: create, list, get, rerun (pinned/latest), code, input.csv (export policy, audited `stats.export`); OpenAPI | `rdl-api/tests/stats.rs` |
| Deployment | `api.Dockerfile` targets `api` and `stats`; compose `stats-worker` (statistics-only, read-only root, mem/cpu limits); smoke test (correlation + pinned rerun hash); CI engine tests + pip-audit | CI pending |
| Web | `features/analyze/AnalyzePage.tsx`, `FigureChart.tsx`; project page link | `analyze.test.tsx` 3 tests |

### M4: AI research copilot (TD-027)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Providers | `crates/rdl-ai/src/provider.rs`: Anthropic, OpenAI-compatible, Scripted; `AiSettings` (default disabled, keys redacted) | unit tests; worker logs which provider is active |
| Copilot jobs | `crates/rdl-ai/src/copilot.rs`: `copilot.plan`, `copilot.execute`; context from registry/profiles; fenced data; SQL validation + one repair; evidence E1; missingness limitations; trace steps | `crates/rdl-ai/tests/copilot.rs` 4 tests, mutation-checked |
| Claim verification | `crates/rdl-ai/src/verify.rs` | unit tests (rounding, percentages, numbers from the question, unknown evidence) |
| Data model | `migrations/0015_ai_copilot.sql` (tenant_ai_policy, ai_runs, ai_steps; RLS), `rdl-db/src/ai.rs` | through the crate and API tests |
| API | `crates/rdl-api/src/ai.rs`: policy GET/PUT, ask, list, get, steps, approve (re-validates edited SQL), reject; OpenAPI | `rdl-api/tests/ai.rs` |
| Worker | `rdl-worker` registers the copilot when `RDL_AI__PROVIDER` is set | build + config tests |
| Web | `features/copilot/CopilotPage.tsx` (policy notice, question, plan review with editable SQL, approve/reject, checked claims, evidence, trace, history); link on the project page | `copilot.test.tsx` 2 tests |

## Session 4, 2026-11-25
### US-6.2: silver Iceberg tables
| Item | Implementation | Verified by |
|------|----------------|-------------|
| Lake crate | `crates/rdl-lake` (`config.rs`, `types.rs`, `lib.rs`, `job.rs`) | `tests/lake.rs` 5 (type mapping incl. u64/dictionary/ns-tz/list/null, tenant location, idempotency, isolation, empty and bad input) + unit test (every mapped type accepted by Iceberg); mutations: idempotency guard and tenant location removed both fail |
| Job | `lake.table` registered by `rdl-worker` when `RDL_LAKE__CATALOG` is set; `rdl_ingest::register_with(IngestOptions { tables })` | `tests/job.rs` 5: upload → ingest → profile → table, no double append on re-run, per-tenant, rejected file gets no table job |
| Registry | `migrations/0009_dataset_tables.sql`, `rdl-db/src/tables.rs` | `rdl-db/tests/tables.rs` 2; mutation (ready-file check removed) fails |
| API | `GET …/files/{f}/table`, `GET …/projects/{p}/tables`; OpenAPI regenerated | `rdl-api/tests/uploads.rs` (members only, no location, snapshot id as string); config tests (env parsing, production requires rest, credential redacted) |
| Web | `FileDetailPage` "Lakehouse table" card; schema, client, contract check | 2 Vitest tests (renders a > 2^53 snapshot id exactly; hidden when not ready) |
| Stack | Lakekeeper migrate/serve/init in `deploy/dev/compose.yaml`; smoke test checks table, location prefix and catalog snapshot | CI containers job |
| KI-022 | `rdl-lake/tests/rest.rs` | CI: A's credentials denied on B's table (read and write) and outside the table |

### DG-1: Iceberg-Rust capability matrix (passed)
| Item | Implementation | Verified by |
|------|----------------|-------------|
| DG-1 | `spikes/dg1-iceberg` (standalone workspace, pinned iceberg 0.11.0 crates): C1 namespaces, C2 DataFusion INSERT/SELECT, C3 time travel, C4 schema evolution, C5 partitioning + pruning, C6 snapshot expiry, C7 concurrent appends, C8 catalog persistence, C9 stale-base rebase | 9/9 locally on the memory catalog and on the SQL catalog (Postgres 16); 2 mutation checks fail as expected; `.github/workflows/dg1-spike.yml` adds S3 (RustFS) |
| DG-4 | REST mode in `tests/capabilities.rs` (`DG1_REST_URI`, `DG1_REST_VENDED`); Lakekeeper 0.15.1 in `dg1-spike.yml` with two warehouses (static keys / STS) | CI run 45727396689: 9/9 with client keys, 9/9 with vended credentials only; mixed-credentials failure reproduced; vended config keys recorded |
| DG-5 | `tests/dg5_query_controls.rs`: d01 tenant-scoped context, d02 read-only (10 statements), d03 memory limit, d04 deadline, d05 cancellation, d06 snapshot-pinned reads | 6/6 locally and in CI; mutation checks: whole-catalog registration (d01 read tenant B's row), SQL options off (d02), unbounded pool (d03) |
| Decisions | TD-019 (Lakekeeper), TD-020 (query path); KI-020 downgraded, KI-021/022/023 added | — |
| Decision | TD-018 (adopt Iceberg-Rust in an isolated `rdl-lake` crate), KI-019 (two Arrow versions), KI-020 (catalog bootstrap race) | Resolve-only check that iceberg 0.11 and the product's sqlx 0.9 and Arrow 60 coexist |

## Session 1, 2026-11-25
### Bootstrap (BL-000, BL-001, BL-002)
- Created the repo and the 9 state files. Converted the 6 spec .docx files to `docs/specs/*.md` with pandoc.
- Repo moved to `D:\researchDataLake\platform`. Cloud workspace syncs through a git bundle (TD-011).

### M0 foundation
| Item | Implementation | Verified by |
|------|----------------|-------------|
| US-1.1 (partial) | Cargo workspace `Cargo.toml`; crates `rdl-core`, `rdl-db`, `rdl-api`; `apps/web` | Build + all tests |
| US-1.3 | `.github/workflows/ci.yml` (fmt, clippy -D warnings, tests with Postgres service, cargo-audit; web lint, typecheck, test, build, pnpm audit) | GitHub Actions run 45618681720: green |
| US-1.4 (partial) | `tower-http` TraceLayer, x-request-id set and propagated, optional JSON logs | Smoke test: request id header present |
| US-1.5 (partial) | `crates/rdl-api/src/config.rs`: defaults < `config/api.toml` < `RDL_*` env; secret min length; Debug redaction | `config::tests::loads_from_rdl_env_vars_and_rejects_short_secrets` |
| RBAC | `crates/rdl-core/src/authz.rs`: 9 roles from doc 04, default-deny `authorize()`, platform admin has no implicit data access | 5 unit tests |
| Tenancy schema | `crates/rdl-db/migrations/0001_tenancy.sql`: users, tenants, memberships, workspaces, projects; FORCE'd RLS; composite FK (tenant_id, workspace_id) | 11 isolation tests; RLS mutation test (3 fail with RLS off) |
| US-2.1 | `Db::ensure_personal_tenant`, `GET /v1/me` (idempotent, race-safe) | DB + API tests |
| US-2.2 (partial) | `POST /v1/tenants`, `POST /v1/tenants/{id}/members` (existing users by email) | DB + API tests |
| US-2.3 | `routes.rs::scope_for`: server-side membership resolution then `authorize`; non-members get 404 | API role tests; authz mutation test (fails with check removed) |
| US-2.5 (metadata) | `crates/rdl-db/tests/tenant_isolation.rs`, `crates/rdl-api/tests/api.rs::tenant_a_cannot_reach_tenant_b_through_any_route` | Passing |
| RLS guard | `Db::assert_rls_enforced`: API refuses to start as superuser or BYPASSRLS; separate migration owner URL | Test + smoke test |
| US-3.1 | Project create, list and get API; `apps/web` ProjectsPage with create form | API + Vitest component tests |
| Dev tooling | `dev-token` bin (needs `RDL_ENV=dev`), `deploy/dev/compose.yaml`, `deploy/docker/api.Dockerfile`, `.env.example`, README | dev-token: run. Compose/Docker: **not run** (KI-003) |

### Bugs found and fixed this session
- Config ignored `RDL_AUTH__*` variables (wrong prefix separator). Fixed and covered by a test.
- Dev compose connected the API as the `postgres` superuser, which bypasses RLS. Fixed with a dedicated `rdl_api` role and a startup guard.

### GitHub (KI-005)
- Pushed to private repo `praburaj0605/research-intelligence-lakehouse`; first CI run green.
- CI: checkout and setup-node moved to v5; prebuilt cargo-audit.
- State files switched to GitHub as the primary remote (TD-011 revised).

## Session 2, 2026-11-25
### US-10.2a: audit foundation (DONE-V)
- `crates/rdl-db/migrations/0002_audit.sql`: `audit_events` (append-only; UPDATE/DELETE/TRUNCATE rejected by trigger for every role; `rdl_app` has SELECT/INSERT only; forced tenant RLS; 4 KB metadata cap; request_id from the `app.request_id` GUC).
- `crates/rdl-db/src/audit.rs`: `AuditEvent`, `record()` in the caller's transaction, `Db::record_audit`, `Db::list_audit` (keyset pagination), task-local request id (`with_request_id`).
- Events: `tenant.provision`, `tenant.create`, `membership.add` (role only), `workspace.create`, `project.create` (ids only, never titles), plus `<action>` with outcome `denied` for role failures.
- API: `request_id_scope` middleware; `scope_for` records denials; `GET /v1/tenants/{id}/audit?limit&before` (tenant_admin, auditor).
- `rdl-core`: `Action::as_str()`.
- Tests: `crates/rdl-db/tests/audit.rs` (6), plus 2 API tests. Mutation: removing the trigger fails `audit_is_append_only_even_for_the_owner`.

### ID-004 (API part): OIDC/JWKS authentication (DONE-V)
- `crates/rdl-api/src/config.rs`: `RDL_ENV` (dev/test/staging/production), `auth.mode` (dev_hs256 | oidc), algorithms, require_mfa, leeway, JWKS ttl and min-refresh; `validate()` fails closed (dev tokens only in dev/test; https and asymmetric algorithms in staging/prod; no HS secret in prod).
- `crates/rdl-api/src/auth/mod.rs`: `Authenticator` built once at startup (`AppState::new`), OIDC verify with alg allow-list + per-key alg pinning + kid required, iss/aud/exp/nbf, `amr`-based MFA (`403 mfa_required`); `mint_dev_token` shared by `dev-token` and tests.
- `crates/rdl-api/src/auth/jwks.rs`: discovery with issuer check, 256 KB response cap, no redirects, 5 s/10 s timeouts, TTL cache, single-flight refresh, unknown-kid refresh rate-limited, stale keys kept while the IdP is down, only `sig` keys with asymmetric algorithms.
- Tests: `crates/rdl-api/tests/oidc.rs` (8, in-process mock IdP, keys generated per run with openssl, none committed) and 3 config unit tests; `tests/common/mod.rs` shared helpers. Mutation: removing the refresh rate limit fails `unknown_kid_spam_is_rate_limited`.

### ID-004 (web part): OIDC sign-in (DONE-V)
- `apps/web/src/auth/config.ts`: OIDC when `VITE_OIDC_AUTHORITY` and `VITE_OIDC_CLIENT_ID` are set, otherwise the dev token form.
- `apps/web/src/auth/oidc.ts`: oidc-client-ts `UserManager`, authorization code + PKCE, sessionStorage store, silent renew; `SessionManager` interface for tests.
- `apps/web/src/auth/AuthGate.tsx`: `OidcGate` (callback handling + URL cleanup, session restore, expired session counts as signed out, error state) and `DevGate` (with sign-out).
- `apps/web/src/test/setup.ts`: Testing Library cleanup (Vitest globals are off; tests leaked DOM between cases).
- Tests: `apps/web/src/auth/auth.test.tsx` (6).

### US-1.4 (API part): OpenTelemetry (DONE-V)
- `crates/rdl-api/src/telemetry.rs`: `init()` (fmt/JSON logs + optional OTLP/HTTP trace and metric exporters, W3C propagator, guard flushes on shutdown), `make_span` (parent from `traceparent`, `otel.name = "METHOD /route/{template}"`, no raw ids or query strings), `record_metrics` (route_layer; method/route/status only, no tenant or user ids).
- `config.rs`: `otel_enabled`. `main.rs` uses `telemetry::init`.
- Test: `crates/rdl-api/tests/telemetry.rs` (in-memory exporters: trace continued, route template, no raw ids, histogram recorded). Smoke test: OTLP enabled with no collector, API still serves 200.

### US-1.1: shared API contract (DONE-V)
- `crates/rdl-api/src/routes.rs`: `#[utoipa::path]` on every handler, `ApiDoc` (bearer security scheme; `/readyz` marked public), `GET /openapi.json`.
- `crates/rdl-api/src/error.rs`: typed `ErrorBody`/`ErrorDetail` (same JSON as before).
- `crates/rdl-db`: `openapi` feature derives `ToSchema` on models; `TenantKind` enum documents the CHECK-constrained column.
- `docs/api/openapi.json`: committed contract. `crates/rdl-api/tests/openapi.rs` (3): drift check (`UPDATE_OPENAPI=1` regenerates), all routes documented and secured, served without auth.
- `tools/api-codegen`: openapi-typescript with its own TypeScript 5 (TS 7 has no compiler API; TD-015). `apps/web/src/api/generated/openapi.ts` + `src/api/contract.ts` type-level checks (mutation-tested: changing a server field type fails `pnpm typecheck`).
- CI web job regenerates the types and fails on `git diff`.

### FE-1: design system and routing (DONE-V)
- `apps/web/src/design-system/{tokens.css,components.css,components.tsx}`.
- `apps/web/src/app/{router.tsx,AppShell.tsx,tenant.tsx,tenant-context.ts}`: routes `/projects`, `/projects/:projectId`, `/audit`, 404; tenant switcher (UI preference only; the server re-checks membership).
- Pages: `features/projects/{ProjectsPage,ProjectDetailPage}.tsx`, `features/audit/AuditPage.tsx` (cursor paging, 403 explanation). Sign-in screens styled.
- API client: `getProject`, `listAudit`; Zod `AuditRecord`/`AuditPage` with contract checks. These caught 3 real spec inaccuracies (outcome enum, required nullable fields, metadata type), fixed in the Rust spec.
- Tests: `src/app/app.test.tsx` (8), shared `src/test/fakeApi.ts`; 17 web tests total.
- Browser check: real API + Vite + Chrome; screenshots light, dark and 375 px; no console errors, no horizontal overflow.

### Bug found by the browser check: personal tenant provisioning was not audited
- `ensure_personal_tenant` was missing its `tenant.provision` audit record (an edit in US-10.2a silently didn't apply). Fixed in `crates/rdl-db/src/repo.rs`, with regression test `personal_tenant_provisioning_is_audited_exactly_once`, which fails without the fix.

### KI-003 / KI-004: deployable stack verified in CI; M0 exit criteria met
- `.github/workflows/ci.yml` `containers` job: lists published RustFS tags, `docker compose up --build`, runs `deploy/dev/smoke_test.py` (stdlib only: readiness, 401, provisioning, project create/read, audit trail, cross-user 404, OpenAPI, RustFS reachable), logs on failure, teardown.
- First run found RustFS crashing with "File access denied" on a root-owned bind mount. Fixed with named volumes. RustFS pinned to 1.0.6 by digest.
- Compose API service now sets `RDL_ENV=dev` and `RDL_AUTH__MODE=dev_hs256` explicitly.

### JOB-1 + US-2.4: durable jobs with retained tenant scope (DONE-V)
- `crates/rdl-db/migrations/0003_jobs.sql`: `jobs` table (idempotency key unique per tenant, status machine, attempts/max, run_after, lease owner/expiry, cancel flag, progress, bounded payload/result/error); composite FK to the tenant's own project (adds `UNIQUE (tenant_id, id)` on projects); forced tenant RLS plus `rdl_worker` policy (cross-tenant **queue** access only); CHECK that `running` ⇔ lease set.
- `crates/rdl-db/src/jobs.rs`: idempotent `enqueue_job` (audited once), `get_job`, `list_jobs`, `cancel_job` (queued → cancelled; running → flagged; idempotent; audited); worker ops `claim_job` (`FOR UPDATE SKIP LOCKED`, lease), `heartbeat_job` (returns cancel flag), `complete_job`, `mark_job_cancelled`, `fail_job` (backoff 5 s·2ⁿ capped at 10 min; terminal failures audited in the job's tenant), `recover_expired_leases`. All worker writes fenced by `lease_owner` (`DbError::LeaseLost`).
- `crates/rdl-jobs`: `Worker` (handler registry, `run_once`/`run`, re-resolves the actor's membership before running, heartbeat with progress, abort on cancel, panic → retry), `JobContext`, `JobError::{retryable, permanent}`.
- API: `GET /v1/tenants/{id}/jobs`, `GET …/jobs/{job_id}`, `POST …/jobs/{job_id}/cancel` (owner, or `JobCancelAny` for tenant_admin/workspace_owner). Payload and lease internals are not serialized.
- RBAC: `Action::JobRead`, `Action::JobCancelAny`.
- Tests: `crates/rdl-jobs/tests/jobs.rs` (11: idempotency, scope propagation, backoff, permanent and exhausted failure, 4 concurrent workers × 30 jobs with no duplicates, lease expiry + fencing, queued and running cancellation, revoked actor, tenant isolation incl. worker role can't read tenant data, panic + progress), 1 API test, 1 RBAC unit test. Mutation-tested: fencing and actor re-validation.

### STO-1 + DG-6 (data path): tenant-scoped object storage (DONE-V)
- `crates/rdl-storage/src/lib.rs`: `Zone` (quarantine, raw, bronze, silver, gold, features, documents, artifacts), `ObjectKey::new(scope, project, zone, name)` with segment validation (no traversal, hidden, empty or non-ASCII segments; ≤ 8 segments), `sanitize_file_name`, `Storage::{memory, local, s3}`, `put` (conditional create in immutable zones), `put_stream` (8 MiB multipart parts, SHA-256 while streaming, size limit, abort on error), `get`, `get_stream`, `get_range`, `head`, `exists`, `delete` (idempotent), scoped `list`. `S3Config` Debug redacts credentials.
- Tests: 4 unit tests + `tests/compat.rs` suite on memory, local FS, and RustFS in CI (`RDL_REQUIRE_S3=1` prevents silent skips).
- CI rust job starts RustFS 1.0.6 by digest and creates the bucket with the AWS CLI.

### US-4.1 / 4.5 (+ part of 4.2, 4.7): resumable uploads (DONE-V)
- `crates/rdl-db/migrations/0004_uploads_datasets.sql`: `upload_sessions`, `upload_parts`, `dataset_files` (forced tenant RLS, composite FKs to the tenant's own project, sanitised `file_name` CHECK).
- `crates/rdl-db/src/uploads.rs`: session create/open (open, unexpired), part upsert (re-send replaces), atomic `complete_upload` (close session + dataset_file + `ingest.file` job keyed `upload:{id}` + 2 audit events), abort, file list/get, worker-side `mark_file_{processing,rejected,ready}` (audited).
- `crates/rdl-api/src/uploads.rs`: `POST …/projects/{p}/uploads`, `PUT …/uploads/{u}/parts/{n}` (own 16 MiB limit; axum's 2 MB extractor default disabled, caught by test), `POST …/complete` (streams parts in order into quarantine with SHA-256 + exact size check, deletes staging parts), `DELETE …/uploads/{u}`, file list/get. Sessions are private to their creator. Storage keys are never serialised.
- `rdl-storage`: `Zone::Staging` (mutable temp parts).
- Config: `storage.*` (memory/local/s3, max_upload_bytes); staging/production require S3 over https.
- Tests: `crates/rdl-api/tests/uploads.rs` (3).
- Build hygiene: dev profile `debug = "line-tables-only"`, deps without debug info (target 24 GB → 1.3 GB); the test harness drops test databases older than 1 h.

### US-4.2 / 4.3 / 4.6 / 4.7: ingestion job + worker (DONE-V; malware scan open)
- `crates/rdl-ingest/src/detect.rs`: magic bytes (Parquet PAR1…PAR1, ZIP→XLSX only), text sniffing (BOM, NUL → binary, UTF-8 incl. a truncated last char, JSON vs NDJSON, `,` `;` tab delimiters), extension cross-check.
- `crates/rdl-ingest/src/convert.rs`: streaming Arrow → zstd Parquet for CSV (BOM skipped), NDJSON, JSON array/object (≤ 256 MiB, rewritten as NDJSON), Parquet (re-encoded), XLSX (first sheet via calamine → CSV); column-name normalisation (blank → `column_N`, case-insensitive dedupe → `_2`); ≤ 2000 columns; ≥ 1 row; error messages never contain cell values.
- `crates/rdl-ingest/src/lib.rs`: `ingest.file` handler: spool to temp + SHA-256 re-check → detect → convert (blocking pool) → bronze `files/{id}/data.parquet` → raw original (immutable; verified on re-run) + `manifest.json` → `mark_file_ready`. Validation failures make the job *succeed* with `status: rejected` (no retries); infrastructure errors retry. Idempotent.
- `crates/rdl-api/src/bin/rdl-worker.rs`: worker process (shared config, RLS guard, graceful shutdown).
- Dev stack: `worker` service (`rdl_ingest` role in rdl_app + rdl_worker), `rustfs-init` bucket creation, API and worker on S3 (RustFS). Smoke test uploads a CSV and waits for `ready`.
- Tests: 2 detection unit tests + `crates/rdl-ingest/tests/ingest.rs` (4: CSV end to end; JSON/NDJSON/Parquet/XLSX; 7 rejection cases with no value leakage; integrity failure + idempotent re-run). Local API + worker processes passed the full smoke test.

## Session 3, 2026-11-25: all 9 open known issues fixed
| Issue | Change | Verified by |
|---|---|---|
| KI-016 (High) | `crates/rdl-ingest/src/scan.rs` clamd INSTREAM scanner, `DisabledScanner` (dev/test only); scan after checksum, before promotion; infected → rejected + `dataset_file.malware` audit (signature only); scanner error → retry; config `scanner.*`, required in staging/prod; compose `clamav` service | 2 ingest tests with a fake clamd; CI smoke test: EICAR rejected by real ClamAV |
| KI-008 | `crates/rdl-api/src/auth/user_cache.rs` | `user_row_is_not_rewritten_on_every_request` |
| KI-009 + US-2.2 | `0005_invitations.sql` (invitee RLS policy on `app.user_email`), `invite_member`, `accept_invitations`; accepted in `/v1/me` and lazily in `scope_for`; `email_verified` claim; only verified emails stored | DB + API + OIDC tests; mutation: removing the verified check fails `invitations_need_a_verified_email_from_the_identity_provider` |
| — (bug found) | Unverified emails went into the unique `users.email`, so anyone could squat an address and lock out its owner (409) | Same OIDC test |
| KI-013 | `0006_security_events.sql`, `Db::record_security_event`, called for non-member probes | DB + API tests (reader role can read, API role cannot) |
| KI-017 | `0007_upload_expiry.sql` (worker SELECT/UPDATE policies), `find_expired_uploads`, `mark_upload_expired`, `rdl_ingest::maintenance::expire_uploads`, 15-min task in `rdl-worker` | Cross-tenant expiry test |
| KI-018 | Ingest deletes the quarantine copy after promotion | Ingest tests (ready → quarantine empty; rejected stay) |
| KI-014 | Lazy routes + lazy oidc-client-ts | Build: main chunk 518 → 445 kB |
| KI-012 | Corepack instead of `pnpm/action-setup` | CI run without annotations |
| KI-006 | `deploy/dev/keycloak/{realm-rdl.json,oidc_check.py}` + CI step | CI run 45649353532: 10/10 checks |

### US-5.1 / 5.2: dataset profiling (DONE-V)
- `crates/rdl-db/migrations/0008_profiles.sql`, `crates/rdl-db/src/profiles.rs` (`save_profile` with auto-incrementing version + audit, `latest_profile`).
- `crates/rdl-ingest/src/profile.rs`: streaming profiler (Arrow row encoding for distinct/duplicate hashing, Welford mean/stddev, fixed-seed reservoir sample of 10k for quartiles and IQR outliers, text lengths/blanks, booleans, temporal range, top-10 values only for ≤ 50-distinct non-identifier columns; identifier = unique ratio > 0.9 with ≥ 10 values).
- `profile.file` job: queued by ingest (key `profile:{file_id}`, also re-queued by an idempotent ingest re-run), spools bronze Parquet, profiles on the blocking pool.
- API `GET /v1/tenants/{t}/files/{id}/profile`; contract + web types regenerated.
- Tests: 4 ingest tests (exact stats on a hand-checked fixture; identifier privacy; 150k rows with capped distinct and sampled median; versioning + tenant isolation), 1 API test; mutation: exposing identifier values fails the privacy test. CI smoke test checks profiling in the compose stack (run 45655691497).

### US-4.4 (web): uploads, file status and profiles (DONE-V)
- `apps/web/src/features/files/upload.ts`: client-side resumable upload (8 MiB parts by default, exponential retry per part, progress callback, abort signal).
- `FilesSection.tsx` on the project page: upload control (accessible label + file input), progress bar, file table with status badges (Scanning/Processing/Ready/Rejected/Failed), polling every 2 s while any file is not terminal.
- `FileDetailPage.tsx` (`/projects/:projectId/files/:fileId`): status, rows/columns, SHA-256, rejection reason, column profile table (type, missing %, distinct, summary, identifier badge).
- API client methods + Zod schemas + contract checks (caught the untyped `DatasetFile.status`, fixed in the Rust spec with a status enum).
- Tests: `src/features/files/files.test.tsx` (6); 23 web tests total.
- Browser check: real API + worker + Vite + Chrome; uploaded a 500-row CSV through the UI, saw Scanning → Ready and the profile; light, dark and 375 px; no console errors, no page overflow. Fixed two visual issues (table border, status label case).

- 2026-12-20: AM-1 platform admin, AM-1.7 worker suspension, AM-2 owners/expiry/bulk, AM-3 teams, AM-4.1 plan ceilings.

## 2026-12-20 AM-6.1/6.2 web
Access page, platform rules and support-request cards, and member guest/owner/expiry/offboard controls. operation_ids made unique; OpenAPI and TS types regenerated.

## 2026-12-20 AM-3.4 and AM-6.1 finished
Workspace owners (TD-087) and the platform usage and audit views.
