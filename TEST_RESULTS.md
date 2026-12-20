# Test Results

## Session 7, 2026-12-04: storage drill (DG-6, TD-070)
| Check | How | Result |
|---|---|---|
| Lifecycle | versioning on; three rules accepted and read back; a deleted object recovered from its earlier version | pass (RustFS 1.0.6, CI) |
| Scoped credentials | STS session policy: own prefix read/write/list; other tenant and other bucket refused; control with a wider policy reads | pass (CI) |
| Backup / restore | copy, delete, restore; SHA-256 manifest identical (7 objects) | pass (CI) |

## Session 7, 2026-12-04: small items (TD-069)
| Check | How | Result |
|---|---|---|
| Design rename | `design.test.tsx`: rename keeps status and details; cancel changes nothing; field focused | pass |
| Encrypted Snowflake key | unit: OpenSSL-style key decrypted and used for a JWT; wrong passphrase, plain key refused. API: created with key and passphrase, wrong passphrase 422, passphrase on Postgres 422, nothing echoed | pass |
| Database spans | `telemetry_db.rs`: client spans in the caller's trace under the request, `postgresql`, `$1` placeholders, no bound value | pass |
| Fault caught | statements outside any span exported as their own traces | the test fails |

## Session 7, 2026-12-04: dataset search by meaning (TD-068)
| Check | How | Result |
|---|---|---|
| API | `meaning_search.rs` (stand-in embedding server): AI off sends nothing; "pupils" finds the enrolment table by meaning; restricted table, sensitive column and values never sent; word matches keep their rank; unrelated search empty; only changed tables re-embedded; provider down → words only; `ai.embed_tables` audited by count | pass |
| Providers | `cloud.rs`: Bedrock Titan (one per call) and Cohere (batch, input type), Vertex `predict` (task type, token), Azure embedding deployment URL and key; wrong vector count is an error | pass |
| Unit | vectors scaled to unit length; bad shapes refused | pass |
| Web | search page marks "Close in meaning" | pass |
| Faults caught | sensitive columns sent; AI policy ignored; response order ignored | each fails its test |

## Session 7, 2026-12-04: report PDF and sharing (TD-067)
| Check | How | Result |
|---|---|---|
| API | `report_shares.rs`: draft refused; bad input 422; organisation member outside a restricted project opens HTML and PDF, views audited and counted; outsider 404, anonymous 401, organisation link not public; public links off by default (403), admin/steward only when on; revoke and expiry close links; audit trail | pass |
| Sensitivity | `reports.rs`: public link refused (409) after a table is labelled sensitive, and an earlier public link closes (404); query snapshots listed in data versions; PDF export starts with `%PDF-` | pass |
| PDF | unit tests: PDF/A-2b validator, 6 pages, header repeated, text extractable; wrapping cuts long words; checked by eye (tables, chart, Greek and Cyrillic) | pass |
| Web | share card (organisation default, expiry, token shown once, revoke), anyone-links only where allowed, shared page in a sandbox with PDF download and a dead-link message; 118 web tests | pass |
| Faults caught | admin/steward rule removed; view-time sensitivity check removed; anyone-link offered whatever the setting | each fails its test |

## Session 7, 2026-12-04: invitation emails (TD-066)
| Check | How | Result |
|---|---|---|
| End to end | stand-in SMTP server: recipient, subject, body; two invites in an hour → one email; accepted before sending → none; email off → no job | pass |
| Unit | email text (no header injection through names); settings fail closed (plain SMTP over the network, http sign-in address, bad sender) and redact the URL | pass |
| Web | members page says whether an email went out | pass |
| Fault caught | hourly limit removed → two emails | the test fails |

## Session 7, 2026-12-04: project editing (US-3.1)
| Check | How | Result |
|---|---|---|
| API | `project_edit.rs`: researcher edits; read-only member, other tenant, blank title refused; restricted project's read-only member refused by the database; archived → 409, restored → editable; audit lists changed fields | pass |
| Web | `details.test.tsx`: edit all fields (questions one per line, tags de-duplicated); refusal explained; no editing while archived | pass |
| Faults caught | trigger removed (restricted read-only member could edit); blank question lines kept | each fails its test |

## Session 6, 2026-11-28: KI-039 (a)
| Check | How | Result |
|---|---|---|
| Storage endpoint pinning | `storage_props_are_checked_and_stripped`: `http://localhost:9000` becomes `http://127.0.0.1:9000`; https keeps the name; refused endpoints unchanged | pass |
| Fault caught | pinning switched off | the test fails |

## Session 6, 2026-11-28: Databricks, BigQuery, Redshift (TD-065)
| Check | How | Result |
|---|---|---|
| Databricks | stand-in API: polling, inline chunks for listing, external links for the export (no token to storage, headers kept), cursor parameter, `row_limit`, Parquet types | pass |
| BigQuery | stand-in API: datasets by location, one `INFORMATION_SCHEMA` query per location, `tables.get`, job not complete then two pages, cursor parameter, bytes-billed cap, Parquet types; bad key and foreign `token_uri` refused before any request | pass |
| Redshift | PostgreSQL test server as a stand-in: connection test lists the reader's two tables; SUPER, GEOMETRY and VARBYTE expressions | pass |
| API | Databricks needs a SQL warehouse; BigQuery only at its Google host | pass |
| Web | Databricks asks for workspace host, catalog, SQL warehouse ID, no role; BigQuery for project and key only | pass |
| Faults caught | Databricks chunks not followed; BigQuery pages not followed; Redshift not dispatched; Role shown for Databricks | each fails its test |

## Session 6, 2026-11-28: on-premises agent (TD-064)
| Check | How | Result |
|---|---|---|
| End to end | real API on a socket, real agent, PostgreSQL source the platform itself may not reach: tables reported, incremental import, next run from the agent's cursor, lineage names the agent | pass |
| Failures | source error reported on the import ("On-premises agent: …"); queued task expires after a day and fails its import | pass |
| Rules | admins only; token shown once, never listed; password refused on an agent connection; Oracle only through an agent; agent not deleted while used; wrong token and user token refused | pass |
| Agent | https only (except localhost), path prefix kept, inline password refused, password variable or file required, unknown kind refused | pass |
| Oracle | type mapping, select expressions, connect strings per TLS mode (no Oracle server here, KI-045) | pass |
| Web | Oracle blocked until an agent exists; token shown once; agent connection asks only name and type; delete refused while used | pass |
| Faults caught | cursor not passed to the agent; failure not recorded; password accepted; expiry window; credential fields shown; Oracle submit not blocked | each fails its test |

## Session 6, 2026-11-28: Snowflake (TD-063)
| Check | How | Result |
|---|---|---|
| Values | each Snowflake type from the jsonv2 encoding: integers (and overflow to text), exact decimals, dates, NTZ, TZ to UTC, binary, nulls | pass |
| Sign-in | real 2048-bit key pair: JWT subject and fingerprint issuer; access token; encrypted key refused | pass |
| SQL API | stand-in: listing, a 202 then two partitions (one gzip), warehouse/role/database and the typed cursor binding, written Parquet types and values | pass |
| API | warehouse required for Snowflake and refused for others | pass |
| Web | Snowflake fields, TLS only; switching kinds drops them | pass |
| Fault caught | gzip partitions not unpacked | fails its test |

## Session 6, 2026-11-28: SCIM provisioning (TD-062)
| Check | How | Result |
|---|---|---|
| Tokens | admins only; secret shown once, never listed; revoked token refused at once | pass |
| Auth | no token, a wrong token, a sign-in token: SCIM 401 | pass |
| Users | create (invited, read-only), duplicate 409 `uniqueness`, `userName eq` filter, unsupported filter 400; sign-in joins; Entra-style deactivate removes the membership and the next request is refused; Okta-style reactivate invites again; delete removes user and membership | pass |
| Audit | six SCIM actions in order, no email | pass |
| Web | SCIM address, token shown once, revoke after confirming | pass |
| Fault caught | deactivation leaves the membership | fails its test |

## Session 6, 2026-11-28: bulk upload tool (TD-061)
| Check | How | Result |
|---|---|---|
| Upload | fake API: folder and file, names from paths, hidden files skipped, parts reassemble the file | pass |
| Resume | a failing part fails that file only; the next run resumes the same session from the missing part and skips finished files | pass |
| Retries and expiry | 503 and 429 retried; an expired session starts again on the next run; name clash refused | pass |
| Fault caught | re-sending every part on resume | fails its test |

## Session 6, 2026-11-28: small items (TD-060)
| Check | How | Result |
|---|---|---|
| Light / Ollama stacks | `docker compose config` for each combination: scanner and statistics worker left out; worker keeps its api and catalog dependencies (a `!reset` fault found and fixed with `!override`) and waits for the model pull | pass |
| Image pins | check now covers every dev compose file | pass |
| Default theme (API) | set alone or with the colour, unknown theme 422, a field left out is cleared, members read it | pass |
| Default theme (web) | admin sets it, people without a choice get it, not stored as their choice, cached for first paint; an own choice wins; boot script parity with four more cases | pass |
| Faults caught | every preference saved on each change; boot script ignoring the cached default | each fails its test |
| Helm chart | generator `--check`; an equivalent render validated by kubeconform (18 resources); a ConfigMap fault (kind dropped) found and fixed | pass; real helm in CI |

## Session 6, 2026-11-28: cloud key management (TD-059)
| Check | How | Result |
|---|---|---|
| References | AWS ARN, Google key name and Key Vault URL parsed; non-ARN, path tricks, plain http, a non-Key-Vault host, unknown service and bad encodings refused | pass |
| Unwrap | stand-in servers: KMS `Decrypt` signed for `<region>/kms` with the session token; Cloud KMS `decrypt` path and bearer; Key Vault `unwrapkey` with RSA-OAEP-256 | pass |
| Settings | a wrapped key passes validation by form and cannot be used until unwrapped; a plain key is left as it is | pass |
| Fault caught | Azure key URL on any host | fails its test |

## Session 6, 2026-11-28: migration assistant (TD-058)
| Check | How | Result |
|---|---|---|
| Reconcile | real PostgreSQL source: after import 3 = 3 rows, a column with a null counted 2 = 2; after the source changed 5 ≠ 3 (`matches` false); after the refresh 5 = 5 | pass |
| Plan | dry run: readable table ok, missing table refused with a reason, nothing created; real run refuses a table already imported; empty plan 422 | pass |
| Web | check then import several tables; reconciliation messages for differs and matches | pass |
| Faults caught | server ignores `dry_run`; web sends a dry run as an import | each fails its test |

## Session 6, 2026-11-28: Parquet and Delta folders (TD-057)
| Check | How | Result |
|---|---|---|
| Parquet folder | Hive partitions as columns, union of columns with nulls, hidden files skipped | pass |
| Delta | adds and removes replayed, partition values, encoded file names; checkpoint plus later commits after the old commits were cleaned up; listing by format | pass |
| Refused | deletion vectors, column mapping, a log gap, `..` and absolute file paths, folders outside the prefix, unknown format, conflicting column types, the row limit; a metadata or plain-http endpoint | pass |
| API | GCS with a 2.4 kB key and no user, S3 folders; incremental import from files 422 | see full suite |
| Web | each storage asks only for its fields; Azure host derived from the account | pass |
| Faults caught | removes ignored; `..` check off; Azure host not derived | each fails its test |

## Session 6, 2026-11-28: Vertex AI and the AI admin screen (TD-056)
| Check | How | Result |
|---|---|---|
| Vertex | stand-in server: Gemini `generateContent` path, bearer token, request and reply shape; Claude `rawPredict` with `anthropic_version` and no model field; global and regional hosts; names that would change the URL refused; loads from environment variables | pass |
| Provider test | admin tests a working provider (label and served model, no key in the reply), a failing one (reason shown), the unconfigured default, an unknown name (422); a researcher gets 403; each test audited | pass |
| Usage | after a copilot run, questions and model calls are counted with the model; researcher 403 | pass |
| Fault caught | provider test allowed with `tenant.read` | fails its test |
| Web | test button follows the chosen provider, success and failure lines, usage table values, empty state | pass |

## Session 6, 2026-11-28: identity provider routing (TD-055)
| Check | How | Result |
|---|---|---|
| Domain list | parsing ignores malformed entries and lower-cases domains | pass |
| Matching | exact and parent domains match; `evil-uni.edu` and `uni.edu.evil.org` do not | pass |
| Sign-in page | email → `kc_idp_hint` + `login_hint`; unknown domain → hint only; "Sign in another way" → no hints | pass; 96 web tests |
| Fault caught | suffix matching instead of label matching | fails its test |
| Entrypoint | good list passed into `config.js`; quotes and `$(...)` refused | pass |
| Real providers | sign-in through Entra, Okta, Google, SAML IdPs | not run (KI-042) |

## Session 6, 2026-11-28: Bedrock and Azure OpenAI (TD-054)
| Check | How | Result |
|---|---|---|
| Bedrock | stand-in server: model id as one encoded segment, SigV4 scope `eu-central-1/bedrock`, signed body hash equals the bytes sent, Converse request and response shape; API key sent as bearer with no SigV4; errors readable | pass |
| Azure OpenAI | deployment URL with `api-version`, `api-key` header; Entra token exchange (client assertion from the token file, scope) cached across calls, used as bearer; Entra errors readable; endpoint must be https, deployment and version cannot change the URL | pass |
| Settings | both kinds load as named providers from environment variables; key redacted | pass |
| Faults caught | model id not encoded; signed as `s3`; token cache ignored | each fails its test |
| Real services | a copilot run through Bedrock and Azure OpenAI | not run (KI-041) |

## Session 6, 2026-11-28: Azure and Google Cloud storage (TD-053)
| Check | How | Result |
|---|---|---|
| Settings | S3 without keys (platform identity), with both keys, an access key alone refused; Azure needs a container, builds with identity or key, key redacted; GCS needs a bucket, a malformed key refused, key redacted; production accepts s3/azure/gcs and refuses local/memory | pass |
| Fault caught | allow an S3 access key without its secret | fails its test |
| Lake storage | table root `s3://` / none → S3, `abfss://` → ADLS, `gs://` → GCS, `file://` and `hdfs://` refused | pass |
| Real clouds | reads, writes, write-once and vended credentials on Azure and GCS | not run (KI-040, EN-3.4) |

## Session 6, 2026-11-28: Iceberg catalog import (TD-052)
| Check | How | Result |
|---|---|---|
| Untrusted catalog | `rdl-lake/tests/external.rs` with a fake REST catalog serving real table metadata: nested namespace listed as `registry.public` with its columns; the connection host must pass the policy; data in local files is not read; a missing table is "not found"; a private storage endpoint is refused by the policy; an overridden catalog `uri` to an allowed address works, to a disallowed address (IP, mapped IPv6, or a name resolving to one) is refused and that server gets **zero** requests; a catalog listing its namespace as its own child does not loop | pass |
| Faults caught | no IP gate; resolver not checking names; storage endpoint not checked; role assumption kept; namespace walk without the child check (found a real loop) | each fails its test |
| API | `tests/connectors.rs`: catalog with bearer token and no client id accepted, path and scope returned, secret never returned; databases still need a user and refuse path/scope; malformed paths 422; incremental import from a catalog 422 (fault caught: rule removed) | pass |
| Web | catalog form fields (URL path, Warehouse, optional Client ID, OAuth scope, secret or token), listing line, edit keeps them, switching to a database clears them (fault caught) | pass; 93 web tests |
| Real catalog and S3 | `rdl-lake/tests/rest.rs`: CI's Lakekeeper as the other catalog; list, copy 3 rows with vended credentials, refuse without the CI networks allowed | written; runs in CI (KI-034) |

## Session 6, 2026-11-28: database import (TD-051)
| Check | How | Result |
|---|---|---|
| API end to end | `tests/connectors.rs` against a real PostgreSQL source with a read-only role: admin-only connections, password never returned and sealed at rest, unknown kind 422, metadata address refused, test lists 2 tables with cursor flags, full import gives typed rows and `source`, full refresh gives 2 versions (current 5 rows, pinned v1 still 3 rows), incremental advances its cursor and a no-change run imports 0 rows, unreadable table fails with a clear message, audit has every action and no password; connectors off → 503 | pass |
| Faults caught (API) | skip the address check; refresh appends instead of replacing; pinned run ignores the old version's table; cursor never advances | each fails its test |
| Unit | address policy (v4/v6, mapped, NAT64, CGNAT, metadata), secret sealing (binding, tamper, wrong key), Parquet sink limits, MySQL and SQL Server type mapping and quoting | pass |
| Web | `connectors.test.tsx`: add, test, edit with password kept, remove after confirming; private address refusal shown; import with cursor and schedule, change schedule, re-import, stop after confirming; no-connection hint | pass; 92 web tests |
| Faults caught (web) | stop importing without confirmation; empty password sent on edit | each fails its test |
| Full suites | `cargo test --workspace`, clippy `-D warnings`, web typecheck/lint/tests, OpenAPI regenerated | 217 Rust + 92 web pass |

## Session 6, 2026-11-28: organisations and members (TD-050)
| Check | How | Result |
|---|---|---|
| API | `tests/tenant_members.rs`: admin-only list (403 member, 404 outsider); members and invitations listed; role change validated (platform_admin, unknown, empty → 422; stranger → 404); last admin can be neither demoted nor removed (409); a second admin lets the first step down; removed member loses access; withdrawn invitation cannot be accepted and a second withdraw is 404; audit has the three actions and no email | pass |
| Fault caught (API) | allow demoting the last admin | fails its test |
| Web | `members.test.tsx`: personal workspace message; non-admin message; create organisation → switched, creator Admin; invite → withdraw; last-admin refusal shown and role restored; role change; removal only after confirmation | pass; 88 web tests |
| Faults caught (web) | admin controls shown to a non-admin; removal without confirmation | each fails its test |
| OpenAPI | contract and web types regenerated; unique operation names | pass |

## Session 5, 2026-11-27: local stack on Docker Desktop (Windows)
| Check | Result |
|---|---|
| `docker compose up -d` (plain, COMPOSE_FILE in .env) | 12 services; postgres, keycloak, clamav and web healthy; api, worker, stats-worker, lakekeeper and rustfs up; init jobs exited 0 |
| Web through nginx | `/`, `/theme-init.js`, `/config.js` 200; CSP allows only the local Keycloak |
| API through the web proxy | `/api/healthz`, `/api/readyz` 200 |
| Sign-in | Keycloak login form → password for `alice` → code → PKCE token → `/api/v1/me` 200 (personal workspace, tenant_admin) |

## Session 5, 2026-11-27: local build cost and Docker context (TD-049)
| Check | How | Result |
|---|---|---|
| Docker context before | Docker matching rules over the repository, no `.dockerignore` | 45,919 files, 11.5 GB per build |
| Docker context after | same, with the allow-list | 298 files, 2.7 MB; every COPY source present; nothing forbidden |
| Check catches faults | allow-list without `services/stats` | fails: `COPY services/stats would find nothing` |
| Release build cost | clean `cargo build --release --jobs 3` (rdl-api, rdl-worker), compiler memory sampled every 2 s | 620 crates, 2,244 s on 2 cores, peak 2.7 GB |

## Session 5, 2026-11-27: workspace brand (TD-048)
| Check | How | Result |
|---|---|---|
| API | `tests/branding.rs`: members read, non-admin PUT 403, non-member 404, admin sets (normalised), 5 invalid colours 422, null restores default, 2 audit events | pass |
| Rust workspace | clippy `-D warnings`; `cargo test --workspace` | pass; 202 tests |
| Web | typecheck, lint, vitest, build | pass; 84 tests |
| Faults caught | brand never applied, applied before save, default not restored (web); members unable to read (API) | each fails its test |
| Local IdP origin rule | 7 URLs incl. look-alikes (`localhost.evil.com`, `localhost:8180@evil.com`) | only https and loopback http accepted |
| OpenAPI | contract regenerated; web types regenerated | pass |

## Session 5, 2026-11-27: themes in the web app (TD-047)
| Check | How | Result |
|---|---|---|
| Web suite | typecheck, lint, vitest, production build (Node 24.22.3) | pass; 83 tests (65 + 18 new theme tests) |
| Theme unit tests | every theme sets all 10 neutral roles in light and dark; no unstyled or unlisted theme; no corner radius anywhere; every named font has a bundled face; boot script = app logic for 7 stored states; switching through both controls applies, persists and stays in step; follows the device; brand colour applies and resets; stored choice restored | pass; 7 deliberate faults (missing token, different boot default, mode not applied, rounded corner, not saved, ignoring device change, missing font) each fail |
| Real browser | Chrome, production build, real API (dev sign-in, real Postgres with row-level security); switching only through the UI, 5 themes × light/dark | all pass: root attributes, page background = theme token, theme font loaded (and Newsreader display in Atlas), weight ≤ 300, 0 rounded corners, layout per theme (rail / icon bar / top bar / brand plane), no overflow at 1440px or 390px, contrast ≥ 4.5:1 for text, muted text, links, text on brand, danger and success (lowest 5.32), axe 0 violations on Projects and Settings, live switch identical to a fresh load |
| Brand colours | yellow, purple, green, near-white brands × 5 themes × 2 modes | text on brand, links ≥ 4.5:1 in all 40 |
| No flash | app bundle blocked; boot script alone | stored theme and mode applied, background already correct |
| Browser test catches faults | Console layout rule removed and boot script mode broken in the built files | 5 failures reported |

## Session 5, 2026-11-27: container hardening (TD-046)
| Check | How | Result |
|---|---|---|
| API runtime assembly | `assemble-rootfs.sh` into an empty root, `chroot --userspec=10001` | `rdl-api` starts (stops at its own config check); 4 system libraries + loader; no `/bin/sh` |
| Stats runtime assembly | same, with Python 3.13.18 and the pinned engine packages | numpy 2.5.5, SciPy 1.18.1, statsmodels 0.15.0, ssl, sqlite3 load; `python -I -m rdl_stats` returns a Welch t-test from Parquet |
| Web on Node 24.22.3 | typecheck, lint, test, production build | pass; 65 tests |
| Pin check | `scripts/check-image-pins.sh` | OK; three deliberate breakages (unpinned Dockerfile base, unpinned compose image, exception in a production Dockerfile) each FAIL |
| Pin script | `scripts/pin-images.sh` against a stub registry | all 4 exceptions rewritten to `tag@digest`, list emptied, mount path untouched |
| Trivy config | Trivy 0.76.2 (SHA-256 verified) | Dockerfiles 0 findings; rendered staging, production and dedicated overlays 0 HIGH/CRITICAL |
| Workflows | actionlint 1.7.12 (+ shellcheck) | pass; new steps clean |
| Image build, Trivy image scan, no-shell check | CI `containers` job | **not run**: GitHub Actions blocked (KI-034, KI-036) |

## Session 5, 2026-11-27: column meanings, join suggestions, review (US-5.3–5.5)
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-ingest --lib semantic`, `-p rdl-lake --lib suggest`, `-p rdl-db --lib suggestions` | names, units, dates, contacts and categories; ambiguous day/month flagged; pattern sampling bounded; role list equals the API's; candidates ranked by name; overlap orients and grades the join; SQL identifiers quoted; decisions validated |
| Ingest | `cargo test -p rdl-ingest --test ingest` | stored profiles carry meanings; still no raw values |
| DB | `cargo test -p rdl-db --test suggestions` | a refresh updates proposed rows only, removes vanished ones, never changes a decided one; another tenant sees nothing |
| Mutation | refresh upsert without its `status = 'proposed'` guard | DB test FAILED, as expected; restored |
| API | `cargo test -p rdl-api --test suggestions` | real CSVs through ingest, lake and the job: visits.student_id → students.student_id many-to-one, coverage 1.0 and 0.9; meanings for kg, email, date and ids; no values stored; one job while queued; accept, reject, correct, invalid 422s, undo; refresh keeps decisions; audit 2 refreshes and 4 decisions; other tenant 403/404; archived 409 |
| Search | same API test | "contact", "kg" and "date" find the right tables; after rejecting the contact meaning it no longer matches; the corrected unit "g" matches |
| Mutation | rejected meanings kept in `meaning_terms` | API test FAILED, as expected; restored |
| UI check (search) | separate agent, one line | hint and page description reworded to the family's list style (no serial comma, shorter) |
| Copilot | `cargo test -p rdl-ai --test copilot the_plan_sees_only_accepted_suggestions_and_no_sensitive_ones` | accepted join and corrected meaning in the plan prompt; rejected, proposed and sensitive ones absent |
| Mutation | sensitive-column filter removed from the copilot context | test FAILED, as expected; restored |
| Found by test | overlap query rejected by DataFusion (unnamed scalar subqueries) | fixed with aliases; failed pairs now counted in the job result |
| Web | typecheck (incl. contract), lint, test | pass; **65 tests** |
| UI check | separate agent, two regions, six lines | all match; plant (hand-coloured span instead of `Badge`) caught; fixed what it found: intro paragraph class, import order, own-key label lookup, "corrected" only when the edit differs |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **201 passed / 0 failed** |

## Session 5, 2026-11-27: documents (US-3.3)
| Suite | Command | Result |
|---|---|---|
| API | `cargo test -p rdl-api --test documents` | PDF and Markdown become ready documents; an infected file is rejected; no table and no profile for documents; downloads are byte-identical; a CSV original downloads, then 403 once its table is restricted; another tenant blocked; downloads off gives 403; audit: 3 successes, 2 refusals |
| Web | typecheck (incl. contract), lint, test | pass; **62 tests** |
| Mutation | document gating removed on the file page | test FAILED, as expected; restored |
| Ingest | `cargo test -p rdl-ingest` | a PDF renamed `.csv` is now rejected as a mismatch, not as non-UTF-8 (expectation updated) |
| UI check | separate agent, three lines | all match; plant (bare `<button>` with literal padding) caught |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **187 passed / 0 failed** |

## Session 5, 2026-11-27: project activity feed (US-3.4)
| Suite | Command | Result |
|---|---|---|
| API | `cargo test -p rdl-api --test design project_activity_lists_what_was_done_newest_first` | empty at first; three events newest first with the actor; paging by `before` with no event twice; another tenant gets 404 or 403 and sees nothing |
| Web | typecheck (incl. contract), lint, test | pass; **60 tests** (links per kind; 20 events, then older; empty state) |
| UI check | separate agent, three lines | all match; plant (`<a href>` instead of `Link`) caught; fixed what it found: status labels and badges, first load and failure replace the card, the unknown-actor fallback, the empty state shown only for an empty project |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **185 passed / 0 failed** |

## Session 5, 2026-11-27: research design (US-3.2)
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-db --lib design` | each kind's fields checked and normalised; unknown kinds, statuses, roles and dates refused |
| API | `cargo test -p rdl-api --test design` | one of each kind; six invalid inputs give 422, including evidence not in the project; status update; the kind cannot change; another tenant gets 404 or 403 and cannot cite this project's report; archived: create and delete give 409, allowed again after restore; 4 creates, 1 update and 1 delete audited |
| Copilot | `cargo test -p rdl-ai --test copilot the_plan_sees_the_research_design_but_not_sensitive_variables` | the plan prompt has the hypothesis and the variable; the variable on a sensitive column and the note are absent |
| Mutation | sensitive-column filter disabled | test FAILED, as expected; restored |
| Web | typecheck (incl. contract), lint, test | pass; **58 tests** |
| UI check | separate agent, five lines | all match; plant (hand-written error box) caught; fixed what it found: a visible h2, no nested labelled regions, import order |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **184 passed / 0 failed** |

## Session 5, 2026-11-27: isolation across data layers, job telemetry
| Suite | Command | Result |
|---|---|---|
| Isolation | `cargo test -p rdl-api --test isolation` | tenant B, knowing every id of tenant A, gets 404 or 403 from 49 checks across storage, search, query, statistics, reports, exports and copilot runs and traces, under both tenants' paths; no body carries A's marker; A's alias does not resolve in B's project; B's AI context has no tables. **Found:** rejecting A's copilot run answered 409 (suggesting it exists); fixed to 404 |
| Telemetry | `cargo test -p rdl-api --test telemetry_jobs` | `job` span exported with kind; the handler's span is its child in the same trace; `rdl.job.duration` and `rdl.job.queue_wait` carry kind and outcome only |
| Mutation | the handler spawned without the job span | test FAILED ("the handler runs inside the job span"), as expected; restored |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **181 passed / 0 failed** |

## Session 5, 2026-11-27: approving the SQL without its analysis
| Suite | Command | Result |
|---|---|---|
| Copilot | `cargo test -p rdl-ai --test copilot the_sql_can_be_approved_without_its_analysis` | no statistics run exists; the plan loses its analysis; the answer cites E1 only; the audit event records `analysis_skipped` |
| Web | typecheck (incl. contract), lint, test | pass; **56 tests**; the box is ticked by default; unticking sends `skip_analysis` |
| UI check | separate agent, three lines | all match; plant (inline style in place of `field`) caught |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **179 passed / 0 failed** |

## Session 5, 2026-11-27: p-value bounds and readable analysis names
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-ai --lib verify` | "p < 0.001" verified against p = 0.0002; "p > 0.05" refused; a bound citing evidence without p-values refused |
| Mutation | `bound_holds` always true | test FAILED (`[true, true, true]`), as expected; restored |
| Web | typecheck, lint, test | pass; **55 tests**; the copilot shows "Compare means (t-test)" |
| UI check | separate agent, three lines | all match; plant (capitalised raw name) caught; fixed what it found: an own-key check for the fallback, a blank line |
| CI | GitHub Actions | **not run from 7a130e3 on: account billing (KI-034)** |

## Session 5, 2026-11-27: statistics engine sandbox (KI-027)
| Suite | Command | Result |
|---|---|---|
| Sandbox | `cargo test -p rdl-stats --lib sandbox` | sandboxed child reads `/usr`; reading a secret, writing a file and a TCP connection to a listening port are all denied; without the sandbox the secret is readable (the test can see) |
| Mutation | the child skips `landlock_restrict_self` | test FAILED (`secret:allowed write:allowed tcp:allowed`), as expected; restored |
| Engine | `cargo test -p rdl-stats` with the real engine | analyses succeed inside the sandbox (input file allowed); the applied level is recorded in the engine metadata |
| Smoke (CI) | statistics run in the `stats` container records `landlock-abi…` | pending CI (also shows the container's default seccomp allows Landlock) |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **177 passed / 0 failed** |

## Session 5, 2026-11-27: rate limiting and hash-pinned engine dependencies
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-api --lib ratelimit` | burst, then the rate, then refill; separate callers; never above the burst; 0 = off |
| API | `cargo test -p rdl-api --test api requests_are_rate_limited_per_caller` | the 4th request in a burst of 3 gets 429 with Retry-After; another token is unaffected; `/healthz` never limited |
| Manifests | kustomize + kubeconform (production) | valid with the ingress limits |
| Engine | fresh venv, `pip install --require-hashes --only-binary=:all: -r requirements.lock`, `pytest` | installs; **18 passed** (R reference results unchanged) |
| Lock | `pip-compile` from `requirements.in` vs `requirements.lock`; `pip-audit --require-hashes` | identical; no known vulnerabilities |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **176 passed / 0 failed** |

## Session 5, 2026-11-27: threat model (DG-7)
| Suite | Command | Result |
|---|---|---|
| Isolation | `cargo test -p rdl-db --test tenant_isolation every_tenant_table_has_forced_row_level_security` | every table with `tenant_id` has RLS enabled and forced |
| Mutation | `NO FORCE ROW LEVEL SECURITY` on `reports` | test FAILED naming `reports`, as expected; restored |
| Review | each claim in the threat model checked against code and tests | one claim (a schema test for forced RLS) had no test; the test was added |

## Session 5, 2026-11-27: per-tenant AI provider
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-api --lib config` | named providers load from `RDL_AI_PROVIDERS__<NAME>__*`, key from a file; a bad name is refused |
| Copilot | `cargo test -p rdl-ai --test copilot runs_use_the_workspaces_named_provider` | the run copies the policy's provider; plan and interpretation both go to it (default never called) even after the policy changes; new runs follow the new policy; a removed provider fails the run, naming it |
| API | `cargo test -p rdl-api --test ai` | `/v1/ai/providers` lists default then named, never the key, needs auth; policy accepts a known name, 422 for unknown; omitted provider = default |
| Web | typecheck (incl. contract), lint, test | pass; **55 tests** (select hidden with one provider; save and clear the choice) |
| UI check | separate agent, four checklist lines | all match; plant (bare `<select>`) caught |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **172 passed / 0 failed** |

## Session 5, 2026-11-27: audit coverage
| Suite | Command | Result |
|---|---|---|
| Copilot | `cargo test -p rdl-ai --test copilot copilot_outcomes_are_audited` | plan, answer (verified, evidence ids), reject and failure each audited once for their run |
| Mutation | the event in `ai_update` not written | test FAILED, as expected; restored (a first attempt did not apply because of formatting; redone) |
| API | `query.rs` background runs; `uploads.rs` profile | `query.complete` success for the run; `dataset_file.profile_read` for the file |
| Engine | copilot statistics test | `stats.complete` carries the run's output hash |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **170 passed / 0 failed** |

## Session 5, 2026-11-27: project export archive
| Suite | Command | Result |
|---|---|---|
| API | `cargo test -p rdl-api --test export` | outsider refused; 202 then the same export while one runs; download before ready 409; archive bytes and SHA-256 match the listing; tables, originals (byte for byte), full history, manifest hashes all correct; restricted table's data and original withheld with a note; downloads off → metadata and history only; archived project exportable; 2 exports and 2 downloads audited |
| Mutation | sensitivity check removed from the export | test FAILED (restricted table and original exported), as expected; restored |
| Retention | `cargo test -p rdl-api --test retention` | still passes with migration 0023 |
| Web | typecheck, lint, test | pass; **53 tests** (export, polling, download offered when finished) |
| UI check | separate agent, five checklist lines | all match; plant (bare `<button>`) caught; fixed what it found: status words, `formatBytes`, download fallback message |
| Smoke (CI) | export of the archived smoke project on Lakekeeper + RustFS, checksum, contents | pending CI |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **169 passed / 0 failed** |

## Session 5, 2026-11-27: copilot statistics tools
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-ai --lib verify` | numbers must be in the evidence a claim cites (E2 numbers do not verify an E1-only claim) |
| Copilot | `cargo test -p rdl-ai --test copilot` (real engine) | t-test proposed → nothing runs before approval → approved → stats run pinned to the query's snapshot → answer cites E2 with its run id and output hash; claims checked per evidence; draft cleared |
| Copilot | same | unknown type, sensitive column, unknown table and a missing parameter are each left out with a limitation; the SQL still reaches approval |
| Mutation | analysis input not checked against the AI policy | test FAILED (the sensitive-column analysis kept), as expected; restored |
| Web | typecheck, lint, test | pass; **52 tests** (plan shows the analysis; E2 line and link) |
| UI check | separate agent, three checklist lines | all match; calibration plant (inline style instead of `meta`) caught. Noted: raw analysis names, not the Analyze page's labels |
| CI (ecd880e) | rust, web, manifests | green (KI-032 fix confirmed); release: images built, attestation refused on a private user repository, now conditional |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **168 passed / 0 failed** |

## Session 5, 2026-11-27: deployment packaging, flags, file secrets
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-api --lib config` | `RDL_X_FILE` secrets; the k8s base ConfigMap is a valid production config, and without the scanner setting it is refused |
| API | `cargo test -p rdl-api --test sso` | `GET /v1/features` needs auth and reports the configured capabilities |
| Manifests | `kustomize build … \| kubeconform -strict -kubernetes-version 1.31.0` | base 18, staging 18, production 19, dedicated 18 resources valid; production and dedicated render pinned `v0.1.0` images (a first version rendered `:latest`, found and fixed) |
| Web entrypoint | dry run | CSP and headers, `/config.js`, `/api/` proxy; invalid upstream, upload limit and non-https authority refused |
| CI race | `data_is_minimised_and_fenced` in run 45908618133 | failed on a race creating `rdl_policy`; fixed in the test helper (KI-032) |
| Workspace | fmt, clippy, `cargo test --workspace` | clean; **165 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **52 tests** (features hide routes; runtime config) |

## Session 5, 2026-11-27: SSO role mapping
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-db --lib sso` | most privileged group wins; single-string claim; domain needs a verified email; validation (no platform_admin, no admin domains, claim syntax, domain normalization) |
| API | `cargo test -p rdl-api --test sso` | invalid mapping 422; a non-admin cannot edit (403); groups join → role change → removal on sign-in; verified domain → read_only; an invited member and the creator are never changed; disabled mapping changes nothing; all changes audited |
| Mutation | the source guard removed | test FAILED (an invited member's role changed), as expected; restored |
| Workspace | fmt, clippy, `cargo test --workspace --locked` | clean; **163 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **49 tests** (2 new settings tests: retention, downloads, SSO mapping with a server validation message; non-admin message) |

## Session 5, 2026-11-27: archive, erasure, retention
| Suite | Command | Result |
|---|---|---|
| API | `cargo test -p rdl-api --test retention` | archive refused while jobs run (409); archived: reads work, report/upload/table edit → 409; restore then write; deletion: wrong title 422, accepted 202, again 409, restore refused; job succeeds; project 404; no stored objects; no lake files; `project.delete` audited with counts; archive/restore/request kept in audit; retention sweep queues only the project past 30 days, once |
| Mutations | `purge_table` → `drop_table` | test FAILED (lake files remain), as expected; restored. A first version of the lake-file assertion was found vacuous (wrong id form) and fixed before this check |
| Workspace | fmt, clippy, `cargo test --workspace --locked` | clean; **160 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **47 tests** (2 new lifecycle tests) |
| Smoke (CI) | archive and erase the smoke project on Lakekeeper + RustFS | pending CI |

## Session 5, 2026-11-27: sensitivity labels
| Suite | Command | Result |
|---|---|---|
| Unit | `cargo test -p rdl-ai policy`, `-p rdl-core` | AI SQL check (names, quoted names, `*`, `t.*`, literals, comments, multiplication); only admins and stewards classify |
| API | `cargo test -p rdl-api --test sensitivity` | suggestion (`email`); a researcher cannot classify (403, audited as denied); bad label/column → 422; steward classifies; results viewable but CSV blocked (`export_blocked`, audited); copilot prompt omits the column and its values, refuses SQL naming it and `SELECT *`; a restricted table is absent from the model's context and cannot be queried; a confidential download succeeds and is audited with its label |
| Mutation | plan validation without the AI SQL check | test FAILED (plan reached approval), as expected; restored |
| Workspace | fmt, clippy, `cargo test --workspace --locked` | clean; **159 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **45 tests** (2 new: steward applies the suggestion and saves; researchers see the label and the suggestion only) |

## Session 5, 2026-11-27: project-level access
| Suite | Command | Result |
|---|---|---|
| API | `cargo test -p rdl-api --test project_access` | 1 end-to-end test: non-owner cannot restrict (403); restricting makes the owner a member; non-members get 404 on the project, files, members, reports, uploads, and the project is absent from listings; unknown email or role → 422; a read-only member reads but report/upload writes → 403 and cannot manage access; a researcher member writes; a removed member is hidden again; reopening restores visibility; audited |
| Mutations | projects policy ignoring visibility; trigger not checking writing roles | both FAILED the test, as expected; restored |
| Regressions found | infinite RLS recursion (helpers run as the caller); `INSERT … RETURNING` of a job with a foreign project hit RLS (403) before the FK (404) | fixed: helpers are SECURITY DEFINER under `rdl_policy`; visibility helper redefined; existing cross-tenant test passes |
| Workspace | fmt, clippy `--locked -D warnings`, `cargo test --workspace --locked` | clean; **156 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **43 tests** (2 new Access card tests) |
| CI | M6 run 45767330325 | **green** on all jobs (stats-worker image, smoke with pinned rerun and report bundle) |

## Session 5, 2026-11-26: M6 reports
| Suite | Command | Result |
|---|---|---|
| rdl-reports | `cargo test -p rdl-reports` | 3 unit: block validation (unknown types/fields, sizes, templates); HTML escapes title/text/labels, no `<script>`, CSP meta, SVG, key results; Markdown escapes line-start control and table pipes, no hash on drafts |
| API | `cargo test -p rdl-api --test reports` (with the engine) | template blocks; invalid block 422; foreign run id → missing block + caveat, finalize 422; document with Q1 preview rows and S1 methods/data versions; finalize → hash; edit/finalize again 409; new data after finalize leaves the frozen document identical; md/html (user HTML escaped)/bundle (all files, manifest hash and file list); unknown format 404; other tenant 404; report.create/update/finalize/export audited |
| Flaky test found | `rdl-stats` engine test failed 1 in 5 with `Broken pipe`: a responding engine that had not read stdin was treated as failed | fixed in `run_engine` (BrokenPipe on write is not fatal); 10/10 runs pass |
| Workspace | fmt, clippy `--locked -D warnings`, `cargo test --workspace --locked` | clean; **155 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **41 tests** (2 new: create, add evidence, reorder, save, sandboxed preview, named finalize confirmation, read-only final with hash, bundle download; cancel keeps edits) |
| CI | run 45765106076 (M5): rust **green** (engine pytest, pip-audit, real-engine Rust tests), web **green**, containers pending | a4930c3 (M6): pending |

## Session 5, 2026-11-26: M5 statistics
| Suite | Command | Result |
|---|---|---|
| Engine | `python -m pytest -q` in `services/stats` (pinned venv) | **18 passed**: Welch and paired t-tests match R `t.test(sleep)` (t, df, p, CI); ANOVA matches R `aov(PlantGrowth)` (F, p, SS) and `TukeyHSD`; Anscombe I r/slope/intercept/R²; Fisher tea tasting p = 0.4857; chi-square by hand; describe; bad params; the CLI is byte-identical across runs; errors are structured; a 16 MB memory limit stops the engine |
| rdl-stats | `RDL_TEST_STATS_PYTHON=… cargo test -p rdl-stats` | 3 unit + 2 integration: real engine end to end (Welch result, input stored, script); pinned rerun **identical output hash**; latest rerun after a new version differs (11 rows); regression; invalid params; input over the limit refused; cross-tenant NotFound; clean env, empty cwd, deadline kill, junk output |
| Mutations | `.env_clear()` removed; pins ignored | both FAILED their tests, as expected; restored |
| API | `cargo test -p rdl-api --test stats` | 503 when off; 4 validation cases (422); queued SQL quoted; cross-tenant 404; pinned rerun before data read → 409; with the engine: result, pinned rerun same hash, list, input CSV (7 lines), code contains the hash |
| Workspace | `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -D warnings`, `cargo test --workspace --locked` | clean; **151 passed / 0 failed** |
| Web | typecheck, lint, test | pass; **39 tests** (3 new Analyze tests: params by design, numeric-only measures, diagnostics, caveats, chart with source, code download, pinned rerun identical, latest rerun comparison, failure message) |
| CI | run 45761195183 (M4) | **green** (rust, web, containers). 624f1e4 (M5): pending |

## Session 5, 2026-11-26: M4 copilot
| Suite | Command | Result |
|---|---|---|
| Workspace | `cargo test --workspace` (local Postgres 16) | **145 passed / 0 failed** (REST tests skip locally) |
| Copilot crate | `cargo test -p rdl-ai` | 4 integration tests (full flow; minimized and fenced context; unsafe SQL rejected then repaired; policy gate and tenant isolation) + verify unit tests; mutation-checked |
| Copilot API | `cargo test -p rdl-api --test ai` | 1 end-to-end test: off by default (403), policy on, ask (202) → plan → edited DELETE refused (403) → approve → verified answer, 6 trace steps, cross-tenant 404, no provider → 503 |
| fmt / clippy | `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| OpenAPI | `UPDATE_OPENAPI=1 cargo test -p rdl-api --test openapi` + codegen | regenerated; 3/3 |
| Web | `pnpm typecheck`, `pnpm lint`, `pnpm test` | pass; **36 tests** (2 new copilot tests) |
| CI | run 45753992432 (b8e8f4b, M3 + search) | **green**. 825fc03 (M4): pending |

## Session 4b, 2026-11-26: US-6.2
| Suite | Command | Result |
|---|---|---|
| Workspace | `cargo test --workspace --locked` (local Postgres 16) | **108 passed / 0 failed**; the 2 REST tests skip locally |
| fmt / clippy | `cargo fmt --all`, `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| Web | `pnpm typecheck`, `pnpm lint`, `pnpm test`, `pnpm build` | pass; **25 tests** |
| Mutations | idempotency guard / tenant table location / ready-file check removed | each FAILED its test, as expected; restored |
| CI run 45734113690 | rust, web, containers | Tests and containers green (smoke: table written via Lakekeeper with vended credentials, location `s3://rdl-dev/tenants/{t}/projects/{p}/silver/tables/ds_…`, catalog snapshot = registry). REST tests 2/2 incl. KI-022 denial. **Dependency audit FAILED**: libsqlite3-sys 0.30.1 and rsa 0.9.10 via sqlx 0.8 (KI-024) |
| Fix | Dropped the SQL-catalog feature; `cargo update -p libsqlite3-sys --precise 0.40.0` | Workspace 108/108 again; CI run 45736349959: **all green** (rust incl. dependency audit and REST/KI-022 tests, web, containers smoke) |

## Session 4, 2026-11-25: DG-1 spike (`spikes/dg1-iceberg`, Rust 1.97.0, PostgreSQL 16)
| Configuration | Command | Result |
|---|---|---|
| Memory catalog + local FS | `cargo test` | 9 passed / 0 failed |
| SQL catalog (Postgres) + local FS, fresh DB | `DG1_SQL_URL=… cargo test` | 7 passed / 1 failed: c02 hit a `pg_type` unique violation from the parallel catalog bootstrap (finding, KI-020) |
| SQL catalog (Postgres) + local FS, bootstrapped | same, 3 runs | 8 passed / 0 failed each run (before C9 was added), then C9 passed on both catalogs |
| Mutation: snapshot pin removed (C3), expiry removed (C6) | `cargo test` | C3 and C6 FAILED, as expected. Restored: 9/9 |
| fmt / clippy | `cargo fmt`, `cargo clippy --tests` | clean |
| DG-5 query controls | `cargo test --test dg5_query_controls` (3 runs) | 6 passed / 0 failed each run. First run: d03 FAILED because reservations were read immediately after the error (sibling partitions release asynchronously); with a ≤1 s wait it reached 0 in 20 ms |
| DG-5 mutations | whole catalog registered / SQL options off / unbounded pool | d01 FAILED (returned tenant B's row) / d02 FAILED / d03 FAILED, as expected. Restored: 6/6 |
| CI run 45726584969 (first Lakekeeper run) | REST + STS warehouse, client-held keys | 2 passed / 7 failed: RustFS `InvalidRequest: invalid token2` (mixed static keys and vended credentials) |
| CI run 45727035654 | REST client keys (STS off) / REST vended only | 9/9 and 9/9 (+ DG-5 6/6 each) |
| CI run 45727396689 | All 7 configurations; vended loadTable config printed (key names only); mixed-credentials step | All required steps green; mixed step fails as expected (continue-on-error) |
| CI run 45671708240 (`dg1-spike.yml`) | memory+FS, SQL+FS, memory+S3 (RustFS 1.0.6), SQL+S3 | 9 passed / 0 failed in each of the four configurations (C8 skips itself on the memory catalog). Main `ci` run 45671708225: green |

## Session 1, 2026-11-25 (cloud workspace: Rust 1.97.0, PostgreSQL 16.15, Node 22.23.5, pnpm 10.28.0)
| Suite | Command | Result |
|-------|---------|--------|
| Rust fmt | `cargo fmt --all --check` | PASS |
| Rust lint | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (0 warnings) |
| rdl-core unit | `cargo test -p rdl-core` | 7 passed / 0 failed |
| rdl-db tenant isolation (real Postgres, non-superuser role) | `cargo test -p rdl-db` | 11 passed / 0 failed |
| rdl-api config unit | `cargo test -p rdl-api --lib` | 1 passed / 0 failed |
| rdl-api HTTP integration | `cargo test -p rdl-api --test api` | 7 passed / 0 failed |
| **Rust total** | `cargo test --workspace` | **26 passed / 0 failed** |
| Web lint | `pnpm lint` (oxlint) | PASS |
| Web types | `pnpm typecheck` (tsc strict) | PASS |
| Web unit/component | `pnpm test` (Vitest) | 5 passed / 0 failed |
| Web build | `pnpm build` | PASS (338 kB JS, 103 kB gzip) |
| Web deps | `pnpm audit --prod` | No known vulnerabilities |

### Mutation checks (tests proven to catch regressions)
- RLS disabled in the migration: 3 isolation tests FAILED, as expected. Restored: 10/10 pass.
- `authorize()` call removed from the API: `roles_are_enforced_on_every_operation` FAILED, as expected. Restored: pass.

### End-to-end smoke test (real binary, local Postgres)
- Start as superuser: refused ("database role bypasses row-level security"). PASS
- Start as `rdl_api` with migrations through the owner URL: `/readyz` returned `ready`. PASS
- `GET /v1/me` with a dev token: 200, personal tenant provisioned, role tenant_admin. PASS
- `GET /v1/me` without a token: 401. PASS
- `x-request-id` present on responses. PASS

### Not executed
- `cargo audit`: not installed locally; runs in CI.
- Docker compose stack and Dockerfile: no Docker daemon available (KI-003).
- GitHub Actions CI: no remote (KI-005).

## Session 1 (continued): first GitHub Actions CI run, 2026-11-25
Run [45618681720](https://github.com/praburaj0605/research-intelligence-lakehouse/actions/runs/45618681720) on commit `63d2078`: **success**.
| Job | Steps | Result | Duration |
|-----|-------|--------|----------|
| rust | fmt check, clippy `-D warnings`, `cargo test --workspace --locked` (Postgres 16 service), `cargo audit` | ✅ success | 12m 01s (cold cache; most of it building cargo-audit from source) |
| web | `pnpm install --frozen-lockfile`, lint, typecheck, test, build, `pnpm audit --prod` | ✅ success | 17s |

This confirms the test suite passes on a clean machine, not just in the dev workspace, and that `cargo audit` finds no known vulnerabilities.
Follow-up in the same session: the CI workflow now uses `actions/checkout@v5` and `setup-node@v5` (Node 20 deprecation warning) and a prebuilt `cargo-audit` (`taiki-e/install-action`). Result of that run is recorded below.
Run [45620806828](https://github.com/praburaj0605/research-intelligence-lakehouse/actions/runs/45620806828) on commit `029b091`: **success**. rust 1m06s (was 12m01s), web 20s. Remaining annotation: `pnpm/action-setup@v4` targets Node 20 (KI-012).

## Session 2, 2026-11-25
| Suite | Result |
|-------|--------|
| `cargo fmt --check`, `cargo clippy -D warnings` | PASS |
| `cargo test --workspace` | **49 passed / 0 failed** (core 7, config 3, db isolation 11, db audit 7, api 9, oidc 8, telemetry 1, openapi 3) |
| web lint, typecheck (incl. contract checks), build | PASS (bundle 518 kB / 155 kB gzip, KI-014) |
| web Vitest | **17 passed / 0 failed** |
| CI run 45629627704 | rust ✅, web ✅, containers ✅ (image build, compose boot, smoke test incl. RustFS 1.0.6) |

Mutation checks this session (each must fail when the protection is removed):
- Audit append-only trigger removed: `audit_is_append_only_even_for_the_owner` FAILED ✔
- JWKS refresh rate limit removed: `unknown_kid_spam_is_rate_limited` FAILED ✔
- Server `Project.title` type changed in the generated contract: `pnpm typecheck` FAILED ✔
- `tenant.provision` audit removed: `personal_tenant_provisioning_is_audited_exactly_once` FAILED ✔

Browser verification (real API + Vite + Chrome; light, dark, 375 px): no console errors, no horizontal overflow. Found two issues (unstyled sign-in, missing provision audit), both fixed.

## Session 2 (continued), 2026-11-25: M1 work
| Suite | Result |
|-------|--------|
| `cargo test --workspace` | **78 passed / 0 failed** (adds: jobs 11, storage 4 unit + 3 compat, uploads 3, ingest 2 unit + 4, RBAC +1, API jobs +1) |
| web Vitest | 17 passed / 0 failed |
| CI run 45641300555 | rust ✅ (incl. storage suite against RustFS 1.0.6, `RDL_REQUIRE_S3=1`), web ✅, containers ✅ (compose: API + worker + RustFS; smoke test uploads a CSV and sees it ingested: status=ready, rows=3) |
| Local multi-process run | API + rdl-worker as separate processes, local storage: full smoke test passed |

Mutation checks: lease fencing removed → `expired_lease_is_recovered_and_the_stale_worker_is_fenced_out` FAILED ✔; actor re-validation removed → `revoked_access_stops_queued_work` FAILED ✔.
Real defects caught by tests: axum's default 2 MB extractor limit silently capped 16 MiB parts (fixed: `DefaultBodyLimit::disable()` on the parts route).

## Session 3, 2026-11-25: known-issue fixes
| Suite | Result |
|---|---|
| `cargo test --workspace` | **87 passed / 0 failed** |
| web lint, typecheck, Vitest, build | PASS, 17/17, main chunk 445 kB |
| CI run 45649353532 | rust ✅ (incl. RustFS suite + **real Keycloak 26.4 OIDC check, 10/10**), web ✅ (Corepack, no Node 20 annotation), containers ✅ (incl. **EICAR rejected by real ClamAV 1.4**) |

Mutation check: verified-email requirement removed → `invitations_need_a_verified_email_from_the_identity_provider` FAILED ✔.
Real defect found: email squatting via unverified emails in the unique `users.email` column (fixed).

### Session 3: profiling
`cargo test --workspace`: **92 passed / 0 failed**. CI run 45655691497: rust ✅, web ✅, containers ✅ ("worker profiled the file (status=200, rows=3)").

- 2026-12-20: new suites platform (4), owners (4), teams (2), plan_quotas (1) pass; mutation checks recorded in TD-072 to TD-075. Full-workspace rerun still due.
- 2026-12-20: full backend regression (core, db, jobs, lake lib tests plus every rdl-api, rdl-jobs, rdl-db integration test file, run one at a time because of disk space): all pass, including the new teams, tenant_erasure, plan_quotas suites.

## 2026-12-20 web
Full web suite: 25 files, 130 tests pass; typecheck and lint clean. New `features/access/access.test.tsx` (8 tests); a UI mutant (fair-share value off by one) was killed.
Backend regression 2026-12-20: all 41 rdl-api integration test files pass, run one at a time.

2026-12-20: new route sweep over the whole contract (anonymous and foreign member): no leak; mutant (readiness probe not listed public) killed. workspace_owners and platform usage tests added.
Backend regression 2026-12-20 (after 0055, 0056): all 42 rdl-api test files pass; web 133 tests; clippy and fmt clean.

2026-12-20: pilot rehearsal test (W1, W2, W5) over synthetic education files passes; mutant killed.
