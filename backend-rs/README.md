# MikroNet backend — Rust port

A drop-in replacement for the .NET backend in [`../backend`](../backend). It talks to the same
TimescaleDB database, applies the same EF Core migrations, serves the same REST API and SignalR hub,
and reads credentials encrypted by ASP.NET Data Protection with the same key ring. The frontend works
against it unchanged.

The .NET backend stays in the repo for comparison.

## Build (Docker only)

No local Rust toolchain is needed. Everything runs in `rust:1.100-slim-bookworm`:

```bash
./build.sh check        # cargo check
./build.sh test         # unit tests
./build.sh clippy
./build.sh bench        # criterion micro-benchmarks (classifier)
./build.sh build        # release binary in the cached target volume
./build.sh cargo test --lib -- json   # any raw cargo command
```

The cargo registry and `target/` live in Docker volumes (`mnrs-cargo-registry`, `mnrs-target`), so
rebuilds are incremental.

The runtime image:

```bash
docker build -t mikrotik-network-rs:dev .
```

## Run

It uses the same environment variables as the .NET backend, so it can replace the `backend` service
in `docker-compose.yml` by pointing `build.context` at `./backend-rs`:

| Variable | Purpose |
|---|---|
| `ConnectionStrings__DefaultConnection` | ADO.NET-style connection string (`DATABASE_URL` also accepted) |
| `DPAPI_KEYS_PATH` | ASP.NET Data Protection key ring directory (XML keys), shared with .NET |
| `GeoIp__MmdbPath`, `GeoIp__Token` | ipinfo lite MMDB path / download token |
| `Ids__RulesFile` | optional IDS rule overrides (JSONC), hot-reloaded |
| `TEST_JWT_KEY` / `TestJwtKey` | enables HS256 test tokens (`POST /api/v1/auth/test-token`) and turns off the rate limiter |
| `CORS_ORIGIN`, `Cors__Origins__N` | allowed CORS origins |
| `SEED_DEMO_DATA=true` | seed demo data into an empty DB (E2E tests) |
| `DNS_SYSLOG_PORT` | UDP port for RouterOS DNS syslog (default 5353) |
| `LISTEN_ADDR` / `ASPNETCORE_URLS` | listen address (default `0.0.0.0:8080`) |
| `DISABLE_BACKGROUND_SERVICES=true` | Rust only: serve the API without polling or background jobs |
| `APP_SIGNATURES_PATH` | Rust only: override the embedded application signature file |
| `RUST_LOG` | log filter, e.g. `info,mikrotik_network=debug` |

## Layout

```
src/
  server.rs            startup: migrations → pool → state → background services → axum
  config.rs, db.rs     env config, connection-string parser, EF migration runner
  error.rs, json.rs    ASP.NET-compatible responses (problem+json, text/plain strings, .NET timestamps)
  auth.rs              bootstrap / test-JWT / OIDC (JWKS) auth, role extractors
  hub.rs               SignalR JSON protocol over WebSocket (/hubs/network)
  api/                 one module per .NET controller
  polling/             RouterOS API client + poller, SwOS, TP-Link, DevicePollingService
  ids/                 IDS rules engine, analyzers, threat-intel feeds, incident store
  services/            classifier, GeoIP, Data Protection, alerts, reports, watchdog, retention, …
migrations/            the EF Core migration scripts (embedded, applied like `Database.Migrate()`)
data/                  embedded app-signatures.json and ids-rules.json (copied from the .NET project)
benches/               criterion benchmarks
```

## Compatibility notes

- **Database**: migrations are the EF-generated SQL scripts, replayed statement by statement under an
  advisory lock. Rows are written to `__EFMigrationsHistory`, so the .NET backend accepts a database
  migrated by Rust and vice versa.
- **JSON**: camelCase like System.Text.Json. Timestamps use .NET's trimmed format
  (`2026-11-23T05:20:36.01784Z`). String results are sent as `text/plain`. `NotFound()` and automatic
  validation errors are sent as `application/problem+json`.
- **Data Protection**: AES-256-CBC + HMAC-SHA256 with the SP800-108 KDF and the purpose chain
  `MikrotikNetwork` → `MikrotikNetwork.Credentials.v1`. Device and integration passwords encrypted by
  .NET decrypt in Rust and the other way round.
- **Behaviour kept as-is**: the Cloudflare endpoints are unauthenticated, as in .NET. Some LINQ
  queries are now hand-written SQL with the same semantics. Where .NET's result depended on an
  unspecified tie order ("latest source IP"), Rust breaks ties by newest row id.
