# Known Issues and Blockers
_Last updated: 2026-11-25 (Session 1)_

| ID | Sev | Description | Status |
|----|-----|-------------|--------|
| KI-001 | — | Requirements undefined | RESOLVED (specs in `docs/specs`) |
| KI-002 | — | Repo in ephemeral workspace | RESOLVED (repo on `D:\researchDataLake\platform`) |
| KI-003 | — | Compose/Dockerfile never executed | RESOLVED: CI `containers` job builds and boots the stack and runs `deploy/dev/smoke_test.py` |
| KI-004 | — | RustFS image unpinned | RESOLVED: `rustfs/rustfs:1.0.6@sha256:ee7170…`; bind mount replaced by named volumes (RustFS runs non-root) |
| KI-005 | — | CI never run (no remote) | RESOLVED: pushed to private GitHub repo; see TEST_RESULTS.md for the first CI run |
| KI-006 | Med | OIDC implemented end to end (ID-004) and tested against a mock IdP only. Validate against a real IdP (Keycloak in a Docker environment, or the pilot institution's Entra/Okta) before the pilot. | OPEN |
| KI-007 | Low | `rust-toolchain.toml` removed because the cloud workspace can't reach static.rust-lang.org. Version pinned to 1.97.0 in CI; MSRV in Cargo.toml. | ACCEPTED |
| KI-008 | Low | `AuthUser` extractor upserts the user row on every request (one write per request). Cache by subject or upsert only on `/v1/me` later. | OPEN |
| KI-009 | Low | `users` table has no RLS (global identity). `add_member_by_email` lets a tenant admin learn whether an email is registered (404 vs 201). Revisit with email invitations (US-2.2). | OPEN |
| KI-010 | Info | Device VM is 2 CPU / 3 GB with no Rust or Docker. All builds and tests run in the cloud workspace; the device holds the repo. | ACCEPTED |
| KI-011 | Low | `Cargo.lock` is committed, but the Dockerfile uses `--locked`, so CI fails if the lock drifts. Intended; noted for awareness. | ACCEPTED |
| KI-013 | Low | Cross-tenant probes by NON-members can't be written to the target tenant's audit log (the actor has no scope there), so they go to the `security` tracing target only. A platform-level security event store may be needed (DG-7). | OPEN |
| KI-014 | Low | Web bundle 518 kB (155 kB gzip), over Vite's 500 kB warning. Add route-level code splitting and lazy-load oidc-client-ts. | OPEN |
| KI-015 | Med | Container images can't be pulled in the cloud workspace (Docker Hub and GHCR blocked) and RustFS 1.0.1 needs rustc 1.98.1 (local is 1.97.0). Container and RustFS checks must run in GitHub Actions (TD-016). | ACCEPTED |
| KI-016 | High | No malware scanning of uploads (doc 01 §7, doc 02 §6 step 4). Plan: ClamAV (clamd) scan step in the ingest job before promotion from quarantine; files stay in quarantine until it passes. Required before the pilot. | OPEN |
| KI-017 | Low | Abandoned upload sessions (never completed or aborted) leave staging parts until a cleanup job exists. Add a periodic job that aborts expired sessions and deletes their parts. | OPEN |
| KI-018 | Low | The quarantine copy is kept after promotion to raw (2× storage per upload). Delete it once retention rules exist (US-10.3). | OPEN |
| KI-012 | Low | CI annotation: `pnpm/action-setup@v4` targets deprecated Node 20 (GitHub forces Node 24). Bump once a Node 24 release of the action is available. | OPEN |
