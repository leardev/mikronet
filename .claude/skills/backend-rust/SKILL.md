---
name: backend-rust
description: "How to build, test and change the Rust backend (backend-rs/, axum + sqlx + TimescaleDB) of this repository — Docker-only commands, module layout, migrations, the OpenAPI spec, auth extractors, API tests, and the rule never to poll a real router. Use when writing, reviewing or testing backend code."
---

# Rust backend (`backend-rs/`)

## Commands (Docker only; no local Rust toolchain)

| Command                                   | What it does                                                                  |
| ----------------------------------------- | ----------------------------------------------------------------------------- |
| `backend-rs/build.sh check`               | `cargo check --all-targets`                                                   |
| `backend-rs/build.sh clippy`              | `cargo clippy --all-targets`                                                  |
| `backend-rs/build.sh test [args]`         | throwaway TimescaleDB + unit tests + `tests/api`; e.g. `test api_devices`     |
| `backend-rs/build.sh chr [filter]`        | `tests/api/chr.rs` against a real RouterOS in an isolated virtual machine     |
| `backend-rs/build.sh build`               | release build                                                                 |
| `backend-rs/build.sh bench`               | classifier benchmarks (`--features bench`)                                    |

Never run `cargo` on the host. CI (`.github/workflows/ci.yml`, job `backend-tests`) runs `cargo test --locked`
against a TimescaleDB service, so a changed dependency needs an updated `Cargo.lock`.

## Never touch real devices

The sample database and `.env` point at the user's real router, and demo-seed devices use 192.168.1.x,
which can match real LAN devices. Before a backend runs against any database copy or fixture, rewrite
`Devices.Host/Port` to an unreachable address (127.x, port 1). The e2e backend must stay on the
`internal: true` network in `e2e/docker-compose.yml`. Output from the sample DB contains real client
data — never commit it.

## Layout

- `src/api/<area>.rs` — HTTP handlers and route registration per area; `src/api/dto.rs` DTOs;
  `src/api/query.rs` shared `Window` (`?hours`/`from`/`to`, clamped) and `Paging` extractors — use them
  instead of parsing these by hand.
- `src/services/` — logic (classifier, alerts, reports, settings, geoip, unifi_api,
  dataprotection, demo_seed …). `src/polling/` — RouterOS/SwOS/TP-Link pollers. `src/ids/` — intrusion
  detection. `src/auth.rs` — JWT (OIDC via JWKS, or the `TEST_JWT_KEY` HS256 test issuer).
- `src/error.rs` — `ApiError`, rendered as RFC 7807 problem details.
- `data/app-signatures.json` — traffic classification rules (see the `traffic-classification` skill).
  `data/ids-rules.json` — IDS rules. Both are embedded in the binary.

## Rules for changes

- **Auth**: handlers take `Viewer` (read) or `Admin`; `AnyUser` allows anonymous callers and is only
  for deliberately public routes. `Admin` covers anything that changes state, reveals secrets or
  triggers outbound actions. State-changing admin
  actions write an audit entry (`audit(&ctx, &user, …)`), as the existing handlers do.
- **Endpoints**: under `/api/v1/`; update `backend-rs/data/openapi.json` in the same change when adding,
  removing or renaming one (a unit test compares it with the registered routes); add a test in
  `backend-rs/tests/api/api_<area>.rs` using the helpers in `tests/api/common`.
- **SQL**: bind parameters (`.bind()` / `query!`-style); dynamic SQL only through
  `sqlx::AssertSqlSafe(format!(…))` with fragments built from constants, never from user input. Bound
  time range + LIMIT on `TrafficEntries` and `DnsQueries` (hypertables, very large).
- **Migrations**: add `migrations/<yyyyMMddHHmmss>_<Name>.sql`, list it at the end of
  `src/migrations_list.rs`, wrap in `START TRANSACTION;` … `COMMIT;` (except statements that cannot run
  in a transaction, such as `CREATE INDEX CONCURRENTLY`), end every statement with `;`; the runner records
  the id in `"SchemaMigrations"` itself (see "Adding a migration" in `backend-rs/README.md`).
  `20261211000000_Initial` is the full initial schema. Never edit a released migration.
- **IPv4 + IPv6** everywhere: parse with `str::parse::<IpAddr>()`, query `/ip/...` and `/ipv6/...` with
  graceful fallback, `varchar(45)` columns.
- **Secrets**: device/UniFi credentials are encrypted with `services::dataprotection` before
  storage and never returned by the API or written to logs.
- **Errors**: no `unwrap()`/`expect()` on device, network or DB data; propagate with `?` and context.
- Keep `cargo clippy --all-targets` clean.
