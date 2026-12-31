# Alerts, problems and maintenance

## Problems

The **Problems** page lists everything that is wrong right now: devices that are down, device issues
(hardware, PoE, optics, port errors, unstable or slower links), duplicate IP addresses and unknown
DHCP servers, VPN and routing peers that are down, silent latency and
watchdog targets, internet outages and, from the intrusion detection, security findings of severity
warning and above.

Effects are grouped under their cause, so one outage doesn't show up as twenty problems: a switch
behind a switch that is down, or a VPN peer during an internet outage. The grouping uses the
topology seen while the devices were online. MikroNet reports an internet outage when at least two
external latency targets are all silent.

## Alerts

Alerts are set up under **Settings → Alerts**, in two steps: configure the channels, then add rules
that use them.

### 1. Channels

Fill in the channels you want under **Channel Settings** and send yourself a message with **Test**.

**Email (SMTP)**

| Field | Notes |
|---|---|
| SMTP Host | Your mail server |
| Encryption | **STARTTLS** upgrades the connection after connecting (usually port 587), **TLS** encrypts from the start (usually port 465), **None** sends the mail and the password unencrypted: only for a relay on a trusted network |
| SMTP Port | Leave empty for the usual port of the encryption you chose |
| Username, Password | Leave empty for a relay that needs no login |
| From Address | The sender |
| Recipient (To) | Several addresses separated by commas or semicolons |

When you change the SMTP host, turn encryption off, or change the port of an unencrypted connection,
enter the password again: the saved one is only
sent to the server it was saved for.

**Telegram**

1. Create a bot with [@BotFather](https://t.me/BotFather) and copy its token into **Bot Token**.
2. Send your bot a message (or add it to a group), then open
   `https://api.telegram.org/bot<token>/getUpdates` and copy the `chat.id` into **Chat ID**.

**Webhook**

MikroNet sends a `POST` with a JSON body to the **Webhook URL**:

```json
{
  "text": "Plain-text message with the link, ready to post into chat tools",
  "title": "Device offline: Core Router",
  "eventType": "DeviceOffline",
  "message": "Core Router stopped responding",
  "details": "Optional extra lines",
  "source": "MikroNet",
  "url": "https://mikronet.example.com/problems?key=device%3A…&at=1765445400",
  "timestamp": "2026-12-11T09:30:00Z"
}
```

`url` links to the alert's details (see **MikroNet address for message links** below), and `text` ends with the
same link. Without an address, `url` is `null` and `text` has no link.

Any 2xx response counts as delivered. The `text` field means services that read only `text`
(Slack and Mattermost incoming webhooks, for example) work without adaptation. Put a secret into the
URL if the receiver needs one: MikroNet keeps the URL out of error messages and logs.

**ntfy**

[ntfy](https://ntfy.sh) delivers push notifications to its Android, iOS and web apps.

1. Pick a topic that is hard to guess (for example `mikronet-7f3k9q`) and subscribe to it in the ntfy app.
   On the public server, anyone who knows the topic can read the messages.
2. Enter it under **Topic**. Leave **Server URL** empty for the public server `https://ntfy.sh`, or
   enter your own server.
3. If your server requires sign-in, enter an **Access token** (`tk_…`) or a **Username** and **Password**.
   The token wins if you enter both.

**Gotify**

1. In your [Gotify](https://gotify.net) server, create an application under **Apps** and copy its token.
2. Enter the server's address under **Server URL** (for example `https://gotify.example.com`, with
   the path if Gotify runs under one) and the token under **Application token**.

**Pushover**

1. Copy your **User key** from the [Pushover](https://pushover.net) dashboard.
2. Create an application there and copy its API token into **Application token**.
3. Optionally enter a **Device** name to send to one device only; empty sends to all of them.
4. **Critical alerts** are sent with high priority. Choose **Emergency** to have Pushover repeat them
   every 5 minutes for up to an hour until someone acknowledges them; emergency alerts can break
   through quiet hours.

Each service gets a priority from the alert's severity:

| Severity | Examples | ntfy | Gotify | Pushover |
|---|---|---|---|---|
| Critical | Device offline, internet down, critical hardware health or IDS incident | 5 (urgent) | 8 | 1 (high), or 2 (emergency) if chosen |
| Warning | High CPU, high latency, VPN peer down | 4 (high) | 5 | 0 (normal) |
| Info | New client, firmware available, MikroNet update available | 3 (default) | 3 | -1 (quiet) |
| Recovered | Device online, a problem that is gone | 2 (low) | 2 | -1 (quiet) |

**MikroNet address for message links**: enter the address you open MikroNet at (for example
`https://mikronet.example.com`) under **MikroNet address**. Messages on every channel then link to the
alert's details there: an IDS alert to its incident on the Security page (with the peer, the client and the
flows), a problem such as a device or VPN peer that is down to that problem on the Problems page, a new
client or unusual upload to the client, high CPU or memory or a changed TLS certificate to the device, and a
changed watchdog answer or latency to that target's changes. Email adds a **Details** line, Telegram a link,
the webhook the `url` field and a **Details** line in `text`, and ntfy, Gotify and Pushover open the link
when the notification is tapped. Without an address, messages are sent without a link, and **Channel
Settings** shows a reminder while alert rules are on. Opening a link while signed out leads to the details
after signing in.

The server addresses must start with `http://` or `https://`. Use `http://` only on a trusted network:
messages and the token or password travel unencrypted. MikroNet doesn't follow redirects to these
servers, so enter the final address. When you change the ntfy or Gotify server, enter the topic,
token or password again: saved ones are only sent to the server they were saved for.

Channel passwords, tokens, the Pushover user key, the ntfy topic and the webhook URL are stored encrypted and shown as `***`. They are part of the
[settings backup](backup-and-export.md) when sign-in is on.

### 2. Rules

**Alert Rules → Add Rule** picks an event, a channel, and a cooldown (15 minutes by default) during
which the same rule doesn't fire again.

| Group | Events |
|---|---|
| Devices | Device offline / online, high CPU, high memory, TLS certificate changed, firmware available |
| Hardware & ports | Hardware health, PoE fault, optics out of range, interface errors, unstable link, slower link speed |
| VPN & routing | VPN peer down, routing peer down |
| Latency | High latency, latency timeout, internet down |
| Network | Duplicate IP address, unknown DHCP server |
| Clients | New client, unusual upload |
| Watchdog | DNS changed, latency changed, unreachable, recovered |
| Security | IDS incident (with a minimum severity) |
| MikroNet | MikroNet update available: once per release, while [update checks](settings.md#updates) are on |

Events that recover (hardware health, PoE, optics, interface errors, unstable and slower links, duplicate IP
addresses, unknown DHCP servers, VPN and routing peers, internet down) send a second message when
the problem is gone. **Monitoring Thresholds** on the same tab sets when
temperatures, optical RX power, port errors and link flaps count as a warning or critical, and
how long a WireGuard peer may go without a handshake before it counts as down.

### Network alerts

| Event | When it fires | Severity | Tune it |
|---|---|---|---|
| **Interface errors** (`InterfaceErrors`) | RX, TX and FCS/CRC errors on a physical port in the last hour reach the warning or critical value. Counters that restart (a reboot, a reset) are not counted as errors | Warning from 10, critical from 1,000 errors an hour | **Monitoring Thresholds → Errors per hour**; **Minimum severity** on the rule |
| **Unstable link** (`LinkFlap`) | A port's link went down too often in the last hour | Warning from 3, critical from 10 an hour | **Monitoring Thresholds → Link flaps per hour**; **Minimum severity** on the rule |
| **Slower link speed** (`LinkSpeedDrop`) | A port has run slower than its usual speed for 15 minutes, for example 100 Mbps instead of 1 Gbps: a bad cable or a renegotiated link. The usual speed is the one the port had most often in the last 7 days, once there is an hour of history. A PC whose network card slows down for Wake-on-LAN while it sleeps does this too: turn this rule off if your PCs do, and you keep the link flap alerts | Warning | Nothing to set. A port that now runs slower on purpose counts as usual once most of a week's readings have the new speed; a port that went down keeps its issue for up to 7 days |
| **Duplicate IP address** (`DuplicateIp`) | Two devices answer for the same IPv4 or IPv6 address: the router's ARP or neighbor table shows two MACs for it at once, or the address switches back to a MAC (or on to a third one) within 10 minutes. One switch is an address that moved, for example a new DHCP lease, and doesn't count. Virtual router addresses (VRRP, HSRP) and those listed as [shared addresses](settings.md#shared-addresses) are left out. It must last about a minute before it alerts. A Wi-Fi repeater in MAC-NAT mode or a router doing proxy ARP answers for the devices behind it and can look like a duplicate. At most 50 addresses get an issue of their own; more are summed up in one. After a restart, open issues are kept for 10 minutes until MikroNet has watched long enough to tell | Warning | **Settings → General → Shared addresses** for addresses that move on purpose. The issue clears once one device has answered alone for 10 minutes |
| **Unknown DHCP server** (`RogueDhcp`) | The router reports a DHCP server it doesn't know. RouterOS only watches for them on interfaces with a DHCP alert, so set one up: `/ip dhcp-server alert add interface=bridge valid-server=<MAC of your DHCP server>` (add the MAC of every legitimate server). IPv4 only: RouterOS doesn't detect unknown DHCPv6 servers or router advertisements. At most 10 unknown servers per interface get an issue of their own; more (for example a DHCP starvation tool answering from random MACs) are summed up in one | Critical, at once | `valid-server` and `alert-timeout` on the router |
| **Unusual upload** (`UploadAnomaly`) | A client uploaded at least 10× its usual amount in the last 60 minutes. Its usual amount is the median of its hours with traffic in the past week (not counting the last two hours), and it needs a day of such hours before it is judged. What visitors download from a [service marked as public](intrusion-detection.md#published-services) doesn't count, from the time it was marked; downloads from any other service do, because somebody could be taking data out through a port forward. Checked every 10 minutes, only while the **Traffic** module is on; a client alerts once per hour of unusual upload (after a restart it can alert again within that hour, unless the rule's cooldown holds it back). The hourly totals are kept no longer than the traffic (at most 8 days) and are deleted when the Traffic module is turned off | Warning | **Minimum upload in MB per hour** on the rule (default 1000 MB). Below 100 MB nothing is checked |

Duplicate IP addresses, unknown DHCP servers and slower links show up as issues of the router or
switch that saw them, and on the **Problems** page. The intrusion detection's *ARP conflict* rule
looks at the same tables for spoofing; the duplicate IP alert is for configuration mistakes and works
without the security module.

### Delivery

Every alert is saved before it is sent. While a channel is unreachable, MikroNet keeps retrying for
24 hours, and an alert that arrives late says when the event happened. **Notification History**
shows what was delivered, what is still retrying and what failed; each message links to its details
there, and so do the notifications inside MikroNet.

## Maintenance windows

Plan a maintenance window in the **Maintenance Windows** card under **Settings → Alerts**, or with
**Maintenance** on a device page,
before planned work. During the window, alerts about the affected devices stay quiet; the problems
are still recorded. A problem that is still there when the window ends sends its alert then, so
planned work can't hide something it broke.

Security alerts and certificate changes are never silenced.

## Latency targets and watchdog

MikroNet pings Google (8.8.8.8), Cloudflare (1.1.1.1) and Facebook continuously, from the MikroNet
server. Add or remove targets in the **Latency Targets** card under **Settings → Alerts**: an IPv4
or IPv6 address or a host name, with an optional name. A host name shows its site's icon, a public
IP address the icon of the network it belongs to (this needs the [GeoIP database](geoip.md)). The
server looks icons up through Google and DuckDuckGo; addresses and local names such as `nas.lan` are
never sent. Deleting a target deletes its latency history. Keep at least two external targets, or
MikroNet can't tell an internet outage from one silent host. The **Watchdog** page checks hosts and
DNS names on a schedule and records every change in their answers or reachability.
