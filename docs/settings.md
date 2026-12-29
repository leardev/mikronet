# Settings reference

Everything here is under **Settings** and needs the admin role.

## General

- **Instance name**: shown in the sidebar, the browser tab and on the sign-in screen. Useful when
  you run more than one MikroNet.
- **Shared addresses**: see [below](#shared-addresses).
- **Updates**: see [below](#updates).
- **Guided setup**: **Run setup again** opens the first-run setup (first device, GeoIP token, alerts).
  It changes nothing by itself. It opens on its own only while there are no devices and nobody has
  finished it or chosen **Set up later**.
- **Backup**: see [Backup and restore](backup-and-export.md).

### Shared addresses

Addresses that move between hosts on purpose, such as those of a Kubernetes load balancer (MetalLB, Cilium),
a failover pair (keepalived, VRRP) or a cluster. In the router's ARP table such a move looks the same as an
address conflict or ARP spoofing, so MikroNet has to be told which addresses may do this.

Give each entry a name and its addresses, IPv4 or IPv6: single ones, networks (`10.0.0.192/27`) or ranges
(`10.0.0.50-10.0.0.69`). A network can have at most /16 for IPv4 and /64 for IPv6. For these addresses:

- **Alerts**: they raise no [duplicate IP address](alerts.md#2-rules) alert, and the intrusion detection's
  *ARP conflict* and *One MAC, many IPs* rules ignore them. This also means that MikroNet won't notice if somebody
  else takes one over, so list only the addresses that really move. There is one exception, for a device that was
  added to MikroNet by its IPv4 address: *ARP conflict* still reports it when this address moves, unless you list
  the address by itself.
- **Clients**: a host that holds one keeps going by its own address.
- **Published services**: each one is listed by itself, under the name of its entry. If several entries have an
  address, the one with the smallest range counts.

The list shows which host answered last for each address, as far as a router saw it in the last 24 hours. This is
empty after a restart until the routers have been read again. Traffic still counts for the client that held the address at the time.

### Updates

MikroNet asks GitHub every 6 hours whether there is a newer release. When there is one, admins see
**Update available** under the version in the sidebar (on phones under **More**), and this card links to
the release notes and to [how to update](installation.md#upgrading). For a message, add an
[alert rule](alerts.md#2-rules) for **MikroNet update available**. MikroNet never installs anything by itself.

**This page is outdated — Reload** in the top bar is something else: the server has been updated already,
and only the open browser tab still shows the old version.

**Privacy**: the check is on by default; turn off **Check for updates** and MikroNet makes no update
checks. GitHub sees the server's public IP address, the MikroNet version and, for a build
that isn't a release, possibly the commit it was made from. Nothing about your network, devices or
settings is sent. The first check runs a minute after the server starts, and a failed one is tried again
after 30 minutes. The choice isn't part of a [settings backup](backup-and-export.md): set it again on a new
installation.

**Builds from source** compare their git commit with the release: GitHub tells whether the commit
contains it. The images have no git history, so the build has to be told the commit;
`scripts/compose.sh` does that:

```bash
scripts/compose.sh up -d --build
```

A commit GitHub doesn't know (not pushed yet) goes by the newest release tag below it. Built with plain
`docker compose`, MikroNet can't tell whether it is up to date, and says so.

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

### GeoIP

The IPinfo token for the GeoIP database (map, countries, network operators). It's stored encrypted
and never shown again. If `IPINFO_TOKEN` is set in the server environment, that token is used and
this card only says so. See [GeoIP](geoip.md).

### DNS enrichment

On by default. MikroNet reads the router's DNS cache to find the domain name behind each
destination address. That name is the strongest signal for
[traffic classification](traffic-classification.md), especially for services behind CDNs (Spotify
on Fastly, YouTube on Google). It only works when clients use the router as their DNS server.

### Local domains

Your own domains, e.g. `example.com, home.example.net`. The DNS page counts these and all their
subdomains as local lookups, together with single-label names and names ending in `.lan`,
`.local` or `.arpa`.

### Domain categories

The DNS page sorts lookups into categories (social media, streaming, gaming …) without asking an
outside service: first by a built-in list of well-known domains, then by the application the
[traffic signatures](traffic-classification.md) recognise in the name (each application has a
category). Malware, phishing and similar domains are detected by the IDS with its blocklists
(**Security → Threat intel & sources**).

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
