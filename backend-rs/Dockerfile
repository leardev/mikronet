# syntax=docker/dockerfile:1.29
FROM rust:1.100.1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY benches ./benches
COPY migrations ./migrations
COPY data ./data
# Release tag from CI (empty otherwise); compiled into the outbound User-Agent
ARG APP_VERSION=
ENV APP_VERSION=${APP_VERSION}
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --bin mikrotik-network \
    && cp target/release/mikrotik-network /usr/local/bin/mikrotik-network

FROM debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini curl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/mikrotik-network /usr/local/bin/mikrotik-network
ENV LISTEN_ADDR=0.0.0.0:8080
EXPOSE 8080 5353/udp
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/mikrotik-network"]
