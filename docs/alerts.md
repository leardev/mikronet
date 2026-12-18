# Alerts, problems and maintenance

## Problems

The **Problems** page lists everything that is wrong right now: devices that are down, device issues
(hardware, PoE, optics, port errors), VPN and routing peers that are down, silent latency and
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
  "text": "Plain-text message, ready to post into chat tools",
  "title": "Device offline: Core Router",
  "eventType": "DeviceOffline",
  "message": "Core Router stopped responding",
  "details": "Optional extra lines",
  "source": "MikroNet",
  "timestamp": "2026-12-11T09:30:00Z"
}
```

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
| Info | New client, firmware available | 3 (default) | 3 | -1 (quiet) |
| Recovered | Device online, a problem that is gone | 2 (low) | 2 | -1 (quiet) |

**MikroNet address for message links**: enter the address you open MikroNet at (for example
`https://mikronet.example.com`) under **MikroNet address**. ntfy, Gotify and Pushover messages then link to its
Problems page.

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
| Hardware & ports | Hardware health, PoE fault, optics out of range |
| VPN & routing | VPN peer down, routing peer down |
| Latency | High latency, latency timeout, internet down |
| Clients | New client |
| Watchdog | DNS changed, latency changed, unreachable, recovered |
| Security | IDS incident (with a minimum severity) |

Events that recover (hardware health, PoE, optics, VPN and routing peers, internet down) send a
second message when the problem is gone. **Monitoring Thresholds** on the same tab sets when
temperatures, optical RX power, port errors and link flaps count as a warning or critical, and
how long a WireGuard peer may go without a handshake before it counts as down.

### Delivery

Every alert is saved before it is sent. While a channel is unreachable, MikroNet keeps retrying for
24 hours, and an alert that arrives late says when the event happened. **Notification History**
shows what was delivered, what is still retrying and what failed.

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
