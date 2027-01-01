# MikroNet Helm chart

Runs [MikroNet](https://github.com/leardev/mikronet), a UniFi-style dashboard for MikroTik routers
and switches, on Kubernetes: the web UI (nginx), the backend (Rust) and, unless you bring your own,
a single TimescaleDB instance.

## Install

The chart is published to GitHub's registry with every release. Its version is the MikroNet version
it deploys.

```bash
helm install mikronet oci://ghcr.io/leardev/mikronet/charts/mikronet \
  --version <version> --namespace mikronet --create-namespace
```

Replace `<version>` with a [release](https://github.com/leardev/mikronet/releases), without the
leading `v`: release `v1.1.0` is chart version `1.1.0`. Each release also has the chart attached as
a `.tgz` file.

Keep your settings in a values file (`-f values.yaml`) rather than `--set`: you need the same file
for every upgrade.

Then open the UI through a port forward, or turn on [ingress](#expose-the-web-ui):

```bash
kubectl port-forward --namespace mikronet service/mikronet-frontend 8080:80
```

> **Until you turn on sign-in, everyone who reaches the web UI is an administrator.** Set up
> [authentication](https://github.com/leardev/mikronet/blob/main/docs/authentication.md) before you
> expose MikroNet beyond a trusted network, and serve it over HTTPS.

## Requirements

- Kubernetes 1.29 or later, with a default storage class (or set `storageClass`).
- Pods need an IPv4 address, and on a dual-stack cluster IPv4 must be the primary family: the web
  UI and the backend listen on IPv4 inside their pods. Users on IPv6 connect through your ingress
  controller or gateway. The DNS syslog listener and the database take both families.

For the ISP page the backend looks up your public address at `ip.leardev.de` every 5 minutes; see
[Public address lookup](../../docs/installation.md#public-address-lookup).

## What it creates

| Resource | Purpose |
|---|---|
| Deployment `<release>-frontend` | Web UI; forwards `/api/` to the backend |
| Deployment `<release>-backend` | REST API, device polling, background jobs. Always exactly one pod, replaced with `Recreate` |
| StatefulSet `<release>-timescaledb` | TimescaleDB (PostgreSQL 18), when `timescaledb.enabled` |
| PersistentVolumeClaim `<release>-data` | Backend `/data`: the encryption key ring (`dpkeys/`), the GeoIP database and the threat feed cache |
| PersistentVolumeClaim `data-<release>-timescaledb-0` | The database |
| Secret `<release>-db` | Database password, generated on first install unless you give one |
| NetworkPolicies | Only the backend reaches the database, only the web UI reaches the backend's API |
| ServiceMonitor `<release>-backend` | Prometheus Operator scrape of `/metrics`, when `metrics.serviceMonitor.enabled` |

`<release>` stands for `<release name>-mikronet`, or just the release name when it contains
`mikronet` (as in `helm install mikronet …`).

Every pod runs as a non-root user with a read-only root filesystem and no capabilities, so the
namespace can enforce the `restricted` Pod Security Standard.

## Keep these safe

- **The `<release>-data` volume** holds the key ring that decrypts every stored device password
  and API key. If it is lost, you have to enter all credentials again. Back it up with the database,
  but store the copy separately.
- **The database password.** A generated password is kept across upgrades and stays behind after
  `helm uninstall`, as do both volumes. Remove them yourself when you really want the data gone.

The generated password relies on Helm reading the existing secret from the cluster. Tools that only
render templates (Argo CD, `helm template`) can't do that and would create a new password every
time: create the secret yourself and set `timescaledb.auth.existingSecret`.

```bash
kubectl create secret generic mikronet-db --namespace mikronet \
  --from-literal=password="$(openssl rand -hex 24)"
```

## Common settings

### Expose the web UI

With an Ingress:

```yaml
ingress:
  enabled: true
  className: nginx
  annotations:
    cert-manager.io/cluster-issuer: letsencrypt
  hosts:
    - host: mikronet.example.com
      paths:
        - path: /
          pathType: Prefix
  tls:
    - secretName: mikronet-tls
      hosts: [mikronet.example.com]
```

Or with the Gateway API:

```yaml
httpRoute:
  enabled: true
  parentRefs:
    - name: gateway
      namespace: gateway-system
  hostnames: [mikronet.example.com]
```

Live updates use Server-Sent Events on `/api/v1/events`. If your ingress controller buffers
responses or closes idle connections after a minute, raise its read timeout for this host.

Importing a settings backup sends up to 32 MB. ingress-nginx refuses requests over 1 MB by default: if an
import fails with "The file is too large", set the annotation `nginx.ingress.kubernetes.io/proxy-body-size: 32m`.

### Tokens for GeoIP and threat feeds

Both can be saved in the web UI instead. Set here, they win and the UI can't change them.

```bash
kubectl create secret generic mikronet-tokens --namespace mikronet \
  --from-literal=ipinfo-token=<token> --from-literal=abusech-auth-key=<key>
```

```yaml
backend:
  secrets:
    existingSecret: mikronet-tokens
```

### DNS logs from the router

The router sends its DNS queries as syslog over UDP to an address outside the cluster, so the
listener needs a LoadBalancer (or NodePort) service of its own. Anyone who can reach it can add
fake lookups, so a LoadBalancer requires `loadBalancerSourceRanges`: set it to the router's address.
It only takes effect with `externalTrafficPolicy: Local` (the default here), which keeps the
sender's address instead of replacing it with a node's.

```yaml
backend:
  dnsSyslog:
    enabled: true
    service:
      type: LoadBalancer
      annotations:
        metallb.io/loadBalancerIPs: 10.0.0.53   # a fixed address, if your load balancer supports it
      loadBalancerSourceRanges: [10.0.0.1/32]
```

Point the router at the service's external address on port 5354. A NodePort service has no source
ranges: limit the port with a firewall in front of the nodes. See
[DNS insights](https://github.com/leardev/mikronet/blob/main/docs/dns-syslog.md).

### IDS rule overrides

The contents of the override file
([Intrusion detection](https://github.com/leardev/mikronet/blob/main/docs/intrusion-detection.md)),
as YAML. They are mounted from a ConfigMap; the backend picks up a change within about a minute,
without a restart.

```yaml
backend:
  idsRules:
    rules:
      - id: dns-doh
        enabled: false
```

### Prometheus metrics

`metrics.enabled` serves `/metrics` on the backend and through the web UI
([Prometheus metrics](https://github.com/leardev/mikronet/blob/main/docs/metrics.md)). It answers only
requests with an API key: turn sign-in on, create a **Viewer** key for Prometheus under
**Settings → Authentication → API keys** and store it in a secret. With the Prometheus Operator, the
chart creates a `ServiceMonitor` that sends the key:

```bash
kubectl -n mikronet create secret generic mikronet-prometheus --from-literal=api-key='mnk_…'
```

```yaml
metrics:
  enabled: true
  # The NetworkPolicy lets only the web UI reach the backend; add your Prometheus pods
  scrapeFrom:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: monitoring
      podSelector:
        matchLabels:
          app.kubernetes.io/name: prometheus
  serviceMonitor:
    enabled: true
    labels:
      release: prometheus
    apiKeySecret: mikronet-prometheus
```

`scrapeFrom` opens the backend's whole API port to those pods, not only `/metrics`: a NetworkPolicy
can't filter by path. Keep it to the Prometheus pods (the `podSelector` above), and leave it empty when
Prometheus scrapes through the web UI's `/metrics` instead, which needs no entry.

Without the Operator, point a scrape job at `http://<release>-backend.<namespace>.svc:8080/metrics`,
or at `/metrics` on your ingress host, with the key as bearer token.

### Your own PostgreSQL

Any PostgreSQL 18 with the `timescaledb` extension available. The user needs to own the database;
the backend creates the extension and the schema on its first start.

`backend.updateTimescaleExtension` (on by default) runs `ALTER EXTENSION timescaledb UPDATE` before
each backend start, which a newer TimescaleDB on the server needs. It works when the user owns the
extension, as it does when the backend created it. When someone else manages the extension, or
updates it for you, set it to `false`: otherwise the backend doesn't start.

```yaml
timescaledb:
  enabled: false
externalDatabase:
  host: postgres.database.svc
  port: 5432
  database: mikronet
  username: mikronet
  existingSecret: mikronet-db
  existingSecretPasswordKey: password
```

The password must not contain `;`. The backend uses TLS when the server offers it, without
checking the server's certificate. To insist on a verified connection, add the standard libpq
variables:

```yaml
backend:
  extraEnv:
    - name: PGSSLMODE
      value: verify-full
    - name: PGSSLROOTCERT
      value: /etc/mikronet/db-ca/ca.crt
  extraVolumes:
    - name: db-ca
      secret:
        secretName: postgres-ca
  extraVolumeMounts:
    - name: db-ca
      mountPath: /etc/mikronet/db-ca
      readOnly: true
```

### Users' addresses: audit log and rate limit

The backend records the user's address in the audit log and limits requests (and failed sign-ins)
per address. With the defaults it sees every request coming from the web UI pod, so all users share
one address and one rate limit. To give it the real address, the web UI must be reachable only
through your ingress controller or gateway. Then set:

```yaml
backend:
  # The web UI pods: the backend believes the X-Real-IP header they send
  trustedProxies: 10.42.0.0/16
frontend:
  # Where your ingress controller's pods get their addresses: the web UI believes their
  # X-Forwarded-For header
  realIpFrom: [10.42.0.0/16]
networkPolicy:
  # Only the ingress controller reaches the web UI, so nobody else can send that header
  frontendFrom:
    - namespaceSelector:
        matchLabels:
          kubernetes.io/metadata.name: ingress-nginx
```

Use your cluster's pod network (the example shows the k3s default; `kubectl get nodes -o
jsonpath='{.items[*].spec.podCIDRs}'` lists it), and add its IPv6 range on a dual-stack cluster.
Whoever sends from these networks can claim any address, which is why the chart refuses
`realIpFrom` while the web UI service is a NodePort or LoadBalancer, or while the network policy
lets every pod reach it. With `networkPolicy.enabled: false` the chart can't check this: limiting
who reaches the web UI is then up to you. With `networkPolicy.enabled` (the default), only the web
UI pods reach the backend's API.

The ingress controller itself must not pass on an `X-Forwarded-For` header that a client sent
(ingress-nginx: `use-forwarded-headers` off, its default), or a client, or a pod calling MikroNet
through the ingress, can still choose its address.

## Upgrading

```bash
helm upgrade mikronet oci://ghcr.io/leardev/mikronet/charts/mikronet --version <version> \
  --namespace mikronet -f values.yaml
```

Pass the same values file as for the install. (Avoid `--reuse-values`: it keeps the old chart's
defaults too, so new settings of the new version don't arrive.) Back up the database and the key
ring first.

The backend runs the database migrations when it starts; on a large database that can take a few
minutes, which the startup probe allows. The old backend stops before the new one starts
(`Recreate`), so the UI shows a short outage.

A changed token or password in a secret of your own (`existingSecret`) reaches the pods only when
they restart: `kubectl rollout restart --namespace mikronet deployment/mikronet-backend`.

The bundled database image stays on the version in the chart's values. Keep its PostgreSQL major
(`-pg18`) when you change `timescaledb.image.tag`: a new major needs a dump and restore.

### Moving from Docker Compose

1. Back up the database and the key ring as in
   [Upgrading](https://github.com/leardev/mikronet/blob/main/docs/installation.md#upgrading): you
   get `mikronet-<date>.dump` and `dpkeys-<date>.tgz`.
2. Stop the Compose stack (`docker compose down`), so that only one installation polls your
   devices. Install the chart with the database user Compose used, `postgres`: the dump's
   TimescaleDB jobs belong to it. Then stop the new backend until the data is in place.

   ```bash
   helm install mikronet oci://ghcr.io/leardev/mikronet/charts/mikronet --version <version> \
     --namespace mikronet --create-namespace --set timescaledb.auth.username=postgres
   kubectl scale --namespace mikronet deployment/mikronet-backend --replicas 0
   ```

3. Replace the new, still empty database with the dump. This deletes only the chart's database,
   not the one in Compose. Use the file names from step 1.

   ```bash
   db() { kubectl exec -i --namespace mikronet mikronet-timescaledb-0 -- sh -c "$1"; }
   db 'psql -U "$POSTGRES_USER" -d postgres -c "DROP DATABASE \"$POSTGRES_DB\" WITH (FORCE)" -c "CREATE DATABASE \"$POSTGRES_DB\""'
   db 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -c "SELECT timescaledb_pre_restore()"'
   db 'pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --no-owner --no-privileges' < mikronet-<date>.dump
   db 'psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" -c "SELECT timescaledb_post_restore()"'
   ```

4. Start the backend, copy the key ring into its volume, and restart it so it loads the keys:

   ```bash
   kubectl scale --namespace mikronet deployment/mikronet-backend --replicas 1
   kubectl rollout status --namespace mikronet deployment/mikronet-backend
   kubectl exec -i --namespace mikronet deployment/mikronet-backend -c backend -- \
     sh -c 'mkdir -p /data/dpkeys && tar xzf - -C /data/dpkeys --no-same-owner' < dpkeys-<date>.tgz
   kubectl rollout restart --namespace mikronet deployment/mikronet-backend
   ```

## Values

| Value | Default | Description |
|---|---|---|
| `imagePullSecrets` | `[]` | Secrets for pulling the images from a private registry |
| `commonLabels` | `{}` | Labels added to every resource |
| `serviceAccount.create` | `true` | Create a service account (its token is not mounted: MikroNet doesn't use the Kubernetes API) |
| `backend.image.repository` | `ghcr.io/leardev/mikronet/backend` | Backend image |
| `backend.image.tag` | chart's `appVersion` | Image tag |
| `backend.image.digest` | `""` | Pin a digest (`sha256:…`); wins over the tag |
| `backend.image.pullPolicy` | `""` | Empty: Kubernetes' default for the tag |
| `backend.trustedProxies` | `""` | CIDRs whose `X-Real-IP` the backend believes, see [users' addresses](#users-addresses-audit-log-and-rate-limit) |
| `backend.exportSecretsWithoutSignIn` | `false` | Lets settings backups include passwords, other secrets, users and API keys while sign-in is off |
| `backend.secrets.ipinfoToken` | `""` | IPinfo token (letters and digits) |
| `backend.secrets.abusechAuthKey` | `""` | abuse.ch Auth-Key (letters and digits) |
| `backend.secrets.existingSecret` | `""` | Secret with the tokens instead of the two values above |
| `backend.secrets.ipinfoTokenKey` | `ipinfo-token` | Key of the IPinfo token in that secret |
| `backend.secrets.abusechAuthKeyKey` | `abusech-auth-key` | Key of the abuse.ch key in that secret |
| `backend.idsRules` | `{}` | IDS rule overrides |
| `backend.persistence.enabled` | `true` | Keep `/data` on a volume. Turn it off only for tests: the key ring is lost on every restart |
| `backend.persistence.existingClaim` | `""` | Use an existing claim |
| `backend.persistence.storageClass` | `""` | Storage class; empty: the cluster default, `-`: none |
| `backend.persistence.size` | `1Gi` | Volume size |
| `backend.service.port` | `8080` | API port inside the cluster |
| `backend.dnsSyslog.enabled` | `false` | Service for DNS logs from the router |
| `backend.dnsSyslog.service.type` | `LoadBalancer` | `LoadBalancer` or `NodePort` |
| `backend.dnsSyslog.service.port` | `5354` | UDP port the router sends to |
| `backend.dnsSyslog.service.nodePort` | `null` | Fixed node port for `NodePort` |
| `backend.dnsSyslog.service.loadBalancerIP` | `""` | Fixed address (deprecated in Kubernetes: prefer your load balancer's annotation) |
| `backend.dnsSyslog.service.loadBalancerSourceRanges` | `[]` | Who may send; required for a LoadBalancer. Set it to the router's address |
| `backend.dnsSyslog.service.annotations` | `{}` | Annotations, e.g. your load balancer's fixed address |
| `backend.dnsSyslog.service.externalTrafficPolicy` | `Local` | `Local` keeps the sender's address; `Cluster` replaces it with a node's |
| `backend.updateTimescaleExtension` | `true` | Update the TimescaleDB extension before each backend start; see [your own PostgreSQL](#your-own-postgresql) |
| `backend.resources` | 100m / 256Mi, limit 1Gi | Requests and limits |
| `backend.podSecurityContext`, `backend.securityContext` | non-root, read-only | Security contexts |
| `backend.livenessProbe` | TCP on the API port | Doesn't depend on the database, so a database outage doesn't restart the backend |
| `backend.readinessProbe`, `startupProbe` | `/api/v1/auth/status` | The startup probe allows 10 minutes for migrations |
| `backend.extraEnv`, `extraEnvFrom` | `[]` | More settings, see [Advanced backend settings](https://github.com/leardev/mikronet/blob/main/docs/installation.md#advanced-backend-settings) |
| `backend.extraVolumes`, `extraVolumeMounts` | `[]` | More volumes |
| `frontend.image.*` | `ghcr.io/leardev/mikronet/frontend` | As for the backend |
| `frontend.replicaCount` | `1` | The web UI is stateless; raise it for availability |
| `frontend.realIpFrom` | `[]` | CIDRs of your ingress controller, whose `X-Forwarded-For` names the user; see [users' addresses](#users-addresses-audit-log-and-rate-limit) |
| `frontend.service.port` | `80` | Web UI port inside the cluster |
| `frontend.podDisruptionBudget.enabled` | `false` | PodDisruptionBudget, useful with more than one replica |
| `frontend.resources` | 10m / 32Mi, limit 128Mi | Requests and limits |
| `frontend.topologySpreadConstraints` | `[]` | Spread replicas over nodes |
| `timescaledb.enabled` | `true` | Run the bundled TimescaleDB |
| `timescaledb.image.repository` | `docker.io/timescale/timescaledb` | Database image |
| `timescaledb.image.tag` | see `values.yaml` | Keep the `-pg18` suffix |
| `timescaledb.auth.database` | `mikronet` | Database name |
| `timescaledb.auth.username` | `mikronet` | Database user (the server's superuser) |
| `timescaledb.auth.password` | `""` | Password; empty: generated |
| `timescaledb.auth.existingSecret` | `""` | Secret with the password |
| `timescaledb.auth.existingSecretPasswordKey` | `password` | Key in that secret |
| `timescaledb.persistence.enabled` | `true` | Keep the database on a volume |
| `timescaledb.persistence.size` | `10Gi` | Volume size. Traffic and DNS history grow with your network and retention |
| `timescaledb.persistence.storageClass`, `existingClaim` | `""` | As for the backend |
| `timescaledb.config` | `{}` | Server settings, e.g. `shared_buffers: 512MB` |
| `timescaledb.shmSize` | `256Mi` | Shared memory for parallel queries |
| `timescaledb.resources` | 250m / 512Mi, limit 2Gi | Requests and limits |
| `externalDatabase.host` | `""` | Your PostgreSQL, when `timescaledb.enabled` is false |
| `externalDatabase.port` | `5432` | Port |
| `externalDatabase.database`, `username` | `mikronet` | Database and user |
| `externalDatabase.password`, `existingSecret`, `existingSecretPasswordKey` | | Password, or the secret holding it |
| `ingress.*` | disabled | Ingress for the web UI |
| `httpRoute.*` | disabled | Gateway API HTTPRoute for the web UI |
| `networkPolicy.enabled` | `true` | Restrict incoming traffic between the components |
| `networkPolicy.frontendFrom` | `[]` | Who may reach the web UI (NetworkPolicy peers); empty: everyone. The `helm test` pod is always allowed |
| `metrics.enabled` | `false` | Serve Prometheus metrics at `/metrics` (backend and web UI); an API key is required |
| `metrics.scrapeFrom` | `[]` | Who may scrape the backend service directly while `networkPolicy.enabled` (NetworkPolicy peers). Opens the whole API port to them; not needed to scrape through the web UI |
| `metrics.serviceMonitor.enabled` | `false` | Create a Prometheus Operator `ServiceMonitor`; needs `metrics.enabled`, `apiKeySecret` and, with the NetworkPolicy, `scrapeFrom` |
| `metrics.serviceMonitor.labels` | `{}` | Extra labels, e.g. the one your Prometheus selects ServiceMonitors by |
| `metrics.serviceMonitor.interval`, `scrapeTimeout` | `60s`, `10s` | Scrape interval and timeout |
| `metrics.serviceMonitor.apiKeySecret`, `apiKeySecretKey` | `""`, `api-key` | Secret (release namespace) and key holding the API key |

Every component also takes `podAnnotations`, `podLabels`, `nodeSelector`, `tolerations`,
`affinity` and `priorityClassName`. `values.schema.json` rejects unknown keys and wrong types.

## Development

`charts/helm.sh lint` lints the chart and validates the rendered manifests for every values file in
`ci/`; `charts/helm.sh install` installs it into a throwaway k3s cluster in Docker and runs
`helm test`. CI runs both on every pull request.
