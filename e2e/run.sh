#!/usr/bin/env bash
# Runs the e2e suite in Docker (see docker-compose.yml), so no local Node.js, browser or database is
# needed. Extra arguments go to `playwright test`, e.g.:
#   e2e/run.sh tests/mobile-responsive.spec.ts
#   e2e/run.sh --grep "theme"
#   E2E_WORKERS=6 e2e/run.sh          # more browsers at once (default: half the CPU cores)
# The HTML report and failure traces are copied to e2e/playwright-report and e2e/test-results.
#
# E2E_PULL=1 pulls E2E_BACKEND_IMAGE / E2E_FRONTEND_IMAGE / E2E_DEMO_IMAGE from a registry instead of building them;
# E2E_PREBUILT=1 uses them as already loaded into Docker (GitHub Actions).
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

compose=(docker compose -f docker-compose.yml)
runner=mikrotik-network-e2e-runner-$$

cleanup() {
  docker rm -f "$runner" >/dev/null 2>&1 || true
  "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
}
trap cleanup EXIT

if [ "${E2E_PULL:-}" = "1" ]; then
  "${compose[@]}" pull postgres backend frontend demo
  "${compose[@]}" build tests
elif [ "${E2E_PREBUILT:-}" = "1" ]; then
  "${compose[@]}" pull postgres
  "${compose[@]}" build tests
else
  "${compose[@]}" build
fi

if ! "${compose[@]}" up -d --wait frontend demo; then
  "${compose[@]}" logs --tail 200 backend frontend demo
  exit 1
fi

status=0
"${compose[@]}" run --name "$runner" tests npx playwright test "$@" || status=$?

rm -rf playwright-report test-results
docker cp "$runner:/e2e/playwright-report" . >/dev/null 2>&1 || true
docker cp "$runner:/e2e/test-results" . >/dev/null 2>&1 || true

if [ "$status" -ne 0 ]; then
  echo "--- backend log (last 100 lines) ---"
  "${compose[@]}" logs --no-color --tail 100 backend
fi
exit "$status"
