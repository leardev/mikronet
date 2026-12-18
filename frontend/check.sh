#!/usr/bin/env bash
# Checks/builds the frontend inside Docker only (no local Node.js needed), with the Node image the
# production Dockerfile uses (kept up to date by Renovate there).
#   ./check.sh            lint + type-check (default)
#   ./check.sh lint       ESLint only
#   ./check.sh types      TypeScript only (tsc -b, noEmit)
#   ./check.sh build      production build (type-check + vite build into dist/)
#   DEMO=1 ./check.sh build   the demo: static files with recorded data, no backend (docs/demo.md)
#   ./check.sh audit      npm audit of the production dependencies
# node_modules lives in a Docker volume per checkout (mnfe-node-modules-<checkout id>), so the host's
# node_modules is never touched and clones or git worktrees with different lockfiles don't share one.
set -euo pipefail
cd "$(dirname "$0")"
# shellcheck source=SCRIPTDIR/../scripts/checkout-id.sh
. ../scripts/checkout-id.sh
MODULES_VOLUME=mnfe-node-modules-$(checkout_id)
IMAGE=$(sed -n 's/^FROM \(node:[^ ]*\).*/\1/p' Dockerfile | head -1)
cmd=${1:-check}; shift || true

run() {
  docker run --rm \
    -v "$PWD":/app:z \
    -v "$PWD/check.sh":/app/check.sh:ro,z \
    -v "$MODULES_VOLUME":/app/node_modules \
    -w /app -e CI=1 -e NO_COLOR=1 -e DEMO \
    "$IMAGE" sh -c '
      # Reinstall only when the lockfile changed since the last install into the volume
      want=$(sha256sum package-lock.json | cut -d" " -f1)
      if [ "$(cat node_modules/.lock-sha 2>/dev/null)" != "$want" ]; then
        npm ci --no-audit --no-fund --loglevel=error && echo "$want" > node_modules/.lock-sha || exit 1
      fi
      exec "$@"' sh "$@"
}

case "$cmd" in
  check) run sh -c 'npm run lint && npx tsc -b' ;;
  lint)  run npm run lint -- "$@" ;;
  types) run npx tsc -b "$@" ;;
  build) run npm run build "$@" ;;
  audit) run npm audit --omit=dev "$@" ;;
  *)     echo "usage: $0 [check|lint|types|build|audit]" >&2; exit 2 ;;
esac
