#!/usr/bin/env bash
# `docker compose` for images built from this checkout. It tells the build which git commit it is made
# from and the newest release below it, so MikroNet can check whether it has the latest release: the
# images themselves contain no git history. Arguments go to `docker compose`, run in the repository root:
#   scripts/compose.sh up -d --build
#   scripts/compose.sh -f docker-compose.yml -f docker-compose.dev.yml up --build
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
# Unset when there is no repository or no release tag (a source archive, a shallow clone)
GIT_HASH=${GIT_HASH:-$(git rev-parse --short=8 HEAD 2>/dev/null || true)}
BASE_VERSION=${BASE_VERSION:-$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude '*-*' 2>/dev/null || true)}
export GIT_HASH BASE_VERSION
exec docker compose "$@"
