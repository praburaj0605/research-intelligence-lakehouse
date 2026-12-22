# syntax=docker/dockerfile:1
# Targets: `api` (API and general worker, default) and `stats` (the statistics
# engine worker, TD-028). Both share one Rust build stage.
#
# Hardening (TD-046):
# - Every base image is pinned by digest. Digests come from Docker's own
#   records (github.com/docker-library/repo-info) and Dependabot keeps them
#   current; scripts/check-image-pins.sh fails CI on an unpinned image.
# - Debian 13 (trixie), the current stable release.
# - Runtimes are distroless by construction: `FROM scratch` plus only the
#   binaries, their shared-library closure, CA certificates and a passwd entry
#   (deploy/docker/assemble-rootfs.sh). No shell, no package manager.
# - Non-root (uid 10001). Trivy scans the built images in CI and before release.

FROM rust:1.97.1-trixie@sha256:b1b3c9c0d921d7fa0a6d1f9ec7e4eab87f8c8ec97644c3d791450f131dec813f AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
# Optional cap on parallel compiler jobs for machines with little memory (e.g. Docker Desktop
# with 8 GB): unset uses every core.
ARG RDL_BUILD_JOBS
# Cache mounts keep downloaded crates and compiled dependencies between builds (KI-037): after
# the first build, a code change recompiles only this workspace's crates. The cache never
# reaches an image; the binaries are copied out to /out.
RUN --mount=type=cache,id=rdl-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=rdl-cargo-target,target=/src/target,sharing=locked \
    cargo build --release --locked ${RDL_BUILD_JOBS:+--jobs "$RDL_BUILD_JOBS"} -p rdl-api --bin rdl-api --bin rdl-worker \
 && mkdir -p /out && cp target/release/rdl-api target/release/rdl-worker /out/

# --- API and general worker -------------------------------------------------
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0 AS api-rootfs
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/rdl-api /out/rdl-worker /rootfs/usr/local/bin/
COPY deploy/docker/assemble-rootfs.sh /opt/assemble-rootfs.sh
RUN sh /opt/assemble-rootfs.sh /rootfs /rootfs/usr/local/bin/rdl-api /rootfs/usr/local/bin/rdl-worker

FROM scratch AS api
COPY --from=api-rootfs /rootfs/ /
ENV HOME=/home/rdl
USER 10001:10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/rdl-api"]

# --- Statistics worker ------------------------------------------------------
# rdl-worker in statistics-only mode plus the pinned Python engine. The engine
# runs allow-listed analyses only (no code from requests), as a child process
# with a clean environment, resource limits and a Landlock sandbox (TD-040).
FROM python:3.13-slim-trixie@sha256:7249d5587b78209a006dc4a3b5340678f84ea729239193aa559962cd8c1fce50 AS stats-rootfs
COPY services/stats /opt/rdl-stats
# Every dependency is pinned by SHA-256 (KI-028); the engine itself adds none.
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: -r /opt/rdl-stats/requirements.lock \
 && pip install --no-cache-dir --no-deps /opt/rdl-stats \
 && python -m pip uninstall -y pip \
 && rm -rf /usr/local/lib/python3.13/ensurepip /usr/local/lib/python3.13/idlelib /usr/local/lib/python3.13/tkinter \
           /usr/local/lib/python3.13/lib-dynload/_tkinter.*.so \
           /usr/local/lib/python3.13/turtledemo /usr/local/bin/idle3* /usr/local/bin/pydoc3* /usr/local/bin/pip* \
 && rm -rf /usr/local/lib/python3.13/test /usr/local/lib/python3.13/idlelib \
 && python3 -I -c "import numpy, scipy, statsmodels, pyarrow, rdl_stats"
COPY --from=build /out/rdl-worker /usr/local/bin/rdl-worker
COPY deploy/docker/assemble-rootfs.sh /opt/assemble-rootfs.sh
RUN mkdir -p /rootfs/usr/local \
 && cp -a /usr/local/bin /usr/local/lib /rootfs/usr/local/ \
 && sh /opt/assemble-rootfs.sh /rootfs $(find /rootfs/usr/local -type f \( -name '*.so' -o -name '*.so.*' \)) \
      /rootfs/usr/local/bin/python3.13 /rootfs/usr/local/bin/rdl-worker

FROM scratch AS stats
COPY --from=stats-rootfs /rootfs/ /
ENV HOME=/home/rdl \
    RDL_STATS__ENABLED=true RDL_STATS__DEDICATED=true RDL_STATS__PYTHON=/usr/local/bin/python3
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/rdl-worker"]
