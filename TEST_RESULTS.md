# Test Results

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
