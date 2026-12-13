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

Channel passwords, the bot token and the webhook URL are stored encrypted and shown as `***`. They are part of the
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
