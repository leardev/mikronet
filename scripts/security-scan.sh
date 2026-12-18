#!/usr/bin/env bash
# Security scans inside Docker only (no local tools needed).
#   scripts/security-scan.sh            deps + secrets (default)
#   scripts/security-scan.sh deps       known vulnerabilities in Cargo.lock and both package-lock.json (OSV)
#   scripts/security-scan.sh secrets    secrets in the uncommitted changes and in commits not yet on origin/main
#   scripts/security-scan.sh history    secrets in the whole git history (slow)
# Exits non-zero when a scan finds something.
set -euo pipefail
cd "$(dirname "$0")/.."
OSV_IMAGE=ghcr.io/google/osv-scanner:v2.7.1@sha256:a70ffffc2bfd33482953e5d6b64c6fcdb30239717a07b0f0d3ab2859ce3e4cde
GITLEAKS_IMAGE=ghcr.io/gitleaks/gitleaks:v8.30.1@sha256:c00b6bd0aeb3071cbcb79009cb16a60dd9e0a7c60e2be9ab65d25e6bc8abbb7f
cmd=${1:-all}

deps() {
  echo "== Dependency vulnerabilities (OSV) =="
  docker run --rm \
    -v "$PWD/backend-rs/Cargo.lock":/src/backend-rs/Cargo.lock:ro,z \
    -v "$PWD/backend-rs/osv-scanner.toml":/src/backend-rs/osv-scanner.toml:ro,z \
    -v "$PWD/frontend/package-lock.json":/src/frontend/package-lock.json:ro,z \
    -v "$PWD/e2e/package-lock.json":/src/e2e/package-lock.json:ro,z \
    "$OSV_IMAGE" scan source \
    --lockfile /src/backend-rs/Cargo.lock \
    --lockfile /src/frontend/package-lock.json \
    --lockfile /src/e2e/package-lock.json
}

# A throwaway copy of the work tree's pending changes, so gitleaks sees exactly what would be committed
# (tracked changes and new files, .gitignore respected; .env and other ignored files are left out).
secrets() {
  echo "== Secrets in pending changes and unpushed commits (gitleaks) =="
  local tmp status=0
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp" "$tmp.list"' RETURN
  # NUL-separated, so unusual file names are not quoted and skipped. Any failure fails the scan.
  { git diff HEAD -z --name-only --diff-filter=d && git ls-files -z --others --exclude-standard; } \
    > "$tmp.list" || return 1
  while IFS= read -r -d '' f; do
    [ -f "$f" ] || continue
    mkdir -p "$tmp/$(dirname "$f")" && cp "$f" "$tmp/$f" || return 1
  done < "$tmp.list"
  rm -f "$tmp.list"
  if [ -n "$(ls -A "$tmp")" ]; then
    docker run --rm --network none -v "$tmp":/scan:ro,z "$GITLEAKS_IMAGE" dir /scan --no-banner --no-color --redact || status=1
  else
    echo "No pending changes."
  fi
  # As commit ids: in a git worktree the container sees the shared repository, whose HEAD is another checkout's
  local range
  range=$(git rev-parse HEAD) || return 1
  git rev-parse -q --verify origin/main >/dev/null && range="$(git rev-parse origin/main)..$range"
  docker run --rm --network none -v "$(git_dir)":/repo/.git:ro,z "$GITLEAKS_IMAGE" git /repo --no-banner --no-color --redact \
    --log-opts="$range" || status=1
  return "$status"
}

# The repository's own .git directory; in a git worktree, .git is only a file that points into it
git_dir() { git rev-parse --path-format=absolute --git-common-dir; }

history() {
  echo "== Secrets in the full git history (gitleaks) =="
  docker run --rm --network none -v "$(git_dir)":/repo/.git:ro,z "$GITLEAKS_IMAGE" git /repo --no-banner --no-color --redact
}

case "$cmd" in
  all)     status=0; deps || status=1; secrets || status=1; exit "$status" ;;
  deps)    deps ;;
  secrets) secrets ;;
  history) history ;;
  *)       echo "usage: $0 [all|deps|secrets|history]" >&2; exit 2 ;;
esac
