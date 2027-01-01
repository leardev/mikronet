# Backup and restore

**Settings → General → Backup** saves your configuration in one password-protected file. Use it to
restore an installation, or to move it to another server.

## What's in the file

Everything you can configure in MikroNet:

| Included | Matched on import by |
|---|---|
| **Devices**, with their connection and certificate settings and ignored sensors | Host |
| **Settings**: instance name, modules, update checks, local domains, DNS enrichment, data retention, monitoring thresholds, presence grace period, reports, threat feeds and address lists | Replaced |
| **Sign-in** (OIDC) settings | Replaced |
| **Alerts**: channels (SMTP, webhook, Telegram, ntfy, Gotify and Pushover), MikroNet's own address for links, and rules | Replaced; rules by ID |
| **UniFi** console, with its site and pinned certificate | Replaced |
| **Shared addresses** (load balancers, failover, clusters) | ID |
| **Latency and watchdog targets** | Host; host and type of check |
| **Security**: mutes, services marked as public and service names | ID; address and port |
| **Maintenance windows** that haven't ended | ID |
| **Clients** you named, gave an icon or chose for Who's home | MAC address |
| **Dashboards** of every user | User name |
| **Users** with their passkeys, and **API keys** (only while sign-in is on, see below) | ID or user name |

Passwords, tokens and other secrets (device passwords, alert channel secrets, the UniFi API key, the IPinfo
token and the abuse.ch key) are in the file only while sign-in is on, see below. User passwords and API keys are
in it only as hashes.

Not included:

- collected data: metrics, traffic, clients you changed nothing about, DNS, logs, incidents, reports;
- IDS rule overrides (`rules.json`) and everything set in the server's environment (`.env`);
- open sessions: everyone signs in again on a new server.

Client names and who a device belongs to are personal data, and the file has them whether sign-in is on or not.

To keep the collected data as well, back up the database and the `dpkeys` volume, as described
under [Upgrading](installation.md#upgrading).

## Export

1. Click **Export** and choose a password of at least 12 characters.
2. The browser downloads `mikronet-settings-<date>.json`.

The file is encrypted with a key derived from that password (PBKDF2-HMAC-SHA256, AES-256-CBC
with an HMAC-SHA256 tag), so it opens on any MikroNet installation, and only with the password.
Without the password it can't be recovered. Keep both somewhere safe: while sign-in is on, the
file holds the passwords of all your devices.

If MikroNet can't decrypt a stored device password or service key (for example after the `dpkeys` volume
was lost), the export leaves it out and names the devices and services concerned. Entries an
import would refuse are left out too, such as a UniFi address without `https://` that an earlier version saved.
MikroNet names them after the export and in the audit log.

## Passwords while sign-in is off

While [sign-in](authentication.md) is off, everyone who can reach MikroNet acts as an
administrator, so anyone on your network could export your device passwords. MikroNet therefore
leaves **passwords, tokens and other secrets, users and API keys** out of the export until you turn sign-in on.

If you really need a full backup without sign-in (say, to move a lab installation), start the
backend with the opt-in, in `.env`:

```bash
EXPORT_SECRETS_WITHOUT_SIGN_IN=true
```

then `docker compose up -d backend`. Turn it off again afterwards. Turning on sign-in is the better
fix.

## Import

1. Click **Import**, choose the file and enter its password.
2. MikroNet then:
   - replaces the settings with the file's;
   - adds devices, alert rules, users and the other entries from the file, and updates the ones that already
     exist (see the table above for how they are matched);
   - leaves entries that aren't in the file as they are.

If anything in the file isn't valid, MikroNet says what and changes nothing.

A file can have up to 32 MB. If MikroNet says it is too large, a reverse proxy in front of it probably allows
less: raise its limit (nginx: `client_max_body_size 32m`).

Files exported by earlier versions still work. They hold fewer settings; the ones they don't have stay as
they are. A file from a newer version is refused: update this installation first.

A file exported without passwords keeps the passwords and keys already stored here. Devices that are new
to this installation then have none: enter them on the Devices page. If such a file has another port
or weaker encryption for a device, another SMTP server or another UniFi console, MikroNet refuses it: a saved
password is never used with an address it wasn't entered for. Change those settings to match first.

### Users and API keys

- Users get back the password, role and **Can sign in** choice they had at the export. Where the password
  differs from the one here, the user's sessions end and passkeys that aren't in the file are removed.
- Users you deleted or disabled, passkeys you removed and API keys you **revoked** since the export work again.
  Delete, disable or revoke them once more after importing an old file, above all the passkeys of a lost device.
  The audit log names the accounts an import changed.
- Passkeys work only under the host name they were made for. On a server with another name, sign in with your
  password and add a new one.
- An import can't leave MikroNet without an enabled admin.

### Sign-in

While sign-in is off, importing a file that changes the sign-in settings or has users or API keys also needs the
[setup code](authentication.md#the-setup-code) from the server log.

If the file would turn sign-in **off** on an installation where it is on, MikroNet stops and asks
first: **Import and turn sign-in off** opens MikroNet to everyone on your network. Note also that
the file's sign-in settings replace yours, so make sure its OIDC client also accepts this
installation's address (see [redirect URIs](authentication.md#1-register-mikronet-with-your-provider)).
