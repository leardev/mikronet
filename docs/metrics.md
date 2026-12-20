# Prometheus metrics

MikroNet can serve its current state at `/metrics`, in the Prometheus text format. Use it to graph
devices, interfaces, latency and incidents in Grafana, or to alert with Alertmanager. It covers
devices, interfaces, hardware sensors, the WAN link, latency, client counts and open incidents.

The endpoint is **off by default**. When it is on, it answers only requests that carry a valid
token. It never answers anonymous requests, even while sign-in is off.

## 1. Turn it on

Set `METRICS_ENABLED=true` on the backend:

- **Docker Compose**: add `METRICS_ENABLED=true` to `.env`, then run `docker compose up -d`.
- **Helm**: set `metrics.enabled: true` (see [Kubernetes](#kubernetes)).

While it is off, `/metrics` answers `404 Not Found`.

## 2. Create an API key for Prometheus

Prometheus sends an [API key](authentication.md#api-keys) as a bearer token. [Sign-in](authentication.md)
must be on, because API keys exist only then.

1. Sign in with a **local** administrator account. Keys made through single sign-on always expire,
   which a scraper doesn't cope with.
2. Under **Settings → Authentication → API keys**, choose **Create API key**. Name it `Prometheus`, set
   **Role** to **Viewer** and pick a lifetime under **Expires after**. Before the key ends, create the
   next one, swap it in Prometheus's key file and revoke the old one. **No expiry** saves that
   rotation, but a leaked key then works until someone notices and revokes it.
3. Copy the key (`mnk_…`). It is shown only once. Store it in a file only Prometheus can read, such as
   `/etc/prometheus/mikronet.key`.

Give Prometheus a key of its own with the **Viewer** role: the endpoint only reads, and a key per
system lets you revoke one without touching the others. A Viewer key can also read the rest of the
API, so treat it like a password. The key stops working when the account that made it is disabled or
deleted; **Revoke** ends it at once.

Check it:

```bash
curl -H "Authorization: Bearer $(cat /etc/prometheus/mikronet.key)" http://localhost:8080/metrics
```

| Answer | Meaning |
|---|---|
| `200` | Works |
| `401` | No key, a wrong, expired or revoked key, or sign-in is off |
| `403` | The token has neither the Viewer nor the Admin role |
| `404` | `METRICS_ENABLED` isn't `true` (also through the web UI, in Docker Compose and in the chart) |

## 3. Add the scrape job

Where to point Prometheus:

| Setup | Address |
|---|---|
| Docker Compose, through the web UI | `http://<host>:8080/metrics` (the UI's nginx passes `/metrics` to the backend) |
| Docker Compose, Prometheus on the same host | `http://127.0.0.1:5130/metrics` (the backend port, published on localhost by default) |
| Behind your HTTPS reverse proxy | `https://mikronet.example.com/metrics` |
| Kubernetes | The backend service, port `http`; see [Kubernetes](#kubernetes) |
| Development (`docker-compose.dev.yml`) | `http://localhost:5173/metrics` (Vite passes it on like `/api`) |

```yaml
scrape_configs:
  - job_name: mikronet
    scrape_interval: 60s
    metrics_path: /metrics
    scheme: https
    authorization:
      type: Bearer
      credentials_file: /etc/prometheus/mikronet.key
    static_configs:
      - targets: ["mikronet.example.com"]
```

Scrape over HTTPS whenever the request leaves the host, so the key isn't sent in clear text. MikroNet
builds the text at most every 10 seconds and serves the same copy to all scrapes in between. A
`scrape_interval` of 30 to 60 seconds matches how often devices are polled.

## Kubernetes

The chart can create a Prometheus Operator `ServiceMonitor` for the backend service:

```bash
kubectl -n mikronet create secret generic mikronet-prometheus --from-literal=api-key='mnk_…'
```

```yaml
metrics:
  enabled: true
  # Your Prometheus pods (the chart's NetworkPolicy allows only the web UI otherwise)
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
      release: prometheus  # whatever your Prometheus selects ServiceMonitors by
    apiKeySecret: mikronet-prometheus
```

`scrapeFrom` opens the backend's whole API port to those pods, not only `/metrics`: a NetworkPolicy
can't filter by path. Keep it to the Prometheus pods with a `podSelector` as above. Scraping through
the web UI's `/metrics` (your ingress host) needs no `scrapeFrom` entry.

Without the Operator, scrape `http://<release>-backend.<namespace>.svc:8080/metrics` (`<release>` as in the chart README) with
the scrape job above, and list your Prometheus in `metrics.scrapeFrom`. With `metrics.enabled`,
`/metrics` is also served through the web UI's ingress. See the [chart README](../charts/mikronet/README.md#prometheus-metrics).

## Metrics

Every metric starts with `mikronet_`. Devices carry `device` (their name) and `device_id` (stable,
and unique even if two devices share a name). The labels never name clients, client addresses or
secrets.

### General

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `mikronet_build_info` | gauge | `version` | The value is always 1; the `version` label is the release (`2.1.0`), or `dev` for builds not made from a release tag |
| `mikronet_internet_up` | gauge | — | 0 while MikroNet reports the internet connection as down (from the latency checks), else 1. Absent without enabled latency targets |
| `mikronet_clients_connected` | gauge | — | Clients connected now |
| `mikronet_clients_known` | gauge | — | Clients MikroNet knows, connected or not |
| `mikronet_incidents_open` | gauge | `type`, `severity` | Open problems, as on the Problems page (`type`: `device-down`, `internet`, `latency`, …) |
| `mikronet_ids_incidents_open` | gauge | `severity` (`info`, `warning`, `critical`) | Open intrusion detection incidents; every severity is always present |

### Devices

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `mikronet_device_info` | gauge | `device`, `device_id`, `type` | Always 1; `type` is `RouterOsRouter`, `RouterOsSwitch`, `SwitchOsSwitch` or `TpLinkSwitch` |
| `mikronet_device_up` | gauge | `device`, `device_id` | 1 when the device answered its last poll |
| `mikronet_device_poll_error` | gauge | `device`, `device_id` | 1 when the last poll failed |
| `mikronet_device_cpu_usage_ratio` | gauge | `device`, `device_id` | CPU usage, 0 to 1 |
| `mikronet_device_memory_used_bytes` | gauge | `device`, `device_id` | Memory in use |
| `mikronet_device_memory_total_bytes` | gauge | `device`, `device_id` | Total memory |
| `mikronet_device_uptime_seconds` | gauge | `device`, `device_id` | Time since the device started |
| `mikronet_device_last_seen_timestamp_seconds` | gauge | `device`, `device_id` | Last answered poll (Unix time) |
| `mikronet_device_temperature_celsius` | gauge | `device`, `device_id`, `sensor` | Temperature sensors (`cpu-temperature`, `sfp-temperature`, …) |
| `mikronet_device_voltage_volts` | gauge | `device`, `device_id`, `sensor` | Voltage sensors |
| `mikronet_device_current_amperes` | gauge | `device`, `device_id`, `sensor` | Current sensors (RouterOS 6 reports mA; converted to amperes) |
| `mikronet_device_power_watts` | gauge | `device`, `device_id`, `sensor` | Power sensors |
| `mikronet_device_fan_speed_rpm` | gauge | `device`, `device_id`, `sensor` | Fan speeds |
| `mikronet_wan_uptime_seconds` | gauge | `device`, `device_id`, `interface` | Time the WAN connection has been up |

Sensors appear only on devices that report them. A device's values stay at the last reading while it
is offline: check `mikronet_device_up`.

### Interfaces

From the latest port reading of each device (RouterOS interfaces: ethernet, SFP, VLAN, bridge,
bond, WireGuard, tunnels, PPPoE, LTE, Wi-Fi). Labels: `device`, `device_id`, `interface`.

| Metric | Type | Meaning |
|---|---|---|
| `mikronet_interface_up` | gauge | 1 when the interface has a link; also labelled `type` (`ether`, `vlan`, `wg`, …) |
| `mikronet_interface_receive_bytes_total` | counter | Bytes received |
| `mikronet_interface_transmit_bytes_total` | counter | Bytes sent |
| `mikronet_interface_receive_errors_total` | counter | Receive errors |
| `mikronet_interface_transmit_errors_total` | counter | Transmit errors |
| `mikronet_interface_fcs_errors_total` | counter | CRC/FCS errors |
| `mikronet_interface_receive_drops_total` | counter | Received packets dropped |
| `mikronet_interface_transmit_drops_total` | counter | Packets to send dropped |
| `mikronet_interface_link_downs_total` | counter | Times the link went down |
| `mikronet_interface_sfp_rx_power_dbm` | gauge | SFP receive power |
| `mikronet_interface_sfp_tx_power_dbm` | gauge | SFP transmit power |

The counters are the device's own. They start again from 0 when the device restarts, which
`rate()` and `increase()` handle. Ports are read about once a minute, so use a range of at
least 5 minutes, e.g. `rate(mikronet_interface_receive_bytes_total[5m]) * 8` for bits per second.

### Latency

One series per enabled latency target. Labels: `name` (its label) and `target` (host name or address).

| Metric | Type | Meaning |
|---|---|---|
| `mikronet_latency_last_seconds` | gauge | Last answered ping; absent when the last ping timed out |
| `mikronet_latency_median_seconds` | gauge | Median over the last 15 minutes |
| `mikronet_latency_p95_seconds` | gauge | 95th percentile over the last 15 minutes |
| `mikronet_latency_loss_ratio` | gauge | Share of pings without an answer over the last 15 minutes, 0 to 1 |

### UniFi

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `mikronet_unifi_device_up` | gauge | `name`, `mac`, `model` | 1 when the UniFi device is online (with the [UniFi integration](unifi.md)) |

## Example alert rules

```yaml
groups:
  - name: mikronet
    rules:
      - alert: MikroNetDeviceDown
        expr: mikronet_device_up == 0
        for: 5m
        annotations:
          summary: "{{ $labels.device }} isn't answering"
      - alert: MikroNetInternetDown
        expr: mikronet_internet_up == 0
        for: 2m
      - alert: MikroNetHighLatency
        expr: mikronet_latency_p95_seconds > 0.1
        for: 15m
        annotations:
          summary: "p95 latency to {{ $labels.name }} is {{ $value | humanizeDuration }}"
      - alert: MikroNetPortErrors
        expr: increase(mikronet_interface_fcs_errors_total[15m]) > 100
      - alert: MikroNetScrapeFailing
        expr: up{job="mikronet"} == 0
        for: 5m
```
