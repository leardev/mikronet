# Installation

MikroNet runs as three containers: the web UI (nginx), the backend (Rust) and TimescaleDB. All you
need is Docker with Docker Compose.

## 1. Get the code and create `.env`

```bash
git clone https://github.com/leardev/mikronet.git
cd mikronet
cp .env.example .env
```

Set at least `POSTGRES_PASSWORD` in `.env`. Everything else has a default.

| Variable | Default | What it does |
|---|---|---|
| `POSTGRES_PASSWORD` | — (required) | Password of the database user |
| `POSTGRES_USER` | `postgres` | Database user |
| `POSTGRES_DB` | `mikrotik_network` | Database name |
| `POSTGRES_PORT` | `5432` | Host port the database is published on |
| `POSTGRES_BIND` | `127.0.0.1` | Address the database port is published on. Leave it on localhost unless another host needs the database |
| `BACKEND_BIND` | `127.0.0.1` | Address the backend's port 5130 is published on. The UI reaches the backend inside Docker, so you only need this for direct API access. Publish it only on a trusted network |
| `TRUSTED_PROXIES` | `172.16.0.0/12` (empty without Compose) | Networks whose `X-Real-IP` header the backend believes. The default covers the UI container on Docker's bridge network. If your LAN also uses 172.16.0.0/12 and the backend port is published, narrow it to the Docker network |
| `IPINFO_TOKEN` | empty | Free IPinfo token for the world map and ASN-based classification. See [GeoIP](geoip.md) |
| `EXPORT_SECRETS_WITHOUT_SIGN_IN` | `false` | Lets settings backups include passwords while sign-in is off. See [Backup](backup-and-export.md#passwords-while-sign-in-is-off) |

## 2. Start it

```bash
docker compose up -d --build
```

| Service | Host port | Purpose |
|---|---|---|
| `frontend` | `8080/tcp` | Web UI; forwards `/api/` to the backend |
| `backend` | `5130/tcp` (localhost only) | REST API, live updates, OpenAPI spec at `/openapi/v1.json` |
| `backend` | `5354/udp` (all addresses) | DNS syslog from your router. See [DNS insights](dns-syslog.md) |
| `postgres` | `5432/tcp` (localhost only) | TimescaleDB (PostgreSQL 18) |

Open `http://<server>:8080`. The backend creates and migrates the database schema on startup.

> **Until you turn on sign-in, everyone who can reach port 8080 is an administrator.** Set up
> [authentication](authentication.md) before you expose MikroNet beyond a trusted network.

Next step: [add your devices](devices.md).

## HTTPS and reverse proxies

The UI container speaks plain HTTP on port 80 (published as 8080). For anything beyond a lab, put
a reverse proxy with a certificate in front of it (Caddy, Traefik, nginx …) and forward everything
to port 8080. Compose publishes 8080 on all addresses, so clients could bypass the proxy over plain
HTTP: change the mapping to `"127.0.0.1:8080:80"` when the proxy runs on the same host. HTTPS is not optional once you use OIDC: browsers only allow the sign-in flow on
`https://` or `localhost`.

The UI container sets `X-Real-IP` to the address it received the request from. Behind another
proxy, that is the proxy's address, so the audit log shows the proxy instead of the user's
address.

## Volumes: what to keep

| Volume | Path in container | Contents |
|---|---|---|
| `pgdata` | `/var/lib/postgresql` | The database |
| `dpkeys` | `/data/dpkeys` | Key ring that encrypts device passwords and API keys |
| `geoip_data` | `/data/geoip` | IPinfo GeoIP database (downloaded again if lost) |
| `ids_rules` | `/data/ids` | Optional IDS rule overrides (`rules.json`) |

Device passwords and API keys are encrypted at rest (AES-256-CBC with an HMAC) with the key ring in
`dpkeys`.

> **If `dpkeys` is lost, every stored password and API key can't be decrypted any more.** You then
> have to enter the credentials of every device and integration again. Back it up whenever you
> back up the database, but store it separately (see [Upgrading](#upgrading)).

## Upgrading

1. Back up the database and the key ring:

   ```bash
   (
     umask 077   # the files hold credentials: readable by you only (inside these brackets)
     docker compose exec -T postgres pg_dump -U postgres -Fc mikrotik_network > mikronet-$(date +%F).dump
     docker run --rm -e OWNER="$(id -u):$(id -g)" -v mikronet_dpkeys:/k -v "$PWD":/out alpine \
       sh -c 'umask 077 && tar czf /out/dpkeys-$(date +%F).tgz -C /k . && chown "$OWNER" /out/dpkeys-$(date +%F).tgz'
   )
   ```

   The dump contains the encrypted device passwords and API keys; the key ring decrypts them. Keep
   the key ring tarball apart from the database dumps (another location, or encrypted on its own),
   so that one leaked backup doesn't hand out every router password.

   Replace `postgres` and `mikrotik_network` if you changed `POSTGRES_USER` or `POSTGRES_DB`, and
   `mikronet_dpkeys` with your volume name, `<project>_dpkeys` (`docker volume ls` shows it).

   A [settings backup](backup-and-export.md) is a good extra: it opens on any installation.

2. Pull and rebuild:

   ```bash
   git pull
   docker compose up -d --build
   ```

   Migrations run automatically when the backend starts.

3. When the TimescaleDB image got a new version, update the extension in the database too:

   ```bash
   docker compose exec -T postgres psql -U postgres -d mikrotik_network -X -c "ALTER EXTENSION timescaledb UPDATE;"
   ```

## Advanced backend settings

These are set in the `backend` service's `environment` in `docker-compose.yml` (or in an override
file), not in `.env`. The middle column shows what Compose sets; where the backend's own default
differs (when you run it without this compose file, e.g. on Kubernetes), it is noted.

| Variable | Compose value | What it does |
|---|---|---|
| `ConnectionStrings__DefaultConnection` | set by Compose | Database connection (`Host=…;Port=…;Database=…;Username=…;Password=…`). `DATABASE_URL` works too |
| `GeoIp__Token` | from `IPINFO_TOKEN` | IPinfo token |
| `GeoIp__MmdbPath` | not set (`/data/geoip/ipinfo_lite.mmdb`) | Where the GeoIP database is stored |
| `DPAPI_KEYS_PATH` | `/data/dpkeys` | Where the encryption key ring is stored. Without Compose the default is `keys` (relative to the working directory): always point it at persistent storage |
| `Ids__RulesFile` | `/data/ids/rules.json` | IDS override file, see [Intrusion detection](intrusion-detection.md). Unset means no override file |
| `DNS_SYSLOG_PORT` | not set (`5353`) | UDP port the DNS syslog listener uses inside the container (Compose publishes it as 5354) |
| `LISTEN_ADDR` | not set (`0.0.0.0:8080`) | Address the API listens on inside the container |
| `CORS_ORIGIN` | not set (default `http://localhost:5173`) | Origin allowed to call the API from a browser. Only needed when the UI is served from a different origin than the API |
| `SEED_DEMO_DATA` | not set (`false`) | Fills an empty database with demo devices and data |
| `DISABLE_BACKGROUND_SERVICES` | not set (`false`) | Turns off all polling and background jobs (for tests) |

Never set `TEST_JWT_KEY` in production. It turns on a test sign-in that issues tokens to anyone.
