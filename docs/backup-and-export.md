# Backup and restore

**Settings → General → Backup** saves your configuration in one password-protected file. Use it to
restore an installation, or to move it to another server.

## What's in the file

| Included | Not included |
|---|---|
| Devices, with their connection and certificate settings | Collected data: metrics, traffic, clients, DNS, logs, incidents |
| Device passwords (only while sign-in is on, see below) | The UniFi integration |
| Sign-in (OIDC) settings | Modules, local domains, shared addresses, service names and other settings |
| Data retention periods | IDS rule overrides (`rules.json`) |
| Alert rules | MikroNet users, their passkeys and API keys |
| Alert channels: SMTP, webhook, Telegram, ntfy, Gotify and Pushover, with their secrets (only while sign-in is on) | |

If you sign in with MikroNet users, add one right after restoring on a new server: until then sign-in is off
there, and everyone who can open MikroNet is an administrator.

To keep the collected data as well, back up the database and the `dpkeys` volume, as described
under [Upgrading](installation.md#upgrading).

## Export

1. Click **Export** and choose a password of at least 12 characters.
2. The browser downloads `mikronet-settings-<date>.json`.

The file is encrypted with a key derived from that password (PBKDF2-HMAC-SHA256, AES-256-CBC
with an HMAC-SHA256 tag), so it opens on any MikroNet installation, and only with the password.
Without the password it can't be recovered. Keep both somewhere safe: while sign-in is on, the
file holds the passwords of all your devices.

If MikroNet can't decrypt a stored device password (for example after the `dpkeys` volume was
lost), the export leaves that password out and names the devices concerned.

## Passwords while sign-in is off

While [sign-in](authentication.md) is off, everyone who can reach MikroNet acts as an
administrator, so anyone on your network could export your device passwords. MikroNet therefore
leaves **device passwords and alert channel secrets** out of the export until you turn sign-in on.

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
   - adds devices and alert rules from the file and updates the ones that already exist (devices
     are matched by host, alert rules by the ID they had when exported); other devices and rules
     stay as they are;
   - replaces the sign-in, retention and alert channel settings with the file's.

A file exported without passwords keeps the passwords already stored here. Devices that are new
to this installation then have none: enter them on the Devices page. If such a file has another port
or weaker encryption for a device, or another SMTP server, MikroNet refuses it: a saved password is
never used with an address it wasn't entered for. Change those settings to match first.

While sign-in is off, importing a file that changes the sign-in settings also needs the
[setup code](authentication.md#the-setup-code) from the server log.

If the file would turn sign-in **off** on an installation where it is on, MikroNet stops and asks
first: **Import and turn sign-in off** opens MikroNet to everyone on your network. Note also that
the file's sign-in settings replace yours, so make sure its OIDC client also accepts this
installation's address (see [redirect URIs](authentication.md#1-register-mikronet-with-your-provider)).
