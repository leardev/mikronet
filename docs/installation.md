# Installation

MikroNet runs as three containers: the web UI (nginx), the backend (Rust) and TimescaleDB. All you
need is Docker, or a Kubernetes cluster. Released images are on GitHub's registry:
`ghcr.io/leardev/mikronet/backend` and `ghcr.io/leardev/mikronet/frontend` (`latest`, or a version
such as `1.0.0`). The examples below use `latest`; replace it with a version to upgrade only when you
choose to. For Kubernetes there is a Helm chart, published with the same versions.

## Quick start

### With Docker Compose

Create a folder with this `docker-compose.yml`:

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

Next to it, create a `.env` with a random database password, then start it:

```bash
(umask 077; echo "POSTGRES_PASSWORD=$(openssl rand -hex 24)" > .env)
docker compose up -d
```

Add `IPINFO_TOKEN=<your token>` to `.env` for the world map (see [GeoIP](geoip.md)).

### With docker run

The same three containers, without Compose. The UI container expects the backend under the name
`backend`, so all three share a network:

```bash
docker network create mikronet
(umask 077; openssl rand -hex 24 > mikronet-db-password)   # keep this file: upgrades need it
PW=$(cat mikronet-db-password)

docker run -d --name mikronet-postgres --network mikronet --restart unless-stopped \
  -e POSTGRES_DB=mikrotik_network -e POSTGRES_PASSWORD="$PW" \
  -v mikronet_pgdata:/var/lib/postgresql \
  timescale/timescaledb:latest-pg18

docker run -d --name mikronet-backend --network mikronet --network-alias backend --restart unless-stopped \
  --security-opt no-new-privileges:true \
  -e ConnectionStrings__DefaultConnection="Host=mikronet-postgres;Port=5432;Database=mikrotik_network;Username=postgres;Password=$PW" \
  -e DPAPI_KEYS_PATH=/data/dpkeys -e Ids__RulesFile=/data/ids/rules.json -e TRUSTED_PROXIES=172.16.0.0/12 \
  -v mikronet_dpkeys:/data/dpkeys -v mikronet_geoip:/data/geoip -v mikronet_ids:/data/ids \
  -p 5354:5353/udp \
  ghcr.io/leardev/mikronet/backend:latest

docker run -d --name mikronet-frontend --network mikronet --restart unless-stopped \
  --security-opt no-new-privileges:true -p 8080:80 \
  ghcr.io/leardev/mikronet/frontend:latest
```

The backend restarts by itself until the database accepts connections. For the world map, add
an IPinfo token in **Settings → Traffic**, or pass `-e GeoIp__Token=<your token>` to the backend.

### On Kubernetes, with Helm

```bash
helm install mikronet oci://ghcr.io/leardev/mikronet/charts/mikronet \
  --version <version> --namespace mikronet --create-namespace
kubectl port-forward --namespace mikronet service/mikronet-frontend 8080:80
```

Replace `<version>` with a [release](https://github.com/leardev/mikronet/releases), such as `1.1.0`.
The chart runs the web UI, the backend and a TimescaleDB with volumes for the database and the key
ring. Ingress, your own PostgreSQL, the DNS syslog listener, upgrades and moving over from Docker
Compose are described in the [chart's README](../charts/mikronet/README.md). The rest of this page
is about Docker; the backend settings at the end apply to both.

### Then

Open `http://<server>:8080`. With the Helm chart and the port forward above, open
`http://localhost:8080`. The backend creates the database schema on its first start.

> **Until you turn on sign-in, everyone who can reach the web UI (port 8080) is an administrator.** Set up
> [authentication](authentication.md) before you expose MikroNet beyond a trusted network, and put
> it behind [HTTPS](#https-and-reverse-proxies).

Next step: [add your devices](devices.md). The rest of this page covers building from source, every
setting, the volumes to back up and upgrades.

## Install from source

The repository's `docker-compose.yml` builds the images from the code and reads its settings from
`.env`.

### 1. Get the code and create `.env`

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
| `IPINFO_TOKEN` | empty | Free IPinfo token for the world map and ASN-based classification. You can also save it in **Settings → Traffic**; set here, it wins and the web UI can't change it. See [GeoIP](geoip.md) |
| `ABUSECH_AUTH_KEY` | empty | Free abuse.ch Auth-Key for the URLhaus and ThreatFox threat feeds. You can also save it on **Security → Threat intel & sources**; set here, it wins and the web UI can't change it |
| `EXPORT_SECRETS_WITHOUT_SIGN_IN` | `false` | Lets settings backups include passwords, other secrets, users and API keys while sign-in is off. See [Backup](backup-and-export.md#passwords-while-sign-in-is-off) |
| `METRICS_ENABLED` | `false` | Serves Prometheus metrics at `/metrics`, to requests with an API key only. See [Prometheus metrics](metrics.md) |

### 2. Start it

```bash
scripts/compose.sh up -d --build   # docker compose, with the commit for the update check
```

| Service | Host port | Purpose |
|---|---|---|
| `frontend` | `8080/tcp` | Web UI; forwards `/api/` to the backend |
| `backend` | `5130/tcp` (localhost only) | REST API, live updates, OpenAPI spec at `/openapi/v1.json` |
| `backend` | `5354/udp` (all addresses) | DNS syslog from your router. See [DNS insights](dns-syslog.md) |
| `postgres` | `5432/tcp` (localhost only) | TimescaleDB (PostgreSQL 18) |

Open `http://<server>:8080`. The backend creates and migrates the database schema on startup.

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

Device passwords, API keys and alert channel secrets (SMTP password, Telegram bot token, ntfy, Gotify and Pushover tokens, webhook URL)
are encrypted at rest (AES-256-CBC with an HMAC) with the key ring in `dpkeys`.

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

2. Get the new version. With the released images:

   ```bash
   docker compose pull
   docker compose up -d
   ```

   From source:

   ```bash
   git pull --tags
   scripts/compose.sh up -d --build   # docker compose, with the commit for the update check
   ```

   With `docker run`: `docker pull` both images, then remove and start the backend and frontend
   containers again with the same commands as above (the volumes keep the data).

   Migrations run automatically when the backend starts.

3. When the TimescaleDB image got a new version (from source: the `postgres` image tag in
   `docker-compose.yml` changed), update the extension in the database too:

   ```bash
   docker compose exec -T postgres psql -U postgres -d mikrotik_network -X -c "ALTER EXTENSION timescaledb UPDATE;"
   ```

## Advanced backend settings

These are set in the `backend` service's `environment` in `docker-compose.yml` (or in an override
file), not in `.env`; with the Helm chart, in `backend.extraEnv`. The middle column shows what
Compose sets; where the backend's own default differs (when you run it without this compose file),
it is noted. The Helm chart sets the same values as Compose, except `TRUSTED_PROXIES` (empty by
default) and `Ids__RulesFile` (only with `backend.idsRules`).

| Variable | Compose value | What it does |
|---|---|---|
| `ConnectionStrings__DefaultConnection` | set by Compose | Database connection (`Host=…;Port=…;Database=…;Username=…;Password=…`). `DATABASE_URL` works too |
| `GeoIp__Token` | from `IPINFO_TOKEN` | IPinfo token. `IPINFO_TOKEN` itself works too |
| `Ids__AbuseChAuthKey` | from `ABUSECH_AUTH_KEY` | abuse.ch Auth-Key. `ABUSECH_AUTH_KEY` itself works too |
| `GeoIp__MmdbPath` | not set (`/data/geoip/ipinfo_lite.mmdb`) | Where the GeoIP database is stored |
| `DPAPI_KEYS_PATH` | `/data/dpkeys` | Where the encryption key ring is stored. Without Compose the default is `keys` (relative to the working directory): always point it at persistent storage |
| `Ids__RulesFile` | `/data/ids/rules.json` | IDS override file, see [Intrusion detection](intrusion-detection.md). Unset means no override file |
| `DNS_SYSLOG_PORT` | not set (`5353`) | UDP port the DNS syslog listener uses inside the container (Compose publishes it as 5354) |
| `LISTEN_ADDR` | not set (`0.0.0.0:8080`) | Address the API listens on inside the container |
| `CORS_ORIGIN` | not set (default `http://localhost:5173`) | Origin allowed to call the API from a browser. Only needed when the UI is served from a different origin than the API |
| `SEED_DEMO_DATA` | not set (`false`) | Fills an empty database with demo devices and data. To host a demo without a database, see [Demo](demo.md) |
| `DISABLE_BACKGROUND_SERVICES` | not set (`false`) | Turns off all polling and background jobs (for tests) |

Never set `TEST_JWT_KEY` in production. It turns on a test sign-in that issues tokens to anyone.

## Public address lookup

Every 5 minutes the backend asks `ip.leardev.de`, `ip4.leardev.de` and `ip6.leardev.de` (run by the
MikroNet maintainer) for your public IPv4 and IPv6 address and your provider's network (AS) name,
shown on the ISP page. These requests send nothing about your network or devices.

Every request the backend makes to an outside service (this lookup, firmware, [update checks](settings.md#updates) and threat feeds,
GeoIP and vendor databases, site icons, push notifications) identifies itself with the User-Agent
`MikroNet/<version> (+https://github.com/leardev/mikronet)`; `<version>` is the release, or `dev`
for other builds.
