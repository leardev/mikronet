#!/usr/bin/env bash
# Measures the backend's API in Docker and records a flame graph, to compare before and after a change.
#   backend-rs/perf/run.sh baseline            measure this checkout, save as results/baseline/
#   backend-rs/perf/run.sh compare baseline x  compare two saved runs (table + differential flame graph)
#
# Settings (use the same ones for runs you want to compare):
#   PERF_SCALE=1          how much traffic and DNS history: 1 is a busy home network (a week, 1.75 million rows a day)
#   PERF_SECONDS=1        measured time per endpoint (slow ones run until they have 12 requests)
#   PERF_CONCURRENCY=4    requests at a time
#   PERF_PROFILE_SECONDS=15   recording time of the flame graph
#   PERF_INLINE=1         show inlined functions in the flame graph (takes a minute longer)
#   PERF_ONLY=<regex>     only the endpoints that match, e.g. '^/dns' (the flame graph too)
#
# A run writes, to the git-ignored results/<label>/:
#   summary.md       latency, throughput and CPU per endpoint, then the database's most expensive statements
#   statements.sql   those statements in full
#   results.json     the same numbers, for `compare`
#   flamegraph.svg   where the backend spends CPU (open in a browser). Every endpoint is called for the same
#                    time, so compare endpoints by the CPU per request in summary.md, not by width here
#   stacks.folded    the samples behind it
# The numbers are taken without the profiler running. Use an otherwise idle
# machine, and one run at a time per checkout.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../e2e"
# shellcheck source=SCRIPTDIR/../../scripts/checkout-id.sh
. ../scripts/checkout-id.sh
id=$(checkout_id)
results=../backend-rs/perf/results

usage() { sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//;p;}' ../backend-rs/perf/run.sh >&2; exit 2; }
check_label() { [[ $1 =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { echo "Label '$1': use letters, digits, . _ and -" >&2; exit 2; }; }

NODE_IMAGE=$(sed -n 's/^FROM \(node:[^ ]*\).*/\1/p' ../frontend/Dockerfile | head -1)
PERF_BACKEND_IMAGE=mikrotik-network-backend:perf-$id
export NODE_IMAGE PERF_BACKEND_IMAGE
project=mikronet-perf-$id
compose=(docker compose -p "$project" -f docker-compose.yml -f ../backend-rs/perf/docker-compose.yml)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

case "${1:-}" in -h | --help) usage ;; esac

if [ "${1:-}" = compare ]; then
  [ $# -eq 3 ] || usage
  for label in "$2" "$3"; do
    check_label "$label"
    [ -f "$results/$label/stacks.folded" ] || { echo "No finished run '$label' in backend-rs/perf/results" >&2; exit 1; }
  done
  out=$results/$3/vs-$2
  docker image inspect "$PERF_BACKEND_IMAGE" >/dev/null 2>&1 || "${compose[@]}" build backend >&2
  docker run --rm --network none -v "$PWD/../backend-rs/perf":/perf:ro,z "$NODE_IMAGE" \
    node /perf/load.mjs compare "/perf/results/$2/results.json" "/perf/results/$3/results.json" | tee "$tmp/vs.md"
  # -n: scales the first run's samples to the second's, as a faster backend gets through more requests
  docker run --rm --network none -v "$PWD/../backend-rs/perf/results":/results:ro,z --entrypoint sh "$PERF_BACKEND_IMAGE" -c \
    'inferno-diff-folded -n "/results/$1/stacks.folded" "/results/$2/stacks.folded" | inferno-flamegraph --title "$2 vs $1 (red: more CPU, blue: less)"' \
    sh "$2" "$3" > "$tmp/vs.svg"
  cp "$tmp/vs.md" "$out.md"
  cp "$tmp/vs.svg" "$out.svg"
  echo "Saved backend-rs/perf/results/$3/vs-$2.md and .svg" >&2
  exit
fi

[ $# -eq 1 ] || usage
label=$1
check_label "$label"
scale=${PERF_SCALE:-1}
inline=--no-inline; [ "${PERF_INLINE:-}" != 1 ] || inline=--inline
profile_seconds=${PERF_PROFILE_SECONDS:-15}
export PERF_SCALE=$scale PERF_PROFILE_SECONDS=$profile_seconds PERF_SECONDS=${PERF_SECONDS:-1} PERF_CONCURRENCY=${PERF_CONCURRENCY:-4}
for name in PERF_SCALE PERF_SECONDS; do
  [[ ${!name} =~ ^[0-9]+(\.[0-9]+)?$ && ${!name} =~ [1-9] ]] || { echo "$name: a number above 0, e.g. 0.5" >&2; exit 2; }
done
for name in PERF_PROFILE_SECONDS PERF_CONCURRENCY; do
  [[ ${!name} =~ ^[1-9][0-9]*$ ]] || { echo "$name: a whole number above 0" >&2; exit 2; }
done
out=$results/$label
[ ! -e "$out" ] || { echo "backend-rs/perf/results/$label exists: pick another label or delete it" >&2; exit 1; }

# Held for the whole run, build included: runs of one checkout share the containers. (mkdir: macOS has no flock)
mkdir -p "$results"
lock=$(cd "$results" && pwd)/.lock
if ! mkdir "$lock" 2>/dev/null; then
  echo "Another run of this checkout is going. If not, one was killed: clean up with" >&2
  echo "  docker compose -p $project down -v; rmdir '$lock'" >&2
  exit 1
fi
cleanup() {
  "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  rm -rf "$tmp"
  rmdir "$lock"
}
trap cleanup EXIT
psql() { "${compose[@]}" exec -T postgres psql -U postgres -d mikrotik_network -q "$@"; }
load() { "${compose[@]}" run --rm -T load "$@"; }

step() { echo "== ${SECONDS}s: $1" >&2; }

# Only what is built or measured with; new files count too
changes=$(git status --porcelain -- ../backend-rs/{src,data,migrations,Cargo.toml,Cargo.lock,perf})
PERF_COMMIT=$(git rev-parse --short HEAD)${changes:+ + uncommitted changes}
step "Build and start"
"${compose[@]}" build backend
"${compose[@]}" up -d --wait backend
step "Add a week of history (scale $scale)"
seed() { psql -v scale="$scale" "$@" < ../backend-rs/perf/seed.sql >&2; }
seed -v step=prepare
jobs=()
for day in 0 1 2 3 4 5 6 7; do seed -v step=day -v day="$day" & jobs+=($!); done
for job in "${jobs[@]}"; do wait "$job"; done
seed -v step=finish
BACKEND_ID=$("${compose[@]}" ps -q backend)
POSTGRES_ID=$("${compose[@]}" ps -q postgres)
export BACKEND_ID POSTGRES_ID PERF_COMMIT

step "Measure"
psql -c 'SELECT pg_stat_statements_reset()' >/dev/null
load measure > "$tmp/results.json"

{
  printf '# %s\n\n' "$label"
  load report /dev/stdin < "$tmp/results.json"
  printf '\n## Most expensive database statements\n\nTotal over all requests above. In full in statements.sql, by number.\n\n'
  printf '| # | Total ms | Calls | Mean ms | Rows | Statement |\n| ---: | ---: | ---: | ---: | ---: | --- |\n'
  psql -At <<'SQL'
CREATE TABLE perf_statements AS
SELECT row_number() OVER (ORDER BY total_exec_time DESC) AS n, * FROM pg_stat_statements
WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) ORDER BY total_exec_time DESC LIMIT 20;
SELECT format('| %s | %s | %s | %s | %s | `%s` |', n, round(total_exec_time), calls, round(mean_exec_time::numeric, 2), rows,
    left(replace(regexp_replace(query, '\s+', ' ', 'g'), '|', '\|'), 160)) FROM perf_statements ORDER BY n;
SQL
} > "$tmp/summary.md"
psql -Atc "SELECT format(E'-- %s: %s ms in %s calls\n%s;\n', n, round(total_exec_time), calls, query) FROM perf_statements ORDER BY n" > "$tmp/statements.sql"

step "Record the flame graph"
"${compose[@]}" exec -T backend sh -c \
  'perf record -q -F 499 --call-graph fp -p "$(pidof mikrotik-network)" -o /tmp/perf.data -- sh -c "until [ -e /tmp/stop ]; do sleep 0.2; done"' &
perf=$!
load mix "$profile_seconds"
"${compose[@]}" exec -T backend touch /tmp/stop
wait "$perf"
step "Draw the flame graph"
# Kernel functions have no names in a container: shown as one "kernel" frame on top of the call into it
"${compose[@]}" exec -T backend sh -c \
  'perf script $1 -i /tmp/perf.data | sed -E "s/^(\s+ffff[0-9a-f]+) \[unknown\].*/\1 kernel (kernel)/" | rustfilt | inferno-collapse-perf \
    | sed -E "s/;kernel(;kernel)+/;kernel/"' sh "$inline" > "$tmp/stacks.folded"
[ -s "$tmp/stacks.folded" ] || { echo "perf recorded no samples" >&2; exit 1; }
"${compose[@]}" exec -T backend inferno-flamegraph --title "Backend CPU: $label" < "$tmp/stacks.folded" > "$tmp/flamegraph.svg"

# Only complete runs are saved
mkdir -p "$out"
cp "$tmp"/{summary.md,statements.sql,results.json,stacks.folded,flamegraph.svg} "$out/"
step "Done"
echo "Saved backend-rs/perf/results/$label/ (summary.md, flamegraph.svg)" >&2
