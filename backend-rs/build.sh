#!/usr/bin/env bash
# Builds/tests inside Docker only (no local Rust toolchain needed).
#   ./build.sh check | build | test | clippy | bench
set -euo pipefail
cd "$(dirname "$0")"
IMAGE=rust:1.100-slim-bookworm
cmd=${1:-build}; shift || true
case "$cmd" in
  check)  args=(cargo check --all-targets "$@") ;;
  build)  args=(cargo build --release "$@") ;;
  test)   args=(cargo test --release "$@") ;;
  clippy) args=(sh -c "rustup component add clippy >/dev/null 2>&1; cargo clippy --all-targets $*") ;;
  bench)  args=(cargo bench "$@") ;;
  *)      args=("$cmd" "$@") ;;
esac
exec docker run --rm \
  -v "$PWD":/src:z \
  -v mnrs-cargo-registry:/usr/local/cargo/registry \
  -v mnrs-target:/src/target \
  -w /src -e CARGO_TERM_COLOR=never \
  "$IMAGE" "${args[@]}"
