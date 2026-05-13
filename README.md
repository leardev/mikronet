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

> **Warning:** If the `dpkeys` volume is lost, all encrypted device passwords and API keys become permanently unrecoverable. You will need to re-enter credentials for every device and integration.

The key path inside the backend container is controlled by the `DPAPI_KEYS_PATH` environment variable (default: `/data/dpkeys`).

## License

[MIT](LICENSE)
