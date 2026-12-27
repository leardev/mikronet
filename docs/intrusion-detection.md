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
the port its visitors use, also when the router forwards it to a different one on the client.

Port forwards are read from the router's destination NAT rules (chain `dstnat`) once a minute. Rules that
only apply to traffic from the LAN are left out, and rules in chains of your own aren't followed: what they
publish shows up with its first visitor.

Mark the services that are meant to be public. From then on, these rules skip incoming connections to
them, because all they would report is that the service is reachable:

- service exposed by port forward, and risky service over the internet
- VPN server reachable from the internet
- blocklisted hosts and Tor exit nodes that connect to it: every public server gets these all day.
  They are still reported on the ports of the `@riskyPorts` list: the standard ports of remote desktop,
  VNC, Telnet, databases and file sharing. SSH isn't on it, and neither is remote desktop on another port.

Everything else still applies, and so do all rules for the connections the client opens itself. A mark
covers one client, protocol and port. Taking it back also takes back the acknowledgements it gave; incidents
resolved in the meantime are raised again with the next visitor. In your own rules, use the
`publicService` condition.

Of the many small visitors a poll finds, only the busiest are stored one by one. The rest are added up
without their port, so they don't count towards a service's visitors.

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
