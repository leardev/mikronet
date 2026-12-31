# Device types and Who's home

## Device types

Every client gets a device type, shown as its icon on the Clients page, in client lists elsewhere, on the
Topology page and in the client exports. The icon's tooltip (and what screen readers hear) names the type.

- **Automatic**: MikroNet guesses the type from the client's hostname, MAC vendor, DHCP vendor class and
  whether it uses a private (randomized) MAC address. The rules are in
  [`backend-rs/data/device-types.json`](../backend-rs/data/device-types.json): tried in order, the first
  match wins. A private MAC with nothing else known counts as a phone, because iOS and Android use private
  addresses by default.
- **Picked by an admin**: open a client, choose a type under **Device type** and save. The admin's choice
  always wins. Choose **Automatic** to go back to the guess.

To improve the guesses, add or reorder rules in `device-types.json` (case-insensitive regular expressions on
`hostname`, `vendor`, `dhcp` and `mac`, plus `notHostname` and `randomizedMac`). The router's own client row is
a router by its vendor, by a hostname with "router" or "gateway" in it, or by the placeholder MAC (`02:FF:…`)
MikroNet uses for a router without one. Each `type` must be one of the types
listed by `GET /api/v1/clients/icons`.

## Who's home

**Who's home** (under Clients in the navigation) shows whether the people in your household are at home,
based on their devices, usually phones, and when they were home in the last 24 hours or 7 days. Point at the
timeline (or tap it) to see the time there and when that stay or absence began and ended. The **History** tab
lists every arrival and departure.

### Choosing devices

Nothing is tracked until an admin opts a device in:

1. Open the device under **Clients**.
2. Turn on **Show this device on Who's home** and, optionally, enter the **Person** it belongs to (for
   example "Alex"). Devices with the same person are shown together; a device without a person is shown under
   its own name.
3. Save.

Turning it off removes the device from the page (and clears its person). Who turned presence on or off is
recorded in the audit log.

> Tracking when someone is at home is sensitive. Only opt devices in with their owner's consent.

### Who can see it

Admins choose the devices and the grace period. Viewers can open the page: it shows only what they can
already see on the Clients page (each client's connection history), grouped by person or listed by arrival.

### How "home" is decided

- A device is **home** while it's connected, and for a grace period after it was last seen (10 minutes by
  default). Phones drop off Wi-Fi while they sleep; the grace period keeps that from looking like leaving.
  Admins change it on the page (**Away after … min**, 1 to 240 minutes). The settings backup doesn't include it.
- "Away" can show a little later than the grace period: the poller first has to miss a device on a few
  checks before it marks it as disconnected.
- A person is home when any of their devices is.
- The timeline comes from the client sessions MikroNet already records (sessions shorter apart than the grace
  period are joined). Nothing extra is stored, so the history follows the **client sessions** retention under
  Settings.
- IPv4 and IPv6 clients are both covered: presence follows the client (its MAC), not an address.

### History

The **History** tab lists when each device arrived, when it left and how long it stayed, latest arrival first,
for the last 24 hours, 7 days or 30 days.

- **Chosen devices** shows the devices on Who's home. **All devices** shows every client MikroNet knows, also
  those nobody chose; viewers can already see each client's sessions on the Clients page.
- Search by device name, hostname, person or MAC address. A device opens its sessions under Clients.
- It uses the same grace period as the timeline: sessions closer together than that are one stay. An arrival
  before the chosen range is shown with its real time.
- It reaches back as far as the **client sessions** retention (30 days by default, counted from the end of a
  session, so a device that is always on keeps its real arrival).

The API is `GET /api/v1/presence/stays`.

### Phones and private Wi-Fi addresses

iOS and Android use a private (randomized) Wi-Fi address per network, and may rotate it. A rotated address
appears as a new client, so presence would stop. For each tracked phone, set the home network's Wi-Fi to use a
fixed address:

- **iPhone**: Settings → Wi-Fi → (i) next to the network → Private Wi-Fi Address → Off (or Fixed).
- **Android**: Settings → Network → Wi-Fi → the network → Privacy → Use device MAC.

The client panel shows a reminder when a tracked device uses a private address.
