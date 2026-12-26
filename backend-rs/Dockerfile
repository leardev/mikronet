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
# The target cache is shared by every build on this host (other clones and git worktrees too) and cargo
# judges it by file times: touching the sources makes it compile this crate from these files, while the
# dependencies stay cached. "locked": one build at a time, so none copies another one's binary or races on
# a download (cargo's package-cache lock sits outside the registry mount); the ids keep builds from older
# Dockerfiles, which neither touch nor lock, out of these caches.
RUN --mount=type=cache,id=mikronet-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=mikronet-backend-target,target=/src/target,sharing=locked \
    find src benches -name '*.rs' -exec touch {} + \
    && cargo build --release --locked --bin mikrotik-network \
    && cp target/release/mikrotik-network /usr/local/bin/mikrotik-network

FROM debian:trixie-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini curl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/mikrotik-network /usr/local/bin/mikrotik-network
# The commit and the newest release below it, for the update check (scripts/compose.sh sets them).
# Not compiled in, so a new commit alone doesn't rebuild the binary
ARG GIT_HASH=
ARG BASE_VERSION=
ENV LISTEN_ADDR=0.0.0.0:8080 GIT_HASH=${GIT_HASH} BASE_VERSION=${BASE_VERSION}
EXPOSE 8080 5353/udp
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/mikrotik-network"]
