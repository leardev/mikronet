<div align="center">

<img src="frontend/public/pwa-192x192.png" alt="" width="96" height="96">

# MikroNet

**A self-hosted, UniFi-style network dashboard for MikroTik equipment.**

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/backend-Rust%20·%20axum-orange?logo=rust&logoColor=white)](backend-rs)
[![React](https://img.shields.io/badge/frontend-React%2019%20·%20TypeScript-61DAFB?logo=react&logoColor=white)](frontend)
[![TimescaleDB](https://img.shields.io/badge/database-TimescaleDB%20·%20PG%2018-FDB515?logo=postgresql&logoColor=white)](https://www.timescale.com/)
[![Docker](https://img.shields.io/badge/deploy-Docker%20Compose-2496ED?logo=docker&logoColor=white)](docker-compose.yml)
[![RouterOS](https://img.shields.io/badge/RouterOS%20·%20SwOS-supported-293239?logo=mikrotik&logoColor=white)](#supported-devices)
[![IPv4 + IPv6](https://img.shields.io/badge/IPv4%20%2B%20IPv6-dual%20stack-success)](#features)

![Dashboard](docs/screenshots/dashboard.png)

</div>

## Why MikroNet?

MikroTik hardware is powerful and affordable, but keeping an eye on it means juggling WinBox, WebFig,
the CLI and a stack of separate tools for graphs, alerts and traffic analysis. Ubiquiti's UniFi
Network application shows how pleasant a single, clear dashboard for a whole network can be — but it
only works with UniFi gear.

MikroNet brings that experience to MikroTik. It connects to your RouterOS routers and switches and
your SwitchOS switches over their APIs, keeps the history in TimescaleDB, and shows everything in one
fast, dark-themed web UI that also works on a phone. It answers the questions you actually have:

- **What is on my network?** Clients from ARP, DHCP and bridge tables, with vendor, connection, IPv4/IPv6 addresses and live throughput.
- **Where does my bandwidth go?** Every connection is classified into an application (Netflix, Steam, Discord, …) and placed on a world map.
- **Is something wrong?** Device health, port errors, VPN and BGP state, latency and internet outages become *problems*, grouped by cause, with alerts by e-mail, Telegram or webhook.
- **Is something suspicious?** A built-in intrusion detection engine flags port scans, DNS bypass, DNS-over-HTTPS, tunnels, lateral movement and more.

It runs entirely on your own hardware: no cloud account, no telemetry, and a read-only API user on
your devices is enough for monitoring.

> MikroNet is an independent project. It is not affiliated with, endorsed by or sponsored by MikroTik
> or Ubiquiti. "MikroTik", "RouterOS", "UniFi" and related names are trademarks of their respective owners.

## Screenshots

| | |
|---|---|
| ![Devices](docs/screenshots/devices.png) **Devices** — status, issues, TLS and firmware at a glance | ![Device detail](docs/screenshots/device.png) **Device detail** — health, ports, VPN, routing, queues, firewall and config changes |
| ![Clients](docs/screenshots/clients.png) **Clients** — everything seen on the network, wired and wireless | ![Traffic](docs/screenshots/traffic.png) **Traffic** — usage per application over time |
| ![Map](docs/screenshots/map.png) **Map** — traffic by country on an interactive globe | ![Topology](docs/screenshots/topology.png) **Topology** — physical links, access points and attached clients |
| ![Security](docs/screenshots/security.png) **Security** — intrusion detection incidents, top rules and clients | ![Problems](docs/screenshots/problems.png) **Problems** — outages and device issues, grouped by cause |
| ![DNS](docs/screenshots/dns.png) **DNS** — lookups by domain, category and client | <img src="docs/screenshots/mobile-dashboard.png" alt="Mobile dashboard" width="260"><br>**Mobile** — every page works on small screens |

<sub>Screenshots show the built-in demo data.</sub>

## Features

- **Dashboard** — devices, clients, live throughput, device issues, ISP/WAN details and latency at a glance.
- **Device monitoring** — CPU, memory, temperature, PSUs, PoE, SFP levels, port errors and flaps, VPN peers (WireGuard, IPsec), BGP sessions, queues, firewall counters and firmware updates.
- **Configuration history** — RouterOS configuration is compared every 15 minutes and every change is shown as a diff.
- **Clients** — ARP, DHCP and bridge data merged into one client list with MAC vendor lookup, IPv4 and IPv6 addresses and per-client traffic.
- **Traffic analysis** — connection tracking classified into applications by a scored, data-driven rule set (ports, domains, ASNs).
- **World map** — traffic per country using a local IPinfo MMDB database (no per-request API calls).
- **DNS insights** — the router's DNS queries (via syslog), grouped by domain, category and client.
- **Topology** — physical links, VLANs, access points and attached clients.
- **Latency & watchdog** — continuous pings to Google, Cloudflare, Facebook or your own hosts, plus service checks with history.
- **Problems & alerts** — one list of everything that is wrong, root causes first; alerts by e-mail (SMTP), Telegram and webhooks, with retries and maintenance windows.
- **Intrusion detection** — JSON-defined rules over connections, DNS, router logs and ARP, overridable at runtime.
- **Reports, logs and audit** — exportable reports, router logs and an audit trail of who changed what.
- **Integrations** — UniFi Network Application (devices, clients, networks), Cloudflare and TP-Link Easy Smart switches.
- **Security** — OIDC single sign-on with admin and viewer roles, credentials encrypted at rest, TLS certificate pinning for the RouterOS API.
- **Dual stack** — IPv4 and IPv6 throughout.
- **Live updates** — the UI updates in real time over Server-Sent Events; light and dark themes; installable as a PWA.

## Supported devices

| Device | Connection |
|---|---|
| RouterOS routers (hEX, RB4011, CCR, CHR, …) | RouterOS API (`8728`) or API-SSL (`8729`) |
| RouterOS switches (CRS series) | RouterOS API / API-SSL |
| SwitchOS switches (CSS series, CRS in SwOS mode) | SwOS web API |
| TP-Link Easy Smart switches | Web UI |
| UniFi devices and clients | UniFi Network Application API |

## Quick start

Requirements: Docker with Docker Compose.

### 1. Clone and configure

```bash
git clone https://github.com/leardev/mikronet.git
cd mikronet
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
| `EXPORT_SECRETS_WITHOUT_SIGN_IN` | No | `true` lets a settings backup include device passwords and alert secrets while sign-in is off (default: `false`, because without sign-in anyone on your network can export) |

### 2. Start it

```bash
docker compose up -d --build
```

This starts three containers:

| Service      | Port  | Description             |
|--------------|-------|-------------------------|
| **frontend** | 8080  | React UI (nginx)        |
| **backend**  | 5130  | Rust API (plus `5354/udp` for DNS syslog) |
| **postgres** | 5432  | TimescaleDB (PG 18)     |

Open **http://localhost:8080** in your browser. The database schema is migrated automatically on startup.

> **Security:** until OIDC is enabled (Settings → Authentication), everyone who can reach the app is an
> administrator. Keep it on a trusted network until then, and serve it over HTTPS.

### 3. Add a MikroTik device

Go to **Devices → Add Device** and enter the device's IP, API port (`8728`, or `8729` for API-SSL)
and credentials. A read-only RouterOS user is enough. Metrics start arriving within seconds.

## Architecture

```
 MikroTik · SwOS · UniFi devices
            │  RouterOS API / API-SSL · HTTP · syslog
            ▼
 ┌─────────────────────┐   REST + SSE    ┌──────────────────────┐
 │  Backend (Rust)     │ ◀─────────────▶ │  Frontend (React)    │
 │  axum · sqlx        │    /api/v1      │  TypeScript · Vite   │
 │  pollers · IDS      │                 │  served by nginx     │
 └─────────┬───────────┘                 └──────────────────────┘
           ▼
 ┌─────────────────────┐
 │  TimescaleDB (PG18) │  hypertables · compression · retention
 └─────────────────────┘
```

- **Backend:** Rust (axum + sqlx), REST API under `/api/v1`, live updates as a Server-Sent Events stream (`/api/v1/events`); the OpenAPI spec is served at `/openapi/v1.json`.
- **Frontend:** React 19 + TypeScript + Vite, with a UniFi-inspired dark design system.
- **Database:** TimescaleDB / PostgreSQL 18 with compression and retention policies for time-series data.

## Development

Everything builds and runs in Docker; no local Rust or Node.js toolchain is needed.

For frontend hot-reload development (Vite on http://localhost:5173, proxying to the backend container):

```bash
docker compose -f docker-compose.yml -f docker-compose.dev.yml up --build
```

Backend (see [`backend-rs/README.md`](backend-rs/README.md)):

```bash
backend-rs/build.sh test     # unit + API/database tests (starts a throwaway TimescaleDB)
backend-rs/build.sh clippy
docker compose up -d --build backend   # rebuild and restart the backend container
```

The end-to-end suite ([`e2e/`](e2e), Playwright) builds the backend and frontend images, starts them
with a fresh database seeded with demo data, and runs the tests; extra arguments go to
`playwright test`. The HTML report lands in `e2e/playwright-report/`.

```bash
e2e/run.sh
e2e/run.sh tests/mobile-responsive.spec.ts --project=mobile
```

Frontend checks and security scans:

```bash
frontend/check.sh              # ESLint + TypeScript (also: lint, types, build, audit)
scripts/security-scan.sh       # OSV scan of all lockfiles + gitleaks on pending changes
```

### AI coding agents

[`AGENTS.md`](AGENTS.md) holds the rules for coding agents; Claude Code also reads
[`CLAUDE.md`](CLAUDE.md) and `.claude/`. Every code change is reviewed by four reviewer subagents
(UX, developer, IT security, QA), and a hook blocks Claude from committing until all four have
approved the exact change.

## Traffic classification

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

## Intrusion detection rules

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

## Incidents, maintenance and configuration history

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

## Data & encryption

### Credential encryption

Device passwords and API keys are encrypted at rest (AES-256-CBC + HMAC) with a key ring stored on
disk. The key ring must be persisted across container restarts — otherwise all saved credentials
become unreadable. Its path inside the backend container is set by `DPAPI_KEYS_PATH` (Docker Compose:
`/data/dpkeys`).

### Docker volumes

The following named volumes are created by `docker-compose.yml` and **must be preserved** (especially during upgrades or migrations):

| Volume       | Container Path             | Purpose                                                  |
|--------------|----------------------------|----------------------------------------------------------|
| `pgdata`     | `/var/lib/postgresql/data` | PostgreSQL database files                                |
| `dpkeys`     | `/data/dpkeys`             | Encryption key ring for stored credentials               |
| `geoip_data` | `/data/geoip`              | IPinfo GeoIP MMDB database                               |
| `ids_rules`  | `/data/ids`                | Optional IDS rule overrides (`rules.json`)               |

> **Warning:** If the `dpkeys` volume is lost, all encrypted device passwords and API keys become permanently unrecoverable. You will need to re-enter credentials for every device and integration.

## Contributing

Issues and pull requests are welcome. Please keep changes small and focused, use conventional commit
prefixes (`feat:`, `fix:`, `chore:` …), and run the backend, frontend and e2e checks above before
opening a pull request. Traffic signatures belong in
[`backend-rs/data/app-signatures.json`](backend-rs/data/app-signatures.json), and schema changes in a
new migration under [`backend-rs/migrations/`](backend-rs/migrations).

## License

Released under the [MIT License](LICENSE).
