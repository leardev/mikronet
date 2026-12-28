# Devices

Add devices under **Devices → Add Device**. MikroNet only reads from your devices: it never changes
their configuration.

| Device | Connection | Default port |
|---|---|---|
| RouterOS router (hEX, RB4011, CCR, CHR …) | RouterOS API-SSL, or the unencrypted API | `8729` / `8728` |
| RouterOS switch (CRS series) | Same as a router | `8729` / `8728` |
| SwitchOS switch (CSS series, CRS in SwOS mode) | SwOS web interface (HTTP) | `80` |
| TP-Link Easy Smart switch | Web interface (HTTP) | `80` |
| UniFi devices and clients | UniFi Network API, see [UniFi](unifi.md) | — |

## RouterOS

### 1. Prepare the router

In the **Add RouterOS Device** dialog, click **Prepare router for MikroNet…**. It writes a script
for you to paste into a RouterOS terminal (WinBox → New Terminal, or SSH) as an administrator. The
script:

1. creates a user group with only the `read`, `api` and `test` policies, and a user in it, with a
   random password. Optionally the user may only log in from MikroNet's address;
2. creates a self-signed certificate for the router's address and turns on API-SSL with it;
3. optionally turns off the unencrypted API on port 8728.

If you'd rather do it by hand, this is what it generates:

```routeros
/user group add name=mikronet-read policy=read,api,test comment="MikroNet read-only"
/user add name=mikronet group=mikronet-read password="<long random password>" address=10.0.0.5 comment="MikroNet monitoring"

/certificate add name=mikronet-api common-name=192.168.88.1 subject-alt-name=IP:192.168.88.1 key-size=2048 days-valid=3650 key-usage=digital-signature,key-encipherment,key-cert-sign,tls-server
/certificate sign mikronet-api
/ip service set api-ssl certificate=mikronet-api tls-version=only-1.2 disabled=no

# Optional: turn off the unencrypted API
/ip service set api disabled=yes
```

If the `api-ssl` line fails with "input does not match any value of certificate", the certificate wasn't
signed: scripts from earlier versions of MikroNet created one that RouterOS (7.24 and 7.25 at least) refuses
to sign. Run `/certificate remove mikronet-api`, then the three certificate commands again.

You can run the script again: RouterOS then reports "CA not found" and that names already exist, which is
fine. The user keeps its old password, though. To use the new one, run
`/user set mikronet password="<new password>"`.

Replace `10.0.0.5` with the address of the MikroNet server (or leave out `address=`), and
`192.168.88.1` with the router's address. If the router's firewall filters input traffic, allow
TCP 8729 (or 8728) from the MikroNet server.

A read-only user is enough for everything MikroNet does, including the configuration history.
MikroNet never asks for passwords or keys, so the history doesn't record changes to them.

### 2. Add it in MikroNet

| Field | What to enter |
|---|---|
| **Name** | Any name, e.g. "Core Router" |
| **Host / IP** | The router's IPv4 or IPv6 address, or a host name |
| **Mode** (Router or Switch) | **Router** collects everything. **Switch** skips VPN, routing, queues and firewall |
| **Encryption** | **Encrypted (API-SSL)** unless the router is on a trusted management network |
| **Certificate** | **Pin on first use**, or **My own CA** (see below) |
| **Username / Password** | The user from step 1 |
| **Polling Interval** | Seconds between polls; 5 is the default |
| **LAN / WAN Interface List** | Which RouterOS interface lists count as LAN and WAN. Leave empty to detect them |

Click **Test connection** before saving. Metrics arrive within seconds.

### Certificates

RouterOS usually presents a self-signed certificate, so there are two ways to trust it:

- **Pin on first use** (default): MikroNet records the SHA-256 fingerprint of the certificate it sees
  first, and afterwards accepts only that exact certificate. Compare the fingerprint in the test
  result with `/certificate print detail where name=mikronet-api` on the router.
- **My own CA**: paste your CA certificate (PEM). MikroNet accepts certificates signed by it that are
  issued for the host you entered.

If a pinned router suddenly presents another certificate, MikroNet stops polling it and shows
**Certificate changed** on the Devices page. This happens after you renew the certificate, and
also when someone intercepts the connection. Check the new fingerprint on the router before you
accept it. To start over, edit the device and choose **Forget pinned certificate**.

MikroNet uses the saved password only with the address and encryption it was saved for. When you change
the host or port, turn encryption off, or forget the pinned certificate, enter the password again.
Turning encryption on with the standard API-SSL port (8729) keeps it.

With **Unencrypted (API)**, the password and all data travel in plain text. The Devices page warns
about every device that still uses it.

### What gets read from RouterOS

- System resources, health sensors, RouterBOARD info, PoE and SFP readings
- Interfaces, bridges, VLANs, interface lists, IPv4 and IPv6 addresses and routes
- ARP and IPv6 neighbours, DHCP leases, bridge hosts and neighbour discovery (for clients and topology)
- IPv4 and IPv6 connection tracking (for traffic, the map and intrusion detection)
- DNS cache (for [DNS enrichment](settings.md#dns-enrichment)), firewall address lists
- WireGuard, IPsec, PPP, BGP and OSPF state, queues and firewall counters (Router mode)
- The router log, streamed live from the first RouterOS router (Logs page and intrusion detection)

Latency checks and watchdog pings are sent from the MikroNet server, not from the router. MikroNet
also checks MikroTik's release feed every 6 hours for new RouterOS versions.

## SwitchOS

Enter the switch's address, its web port (usually 80) and the admin user. SwitchOS has no password by
default; leave **Password** empty in that case. MikroNet logs in with HTTP Digest, the same way your
browser does. SwOS has no encrypted API, so keep the switch on a management network.

## TP-Link Easy Smart switches

Enter the switch's address, web port and its web interface login. As with SwitchOS, the connection
is unencrypted.
