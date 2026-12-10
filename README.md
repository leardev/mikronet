# Mikrotik Network Server

A UniFi-style network management dashboard for **Mikrotik** equipment. Displays device metrics, client overview, traffic analytics, latency monitoring, and geo-traffic maps — all in a dark-themed professional UI.

## Quick Start

### 1. Create a `.env` file

```bash
cp .env.example .env
```

Edit `.env` and set your values:

| Variable            | Required | Description                                           |
|---------------------|----------|-------------------------------------------------------|
| `POSTGRES_PASSWORD` | **Yes**  | PostgreSQL password                                   |
| `POSTGRES_USER`     | No       | PostgreSQL user (default: `postgres`)                 |
| `POSTGRES_DB`       | No       | Database name (default: `mikrotik_network`)           |
| `POSTGRES_PORT`     | No       | Host port for PostgreSQL (default: `5432`)            |
| `POSTGRES_BIND`     | No       | Address PostgreSQL is published on (default: `127.0.0.1`) |
| `BACKEND_BIND`      | No       | Address the API port 5130 is published on (default: `127.0.0.1`) |
| `TRUSTED_PROXIES`   | No       | Networks whose `X-Real-IP` the backend believes (default: `172.16.0.0/12`, Docker's bridge range) |
| `IPINFO_TOKEN`      | No       | Free token from [ipinfo.io](https://ipinfo.io/signup) for GeoIP lookups |
| `EXPORT_SECRETS_WITHOUT_SIGN_IN` | No | `true` lets a settings backup include device passwords and alert secrets while sign-in is off (default: `false`, left out, because without sign-in anyone on your network can export) |

### 2. Run with Docker Compose

```bash
docker compose up -d
```

This starts three containers:

| Service      | Port  | Description             |
|--------------|-------|-------------------------|
| **frontend** | 8080  | React UI (nginx)        |
| **backend**  | 5130  | Rust API                |
| **postgres** | 5432  | TimescaleDB (PG 18)     |

Open **http://localhost:8080** in your browser.

> **Security:** until OIDC is enabled (Settings → Authentication), everyone who can reach the app is an
> administrator. Keep it on a trusted network until then, and serve it over HTTPS.

### 3. Add a Mikrotik Device

Go to **Devices → Add Device** and enter your router's IP, API port (default `8728`), and credentials. The dashboard will start collecting metrics immediately.

## Development

For frontend hot-reload development (Vite on http://localhost:5173, proxying to the backend container):

```bash
docker compose -f docker-compose.yml -f docker-compose.dev.yml up --build
```

The backend is built and tested in Docker only, so no local Rust toolchain is needed — see
[`backend-rs/README.md`](backend-rs/README.md):

```bash
backend-rs/build.sh test     # unit + API/database tests (starts a throwaway TimescaleDB)
backend-rs/build.sh clippy
docker compose up -d --build backend   # rebuild and restart the backend container
```

The e2e suite ([`e2e/`](e2e), Playwright) also runs entirely in Docker. `e2e/run.sh` builds the backend
and frontend images, starts them with a fresh database seeded with demo data, and runs the tests;
extra arguments go to `playwright test`. The HTML report lands in `e2e/playwright-report/`.

```bash
e2e/run.sh
e2e/run.sh tests/mobile-responsive.spec.ts --project=mobile
```

The frontend checks and the security scans run in Docker too:

```bash
frontend/check.sh              # ESLint + TypeScript (also: lint, types, build, audit)
scripts/security-scan.sh       # OSV scan of all lockfiles + gitleaks on pending changes
```

### AI coding agents

[`AGENTS.md`](AGENTS.md) holds the rules for coding agents; Claude Code also reads
[`CLAUDE.md`](CLAUDE.md) and `.claude/`. Every code change is reviewed by four senior reviewer
subagents (UX, developer, IT security, QA) through the `/review-change` skill, and a hook blocks
`git commit` from Claude until all four have approved the exact change being committed.

## Architecture

- **Frontend:** React + TypeScript + Vite
- **Backend:** Rust (axum + sqlx), REST API under `/api/v1`, with live updates as a Server-Sent Events stream (`/api/v1/events`)
- **Database:** TimescaleDB / PostgreSQL 18 (auto-migrated on startup)

## Traffic Classification

Every connection is labelled with an application ("Netflix", "Apple Push Notifications", "SSH", …).
The signatures live in a single file — [`backend-rs/data/app-signatures.json`](backend-rs/data/app-signatures.json) —
which is embedded in the backend binary and compiled at startup into one scored rule list. No code changes are
needed to add or fix a service.

### How a label is chosen

A rule matches only when **all** of its conditions match, and its score is the **sum** of the matched
signals — so a rule combining several signals always wins over a single-signal rule:

| Signal                                | Weight |
|---------------------------------------|--------|
| `ports` / `ranges`                    | 600 (50 if `"generic": true`) |
| `domains` (hostname suffix)           | 500 + length of the matched fragment |
| `hostContains` (substring)            | 400 + length of the matched keyword |
| `asDomains` (exact ASN domain)        | 300 |
| `asNameContains` (ASN name substring) | 200 |

Penalties: −75 if the hostname came from a PTR record instead of forward DNS, −60/−120 for matches
inside a CDN wrapper hostname. Highest score wins, ties go to the rule declared first. Ports without
a rule fall back to `TCP/12345`, so anything unclassified stays visible instead of disappearing into
an "Other" bucket.

### 1. Ask the API why something was classified the way it was

```bash
curl "http://localhost:5173/api/v1/traffic/classify?protocol=TCP&port=5223&ip=17.188.178.238"
```

```jsonc
{
  "app": "Apple Push Notifications",
  "source": "rules",
  "hostname": "courier.push.apple.com",
  "asName": "APPLE-ENGINEERING", "asDomain": "apple.com",
  "candidates": [
    { "app": "Apple Push Notifications", "score": 350, "source": "rules",
      "evidence": ["port TCP/5223", "asDomain apple.com"] },
    { "app": "Apple",            "score": 300, "source": "asDomains",  "evidence": ["asDomain apple.com"] },
    { "app": "XMPP / Game Chat", "score": 50,  "source": "portRules",  "evidence": ["port TCP/5223"] }
  ]
}
```

`candidates` lists **every** rule that matched, with the evidence behind it — that tells you which
condition is missing or which one is scoring too high.

### 2. Add or fix a signature

Pick the most specific section that expresses the evidence:

| Situation | Section | Example |
|---|---|---|
| The service owns hostnames | `domainPatterns` | `"Netflix": ["netflix.com", "nflxvideo.net"]` |
| A whole ASN belongs to it | `asDomains` | `"netflix.com": "Netflix"` |
| Only the ASN *name* identifies it | `asNameKeywords` | `"NETFLIX": "Netflix"` |
| A port identifies it | `portRules` | `{ "app": "Plex Media Server", "protocols": ["TCP"], "ports": [32400] }` |
| It needs **several** signals | `rules` | `{ "app": "Instagram", "hostContains": ["instagram"], "domains": ["fbcdn.net"] }` |

Notes:

- `domains` are suffix matches (`t.co` matches `foo.t.co`, not `reddit.co`); prefix with `*` for a
  raw substring match. Lowercase, no scheme, no path.
- Mark ports that everything uses (`80`, `443`, `8080`) with `"generic": true` so ASN/hostname
  evidence can override them, and never claim a shared port for a single product.
- Add an `iconDomains` entry for every new application name so the UI can show its favicon.
- Rebuild the backend (`docker compose up -d --build backend`) — the file is embedded at compile time.

### 3. Add a regression test

Add the real connection as a test in the `tests` module of
[`backend-rs/src/services/classifier.rs`](backend-rs/src/services/classifier.rs):

```rust
#[test]
fn spotify_cdn() {
    let r = c().classify("TCP", Some(443), Some("AKAMAI-AS"), Some("akamai.com"),
        Some("audio-ak-spotify-com.akamaized.net"), false, None);
    assert_eq!(r, "Spotify");
}
```

```bash
backend-rs/build.sh test
```

## Intrusion Detection Rules

Every IDS rule — connection heuristics, DNS, router-log and ARP detectors — is defined in
[`backend-rs/data/ids-rules.json`](backend-rs/data/ids-rules.json),
which is built into the backend. To change them without rebuilding, write an **override file** at the path in
`Ids__RulesFile` (Docker Compose: `/data/ids/rules.json` on the `ids_rules` volume). It is merged onto the
built-in rules and picked up within ~10 seconds of saving; **Security → Rules** shows what is active and
any validation error. A broken file never switches detection off: the previous rules stay active.

```jsonc
{
  "rules": [
    // Patch a rule by id: only the fields you give change (JSON merge patch, null removes a field)
    { "id": "dns-bypass", "exclude": [{ "client": ["dc01.example.loc", "192.168.40.0/28"] }] },
    { "id": "port-scan", "having": { "portCount": { "gte": 30 } } },
    { "id": "dns-doh", "enabled": false },
    { "id": "dns-tunnel", "params": { "uniqueNames": 200 } },

    // Or add a rule of your own
    {
      "id": "telnet-lan",
      "title": "Telnet on the LAN",
      "severity": "warning",
      "match": { "port": 23, "peer": "private" },
      "groupBy": ["client"],
      "detail": "{client} uses Telnet to {hosts|list}"
    }
  ],
  // Replace a list, or append to it with "name+"
  "lists": { "miningDomains+": ["pool.example.net"] }
}
```

Download the effective rules (Security → Rules, or `GET /api/v1/ids/rules/effective`) for the full format:
conditions, `groupBy` / `aggregate` / `having`, `cases`, severity escalation and the template placeholders are
documented in its `_rules` comment.

## Incidents, Maintenance and Configuration History

**Incidents** lists every problem in one place: devices that are down, device issues, silent latency and
watchdog targets, internet outages and (from the IDS) security findings of severity warning and above.
Effects are grouped under their cause: a switch behind a switch that is down, or a VPN peer during an
internet outage. The grouping uses the topology seen while the devices were online. An internet outage
needs at least two external latency targets, all of them silent.

**Alerts** are saved before they are sent and retried for 24 hours while a channel is unreachable. An alert
that arrives late says when the event happened.

**Maintenance windows** (Settings → Alerts, or *Maintenance* on a device page) keep device alerts quiet
during planned work. A problem that is still there when the window ends alerts then. Security and
certificate alerts are never silenced.

**Configuration history** (device page → *Changes*) compares the configuration of RouterOS devices every
15 minutes. It works with the read-only API user. Passwords and keys are never read, so changes to them
are not recorded; scripts are compared by fingerprint.

## Data & Encryption

### Credential Encryption

Device passwords and API keys are encrypted at rest in the **ASP.NET Core Data Protection** format (AES-256-CBC + HMAC), so key rings and credentials from earlier .NET-based releases keep working. Encryption keys are stored on disk and must be persisted across container restarts — otherwise all saved credentials become unreadable.

### Docker Volumes

The following named volumes are created by `docker-compose.yml` and **must be preserved** (especially during upgrades or migrations):

| Volume       | Container Path             | Purpose                                                  |
|--------------|----------------------------|----------------------------------------------------------|
| `pgdata`     | `/var/lib/postgresql/data` | PostgreSQL database files                                |
| `dpkeys`     | `/data/dpkeys`             | Data Protection encryption keys (AES-256 key ring)       |
| `geoip_data` | `/data/geoip`              | IPInfo GeoIP MMDB database                               |
| `ids_rules`  | `/data/ids`                | Optional IDS rule overrides (`rules.json`)               |

> **Warning:** If the `dpkeys` volume is lost, all encrypted device passwords and API keys become permanently unrecoverable. You will need to re-enter credentials for every device and integration.

The key path inside the backend container is controlled by the `DPAPI_KEYS_PATH` environment variable (default: `/data/dpkeys`).

## License

[MIT](LICENSE)
