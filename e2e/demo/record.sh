#!/usr/bin/env bash
# Re-records the API responses behind the demo build (frontend/src/demo/recording.json) from the
# backend's demo data, with the icons it shows. Run it after changing an API response or the demo seed.
# Needs internet access for the icons.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

NODE_IMAGE=$(sed -n 's/^FROM \(node:[^ ]*\).*/\1/p' ../frontend/Dockerfile | head -1)
RECORDER_USER="$(id -u):$(id -g)"
# A project and backend image of this checkout's own, as in run.sh
# shellcheck source=SCRIPTDIR/../../scripts/checkout-id.sh
. ../scripts/checkout-id.sh
checkout=$(checkout_id)
: "${E2E_BACKEND_IMAGE:=mikrotik-network-backend:e2e-$checkout}"
export NODE_IMAGE RECORDER_USER E2E_BACKEND_IMAGE
compose=(docker compose -p "mikronet-demo-recorder-$checkout" -f docker-compose.yml -f demo/docker-compose.yml)

cleanup() { "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true; }
trap cleanup EXIT

"${compose[@]}" build backend
"${compose[@]}" up -d --wait backend
# Seeding is done; this one finds the data in place and only adds its background jobs
"${compose[@]}" up -d --wait backend-jobs
# Fetches the icons, from a database of its own
"${compose[@]}" up -d --wait backend-icons
"${compose[@]}" run --rm --use-aliases recorder
