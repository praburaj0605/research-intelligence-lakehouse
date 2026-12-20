# Multi-tenant threat model (DG-7)

_Version 2, 2026-11-28. Version 1 (2026-11-27) reviewed the system at commit 098145a, against doc 04 §11 and §12. Version 2 adds the Phase I boundaries: outbound connections to databases, catalogs, warehouses and storage folders; the on-premises agent; SCIM provisioning; organisations' identity providers through Keycloak; cloud AI providers; and cloud key management (TD-051 to TD-065)._

This document lists, for each trust boundary:
- what an attacker can reach;
- what stops them;
- which test proves the control;
- what risk remains.

It is the input to the external penetration test, which is still required before institutional production (doc 04 §12). Review it again for any change that adds a boundary, a data store or a new kind of job.

## 1. Assets

| Asset | Where it lives | Why it matters |
|---|---|---|
| **Research data.** Uploaded originals, Iceberg tables, query results, exports | Object storage (raw, artifacts and lake zones under `tenants/<t>/projects/<p>/`), Lakekeeper metadata | The data may hold personal or restricted data about research participants |
| **Tenant metadata.** Projects, members, labels, history, reports, copilot runs | PostgreSQL, under forced row-level security | It shows who studies what. Reports and answers quote the data |
| **Audit and security logs** | `audit_events` (per tenant, append-only) and `security_events` (platform, write-only for the app) | Evidence for institutions and for incident response |
| **Credentials** | Database URLs, S3 keys, the catalog credential, AI provider keys, OIDC configuration: files mounted from `rdl-secrets` | Any one of them gives broad access |
| **Connection secrets.** Database, warehouse and storage passwords, private keys, tokens and service account keys | `data_connections`, sealed with AES-256-GCM under the connector key. The key is a mounted file or a KMS-wrapped reference (TD-059) | Each opens an organisation's own systems, often outside this platform |
| **Integration tokens.** Agent tokens and SCIM tokens | SHA-256 hashes only (`connection_agents`, `scim_tokens`); the token itself is shown once | An agent token can feed data into imports; a SCIM token can invite and remove people |
| **Integrity of results** | Snapshot pins, SHA-256 of SQL, outputs and archives, frozen reports, reproduction scripts | Research conclusions depend on it |

## 2. Trust boundaries

```
 Browser ──B1──▶ web (nginx: CSP, /api proxy) ──B2──▶ API ──B3──▶ PostgreSQL (RLS)
                                                    │  └──B4──▶ object storage / Lakekeeper
 IdP (OIDC) ──B5── tokens verified by API (JWKS)     │
                                                    ▼
                              jobs table ──▶ general worker ──B6──▶ AI provider(s)
                                         └─▶ statistics worker ──B7──▶ Python engine (child)
 Uploaded files ──B8──▶ ClamAV + parsers (ingestion)

 API / worker ──B9──▶ external sources: databases, Iceberg catalogs, warehouse APIs, storage folders
 On-premises agent (inside an institution) ──B10──▶ API /agent/v1 (agent token; outbound from the agent only)
 Organisation's IdP ──B11──▶ API /scim/v2 (SCIM token)    IdPs ──▶ Keycloak broker ──B5──▶ API
 API / worker ──B12──▶ cloud KMS (at start-up), Bedrock / Azure OpenAI / Vertex AI (copilot)
```

- **B1, the browser and web container.** The web container serves a static single-page app. Its CSP and security headers are written by `web-entrypoint.sh`. It holds no secrets.
- **B2, the API (authentication and authorization).** Every request carries an OIDC bearer token. The tenant scope is resolved from memberships and is never taken from the client. Role actions are checked in `rdl-core`.
- **B3, the database.** The application roles have `NOBYPASSRLS`. Each transaction sets `app_tenant_id()` and `app_user_id()`. Policy helpers are SECURITY DEFINER functions owned by the NOLOGIN role `rdl_policy`. A trigger enforces project visibility, write and archive rules.
- **B4, storage and the lake.** Object keys are built only from a scope (`ObjectKey::new`); tenant and project prefixes are never taken from input. The lake is read through Lakekeeper with vended credentials. Queries are read-only (DataFusion `SQLOptions`), and every table reference is resolved against the project's registered tables.
- **B5, identity.** Issuer, audience, algorithms and the JWKS are pinned in the configuration. HS256 is refused outside dev and test. MFA can be required through `amr`. SSO role mapping changes only `source = 'sso'` memberships and never removes the last admin.
- **B6, the AI providers.** The model sees schemas, aggregate profiles and (if the policy allows) example values from tables it may see. Restricted tables and sensitive columns are never sent. The model proposes SQL and analysis specifications only. A person approves them before anything runs, and the platform checks them again before execution.
- **B7, the statistics engine.** The engine runs as `python -I -m rdl_stats` with:
  - a clean environment and an empty working directory;
  - resource limits and a wall-clock timeout;
  - an allow-list of analyses;
  - input given as data, not code.

  It runs on a dedicated worker with no ingress and narrowed egress.
- **B8, uploads.** Uploads go through quarantine, a size check and a SHA-256 check, a ClamAV scan (required in production), and type-checked parsers. Only then are they promoted to the raw zone.

- **B9, outbound connections (TD-051, TD-052, TD-057, TD-063, TD-065).** Organisation admins add connections; the platform then connects out. Before connecting, every host name is resolved and each address must be public, unless the operator allows the network (`ALLOWED_NETWORKS`, and optionally `ALLOWED_HOSTS`). The connection goes to the checked address, no redirects are followed, and TLS is required in production. Sessions are read-only, with time, row and byte limits. Everything a source returns (catalog configuration, storage endpoints, result links, rows) is untrusted.
- **B10, the on-premises agent (TD-064).** The agent runs inside an institution's network, keeps its sources' credentials, and only calls out. With its token it can report tables, claim the export tasks queued for it, upload parts and complete or fail those tasks, and nothing else. The platform never connects to the agent or to the agent's databases.
- **B11, SCIM provisioning (TD-062).** An organisation's IdP creates, renames, deactivates and deletes people with a SCIM token. A provisioned person is an invitation, never an admin. Roles still come from the SSO group mapping.
- **B12, cloud services (TD-054, TD-056, TD-059).** The API and worker unwrap the connector key with the cloud KMS once at start-up, using their workload identity, and keep it only in memory. The copilot can use Bedrock, Azure OpenAI or Vertex AI. These are operator configuration only, with the same data rules as B6.

## 3. Adversaries

| ID | Adversary | Starting point |
|---|---|---|
| A1 | Outsider | Network access to the ingress only |
| A2 | Member of another tenant | A valid account; guesses or learns ids from tenant B |
| A3 | Low-privilege member of the same tenant | Read-only member, or not a member of a restricted project |
| A4 | Tenant admin | Full control of one tenant; tries to reach other tenants or platform secrets |
| A5 | Malicious content | A crafted file, cell value, document or model reply: prompt injection, parser exploits |
| A6 | Compromised dependency or provider | A malicious Python wheel or Parquet library exploit; a hostile or breached AI provider |
| A7 | Insider operator | Cluster or database access |
| A8 | Hostile or compromised source | A database, catalog, warehouse or storage endpoint that an organisation admin connected, returning crafted answers, addresses, links or data |
| A9 | Holder of a stolen integration token | An agent token or a SCIM token, from a misconfigured host or a leaked file |

## 4. Threats, controls and evidence

The "Evidence" column names the test that fails if the control is removed. Where a mutation check was run, the threat ID is marked †.

### 4.1 Tenant isolation (A2, A4)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T1† | Reading another tenant's rows by guessing an id | Forced RLS on every tenant table. Scope resolved from membership. 404 rather than 403 for foreign ids | `rdl-db/tests/tenant_isolation.rs` (`raw_query_in_tenant_a_context_cannot_see_or_write_tenant_b`, `scoped_reads_never_return_foreign_rows`), `rdl-api/tests/query.rs::another_tenant_cannot_reach_the_tables` | A new table added without RLS fails `every_tenant_table_has_forced_row_level_security` (every table with a `tenant_id` column must have RLS enabled and forced; mutation-checked). A tenant table without a `tenant_id` column would escape it, but there is none by design |
| T2 | Tenant context leaking through pooled connections | Context set per transaction with `set_config(..., true)` | `context_does_not_leak_across_pooled_connections` | — |
| T3 | Writing into another tenant (for example a job or project for a foreign workspace) | Foreign keys carry `tenant_id`. RLS `WITH CHECK`. The project trigger | `project_cannot_attach_to_foreign_tenant_workspace` | — |
| T4 | Reaching another tenant's objects in storage | Keys derived from the scope only. The tenant and project prefix is checked when a stored path is reused (exports, originals) | `ObjectKey` unit tests. Export test: an original is included only when its recomputed key equals the recorded one | One bucket for the shared deployment: a stolen S3 key reaches every tenant (see T22). Dedicated deployments get their own bucket |
| T5 | Background jobs running with the wrong tenant | Jobs run under the scope of their enqueuer, rebuilt from the job row. Workers connect as `rdl_worker`, which is not BYPASSRLS | Copilot, statistics and export tests run through real workers and RLS | — |
| T6 | Leakage through search, caches or results | No shared result cache. Background results are stored under the project's prefix and read only through the API with scope checks | `background_runs_store_page_and_export_results` (other tenant gets 404) | — |

### 4.2 Authorization within a tenant (A3)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T7† | A non-member seeing or querying a members-only project | `app_project_visible` in read policies. The trigger raises P0002 (shown as 404) | `project_access.rs::restricted_projects_are_invisible_and_roles_limit_writes` | — |
| T8 | A read-only member writing | The trigger raises 42501 (shown as 403). Role actions are checked in the API | Same test | — |
| T9 | Changing an archived project | The trigger raises 55000 (shown as 409). Only the export job may be inserted | `retention.rs`, `export.rs` | — |
| T10† | Exporting or downloading sensitive or restricted data | `export_blocked` applies to CSV exports, report bundles, statistics inputs and project archives. The workspace download switch also applies | `sensitivity.rs::labels_are_set_by_stewards_and_limit_exports_and_ai`, `export.rs` (mutation-checked) | A label set after a download does not recall it. The audit log records the download |
| T11 | Privilege escalation through SSO groups | Mapping changes only SSO-sourced memberships, never the last admin, and only verified email domains | `sso.rs` | The IdP is trusted for group claims. A compromised IdP is out of scope (A7-like) |
| T12 | Invitation hijack | Accepted only by the verified invitee email | `invitations_are_accepted_only_by_the_verified_invitee` | Depends on the IdP verifying email |

### 4.3 Query and compute (A3, A5)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T13 | SQL injection or writes through the query editor | DataFusion read-only `SQLOptions` (no DDL, DML or statements). Only registered aliases resolve. Attempts are recorded in the security log | `writes_are_forbidden_and_recorded_as_security_events` | DataFusion parser bugs. Mitigated by per-query time, row and memory limits |
| T14 | Denial of service through heavy queries | Per-query limits (time, rows, memory). Per-tenant daily quotas and concurrency for queries, uploads and copilot runs | `limits_apply_per_query_and_per_tenant`, `tenant_admins_set_quotas_that_are_enforced` | Per-caller rate limit in the API and per-address limits at the ingress (KI-033, TD-039); buckets are per API process. Tested by `requests_are_rate_limited_per_caller` |
| T15 | Escape from the statistics engine through a crafted Parquet file or a library exploit (A6) | Isolated Python, clean environment, resource limits, timeout, allow-listed analyses, dedicated worker with no ingress and egress only to the database and storage | Engine tests. `rdl-stats` limits tests | Mitigated (KI-027, TD-040): the engine runs under Landlock: read-only system and Python directories plus its one input file, no secrets, no writes, no TCP (kernel 6.7+), no ptrace of the worker. UDP is not covered; NetworkPolicy still limits egress |
| T16 | Supply chain in the Python engine | Version-pinned lock file, `pip-audit` in CI | CI `stats` job | Resolved (KI-028): every package hash-pinned, wheels only, lock checked in CI |

### 4.4 AI copilot (A5, A6)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T17 | Prompt injection in cell values or descriptions steering the model | Data is wrapped as `<data>`. The model has no tools. It proposes SQL and analysis specs only. A person approves every plan. The platform checks again before running | `copilot.rs` tests (injection fixture), TD-026 | An approver can be persuaded by a plausible plan. The plan shows the exact SQL and analysis |
| T18† | The model reading restricted or sensitive data | `ai_tables` excludes restricted tables. `check_ai_sql` refuses sensitive columns and wildcards. Analyses are checked the same way | `sensitivity.rs`, `invalid_or_sensitive_analyses_are_left_out_of_the_plan` (mutation-checked) | Aggregates over allowed columns can still reveal small groups (no disclosure control yet) |
| T19 | Data sent to a provider the tenant did not choose | Named providers only (TD-038). Each run keeps its provider. A missing provider fails the run, with no fallback | `runs_use_the_workspaces_named_provider` | Provider-side retention is governed by the provider contract |
| T20 | Fabricated numbers in answers | Every number in a result claim must appear in the evidence it cites (E1, E2). Unverified claims are flagged | `verify.rs` tests | KI-031: bounds such as "p < 0.001" are flagged even when true (fails safe) |

### 4.5 Uploads and files (A5)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T21 | Malware or parser exploits in uploads | Quarantine, size and SHA-256 checks, ClamAV (required in production), type-checked parsers, promotion only after a clean scan | `uploads.rs` | ClamAV detection is signature-based. Parsers run in the worker process |

### 4.6 Secrets and infrastructure (A1, A4, A7)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T22 | Credential theft from pods or the environment | Secrets are mounted files (`*_FILE`), never in the pod environment or images. Secrets are redacted in debug output. No service-account token. Read-only root filesystem. Network policies deny by default. No access to the metadata endpoint | Config tests, kubeconform in CI | One S3 key and one database role per component, not per tenant |
| T23 | Cross-site scripting or clickjacking in the web app | Strict CSP from the entrypoint. React escaping. `nosniff`. `frame-ancestors 'none'` | Web entrypoint dry run, smoke-test header check | Report HTML exports are opened outside the app. Content is escaped by the renderer |
| T24 | A token stolen from the browser | Short-lived OIDC tokens (IdP policy). PKCE public client. No refresh token stored by the app | OIDC tests | XSS would expose the token in memory. The CSP is the main defence |
| T25 | Tampering with the audit log | Append-only for every application role, including the owner. A separate write-only security log | `audit_is_append_only_even_for_the_owner`, `security_log_is_write_only_for_the_app_and_append_only` | A database superuser (A7) can alter both. Ship the logs to external storage if required |
| T26 | Supply chain in the images | Pinned base images. SBOM and provenance published with every release image. `cargo audit` and `pnpm audit` in CI | Release workflow | Attestations need a public or organization repository |

### 4.7 Connections and imports (A4, A8)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T27 | An admin points a connection at an internal address (cloud metadata, the database, Lakekeeper, a pod) | Every address is resolved and vetted: loopback, private, link-local, metadata, CGNAT, ULA, documentation and mapped forms are refused unless the operator allows the network. The connection goes to the checked address. No redirects | `safety.rs` (`classifies_addresses`, `checks_before_connecting`), `connectors.rs::admins_connect_researchers_import_and_refresh_safely` | An operator who allows a wide network allows everything in it |
| T28 | A hostile catalog steers requests or credentials: an overridden `uri`, storage endpoints, role assumption, local files | The catalog client resolves every name through the policy, IP-address URLs are vetted per request, and no redirects are followed. Storage endpoints must pass the policy, role assumption is removed, and ambient credentials are never loaded. Only S3-compatible storage is read | `external.rs` (`an_overridden_catalog_address_must_pass_the_policy`, `lists_tables_and_refuses_what_the_catalog_should_not_get`, `storage_props_are_checked_and_stripped`) | The storage client resolves a checked name again. Over http the request is sent to the checked address; over https a changed answer fails the certificate check before any request, leaving at most a blind connection attempt (KI-039a, fixed 2026-11-28) |
| T29 | A warehouse API (Snowflake, Databricks, BigQuery) steers requests or credentials | Pinned client to the checked address, https only, no redirects. Databricks result links are vetted by the policy and fetched without the Databricks token, with only the headers Databricks names. The BigQuery host is fixed, and the key's `token_uri` must be Google's | `databricks.rs::lists_and_exports_through_external_links` (no token to storage), `bigquery.rs::service_account_keys_are_checked_before_any_request`, `connectors.rs` (BigQuery host rule) | Tested against stand-in APIs only (KI-044, KI-046) |
| T30 | Crafted data from a source: odd types, huge tables, Delta logs naming files outside the table | Typed export to Parquet, row and byte caps, run timeouts. Delta paths outside the folder, absolute URIs and unsupported reader features are refused. Then the normal ingestion pipeline (B8) | `files.rs::refuses_what_it_cannot_read_correctly`, `storage_endpoints_must_pass_the_policy`, export limit tests | Parsers run in the worker process, as for uploads |
| T31 | The platform writing to or locking a source | Read-only sessions (PostgreSQL, Redshift, MySQL, SQL Server, Oracle) with a statement timeout. Only statements the connector builds are sent, with quoted identifiers and bound cursor values | Connector unit tests (quoting, cursors); the end-to-end imports | Warehouses rely on the account's grants: the guides advise a read-only role |
| T32 | Theft or reuse of a connection secret | Sealed with AES-256-GCM, bound to the organisation and connection, so a copied value does not open. Never returned by the API. The key can be KMS-wrapped | `secretbox.rs::round_trip_and_binding`, `kms.rs` tests | The API and worker hold the key in memory. Anyone with their pod identity can unwrap it |
| T33 | Running up an organisation's warehouse bill | BigQuery queries set a bytes-billed cap. Databricks `row_limit` is one past the import limit. Statement timeouts | `bigquery.rs::lists_by_location_and_exports_every_page` (cap sent) | Snowflake and Databricks compute is billed per query on the organisation's own warehouse |

### 4.8 On-premises agent (A8, A9)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T34 | A stolen agent token used against the platform | Hash-only storage. Deleting the agent revokes it at once. The token acts only while its creator is still an admin. It reaches only its own tasks, and uploads are bounded (part size, part count, declared size against the task's limits) | `agent.rs::an_agent_exports_from_inside_the_network` (a wrong token and a user's token are refused) | The holder can upload false data into imports that go through that agent. Lineage names the agent and audit records each run, but the data is accepted as the source's |
| T35 | The platform, or someone who controls it, using the agent to reach the institution's network | The agent only calls out. A task names a table of a source in the agent's own configuration, never SQL. The agent builds the query itself, read-only, and refuses private addresses outside its `allowed_networks`. HTTPS only, no redirects | `rdl-agent` unit tests, the end-to-end agent test | A compromised platform can ask for any table the source account can read: give each source an account limited to the research tables |
| T36 | A tampered agent configuration or a host the agent runs on | Passwords come from files or environment variables, never the configuration; inline passwords are refused | `configs_keep_passwords_out_and_names_unique` | The agent host is the institution's to secure |

### 4.9 Identity and provisioning (A2, A9)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T37 | A stolen SCIM token | Hash-only storage, revocable at once, acts only while its creator is an admin. A provisioned person joins with the domain role or read-only, never as admin. The last admin cannot be removed | `scim.rs::an_identity_provider_provisions_and_deprovisions_people` | The holder can invite people (who still need the IdP to sign in) or remove members: a denial of service |
| T38 | One organisation's IdP vouching for another's people | One trusted issuer, the Keycloak realm; organisations' IdPs are brokered inside it. Email-domain routing comes from an operator list and matches whole labels only | `auth.test.tsx` ("matches the domain or a parent domain, never a look-alike") | Keycloak broker configuration is the operator's: a mis-mapped IdP alias is not detected by the platform |

### 4.10 Cloud services (A4, A6, A7)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T39 | Copilot traffic sent to an unintended endpoint | Providers are operator configuration only. Endpoints must be https; deployment, model, project and location are checked so they cannot change the URL. Workload identity instead of keys where possible | `cloud.rs` (`azure_urls_are_checked`, `vertex_names_cannot_change_the_url`) | As T19: provider-side retention is governed by the provider contract. Tested against stand-ins (KI-041) |
| T40 | The connector key exposed through KMS | Reference form checked at start-up (AWS ARN, Google key name, `*.vault.azure.net`). Unwrapped once, kept in memory only | `kms.rs::references_are_checked_before_anything_is_called` | Not yet run against real KMS (KI-040) |
| T41 | A shared report leaks data or is found by guessing | Final reports only (frozen); token of 32 random bytes, stored hashed, expiring and revocable; organisation links need membership, views audited; links for anyone off by default, admin/steward only, never for reports that read sensitive or restricted tables (checked again at every view); pages sandboxed, not cached or indexed (TD-067) | `report_shares.rs`, `reports.rs` | A public link can be forwarded: by design, so it is opt-in per deployment |
| T42 | Search by meaning sends data to the AI provider | Metadata only (never values); restricted tables and sensitive columns left out; only for tenants with AI on and their chosen provider; batches audited by count (TD-068) | `meaning_search.rs` | The search words go to the provider, as copilot questions do |

### 4.12 Platform, access management and delegation (A2, A4, A7, A9)

| ID | Threat | Control | Evidence | Residual |
|---|---|---|---|---|
| T43 | Platform staff reading research data | Platform roles reach counts, status and the platform audit log only. Every platform function is a `SECURITY DEFINER` function that checks the role; none returns research rows. Support gets data access only through T44 | `platform.rs::platform_roles_cannot_read_tenant_data`, `query.rs::platform_usage_counts_each_organisation_for_platform_roles_only` | Whoever holds database superuser still reads everything (see 4.11) |
| T44 | Support break-glass abused or left open | Off by default per organisation. An owner approves each request. Time-boxed, read-only, never owner or guest, revocable, visible to the organisation. Switching it off revokes all open grants. A database CHECK enforces read-only, expiry and not-owner | `support_access.rs` | An owner can approve without reading the reason; the grant is visible in Members and the audit log |
| T45 | Anyone creating organisations or taking over a domain | Organisation creation is operator-only in staging and production. SSO email-domain routing and mapping work only for domains proved by a DNS TXT record; unverified domains are ignored at sign-in | `platform.rs::closed_creation_...`, `domains.rs` | DNS control is the proof: a hijacked domain is a hijacked claim. Domain checks use one DNS-over-HTTPS resolver by default |
| T46 | A weaker organisation rule undoing a platform rule | Platform rules (exports, AI, MFA, retention cap) are enforced in the server on every request; an organisation can only be stricter. MFA is checked from the token | `query.rs::platform_rules_beat_the_organisation...` | The MFA claim comes from the IdP; a mis-mapped claim is the operator's to fix |
| T47 | A delegated manager going beyond their reach | Workspace owners (TD-087) are named by an organisation admin, audited, must stay non-guest and not read-only or auditor, and act only through project member lists and team grants in one workspace. Rules live in RLS, not in handlers | `workspace_owners.rs` (7 mutants killed) | A workspace owner can add themselves to a project and read it: that is the delegated power, and it is audited |
| T48 | Standing access that nobody reviews | Guests carry an end date. Offboarding hands projects over. Access reviews list admins, guests and support grants; a person cannot decide on themselves | `guests.rs`, `offboarding.rs`, `access_reviews.rs` | Reviews are started by an owner; there is no reminder yet |
| T49 | Any route answering a stranger or another organisation's member | Every route in the contract is tried anonymously and by a foreign member in a standing test; any success or server error fails it. The readiness probe is the only public route | `route_sweep.rs` | Covers authorization on empty and default bodies only; business-logic abuse still needs the external tester |

### 4.11 Insider (A7)

Cluster and database operators can read everything. The controls here are organizational:
- least-privilege access to the cluster and the database;
- break-glass access with review;
- database and object-storage encryption at rest;
- the separate dedicated-deployment option, where the institution runs the infrastructure itself.

The platform's own part is the audit trail, and keeping keys out of the database.

## 5. Residual risks to accept or fix before institutional production

| Risk | Issue | Recommendation |
|---|---|---|
| Engine sandbox: UDP not covered; filesystem only on kernels below 6.7 | KI-027 (mitigated) | Run statistics workers on nodes with Linux 6.7 or later |
| Python dependencies hash-pinned | KI-028 (resolved) | — |
| Rate limits are per API process | KI-033 (mitigated) | Enough for the pilot. Add a shared limit if abuse spreads across replicas |
| Small-group disclosure through aggregates | — | Decide per institution. A minimum cell size for AI-visible aggregates could be a later decision |
| Shared bucket and database in multi-tenant production | — | Accepted by design (doc 04 tier 1). Restricted data belongs on the dedicated tier |
| A stolen agent token can feed false data into imports through that agent | T34 | Keep agent tokens in a file readable only by the agent's service account. Delete and recreate the agent if a token may have leaked |
| Source accounts broader than the research needs | T31, T35 | Use read-only accounts limited to the tables researchers need, on every connection and agent source |
| A blind connection attempt to a re-resolved https storage endpoint | KI-039 (a) | Accept. No request or credential is sent |
| Connectors, providers and KMS untested against real services | KI-038, KI-040 to KI-046 | Run each once with test accounts before institutional production |

## 6. Penetration test plan

**Accounts needed:**
- two tenants, each with an admin, a data steward, a researcher and a read-only member;
- one tenant with a members-only project and restricted tables;
- SSO mapping enabled on one tenant;
- connectors enabled, with a test database, an Iceberg catalog the tester controls, an on-premises agent and a SCIM token.

**Priorities, in order:**
1. **Cross-tenant access (T1–T6).** Try foreign ids on every route in `docs/api/openapi.json`, including job, export, statistics-run and report-download routes. Include tampered pagination cursors.
2. **Within-tenant authorization (T7–T12).** Try restricted projects, read-only members, archived projects, and export of sensitive data through every export path.
3. **Query sandbox (T13, T14).** Try DataFusion SQL features, functions and very large or deeply nested queries.
4. **Copilot (T17–T19).** Use injection payloads in uploaded cells and descriptions. Try to get restricted data into a prompt. Check the provider trace for what was sent.
5. **Uploads (T21).** Try malformed CSV, XLSX and Parquet files, zip bombs and polyglots.
6. **Web (T23, T24).** Bypass the CSP, try XSS through table titles, report blocks and copilot answers, and inspect token handling.
7. **Infrastructure (T22).** From a compromised API pod: what can be reached, and are the network policies enforced?
8. **Connections (T27–T33).** Point connections at internal addresses, metadata endpoints and names that rebind between checks. Use a hostile catalog (overridden `uri`, storage endpoints, redirects) and a hostile database returning crafted values, and try Delta logs with paths outside the table.
9. **Agent and SCIM tokens (T34–T37).** With each token, try every other route; try tasks and uploads of another agent, oversized or inconsistent uploads, and promoting a provisioned person to admin.

10. **Platform and delegation (T43–T48).** With each platform role, try every tenant route and every platform route. Try to approve your own support request, extend a grant, or become an owner through SCIM, SSO group mapping, invitations or offboarding. Try a workspace owner reaching another workspace. Claim a domain you do not control, then try to route sign-ins through it.

**Out of scope:** the IdP itself, the AI provider's internals, the cloud provider's control plane, and the host an on-premises agent runs on.

## 7. Review

- **Owner:** the platform team.
- **When:**
  - when a new trust boundary is added (a new external service, a new job kind that reads data, a new export path);
  - before each institutional onboarding;
  - after the penetration test, to record its findings here and in KNOWN_ISSUES.md.
