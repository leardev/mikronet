#!/usr/bin/env bash
# Re-records the API responses behind the demo build (frontend/src/demo/recording.json) from the
# backend's demo data, with the icons it shows. Run it after changing an API response or the demo seed.
# Needs internet access for the icons.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

NODE_IMAGE=$(sed -n 's/^FROM \(node:[^ ]*\).*/\1/p' ../frontend/Dockerfile | head -1)
RECORDER_USER="$(id -u):$(id -g)"
export NODE_IMAGE RECORDER_USER
compose=(docker compose -p mikronet-demo-recorder -f docker-compose.yml -f demo/docker-compose.yml)

cleanup() { "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true; }
trap cleanup EXIT

"${compose[@]}" build backend
"${compose[@]}" up -d --wait backend
# Seeding is done; this one finds the data in place and only adds its background jobs
"${compose[@]}" up -d --wait backend-jobs
# Fetches the icons, from a database of its own
"${compose[@]}" up -d --wait backend-icons
"${compose[@]}" run --rm --use-aliases recorder
