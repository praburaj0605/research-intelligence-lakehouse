# syntax=docker/dockerfile:1
# Targets: `api` (API and general worker, default) and `stats` (the statistics
# engine worker, TD-028). Both share one Rust build stage.
FROM rust:1.97-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
RUN cargo build --release --locked -p rdl-api --bin rdl-api --bin rdl-worker

# Statistics worker: rdl-worker in statistics-only mode plus the pinned
# Python engine. The engine runs allow-listed analyses only (no code from
# requests), as a child process with a clean environment and resource limits.
FROM python:3.13-slim-bookworm AS stats
COPY services/stats /opt/rdl-stats
# Every dependency is pinned by SHA-256 (KI-028); the engine itself adds none.
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /opt/rdl-stats/requirements.lock \
 && pip install --no-cache-dir --no-deps /opt/rdl-stats \
 && useradd --system --uid 10001 rdl
COPY --from=build /src/target/release/rdl-worker /usr/local/bin/rdl-worker
ENV RDL_STATS__ENABLED=true RDL_STATS__DEDICATED=true RDL_STATS__PYTHON=/usr/local/bin/python3
USER 10001
ENTRYPOINT ["/usr/local/bin/rdl-worker"]

FROM debian:bookworm-slim AS api
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 rdl
COPY --from=build /src/target/release/rdl-api /usr/local/bin/rdl-api
COPY --from=build /src/target/release/rdl-worker /usr/local/bin/rdl-worker
USER 10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/rdl-api"]
