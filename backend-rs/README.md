# MikroNet backend

The Rust backend (axum + sqlx). It replaced the original .NET backend and stays compatible with
existing installations: it runs on the same TimescaleDB database (taking over its migration history), serves the
same REST API, and reads credentials encrypted with the same ASP.NET Data Protection key ring. Live
updates are a Server-Sent Events stream at `/api/v1/events`.

## Build (Docker only)

No local Rust toolchain is needed. Everything runs in the Rust image pinned in `build.sh`:

```bash
./build.sh check        # cargo check
./build.sh test         # all tests (starts a throwaway TimescaleDB for tests/api)
./build.sh test --lib   # unit tests only; extra arguments go to cargo test
./build.sh test --test api api_traffic   # one area of the API tests
./build.sh coverage     # all tests, and how much of src/ they reach
./build.sh chr          # tests against a real RouterOS
./build.sh clippy
./build.sh bench        # criterion micro-benchmarks (classifier; the `bench` feature keeps criterion out of test builds)
./build.sh build        # release binary in the cached target volume
./build.sh cargo fmt    # any raw cargo command
```

The cargo home and `target/` live in Docker volumes, so rebuilds are incremental. `target/` has one
volume per checkout (`mnrs-target-<checkout id>`, see `scripts/checkout-id.sh`), so clones and git
worktrees can build at the same time without reusing each other's builds; the cargo home
(`mnrs-cargo-home`: registry, git dependencies and cargo's download lock) is shared.

Cleaning up: `docker volume ls -q --filter name=mnrs-target- --filter name=mnfe-node-modules-` and
`docker image ls 'mikrotik-network-*'` list the volumes and e2e images per checkout; remove those of
checkouts that are gone with `docker volume rm` / `docker image rm`. Left over from before the
per-checkout names and no longer used: the volumes `mnrs-cargo-registry`, `mnrs-target` and
`mnfe-node-modules`, and the images tagged `:e2e` (`mikrotik-network-backend:e2e` and so on) and
`mikrotik-network-e2e-runner:latest`.

## Tests

- **Unit tests** sit next to the code (`#[cfg(test)]` modules; the larger suites in
  `src/services/classifier_tests.rs` and `src/ids/tests.rs`). They need no database.
- **API and database tests** in `tests/api` drive the real router (auth, JSON, status codes) and the
  services against TimescaleDB. `tests/api/common` keeps a migrated template database on the server
  (rebuilt when the migrations change) and gives every test its own copy, so tests run in parallel and
  never see each other's rows. They need `TEST_DATABASE_URL` (a connection string without a database,
  e.g. `Host=localhost;Username=postgres;Password=postgres`); `./build.sh test` and the CI job start a
  throwaway server, but a long-running one works too and saves the start-up.
- **Router tests** in `tests/api/chr.rs` poll a real RouterOS: MikroTik's Cloud Hosted Router (CHR) in a virtual
  machine, set up with the commands from the docs, with a visitor on its internet side and a server on its LAN side
  (`chr/`). The other tests simulate routers, so what RouterOS really answers belongs here. `./build.sh chr` starts all
  of it on a network without a way out and removes it afterwards. It takes about a minute, also without KVM. The
  first run downloads the router (45 MB) from MikroTik; its version is in `chr/Dockerfile`, and a newer one needs its
  checksum there, too.
- The classifier timing budgets are `#[ignore]`d because shared runners measure noise; run them on an
  idle machine with `./build.sh test --release --lib -- --ignored`.

### Coverage

`./build.sh coverage` runs the unit and API tests with [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov), prints
the files with the most lines no test reaches, and writes the report to `target-coverage/index.html`. CI does the same on
every pull request (the number is in the job's summary) and publishes `main` at
<https://leardev.github.io/mikronet/coverage/>, where the badge in the main README gets its number: this needs GitHub
Pages with the source **GitHub Actions** (repository settings, **Pages**). The aim is 80%; nothing fails below it.

The badge counts the lines of `src/` without the `mod tests` in them. The report counts those too, so its total is a few
points higher. The Playwright suite isn't measured: neither what it reaches in the backend nor the frontend, which has
no tests of its own besides it.

The runtime image:

```bash
docker build -t mikrotik-network-rs:dev .
```

## Performance

Optional, for working on performance: no review, commit or CI check runs or needs it.

```bash
perf/run.sh baseline            # measure this checkout (about 4 minutes after the first build)
# …change something…
perf/run.sh faster-talkers      # measure again
perf/run.sh compare baseline faster-talkers
```

A run starts the backend and TimescaleDB on the e2e suite's isolated network, adds a week of made-up
history (`perf/seed.sql`, sized like a busy home network) and calls 42 read endpoints one after another.
It writes to the git-ignored `perf/results/<label>/`:

- `summary.md`: latency, throughput and CPU time per request for each endpoint, split into backend and
  database, and the most expensive SQL statements (in full in `statements.sql`).
- `flamegraph.svg`: where the backend spends its CPU time. Open it in a browser; click to zoom, Ctrl+F to
  search. It doesn't show time spent waiting for the database: when "DB CPU ms" is the larger number,
  look at the statements in `summary.md` instead.

Every endpoint is called for the same time, so the width in a flame graph is not the cost per request, and
a faster endpoint doesn't get narrower, it answers more requests. Compare endpoints and runs by "Backend
CPU ms"; use the graphs to see which functions are behind it.

The same code measured twice differs by up to about 6% in p50, 12% in CPU and 20% in p95, so treat smaller
changes as noise (or run again). `/connections/active` can differ more: its demo connections change every
few seconds.

`compare` prints the differences and draws a differential flame graph (red: more CPU, blue: less). The
settings (`PERF_ONLY='^/dns'` for a quick look at some endpoints, amount of history, durations) are
described at the top of `perf/run.sh`; one run at a time per checkout. Polling devices and other background jobs are not measured.

## Run

`docker-compose.yml` in the repo root builds and runs it as the `backend` service. The environment
variable names are the ones the .NET backend used, so existing `.env` files and volumes keep working:

| Variable | Purpose |
|---|---|
| `ConnectionStrings__DefaultConnection` | ADO.NET-style connection string (`DATABASE_URL` also accepted) |
| `DPAPI_KEYS_PATH` | ASP.NET Data Protection key ring directory (XML keys) |
| `GeoIp__MmdbPath`, `GeoIp__Token` | ipinfo lite MMDB path / download token |
| `Ids__RulesFile` | optional IDS rule overrides (JSONC), hot-reloaded |
| `TEST_JWT_KEY` / `TestJwtKey` | enables HS256 test tokens (`POST /api/v1/auth/test-token`) and turns off the rate limiter |
| `CORS_ORIGIN`, `Cors__Origins__N` | allowed CORS origins |
| `TRUSTED_PROXIES` | networks or addresses whose `X-Real-IP` header is used as the client address (rate limit, audit log); default none |
| `SEED_DEMO_DATA=true` | seed demo data into an empty DB (E2E tests) |
| `DNS_SYSLOG_PORT` | UDP port for RouterOS DNS syslog (default 5353) |
| `LISTEN_ADDR` / `ASPNETCORE_URLS` | listen address (default `0.0.0.0:8080`) |
| `DISABLE_BACKGROUND_SERVICES=true` | serve the API without polling or background jobs |
| `EXPORT_SECRETS_WITHOUT_SIGN_IN=true` | let settings exports include device passwords and alert secrets while sign-in (OIDC) is off; by default they are left out, because without sign-in anyone on the network can export |
| `METRICS_ENABLED=true` | serve Prometheus metrics at `/metrics` (signed-in viewer or admin only, e.g. an API key; never while sign-in is off); see `docs/metrics.md` |
| `APP_SIGNATURES_PATH` | override the embedded application signature file |
| `RUST_LOG` | log filter, e.g. `info,mikrotik_network=debug` |

## Layout

```
src/
  server.rs            startup: migrations → pool → state → background services → axum
  config.rs, db.rs     env config, connection-string parser, migration runner
  error.rs, json.rs    ASP.NET-compatible responses (problem+json, text/plain strings, .NET timestamps)
  auth.rs              bootstrap / test-JWT / OIDC (JWKS) auth, role extractors
  hub.rs               live-updates broadcaster; streamed by api/events.rs (/api/v1/events, SSE)
  api/                 one module per API area (former .NET controller)
  polling/             RouterOS API client + poller, SwOS, TP-Link, DevicePollingService
  ids/                 IDS rules engine, analyzers, threat-intel feeds, incident store
  services/            classifier, GeoIP, Data Protection, alerts, reports, watchdog, retention, …
migrations/            SQL migrations (embedded via migrations_list.rs, applied on startup)
data/                  embedded app-signatures.json, ids-rules.json and openapi.json
benches/               criterion benchmarks
tests/api/             API and database tests (see Tests)
```

## OpenAPI

`GET /openapi/v1.json` serves `data/openapi.json` without authentication, as the .NET backend did.
The document was exported from the last .NET release and is maintained by hand: when you add, remove
or rename an endpoint, update `data/openapi.json` in the same change.
`api::openapi::tests::every_route_is_documented_and_every_documented_route_exists` compares it with
the routes registered in `src/api` and fails until both agree.

## Adding a migration

`migrations/20261211000000_Initial.sql` is the complete initial schema. For a schema change, add
`migrations/<yyyyMMddHHmmss>_<Name>.sql` and list it at the end of `src/migrations_list.rs`; never edit
a script that has been released. The runner applies every script whose id is missing from
`"SchemaMigrations"`, statement by statement on one connection under an advisory lock, and records the
id itself: just before the script's closing `COMMIT;`, so the changes and the record commit together.
Wrap the changes in `START TRANSACTION;` … `COMMIT;` (leave it out for statements that cannot run in a
transaction, such as `CREATE INDEX CONCURRENTLY`; the id is then recorded after the last statement)
and end **every** statement with `;`.

`db::tests::migrations_split_into_single_commands` catches a missing `;`, which would otherwise only
fail on a fresh database.

### Databases from before the initial script

Installations created by the .NET backend or by earlier Rust builds carry the former migration chain's
history in `__EFMigrationsHistory`. When it lists that chain's last script
(`20261203120000_AddIncidentsMaintenanceAndConfigHistory`), their schema equals the initial script's:
the runner records `20261211000000_Initial` as applied without running it and drops
`__EFMigrationsHistory`, in one transaction, then applies any newer scripts as usual. A database whose
history stops earlier is refused unchanged: start the previous release once to finish its migrations,
then this one. After the takeover, releases from before the initial script no longer start on that
database; one that was tried leaves an empty `__EFMigrationsHistory`, which the next start of this
release drops.

## Compatibility notes

These describe how the backend matches the .NET implementation it replaced, which matters for
databases, key rings and API clients carried over from it.

- **Database**: databases created by the .NET backend are taken over on first start (see "Databases
  from before the initial script").
- **JSON**: camelCase like System.Text.Json. Timestamps use .NET's trimmed format
  (`2026-11-23T05:20:36.01784Z`). String results are sent as `text/plain`. `NotFound()` and automatic
  validation errors are sent as `application/problem+json`.
- **Data Protection**: AES-256-CBC + HMAC-SHA256 with the SP800-108 KDF and the purpose chain
  `MikrotikNetwork` → `MikrotikNetwork.Credentials.v1`, so passwords encrypted by the .NET backend
  still decrypt.
- **Stricter than .NET**: viewers only read; live updates need a signed-in user,
  and no route takes a token from the URL; OIDC needs a client id, which is the expected audience; in bootstrap
  mode, browser requests from other websites get no role (allow origins with `CORS_ORIGIN`);
  `GET /unifi/sites` no longer takes a key in the URL (use `POST`).
- **Behaviour kept as-is**: some LINQ
  queries are now hand-written SQL with the same semantics. Where .NET's result depended on an
  unspecified tie order ("latest source IP"), Rust breaks ties by newest row id.
