# syntax=docker/dockerfile:1
FROM rust:1.97-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY crates ./crates
RUN cargo build --release --locked -p rdl-api --bin rdl-api --bin rdl-worker

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 rdl
COPY --from=build /src/target/release/rdl-api /usr/local/bin/rdl-api
COPY --from=build /src/target/release/rdl-worker /usr/local/bin/rdl-worker
USER 10001
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/rdl-api"]
