<div align="center">

<img src="frontend/public/favicon.svg" alt="" width="96" height="96">

# MikroNet

**A self-hosted, UniFi-style network dashboard for MikroTik equipment.**

**[Try the live demo](https://demo.mikronet.leardev.de)** — sample data, no sign-in

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/backend-Rust%20·%20axum-orange?logo=rust&logoColor=white)](backend-rs)
[![React](https://img.shields.io/badge/frontend-React%2019%20·%20TypeScript-61DAFB?logo=react&logoColor=white)](frontend)
[![TimescaleDB](https://img.shields.io/badge/database-TimescaleDB%20·%20PG%2018-FDB515?logo=postgresql&logoColor=white)](https://www.timescale.com/)
[![Docker](https://img.shields.io/badge/deploy-Docker%20Compose-2496ED?logo=docker&logoColor=white)](docker-compose.yml)
[![Helm](https://img.shields.io/badge/deploy-Helm%20chart-0F1689?logo=helm&logoColor=white)](charts/mikronet)
[![RouterOS](https://img.shields.io/badge/RouterOS%20·%20SwOS-supported-293239?logo=mikrotik&logoColor=white)](#supported-devices)
[![Backend coverage](https://img.shields.io/endpoint?url=https%3A%2F%2Fleardev.github.io%2Fmikronet%2Fcoverage%2Fbadge.json)](backend-rs/README.md#coverage)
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
fast web UI, dark or light, that also works on a phone. It answers the questions you actually have:

- **What is on my network?** Clients from ARP, DHCP and bridge tables, with device type, vendor, connection, IPv4/IPv6 addresses and live throughput.
- **Who is home?** Presence of the phones you choose, and when any device came and went.
- **Where does my bandwidth go?** Every connection is classified into an application (Netflix, Steam, Discord, …) and placed on a world map.
- **Is something wrong?** Device health, port errors, VPN and BGP state, latency and internet outages become *problems*, grouped by cause, with alerts by email, Telegram, ntfy, Gotify, Pushover or webhook.
- **Is something suspicious?** A built-in intrusion detection engine flags port scans, DNS bypass, DNS-over-HTTPS, tunnels, lateral movement and more.

It runs entirely on your own hardware: no cloud account, no telemetry, and a read-only API user on
your devices is enough for monitoring.

> MikroNet is an independent project. It is not affiliated with, endorsed by or sponsored by MikroTik
> or Ubiquiti. "MikroTik", "RouterOS", "UniFi" and related names are trademarks of their respective owners.

## Screenshots

| | |
|---|---|
| ![Devices](docs/screenshots/devices.png) **Devices** — status, issues, connection security and firmware at a glance, UniFi included | ![Device detail](docs/screenshots/device.png) **Device detail** — health, ports, VPN, routing, queues, firewall and config changes |
| ![Clients](docs/screenshots/clients.png) **Clients** — everything seen on the network, with device type, vendor, traffic and sessions | ![Who's home](docs/screenshots/presence.png) **Who's home** — the history of when each device arrived and left |
| ![Traffic](docs/screenshots/traffic.png) **Traffic** — usage per application over time | ![Connections](docs/screenshots/connections.png) **Connections** — live flows with destination, application and network |
| ![Map](docs/screenshots/map.png) **Map** — traffic by country on an interactive globe | ![Topology](docs/screenshots/topology.png) **Topology** — physical links, access points and attached clients |
| ![Security](docs/screenshots/security.png) **Security** — intrusion detection incidents, top rules and clients | ![Problems](docs/screenshots/problems.png) **Problems** — outages and device issues, grouped by cause |
| ![DNS](docs/screenshots/dns.png) **DNS** — lookups by domain, category and client | ![Light theme](docs/screenshots/dashboard-light.png) **Light theme** — every page in dark or light |

**On a phone** — every page works on small screens, and MikroNet can be installed as an app:

<p>
<img src="docs/screenshots/mobile-dashboard.png" alt="Dashboard on a phone" width="260">
<img src="docs/screenshots/mobile-presence.png" alt="Who's home on a phone" width="260">
<img src="docs/screenshots/mobile-traffic.png" alt="Traffic on a phone" width="260">
</p>

<sub>Screenshots show the built-in demo data.</sub>

## Features

### Network and devices

- **Dashboard** — devices, clients, live throughput, device issues, ISP/WAN details and latency at a glance.
- **Device monitoring** — CPU, memory, temperature, PSUs, PoE, SFP levels, port errors and flaps, VPN peers (WireGuard, IPsec, PPP), BGP and OSPF, queues, firewall counters and firmware updates.
- **Configuration history** — RouterOS configuration is compared every 15 minutes and every change is shown as a diff.
- **Topology** — physical links, VLANs, access points and attached clients.
- **Integrations** — UniFi Network Application (devices, clients, networks, Wi-Fi) and TP-Link Easy Smart switches ([UniFi](docs/unifi.md)).

### Clients and presence

- **Clients** — ARP, DHCP, bridge and UniFi data merged into one list with MAC vendor lookup, IPv4 and IPv6 addresses, per-client traffic and session history.
- **Device types** — every client gets an icon for what it is, guessed from its hostname, vendor, DHCP data and MAC address; admins can pick another ([details](docs/presence.md#device-types)).
- **Who's home** — opt-in presence of chosen devices such as phones, grouped by person, with a timeline. Its history lists every arrival and departure, of these or all known devices ([details](docs/presence.md#whos-home)).

### Traffic

- **Applications** — connection tracking classified into applications by a scored, data-driven rule set (ports, domains, ASNs).
- **Live connections** — every flow with its client, destination, application and network, with filters and insights.
- **World map** — traffic per country using a local IPinfo MMDB database (no per-request API calls).
- **DNS insights** — the router's DNS queries (via syslog), grouped by domain, category and client.

### Monitoring and alerts

- **Problems** — one list of everything that is wrong, root causes first.
- **Alerts** — by email (SMTP), Telegram, ntfy, Gotify, Pushover and webhooks, with retries, links straight to the details, and maintenance windows for planned work ([details](docs/alerts.md)).
- **Network alerts** — duplicate IPv4/IPv6 addresses, unknown DHCP servers, rising port errors, unstable links, slower link speeds and clients uploading far more than usual ([details](docs/alerts.md#network-alerts)).
- **Latency & watchdog** — continuous pings to Google, Cloudflare, Facebook or your own hosts with median and p95, plus scheduled DNS and ping checks that record every change.
- **Intrusion detection** — JSON-defined rules over connections, DNS, router logs and ARP, with threat-intelligence feeds, overridable at runtime ([details](docs/intrusion-detection.md)).
- **Reports, logs and audit** — weekly reports, a live router log, CSV and JSON exports, and an audit trail of who changed what.
- **Prometheus metrics** — devices, interfaces, sensors, latency and incidents at `/metrics`, for Grafana and Alertmanager (off by default, API key required).

### Running it

- **Guided setup** — the first start walks you through adding a device, GeoIP and alerts.
- **Sign-in and roles** — local users with passwords and passkeys, OIDC single sign-on, API keys, and admin and viewer roles ([details](docs/authentication.md)).
- **Security** — credentials encrypted at rest and TLS certificate pinning for the RouterOS API and UniFi.
- **Backup** — devices, alerts, retention and single sign-on settings in one encrypted file, to restore or move an installation; not users or collected data ([details](docs/backup-and-export.md)).
- **Modules** — turn off what you don't need to save router and server resources, and set how long each kind of data is kept ([details](docs/settings.md)).
- **Command palette** — `Ctrl K` finds pages, devices, clients, problems and domains, and investigates any IP.
- **Live updates** — the UI updates in real time over Server-Sent Events; light and dark themes; installable as a PWA.
- **Dual stack** — IPv4 and IPv6 throughout.

## Supported devices

| Device | Connection |
|---|---|
| RouterOS routers (hEX, RB4011, CCR, CHR, …) | RouterOS API (`8728`) or API-SSL (`8729`) |
| RouterOS switches (CRS series) | RouterOS API / API-SSL |
| SwitchOS switches (CSS series, CRS in SwOS mode) | SwOS web API |
| TP-Link Easy Smart switches | Web UI |
| UniFi devices and clients | UniFi Network Application API |

## Quick start

Requirements: Docker with Docker Compose, or a Kubernetes cluster with Helm.

Pick one of these three ways to install.

> **Security:** until sign-in is on (add a user or turn on single sign-on under **Settings → Authentication**),
> everyone who can reach the app is an administrator. Keep it on a trusted network until then, and serve it
> over HTTPS. See [Authentication](docs/authentication.md).

### Docker Compose

The fastest way runs the prebuilt images. Create a folder with this `docker-compose.yml`:

```yaml
services:
  postgres:
    image: timescale/timescaledb:latest-pg18
    restart: unless-stopped
    environment:
      POSTGRES_DB: mikrotik_network
      POSTGRES_USER: postgres
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD:?Set POSTGRES_PASSWORD in .env}
    volumes:
      - pgdata:/var/lib/postgresql
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U postgres -h 127.0.0.1"]
      interval: 5s
      timeout: 3s
      retries: 5

  backend:
    image: ghcr.io/leardev/mikronet/backend:latest
    restart: unless-stopped
    security_opt: ["no-new-privileges:true"]
    environment:
      ConnectionStrings__DefaultConnection: "Host=postgres;Port=5432;Database=mikrotik_network;Username=postgres;Password=${POSTGRES_PASSWORD}"
      GeoIp__Token: ${IPINFO_TOKEN:-}
      Ids__AbuseChAuthKey: ${ABUSECH_AUTH_KEY:-}
      DPAPI_KEYS_PATH: /data/dpkeys
      Ids__RulesFile: /data/ids/rules.json
      TRUSTED_PROXIES: 172.16.0.0/12
      EXPORT_SECRETS_WITHOUT_SIGN_IN: ${EXPORT_SECRETS_WITHOUT_SIGN_IN:-false}
      METRICS_ENABLED: ${METRICS_ENABLED:-false}
    ports:
      - "5354:5353/udp"   # DNS syslog from your router (optional)
    volumes:
      - dpkeys:/data/dpkeys
      - geoip_data:/data/geoip
      - ids_rules:/data/ids
    depends_on:
      postgres:
        condition: service_healthy

  frontend:
    image: ghcr.io/leardev/mikronet/frontend:latest
    restart: unless-stopped
    security_opt: ["no-new-privileges:true"]
    ports:
      - "8080:80"
    depends_on:
      - backend

volumes:
  pgdata:
  dpkeys:
  geoip_data:
  ids_rules:
```

Next to it, create a `.env` with a random database password, then start it. Run the `echo` line once and
keep `.env`: upgrades need the same password.

```bash
(umask 077; echo "POSTGRES_PASSWORD=$(openssl rand -hex 24)" > .env)
docker compose up -d
```

Open **`http://<server>:8080`** (or **http://localhost:8080** on the same machine). The database schema is
migrated automatically on startup. Add `IPINFO_TOKEN=<your token>` to `.env` for the world map
([GeoIP](docs/geoip.md)), then run `docker compose up -d` again. Set `METRICS_ENABLED=true` in `.env` to serve [Prometheus metrics](#prometheus-metrics).
Without Compose, see [docs/installation.md](docs/installation.md#with-docker-run) for the `docker run`
commands. Upgrading is described in [docs/installation.md](docs/installation.md#upgrading).

### Kubernetes

Install the [Helm chart](charts/mikronet/README.md) (`<version>` is a release without the `v`, such as
`1.1.0`):

```bash
helm install mikronet oci://ghcr.io/leardev/mikronet/charts/mikronet --version <version> \
  --namespace mikronet --create-namespace --wait
```

Then open a port forward and browse to **http://localhost:8080** while it runs:

```bash
kubectl port-forward --namespace mikronet service/mikronet-frontend 8080:80
```

### Build from source with Docker

#### 1. Clone and configure

```bash
git clone https://github.com/leardev/mikronet.git
cd mikronet
cp .env.example .env
```

Edit `.env` and set your values ([all settings](docs/installation.md)):

| Variable            | Required | Description                                           |
|---------------------|----------|-------------------------------------------------------|
| `POSTGRES_PASSWORD` | **Yes**  | PostgreSQL password                                   |
| `POSTGRES_USER`     | No       | PostgreSQL user (default: `postgres`)                 |
| `POSTGRES_DB`       | No       | Database name (default: `mikrotik_network`)           |
| `POSTGRES_PORT`     | No       | Host port for PostgreSQL (default: `5432`)            |
| `POSTGRES_BIND`     | No       | Address PostgreSQL is published on (default: `127.0.0.1`) |
| `BACKEND_BIND`      | No       | Address the API port 5130 is published on (default: `127.0.0.1`) |
| `TRUSTED_PROXIES`   | No       | Networks whose `X-Real-IP` the backend believes (default: `172.16.0.0/12`, Docker's bridge range) |
| `IPINFO_TOKEN`      | No       | Free token from [ipinfo.io](https://ipinfo.io/signup) for GeoIP lookups; can be saved in Settings → Traffic instead |
| `ABUSECH_AUTH_KEY`  | No       | Free [abuse.ch](https://auth.abuse.ch/) Auth-Key for the URLhaus and ThreatFox feeds; can be saved in Security → Threat intel & sources instead |
| `EXPORT_SECRETS_WITHOUT_SIGN_IN` | No | `true` lets a settings backup include device passwords and alert secrets while sign-in is off (default: `false`, because without sign-in anyone on your network can export) |
| `METRICS_ENABLED` | No | `true` serves [Prometheus metrics](#prometheus-metrics) at `/metrics` (default: `false`) |

#### 2. Start it

```bash
scripts/compose.sh up -d --build   # docker compose, with the commit for the update check
```

This starts three containers:

| Service      | Port  | Description             |
|--------------|-------|-------------------------|
| **frontend** | 8080  | React UI (nginx)        |
| **backend**  | 5130  | Rust API (plus `5354/udp` for DNS syslog) |
| **postgres** | 5432  | TimescaleDB (PG 18)     |

Open **http://localhost:8080** in your browser. The database schema is migrated automatically on startup.

### First run: the guided setup

The first time an administrator opens MikroNet with no devices, a guided setup takes over the dashboard.
It walks through adding your first device (with a connection test that says what to fix on the router),
the optional IPinfo token for the world map, and where to set up alerts. Choose **Set up later** to skip
it; it stays away until you start it again from **Settings → General → Run setup again**. Viewers see a
note that an administrator has to set MikroNet up first.

### Add more MikroTik devices

Go to **Devices → Add Device** and enter the device's IP, API port (`8728`, or `8729` for API-SSL)
and credentials. A read-only RouterOS user is enough, and **Prepare router for MikroNet…** in the dialog
writes the RouterOS commands that create one. Metrics start arriving within seconds. See [Devices](docs/devices.md).

## Prometheus metrics

MikroNet can serve devices, interfaces, hardware sensors, WAN, latency, client counts and open
incidents at `/metrics` in the Prometheus format, for Grafana dashboards and Alertmanager rules.

1. Set `METRICS_ENABLED=true` in `.env` and run `docker compose up -d` (Helm: `metrics.enabled`).
2. Turn sign-in on, then create an API key with the **Viewer** role for Prometheus under
   **Settings → Authentication → API keys**. `/metrics` never answers without a key, not even
   while sign-in is off.
3. Add a scrape job that sends the key as a bearer token:

```yaml
scrape_configs:
  - job_name: mikronet
    scrape_interval: 60s
    scheme: https
    authorization:
      type: Bearer
      credentials_file: /etc/prometheus/mikronet.key
    static_configs:
      - targets: ["mikronet.example.com"]
```

[Prometheus metrics](docs/metrics.md) lists every metric and covers the Kubernetes `ServiceMonitor`.

## Documentation

The [documentation](docs/README.md) explains setup and every feature that needs configuring:

- [Installation](docs/installation.md): environment variables, ports, volumes, HTTPS, upgrades
- [Helm chart](charts/mikronet/README.md): Kubernetes install, ingress, your own PostgreSQL, moving over from Docker Compose
- [Devices](docs/devices.md): the read-only RouterOS user, API-SSL and certificate pinning, SwitchOS, TP-Link
- [Authentication](docs/authentication.md): users with passwords and passkeys, OIDC sign-in, API keys, admin and viewer roles
- [DNS insights](docs/dns-syslog.md): sending the router's DNS queries over syslog
- [GeoIP](docs/geoip.md): the free IPinfo token for the map and classification
- [Device types and Who's home](docs/presence.md): client icons, choosing devices for presence, the arrival and departure history
- [UniFi](docs/unifi.md), [Alerts and maintenance](docs/alerts.md), [Backup and restore](docs/backup-and-export.md), [Settings](docs/settings.md)
- [Traffic classification](docs/traffic-classification.md) and [intrusion detection rules](docs/intrusion-detection.md)
- [Prometheus metrics](docs/metrics.md): turning on `/metrics`, the API key for Prometheus, every metric
- [Demo](docs/demo.md): hosting the demo with sample data yourself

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
- **Frontend:** React 19 + TypeScript + Vite, with a UniFi-inspired design system in dark and light.
- **Database:** TimescaleDB / PostgreSQL 18 with compression and retention policies for time-series data.

## Development

Everything builds and runs in Docker; no local Rust or Node.js toolchain is needed.

For frontend hot-reload development (Vite on http://localhost:5173, proxying to the backend container):

```bash
docker compose -f docker-compose.yml -f docker-compose.dev.yml up --build
```

Use `scripts/compose.sh` in place of `docker compose` to tell the build its git commit, which the
[update check](docs/settings.md#updates) needs in builds that aren't a release.

Backend (see [`backend-rs/README.md`](backend-rs/README.md)):

```bash
backend-rs/build.sh test     # unit + API/database tests (starts a throwaway TimescaleDB)
backend-rs/build.sh coverage # the same tests, and how much of the code they reach
backend-rs/build.sh chr      # tests against a real RouterOS (MikroTik's CHR) in a virtual machine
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

Frontend checks, the Helm chart and security scans:

```bash
frontend/check.sh              # ESLint + TypeScript (also: lint, types, build, audit)
charts/helm.sh lint            # helm lint + schema validation of the rendered chart
charts/helm.sh install         # install, upgrade and `helm test` in a throwaway k3s cluster
scripts/security-scan.sh       # OSV scan of all lockfiles + gitleaks on pending changes
```

### AI coding agents

[`AGENTS.md`](AGENTS.md) holds the rules for coding agents; Claude Code also reads
[`CLAUDE.md`](CLAUDE.md) and `.claude/`. Every code change is reviewed by four reviewer subagents
(UX, developer, IT security, QA), and a hook blocks Claude from committing until all four have
approved the exact change.

## Contributing

Issues and pull requests are welcome. Please keep changes small and focused, use conventional commit
prefixes (`feat:`, `fix:`, `chore:` …), and run the backend, frontend and e2e checks above before
opening a pull request. Traffic signatures belong in
[`backend-rs/data/app-signatures.json`](backend-rs/data/app-signatures.json), and schema changes in a
new migration under [`backend-rs/migrations/`](backend-rs/migrations).

## License

Released under the [MIT License](LICENSE).
