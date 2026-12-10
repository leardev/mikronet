#!/usr/bin/env bash
# Builds/tests inside Docker only (no local Rust toolchain needed).
#   ./build.sh check | build | test [cargo test args] | clippy | bench
# `test` also starts a throwaway TimescaleDB for the API/database tests (tests/api) and removes it afterwards.
set -euo pipefail
cd "$(dirname "$0")"
IMAGE=rust:1.100.1-slim-trixie
DB_IMAGE=timescale/timescaledb:latest-pg18
cmd=${1:-build}; shift || true

run() {
  docker run --rm \
    -v "$PWD":/src:z \
    -v "$PWD/build.sh":/src/build.sh:ro,z \
    -v mnrs-cargo-registry:/usr/local/cargo/registry \
    -v mnrs-target:/src/target \
    -w /src -e CARGO_TERM_COLOR=never \
    "$@"
}

case "$cmd" in
  check)  run "$IMAGE" cargo check --all-targets "$@" ;;
  build)  run "$IMAGE" cargo build --release "$@" ;;
  clippy) run "$IMAGE" sh -c 'rustup component add clippy >/dev/null 2>&1; exec cargo clippy --all-targets "$@"' sh "$@" ;;
  bench)  run "$IMAGE" cargo bench --features bench "$@" ;;
  test)
    net=mnrs-test-$$
    db=mnrs-test-db-$$
    cleanup() {
      local rc=$?
      docker rm -f "$db" >/dev/null 2>&1 || true
      docker network rm "$net" >/dev/null 2>&1 || true
      exit "$rc"
    }
    trap cleanup EXIT
    docker network create "$net" >/dev/null
    # Throwaway database (trust auth: no password hashing on the tests' many connections)
    docker run -d --name "$db" --network "$net" --tmpfs /var/lib/postgresql \
      -e POSTGRES_PASSWORD=postgres -e POSTGRES_HOST_AUTH_METHOD=trust -e NO_TS_TUNE=true "$DB_IMAGE" \
      -c fsync=off -c synchronous_commit=off -c full_page_writes=off -c max_connections=500 >/dev/null
    # Compile while the database starts (cargo options only: everything before a `--`)
    build_args=()
    for a in "$@"; do [ "$a" = "--" ] && break; build_args+=("$a"); done
    # (the +-form: an empty array is "unbound" for macOS's bash 3.2 under set -u)
    run "$IMAGE" cargo test --no-run -q ${build_args[@]+"${build_args[@]}"}
    until docker exec "$db" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do sleep 0.5; done
    run --network "$net" -e TEST_DATABASE_URL="Host=$db;Username=postgres;Password=postgres" "$IMAGE" cargo test "$@"
    ;;
  *)      run "$IMAGE" "$cmd" "$@" ;;
esac
