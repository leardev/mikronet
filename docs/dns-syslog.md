# DNS insights (syslog)

The **DNS** page shows which domains your clients look up, grouped by domain, category and client.
The intrusion detection uses the same lookups to spot DNS tunnels, DNS bypass and malware domains.

RouterOS doesn't offer DNS queries through its API, so the router sends them to MikroNet as syslog
messages over UDP.

## Requirements

- Your clients use the router as their DNS server (typically handed out by DHCP), and the router
  answers them (`/ip dns set allow-remote-requests=yes`). Queries that go straight to another
  resolver never reach the router.
- The router can reach the MikroNet server on **UDP 5354**.
- The **DNS** module is on (Settings → Modules). For detection only, **Security** is enough.

## Configure the router

Replace `10.0.0.5` with the address of the MikroNet server:

```routeros
/system logging action add name=mikronet target=remote remote=10.0.0.5 remote-port=5354
/system logging add topics=dns,!packet action=mikronet
```

The first line creates a remote log target, the second sends DNS log messages (without the
packet dumps) to it. MikroNet reads lines like:

```
dns,info: query from 192.168.1.100: #12345 google.com. A
```

Lookups appear on the DNS page within a few seconds.

## What MikroNet keeps

- Only queries from your own network count; others are dropped. That means private addresses
  (for IPv6: `fc00::/7` and link-local) and addresses MikroNet knows from the router: a client's
  own address, or a global IPv6 address in the same /64 network as a client.
- Reverse lookups (`in-addr.arpa`, `ip6.arpa`) are ignored.
- MikroNet stores the time, client address, domain and query type, for 30 days by default
  (Settings → Data Retention → DNS Queries).
- Single-label names, `.lan`, `.local`, `.arpa` and your
  [local domains](settings.md#local-domains) count as local lookups.

## Security

The listener accepts messages from any sender, and Docker Compose publishes UDP 5354 on all of the
server's addresses. Anyone who can reach the port could add fake lookups, which feed the DNS page
and the intrusion detection. Publish the port only on the address that faces the router, in
`docker-compose.yml`:

```yaml
    ports:
      - "10.0.0.5:5354:5353/udp"
```

To limit it to the router's address as well, use a firewall rule in Docker's `DOCKER-USER` chain.
Rules in ufw or firewalld's normal input chains don't apply to ports Docker publishes. If the server has
a public IPv6 address, block the port there too: no NAT stands in front of it.

The router sends syslog unencrypted, so the domains your clients look up cross the network between
router and server in plain text.

## Troubleshooting

| Symptom | Check |
|---|---|
| Nothing arrives | `docker compose logs backend \| grep -i syslog` should show `DNS syslog listener started on UDP :5353` |
| Still nothing | On the router: `/log print where topics~"dns"`. No lines means the router isn't answering the queries itself |
| Router logs, server receives nothing | Firewalls between router and server; on the server: `sudo tcpdump -ni any udp port 5354` |
| Packets arrive, page stays empty | Is the DNS module on? Do the queries come from your own network? Global IPv6 addresses count once the Clients page shows a client with an address in the same /64 (open the client to see its IPv6 addresses) |
| Port 5354 is taken | Change the host side of `5354:5353/udp` in `docker-compose.yml` and `remote-port` on the router |
