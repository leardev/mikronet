# Mikrotik Network Application — Project Instructions

## Project Overview

This application recreates the **Ubiquiti UniFi Network Server** experience for **Mikrotik** equipment. It provides a professional, dark-themed network management dashboard that displays metrics, device status, traffic analytics, and network topology — all styled to match the UniFi Network aesthetic.

## Architecture

- **Frontend:** React (TypeScript) with Vite, styled-components or CSS modules following the UniFi design system
- **Backend:** Rust (axum + sqlx) in `backend-rs/` — built and tested in Docker only (`backend-rs/build.sh`)
- **Database:** TimescaleDB (PostgreSQL) with SQL migrations in `backend-rs/migrations/`
- **Communication:** REST API (JSON); live updates as Server-Sent Events from `/api/v1/events`
- **Device Communication:** Mikrotik RouterOS API (port 8728/8729) and SwitchOS API

## Supported Mikrotik Device Types

1. **RouterOS Router** — Full RouterOS device acting as gateway/router (e.g., RB4011, CCR series)
2. **RouterOS Switch** — RouterOS device configured primarily as a managed switch (e.g., CRS series running RouterOS)
3. **SwitchOS Switch** — Mikrotik switch running SwitchOS (e.g., CSS series, CRS in SwitchOS mode)

## Core Features

### 1. Device Management
- Add/edit/remove Mikrotik devices via the UI
- Store device credentials securely (encrypted at rest)
- Device discovery and status monitoring (online/offline/updating)
- Support for RouterOS API and SwitchOS API connections
- Device detail pages showing hardware info, firmware version, uptime, CPU/memory usage

### 2. Dashboard
- Overview stats: total devices, connected clients, total throughput, alerts
- Per-device status cards with real-time metrics
- Network health summary

### 3. ISP Information
- WAN interface details from the router (IP, gateway, DNS)
- ISP name resolution (reverse DNS / whois)
- WAN uptime tracking

### 4. Latency Monitoring
- Continuous ping/latency measurements to configurable hosts:
  - Google (8.8.8.8)
  - Cloudflare (1.1.1.1)
  - Facebook (facebook.com)
  - Custom user-defined hosts
- Historical latency graphs (line charts, sparklines)
- Latency alerts on threshold breach

### 5. Traffic Analysis by Application
- Deep packet inspection / connection tracking from RouterOS
- Categorize traffic by application/protocol:
  - HTTPS, HTTP, DNS
  - Battle.net, Steam
  - Teamspeak, Discord
  - Streaming (Netflix, YouTube, Twitch)
  - Custom application signatures
- Traffic volume (bytes in/out) per application over time
- Top talkers and top applications charts

### 6. World Map — Traffic Geo View
- World map visualization highlighting countries where traffic flows
- IP geolocation via **IPInfo.io MMDB** database (local lookup, no API calls per request)
- Choropleth or bubble map showing traffic volume per country
- Drill-down to see top IPs per country

### 7. Client / Device Overview (ARP Table)
- ARP list from the router displayed as a client table
- Columns: hostname, IP address, MAC address, interface, status
- Link clients to traffic stats where possible
- Search and filter capabilities

### 8. UniFi Network Application Integration
- Connect to an existing **Ubiquiti UniFi Network Application** instance via its API
- **Configuration (Settings page):**
  - API Host — the base URL of the UniFi Network Application (e.g., `https://192.168.1.1:8443`)
  - API Key — authentication token for the UniFi API (stored encrypted at rest)
  - Site Name — selected via dropdown; the dropdown is populated by querying the UniFi API (`GET /api/s/` or `/proxy/network/api/s/`) for available sites
- **Data consumed from UniFi API:**
  - **Adopted Devices** — list all UniFi devices adopted by the controller (APs, switches, gateways) with model, firmware, status, uptime, and IP
  - **Clients** — list connected and recent clients with hostname, IP, MAC, RSSI/signal (for wireless), uptime, and traffic usage
  - **Networks** — list configured networks (VLANs, corporate, guest) with name, subnet, VLAN ID, DHCP settings, and purpose
- Display UniFi data alongside Mikrotik data in the dashboard for a unified network overview
- Periodic polling with configurable interval to keep UniFi data up to date
- Connection status indicator (connected/disconnected/error) shown in the UI

## Database Schema Guidelines

- Every schema change is a SQL migration in `backend-rs/migrations/` (see "Adding a migration" in `backend-rs/README.md`)
- Key entities:
  - `Device` — Mikrotik device (type, IP, credentials, firmware, model)
  - `DeviceMetric` — Time-series device metrics (CPU, memory, uptime, throughput)
  - `LatencyMeasurement` — Ping results to monitored hosts
  - `TrafficEntry` — Connection/traffic records with application classification
  - `ArpEntry` — ARP table snapshots from router
  - `GeoTrafficSummary` — Aggregated traffic per country
  - `MonitoredHost` — Configurable latency monitoring targets
  - `UnifiConfig` — UniFi Network Application connection settings (host URL, encrypted API key, selected site)
  - `UnifiDevice` — Cached adopted UniFi devices (model, firmware, status, IP)
  - `UnifiClient` — Cached UniFi client entries (hostname, IP, MAC, signal, traffic)
  - `UnifiNetwork` — Cached UniFi networks (name, subnet, VLAN ID, purpose)
- Use appropriate indexes for time-series queries
- Consider table partitioning or retention policies for high-volume data

## API Design Principles

- RESTful endpoints under `/api/v1/`
- Consistent error responses with problem details (RFC 7807)
- Pagination for list endpoints
- DTOs separate from domain models
- API versioning from the start
- **OpenAPI spec** is served at `/openapi/v1.json` (source: `backend-rs/data/openapi.json`) — check it first to understand existing endpoints; routes are registered per area in `backend-rs/src/api/*.rs`
- When adding, removing or renaming an endpoint, update `backend-rs/data/openapi.json` in the same change — a test fails while the spec and the registered routes disagree
- Cover new endpoints with a test in `backend-rs/tests/api` (real router against TimescaleDB)

## IPv4 and IPv6

- **All network features must support both IPv4 and IPv6** from day one
- RouterOS API queries: always fetch both `/ip/...` and `/ipv6/...` variants (with graceful fallback if IPv6 is disabled)
- IP parsing: use `str::parse::<std::net::IpAddr>()`, which handles both families
- Database columns for IPs: use `character varying(45)` to accommodate IPv6
- GeoIP lookups: the MMDB database supports both IPv4 and IPv6
- Client pages: display both IPv4 and IPv6 addresses when available

## Traffic Classification Debugging

- All signatures live in `backend-rs/data/app-signatures.json` and are compiled into one scored rule list by the classifier (`backend-rs/src/services/classifier.rs`) — add rules there, never in code
- **Before modifying traffic classification rules**, always query the API first to understand the current state:
  - `GET /api/v1/traffic/classify?protocol=TCP&port=5223&ip=<ip>` — the winning application plus **every** rule that matched, with its score and evidence
  - `GET /api/v1/traffic/applications?hours=N` — see all classified applications
  - `GET /api/v1/traffic/applications/destinations/{appName}?hours=N` — see destinations for a specific app
  - Query the database directly for `TrafficEntries` to see raw DestinationIp, DestinationDomain, DestinationAsn, Port
  - `DestinationDomain` is the name the client looked up; when it is a CNAME alias, pass the address record's name as `cnameTarget` to `/traffic/classify` to reproduce the stored application
- This provides justification for changes and helps identify the root cause (port vs ASN vs domain mismatch)
- See `.github/instructions/traffic-classification.instructions.md` for the scoring model and where each kind of signature belongs

## Security Considerations

- Device credentials encrypted at rest (AES-256 or Data Protection API)
- API authentication (JWT or cookie-based session)
- Input validation on all endpoints
- No sensitive data in logs
- CORS configured for frontend origin only

## Development Conventions

- Follow the UniFi Design System (see DESIGN.md skill) for all frontend work
- Use TypeScript strict mode
- Backend layout: HTTP handlers in `src/api/`, logic in `src/services/`, device polling in `src/polling/`
- All database changes via migrations in `backend-rs/migrations/` (never ad-hoc schema changes)
- Use environment variables for connection strings and secrets
- Every change is reviewed against the senior UX, developer, security and QA checklists before it is committed — see `AGENTS.md`
