# Research Intelligence Lakehouse

Multi-tenant research data platform: a Rust and React lakehouse with research AI.
The specifications are in [`docs/specs/`](docs/specs/), converted from the blueprint documents in the parent folder.

**Start every session by reading [`PROJECT_STATUS.md`](PROJECT_STATUS.md).** It links to the other state files.

## Layout
| Path | What |
|------|------|
| `crates/rdl-core` | Domain IDs, RBAC roles, default-deny `authorize()` |
| `crates/rdl-db` | PostgreSQL control plane: migrations, tenant-scoped repositories, row-level security |
| `crates/rdl-api` | Axum HTTP API, JWT auth, tenant resolution; `dev-token` tool |
| `apps/web` | React 19 + TypeScript (strict) + Vite + TanStack Query |
| `deploy/dev` | Docker Compose stack: PostgreSQL, RustFS, API |
| `docs/specs` | Product and architecture specifications |

## Local development
```bash
cp .env.example .env
docker compose -f deploy/dev/compose.yaml --env-file .env up --build   # Postgres, RustFS, API on :8080
set -a; . ./.env; set +a
cargo run -p rdl-api --bin dev-token -- alice                          # paste the token into the web app
cd apps/web && pnpm install && pnpm dev                                # http://localhost:5173
```

### Local sign-in with a username and password
Runs the whole stack in containers, with Keycloak (test realm `rdl`) for sign-in instead of a pasted token:
```bash
cp .env.example .env    # then change the passwords in it
docker compose build api   # first time only: the heavy Rust compile, built alone (set RDL_BUILD_JOBS=3 on 8 GB Docker)
docker compose up -d       # builds the rest from cache and starts everything
```
Open http://localhost:8081 and sign in as `alice` / `alice-test-password` (also `bob` and `mallory`; these test users exist only in the local realm). Keycloak's own console is http://localhost:8180 (`admin` / `KEYCLOAK_ADMIN_PASSWORD` from `.env`).

## Tests
```bash
# Needs a PostgreSQL superuser URL; each test creates a throwaway database.
export RDL_TEST_ADMIN_URL=postgres://postgres:postgres_dev@localhost:5432/postgres
cargo test --workspace
cd apps/web && pnpm test
```
