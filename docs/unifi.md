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
| **API Host** | The console's `https://` base URL, e.g. `https://192.168.1.1` (no path). Plain `http://` isn't accepted: the API key goes with every request |
| **API Key** | The key from step 1 |
| **Certificate** | **Signed by a trusted CA**, or **Self-signed** (see below) |
| **Site** | Click **Fetch** to load the sites, then pick one |

MikroNet stores the API key encrypted and polls UniFi every 60 seconds. The connection status
(connected, disconnected, error, certificate changed) shows on the Devices page.

## Certificates

UniFi consoles ship with a self-signed certificate. Choose how MikroNet trusts it:

- **Signed by a trusted CA**: the certificate must chain to a CA the MikroNet server trusts and
  name the API host. Use this when you gave the console a proper certificate.
- **Self-signed**: MikroNet pins the console's certificate, the same way it does for RouterOS.
  When you click **Fetch**, the dialog shows the SHA-256 fingerprint of the certificate the console
  presented. Compare it with the certificate on the console, then save: MikroNet accepts only that
  certificate from then on. If you save without fetching, the first connection pins the
  certificate it sees.

If the console later presents a different certificate, MikroNet can't poll it and the status
shows **Certificate changed**. That happens after you renew the console's certificate, and also
when someone intercepts the connection. After a renewal:

1. Open **Edit UniFi Controller** and click **Forget pinned certificate**.
2. Click **Fetch**. MikroNet shows the console's new fingerprint, but doesn't send the saved API key
   yet.
3. Compare the fingerprint with the certificate on the console. If it matches, click **Fetch**
   again to trust it and load the sites, then save.

The same check applies when you turn pinning on, unless you enter the API key again. Pointing MikroNet
at another console always needs the API key: the saved one is only sent to the console it was saved for.

## What you get

- **Devices**: adopted UniFi devices with model, firmware, status, uptime and IP address
- **Clients**: connected clients with host name, IP, MAC, signal and traffic, merged into the
  Clients page
- **Networks**: name, subnet, VLAN ID and purpose
- **Wi-Fi**: the configured SSIDs
