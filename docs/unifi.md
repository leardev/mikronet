# UniFi integration

If you also run Ubiquiti UniFi gear, MikroNet can show its access points, switches and gateways,
its clients (with signal strength for wireless clients), its networks and its Wi-Fi broadcasts
next to your MikroTik devices. MikroNet only reads from the UniFi Network application.

## Requirements

- UniFi Network application **9.0 or later** on a UniFi OS console (Dream Machine, Cloud Gateway,
  Cloud Key) or UniFi OS Server. MikroNet uses the official integration API under
  `/proxy/network/integration/v1`, which those provide.
- The MikroNet server can reach the console over HTTPS.

## 1. Create an API key in UniFi

In the UniFi Network application (not in MikroNet), open **Settings → Control Plane →
Integrations** and create an API key. Copy it: UniFi shows it only once. The menu path is the one
of Network 9.x; UniFi moves its menus between versions.

## 2. Connect MikroNet

Go to **Devices → Add Device → UniFi Controller**:

| Field | What to enter |
|---|---|
| **API Host** | The console's base URL, e.g. `https://192.168.1.1` (no path) |
| **API Key** | The key from step 1 |
| **Site** | Click **Fetch** to load the sites, then pick one |

MikroNet stores the API key encrypted and polls UniFi every 60 seconds. The connection status
(connected, disconnected, error) shows on the Devices page.

## Certificates

MikroNet checks the console's HTTPS certificate. UniFi consoles ship with a self-signed
certificate, which fails that check, and the dialog has no option to accept one yet.

The preferred fix is to give the console a certificate your server trusts.

The alternative is `trustSelfSignedCert: true`, set through the API (`POST` / `PUT
/api/v1/unifi/config`; the OpenAPI spec at `/openapi/v1.json` has the details). It turns certificate
checks off completely for the UniFi connection, and the UI doesn't show that it is on: anyone on
the network path could then read the API key and the data. Use it only when the MikroNet server and
the console share a trusted management network.

## What you get

- **Devices**: adopted UniFi devices with model, firmware, status, uptime and IP address
- **Clients**: connected clients with host name, IP, MAC, signal and traffic, merged into the
  Clients page
- **Networks**: name, subnet, VLAN ID and purpose
- **Wi-Fi**: the configured SSIDs
