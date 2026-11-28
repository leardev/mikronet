#!/usr/bin/env bash
# Runs the e2e suite inside a container (see Dockerfile.e2e), so no local Node.js or Chromium
# system libraries are needed. Extra arguments are passed to `dotnet test`, e.g.:
#   backend/run-e2e.sh --filter "FullyQualifiedName~MobileResponsiveTests"
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
csproj="$repo/backend/MikrotikNetwork.E2eTests/MikrotikNetwork.E2eTests.csproj"
dockerfile="$repo/backend/Dockerfile.e2e"
pw_version="$(sed -n 's/.*"Microsoft.Playwright" Version="\([^"]*\)".*/\1/p' "$csproj")"
image="mikrotik-network-e2e:pw-$pw_version-$(sha256sum "$dockerfile" | cut -c1-8)"

if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build -t "$image" --build-arg PLAYWRIGHT_VERSION="$pw_version" \
    -f "$dockerfile" "$repo/backend"
fi

nuget="${NUGET_PACKAGES:-$HOME/.nuget/packages}"
mkdir -p "$nuget"

# - Repo and NuGet cache are mounted at their host paths, so obj/ and bin/ stay valid for host builds.
# - Aspire starts Postgres through the host's Docker daemon; host networking makes its published
#   port reachable on localhost from inside this container.
# - Running as the host user keeps build output owned by you.
# - SELinux hosts (Fedora) deny bind mounts and the Docker socket to labelled containers; the socket
#   already grants root-equivalent access, so label confinement adds nothing here.
exec docker run --rm -t \
  --network host \
  --security-opt label=disable \
  --user "$(id -u):$(id -g)" \
  --group-add "$(stat -c %g /var/run/docker.sock)" \
  -v /var/run/docker.sock:/var/run/docker.sock \
  -v "$repo:$repo" \
  -v "$nuget:$nuget" \
  -e NUGET_PACKAGES="$nuget" \
  -e DOTNET_CLI_HOME=/tmp/dotnet-home \
  -e HOME=/tmp/home \
  -e DOTNET_CLI_TELEMETRY_OPTOUT=1 \
  -w "$repo" \
  "$image" \
  bash -c '
    set -e
    # .NET resolves special folders to "" when they do not exist, and NuGet would then write .local/ into the repo
    mkdir -p "$HOME/.local/share" "$DOTNET_CLI_HOME"
    # The dev compose file leaves an empty node_modules mount point behind, so check for an actual install
    [ -x frontend/node_modules/.bin/vite ] || (cd frontend && npm ci)
    dotnet build "$0"
    dotnet test "$0" --no-build --logger "console;verbosity=normal" --blame-hang-timeout 4m "$@"
  ' "$csproj" "$@"
