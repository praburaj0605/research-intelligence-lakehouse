# Known Issues and Blockers
_Last updated: 2026-11-25 (Session 3)_

| ID | Sev | Description | Status |
|----|-----|-------------|--------|
| KI-001 | — | Requirements undefined | RESOLVED (specs in `docs/specs`) |
| KI-002 | — | Repo in ephemeral workspace | RESOLVED (repo on `D:\researchDataLake\platform`) |
| KI-003 | — | Compose/Dockerfile never executed | RESOLVED: CI `containers` job builds and boots the stack and runs `deploy/dev/smoke_test.py` |
| KI-004 | — | RustFS image unpinned | RESOLVED: `rustfs/rustfs:1.0.6@sha256:ee7170…`; bind mount replaced by named volumes (RustFS runs non-root) |
| KI-005 | — | CI never run (no remote) | RESOLVED: pushed to private GitHub repo; see TEST_RESULTS.md for the first CI run |
| KI-006 | — | OIDC never tested against a real IdP | RESOLVED: CI runs the API in oidc mode against Keycloak 26.4 (`deploy/dev/keycloak/`): real RS256 tokens, tampering, verified vs unverified invitation acceptance. Still validate the pilot institution's own IdP (Entra/Okta) during M7 |
| KI-007 | Low | `rust-toolchain.toml` removed because the cloud workspace can't reach static.rust-lang.org. Version pinned to 1.97.0 in CI; MSRV in Cargo.toml. | ACCEPTED |
| KI-008 | — | User row upserted on every request | RESOLVED: subject→user cache (`auth/user_cache.rs`), upsert only on miss, claim change or TTL; test asserts 1 write per 10 requests |
| KI-009 | — | Member add revealed registered emails | RESOLVED: every add is an invitation (identical 202 + audit event, no emails in audit); accepted only with an IdP-verified email. Also fixed an email-squatting lockout found by the tests |
| KI-010 | Info | Device VM is 2 CPU / 3 GB with no Rust or Docker. All builds and tests run in the cloud workspace; the device holds the repo. | ACCEPTED |
| KI-011 | Low | `Cargo.lock` is committed, but the Dockerfile uses `--locked`, so CI fails if the lock drifts. Intended; noted for awareness. | ACCEPTED |
| KI-013 | — | Non-member probes only in app logs | RESOLVED: append-only `security_events` (insert-only for the API, readable only by `rdl_security_reader`) |
| KI-014 | — | Web bundle over 500 kB | RESOLVED: route-level code splitting + lazy oidc-client-ts; main chunk 445 kB |
| KI-015 | Med | Container images can't be pulled in the cloud workspace (Docker Hub and GHCR blocked) and RustFS 1.0.1 needs rustc 1.98.1 (local is 1.97.0). Container and RustFS checks must run in GitHub Actions (TD-016). | ACCEPTED |
| KI-016 | — | No malware scanning | RESOLVED: ClamAV (clamd INSTREAM) before promotion, fail closed, required outside dev/test; EICAR rejected in CI against real ClamAV 1.4 |
| KI-017 | — | Abandoned upload parts | RESOLVED: worker maintenance every 15 min (worker-only RLS policies) deletes parts, aborts sessions, audits `upload.expire` |
| KI-018 | — | Quarantine copy kept after promotion | RESOLVED: deleted after successful promotion; rejected/infected files stay quarantined for review until retention (US-10.3) |
| KI-019 | Low | Two Arrow majors in the build: product Arrow/Parquet 60, and iceberg 0.11 needs 58 (with DataFusion 54 and sqlx 0.8). Contained in `rdl-lake` (TD-018); costs build time and binary size. Converge when iceberg-rust releases on Arrow 60. | ACCEPTED |
| KI-020 | Low | The iceberg SQL catalog creates its tables at load, and that races on a fresh database. Production uses Lakekeeper (TD-019); the SQL catalog is test/fallback only, and tests bootstrap it serially. | ACCEPTED |
| KI-021 | Low | Lakekeeper is pre-1.0 (0.15.1) and vendor-led. Pinned by digest; all access goes through the iceberg `Catalog` trait, with the SQL catalog as a proven fallback. | ACCEPTED |
| KI-022 | — | Vended-credential scope unproven | RESOLVED: CI test `rdl-lake/tests/rest.rs` (Lakekeeper 0.15.1 + RustFS 1.0.6 STS): tenant A's per-table credentials read A's metadata but are denied reading or writing tenant B's table and anything outside the table (`lacked the necessary privileges`) |
| KI-023 | Low | iceberg-rust 0.11 doesn't refresh vended credentials. Mitigated: the `lake.table` job reloads the table each attempt; a single write must finish within the STS lifetime (default 3600 s). Revisit for very large files or long queries (US-6.3). | ACCEPTED |
| KI-024 | — | sqlx 0.8 (from the optional SQL-catalog feature) forced `libsqlite3-sys` down to a vulnerable 0.30 for the whole workspace (one `links = "sqlite3"` crate per build) and added rsa 0.9; `cargo audit` failed. | RESOLVED: the feature was dropped (TD-021); lockfile back to `libsqlite3-sys` 0.40.0 |
| KI-025 | Low | iceberg-rust 0.11 has no overwrite or delete, so a table cannot be replaced or have rows removed; corrections are new versions (appends) or a new table. Revisit when iceberg-rust adds overwrite (also needed for retention/erasure, US-10.3). | ACCEPTED |
| KI-026 | — | SQL queries ran only on the API runtime | RESOLVED: background runs execute on workers with their own limits (TD-024); interactive queries keep tight limits |
| KI-027 | Medium | The statistics engine runs as the same OS user and in the same network namespace as its worker. A compromised engine (for example through a malicious Parquet file exploiting pyarrow) could read the worker's environment through `/proc` and reach the database, catalog and storage. Mitigations: input Parquet is written by our own query path (never user-supplied bytes), there is no code-execution path, the child gets an empty environment, rlimits apply, and the worker container is statistics-only with a read-only root. To do before institutional use (DG-7): run the engine under a separate UID with no network (nsjail/gVisor or a sidecar), and give the statistics worker a DB role limited to `stats_runs` and jobs. | OPEN |
| KI-028 | Low | Python dependencies are version-pinned (`requirements.lock`) but not hash-pinned, and the image installs from PyPI at build time. CI runs `pip-audit` on the lock file. To do: hash-pinned lock (`pip-compile --generate-hashes`) and `--require-hashes`. | OPEN |
| KI-029 | Low | Erasure lag outside the platform: Lakekeeper may soft-delete purged tables before removing files (warehouse setting), and S3 versioning or backups keep copies by their own retention. The platform-side erasure is complete and tested (TD-032). To do: set the warehouse to hard delete for erasure-sensitive tenants, and document backup retention in the deployment runbook (US-10.5). Runbook section added (`deploy/k8s/README.md`, Erasure and backups); the warehouse setting is per deployment. | MITIGATED |
| KI-030 | — | Parallel tests raced to create the cluster role `rdl_policy` in migration 0018 (CI run 45908618133, `data_is_minimised_and_fenced`) | RESOLVED: the test helper creates every shared role first, each on its own with retries |
| KI-030 | Low | A deletion job runs as the user who requested it (or who archived the project, for retention). If that user loses access to a members-only project or leaves the tenant before the job runs, it fails or is skipped, and a tenant admin must request deletion again. | ACCEPTED |
| KI-012 | — | CI Node 20 deprecation | RESOLVED: pnpm via Corepack, `packageManager` pinned; no annotations in run 45649353532 |
