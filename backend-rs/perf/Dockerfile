# syntax=docker/dockerfile:1.29
# The backend with what a profiler needs: release code plus line tables and frame pointers, next to
# perf, inferno (flame graphs) and rustfilt (readable Rust names). Built from backend-rs/ by run.sh; never deployed.
FROM rust:1.100.1-slim-trixie AS build
RUN cargo install inferno --version 0.12.8 --locked --root /opt/tools \
    && cargo install rustfilt --version 0.2.2 --locked --root /opt/tools
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY benches ./benches
COPY migrations ./migrations
COPY data ./data
ENV CARGO_PROFILE_RELEASE_DEBUG=line-tables-only RUSTFLAGS="-C force-frame-pointers=yes"
# Same caching as ../Dockerfile, with a target cache of its own: the flags above differ
RUN --mount=type=cache,id=mikronet-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=mikronet-backend-perf-target,target=/src/target,sharing=locked \
    find src benches -name '*.rs' -exec touch {} + \
    && cargo build --release --locked --bin mikrotik-network \
    && cp target/release/mikrotik-network /usr/local/bin/mikrotik-network

# Fedora builds its libraries with frame pointers. With Debian's libc (the released image) the stacks end
# at malloc and memcpy, without the function that called them.
FROM fedora:46
RUN dnf install -y --setopt=install_weak_deps=False perf procps-ng tini && dnf clean all
COPY --from=build /opt/tools/bin/ /usr/local/bin/
COPY --from=build /usr/local/bin/mikrotik-network /usr/local/bin/mikrotik-network
ENV LISTEN_ADDR=0.0.0.0:8080
ENTRYPOINT ["tini", "--", "/usr/local/bin/mikrotik-network"]
