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
| `IPINFO_TOKEN`      | No       | Free token from [ipinfo.io](https://ipinfo.io/signup) for GeoIP lookups |

### 2. Run with Docker Compose

```bash
docker compose up -d
```

This starts three containers:

| Service      | Port  | Description             |
|--------------|-------|-------------------------|
| **frontend** | 8080  | React UI (nginx)        |
| **backend**  | 5130  | .NET 10 API             |
| **postgres** | 5432  | PostgreSQL 17           |

Open **http://localhost:8080** in your browser.

### 3. Add a Mikrotik Device

Go to **Devices → Add Device** and enter your router's IP, API port (default `8728`), and credentials. The dashboard will start collecting metrics immediately.

## Development

For hot-reload development:

```bash
docker compose -f docker-compose.yml -f docker-compose.dev.yml up --build
```

## Architecture

- **Frontend:** React + TypeScript + Vite
- **Backend:** .NET 10 Web API (C#) + Entity Framework Core
- **Database:** PostgreSQL 17 (auto-migrated on startup)

## Traffic Classification

Every connection is labelled with an application ("Netflix", "Apple Push Notifications", "SSH", …).
The signatures live in a single file — [`backend/MikrotikNetwork.Api/Data/app-signatures.json`](backend/MikrotikNetwork.Api/Data/app-signatures.json) —
and are compiled at startup into one scored rule list. No code changes are needed to add or fix a service.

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
- Restart the backend (or the dev container) — the file is read once at startup.

### 3. Add a regression test

Add the real connection to the `Classify_RealWorldSamples` theory in
[`ApplicationClassifierTests`](backend/MikrotikNetwork.Tests/Services/ApplicationClassifierTests.cs):

```csharp
[InlineData("TCP", 443, "AKAMAI-AS", "akamai.com", "audio-ak-spotify-com.akamaized.net", "Spotify")]
```

`AppSignaturesFileTests` additionally validates the file itself (no duplicate port claims, no
malformed domain fragments, no application without an icon), and
`ApplicationClassifierPerformanceTests` keeps classification under 25 µs per uncached connection.

```bash
cd backend && dotnet test MikrotikNetwork.Tests/MikrotikNetwork.Tests.csproj
```

The e2e suite (Aspire + Playwright) can run in a container that mirrors the CI job, so no local
Node.js or Chromium libraries are needed — only Docker. Extra arguments go to `dotnet test`:

```bash
backend/run-e2e.sh --filter "FullyQualifiedName~MobileResponsiveTests"
```

## Intrusion Detection Rules

Every IDS rule — connection heuristics, DNS, router-log and ARP detectors — is defined in
[`backend/MikrotikNetwork.Api/Data/ids-rules.json`](backend/MikrotikNetwork.Api/Data/ids-rules.json),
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

## Data & Encryption

### Credential Encryption

Device passwords and API keys are encrypted at rest using the **.NET Data Protection API** (AES-256-CBC + HMAC). Encryption keys are stored on disk and must be persisted across container restarts — otherwise all saved credentials become unreadable.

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
