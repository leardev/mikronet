# Intrusion detection rules

MikroNet's intrusion detection watches the router's connections, the [DNS lookups](dns-syslog.md),
the router log and the ARP table. It flags port scans, DNS bypass, DNS-over-HTTPS, tunnels, lateral
movement and more, and shows the findings on the **Security** page. Findings of severity warning
and above also appear under [Problems](alerts.md#problems) and can trigger alerts.

## Built-in rules

Every rule (connection heuristics, DNS, router-log and ARP detectors) is defined in
[`backend-rs/data/ids-rules.json`](../backend-rs/data/ids-rules.json), which is built into the
backend. **Security → Rules** shows what is active.

## Published services

**Security → Published services** lists what hosts on the internet can reach behind the router: every
port forward (IPv4 and IPv6, including the ones UPnP opened) and every client port that had visitors in
the chosen time range, with the number of visitors, their countries and the traffic. A service goes by
the address it answers on and the port its visitors use, also when the router forwards that to a different
one on the client. So a Kubernetes load balancer address or a VRRP address stays the same service when another
host takes it over, and the IPv4 and the IPv6 address of a server are listed as two.

The services of one host are grouped: a mail server is one row with its totals, which opens to show SMTP, IMAP
and the rest. Its IPv4 and IPv6 addresses are in the same group. A host that also answers for IPv4 addresses other
than its own, such as a cluster node with load balancer addresses, gets one group per address, so the services
behind it stay apart. So does a server that got a new IPv4 address, as long as the time range has visits to the
old one. [Shared addresses](settings.md#shared-addresses) always get a group of their own, under the name you gave
them. The same visitor can use several services of a host, so its number of visitors is a minimum
(`12+`).

A service goes by the comment of its port forward on the router, if the forward lists this port and not a range around
it. Comments that UPnP added aren't used, because the device that asked for the port chooses them. To use a name of
your own, select the service and click **Add name** or **Change name**. The name covers the port on this address, over TCP and
UDP. The IPv4 and the IPv6 address of a server are named separately. A name doesn't mark the service as public, and it
stays when you remove the mark.

Only visitors with a public address count. Hosts of your other sites and VPN clients reach your clients
without being on the internet. A port that never sent anything was only probed: it is listed only if it has
a port forward of its own or a mark, not as part of a forwarded range, and it isn't reported as exposed either.

Without NAT, as usual for IPv6, a service is opened by a filter rule, which MikroNet doesn't read. It is listed
after its first visitor.

Port forwards are read from the router's destination NAT rules (chain `dstnat`) once a minute. Rules that
only apply to traffic from the LAN are left out, and rules in chains of your own aren't followed: what they
publish shows up with its first visitor.

MikroNet leaves a rule out only when it is sure that the rule is for the LAN. These count as the LAN:
interfaces with a DHCP server, bridges that no default route goes through, and interface lists that hold
only such interfaces and don't include other lists. If a rule for the LAN is listed anyway, such as one that
redirects DNS, set the **LAN / WAN Interface List** of the device.

Mark the services that are meant to be public. From then on, these rules skip incoming connections to
them, because all they would report is that the service is reachable and used:

- service exposed by port forward, and risky service over the internet
- VPN server reachable from the internet
- large transfer to a visitor
- blocklisted hosts and Tor exit nodes that connect to it: every public server gets these all day.
  They are still reported on the ports of the `@riskyPorts` list: the standard ports of remote desktop,
  VNC, Telnet, databases and file sharing. SSH isn't on it, and neither is remote desktop on another port.

The [unusual upload alert](alerts.md) doesn't count what their visitors download, either.

Everything else still applies, and so do all rules for the connections the client opens itself. A mark
covers one address, protocol and port; when a server gets a new address, for example because the provider
assigns another IPv6 prefix, mark it again. The mark stays with the address, so give a marked server a fixed
one. What the server sends from the marked port to a port above 1023 counts as an answer to a visitor
([why](traffic-classification.md)), so blocklisted hosts aren't reported there either. The exception is a TCP port that
the server also opens connections from. Taking the mark back also takes back the acknowledgements it gave; incidents
resolved in the meantime come back with the next visitor. In your own rules, use the
`publicService` condition.

Of the many small visitors a poll finds, only the busiest are stored one by one. The rest are added up
without their port, so they don't count towards a service's visitors.

## Attacks from the internet

Four rules watch the connections that hosts on the internet open to your clients:

| Rule | Reports | Severity |
| --- | --- | --- |
| Incoming scan (`inbound-scan`) | one host tried 15 or more ports or clients, and at least half didn't answer | Info |
| Flood of incoming connections (`inbound-flood`) | 500 or more TCP handshakes that weren't completed, or UDP connections that weren't answered, to one service | Warning |
| Many connections from one visitor (`inbound-hog`) | one host holds 1,000 or more connections to a client | Warning |
| Large transfer to a visitor (`inbound-transfer`) | a client sent 1 GB or more, and more than four times what it received, over a connection opened from the internet; services marked as public are skipped | Info |

They see what is in the router's connection table when it is read. Packets that the firewall drops never
get there, so a scan or flood that the router already blocks isn't reported, and neither are connections
that open and close between two polls. A scan is only noticed when 15 or more services are open to the
internet.

If your own monitoring, reverse proxy or CDN triggers one of these rules, exclude its address as shown below.

## Load balancers and failover addresses

Two rules watch the router's ARP table for spoofing: an address that moves to another MAC while the old one is still
there (`arp-conflict`), and one MAC that answers for five or more IPv4 addresses (`arp-multi-ip`). The first one also
watches the IPv6 neighbor table, except link-local addresses (`fe80::`). For IPv6, it is a conflict if the router
reaches the old MAC within 30 minutes (`memoryMinutes`) of last seeing it with the address; after that, the address
counts as moved. The second rule is IPv4 only, because a phone or PC normally has several IPv6 addresses.

Hosts that share addresses look the same in normal operation: Kubernetes load balancers, VRRP and other failover
setups. List their addresses under [**Settings → General → Shared addresses**](settings.md#shared-addresses). Both
rules then ignore these addresses, whichever host has them, and go on watching all others. A mute with
**Client addresses** does the same for these two rules, but not for the *Duplicate IP address* alert.

## Incidents that come back

An incident is resolved once it hasn't been seen for 10 minutes. If a connection rule sees the same traffic
from the internet again within 6 hours, the old incident is continued: it keeps its start time and
acknowledgement, and alerts again only if it got worse. Everything else is recorded as a new incident and
alerts again: what your own clients do, router logins, configuration changes and address conflicts.

The number of open incidents is limited. Those caused from the internet, including failed router logins, are counted
separately from those about your own network. A new incident is dropped if this many are already open on its side, of
any severity:

| Severity of the new incident | Your own network | From the internet |
| ---------------------------- | ---------------- | ----------------- |
| Info                         | 4,000            | 1,000             |
| Warning                      | 5,000            | 2,500             |
| Critical                     | 7,500            | 5,000             |

So less severe incidents can't crowd out critical ones, and an attacker on the internet can't crowd out those about
your own network.

## Changing rules without a rebuild

Write an **override file** to the path in `Ids__RulesFile` (Docker Compose: `/data/ids/rules.json`
on the `ids_rules` volume). It is merged onto the built-in rules and picked up within about 10
seconds of saving. **Security → Rules** shows any validation error. A broken file never switches
detection off: the previous rules stay active.

```bash
docker compose cp rules.json backend:/data/ids/rules.json
```

```jsonc
{
  "rules": [
    // Patch a rule by id: only the fields you give change (JSON merge patch; null removes a field)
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

For one-off noise, muting an incident on the Security page is quicker than an override.

## The full format

Download the effective rules (**Security → Rules**, or `GET /api/v1/ids/rules/effective`). Its
`_rules` comment documents conditions, `groupBy` / `aggregate` / `having`, `cases`, severity
escalation and the template placeholders.
