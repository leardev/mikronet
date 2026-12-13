# Settings reference

Everything here is under **Settings** and needs the admin role.

## General

- **Instance name**: shown in the sidebar, the browser tab and on the sign-in screen. Useful when
  you run more than one MikroNet.
- **Backup**: see [Backup and restore](backup-and-export.md).

## Modules

Turn off what you don't use. A module that is off disappears from the sidebar and stops the work
behind it, which saves router CPU, server CPU and database space. Data already stored stays until
its retention period ends. Changes apply within about 10 seconds. The dashboard, devices and latency
monitoring are always on.

| Module | Turning it off stops |
|---|---|
| Clients | Client session history and ARP-ping liveness checks on the router |
| Traffic | Per-application traffic history (the largest table), unless Map or Reports still need it |
| Connections | The live connection snapshot held in memory |
| Security | Intrusion detection: connection, DNS, log and ARP analysis, address-list polling and threat-intel feed downloads |
| Map | Hourly per-country traffic summaries and the live geo view |
| Topology | Neighbour, bridge-host and VLAN queries on every device poll |
| DNS | Storing DNS queries received via [syslog](dns-syslog.md) |
| Watchdog | Scheduled DNS and ping checks of watchdog targets |
| Logs | Router log buffering and live updates; the log stream stays open while Security is on |
| Reports | Scheduled weekly report generation |

The connection table is read from the router only while Clients, Traffic, Connections, Security,
Map or Reports is on.

## Traffic

### DNS enrichment

On by default. MikroNet reads the router's DNS cache to find the domain name behind each
destination address. That name is the strongest signal for
[traffic classification](traffic-classification.md), especially for services behind CDNs (Spotify
on Fastly, YouTube on Google). It only works when clients use the router as their DNS server.

### Local domains

Your own domains, e.g. `example.com, home.example.net`. The DNS page counts these and all their
subdomains as local lookups, together with single-label names and names ending in `.lan`,
`.local` or `.arpa`.

### Cloudflare domain categorization

Optional. Sorts DNS lookups into content categories (social media, streaming, adult content …)
with the Cloudflare Intel API.

1. In the Cloudflare dashboard, copy your **Account ID**.
2. Create an API token with the account permission **Intel: Read**.
3. Enter both under **Cloudflare Domain Intelligence** and save. MikroNet stores the token encrypted.

Each domain is looked up once and cached for 7 days, including domains Cloudflare knows nothing
about. Local domains and the DNS suffixes of your clients' names are never sent. Note that this
sends the other domain names your clients look up to Cloudflare.

The Cloudflare account has a quota for Intel lookups. If Cloudflare refuses lookups because the
quota is used up, the token is rejected or the rate limit is reached, MikroNet stops looking domains
up for an hour, then for twice as long each time Cloudflare refuses again, up to a day. The settings
card then shows **Paused** with the reason. Saving a new API token tries again right away. Until
then, domains are categorized with the built-in list.

## Data retention

How long each kind of data is kept, in days. TimescaleDB drops old data of the large tables by
itself; the rest is purged every hour. **Settings → Data Retention → Purge Data → Purge Now** does that right away.

| Data | Default |
|---|---|
| Device metrics, hardware health | 30 days |
| Port statistics, queue and firewall counters | 14 days |
| Device events, problems, configuration changes | 90 days |
| Latency measurements | 30 days |
| Traffic entries | 14 days |
| Geo traffic summaries | 30 days |
| ARP entries | 7 days |
| Client sessions | 30 days |
| DNS queries | 30 days |
| Router logs (in memory) | 30 days |
| Security incidents (resolved only; open ones are kept) | 90 days |
| Watchdog checks / events | 30 / 365 days |
| Icon cache | 30 days |

The Traffic timeline is drawn from per-minute totals, which are kept for 90 days. **Reset All Stats**
deletes those too.

## Authentication and alerts

See [Authentication](authentication.md) and [Alerts](alerts.md). **Audit Log** shows who changed
what, and from which address.
