# MikroNet documentation

Guides for running MikroNet on your own network. Start with installation, add your devices, then
turn on what you need.

## Setup

| Guide | What it covers |
|---|---|
| [Installation](installation.md) | Docker Compose, environment variables, ports, volumes, HTTPS, upgrades |
| [Helm chart](../charts/mikronet/README.md) | Kubernetes: install, ingress, your own PostgreSQL, DNS syslog, upgrades, moving over from Docker Compose |
| [Devices](devices.md) | RouterOS routers and switches, SwitchOS, TP-Link; the read-only user, API-SSL and certificate pinning |
| [Authentication](authentication.md) | Users with passwords and passkeys, OIDC single sign-on, API keys, roles, what happens while sign-in is off |
| [Demo](demo.md) | Hosting a public demo with sample data, without a backend or database |

## Features that need extra setup

| Guide | What it covers |
|---|---|
| [DNS insights (syslog)](dns-syslog.md) | Sending the router's DNS queries to MikroNet |
| [GeoIP and ASN data](geoip.md) | The free IPinfo token behind the world map and traffic classification |
| [UniFi integration](unifi.md) | Showing UniFi devices, clients and networks next to MikroTik |
| [Device types and Who's home](presence.md) | Client icons, the rules behind them, presence of chosen devices, and when devices arrived and left |
| [Alerts and maintenance](alerts.md) | Email, Telegram, ntfy, Gotify, Pushover and webhook alerts, problems, maintenance windows |
| [Backup and restore](backup-and-export.md) | The encrypted settings backup, and when it includes passwords |
| [Settings reference](settings.md) | Modules, retention, DNS enrichment, local domains, domain categories |
| [Prometheus metrics](metrics.md) | Turning on `/metrics`, the API key for Prometheus, scrape config, every metric |

## Customising detection

| Guide | What it covers |
|---|---|
| [Traffic classification](traffic-classification.md) | How connections get an application name, and how to fix a wrong one |
| [Intrusion detection rules](intrusion-detection.md) | Changing or adding IDS rules without a rebuild |
