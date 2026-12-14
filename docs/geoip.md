# GeoIP and ASN data (IPinfo)

MikroNet looks up the country and the network operator (ASN) of every public address your clients
connect to. It uses the free **IPinfo Lite** database, stored on the server, so no address ever
leaves your network for a lookup.

The data powers:

- the **Map** page (traffic per country);
- countries and operators on the Connections and Traffic pages;
- [traffic classification](traffic-classification.md): many applications are recognised by the
  operator that owns an address (`asDomains`, `asNameKeywords`).

Without it, MikroNet still works, but the map stays empty and fewer connections get an application
name.

## Set it up

1. Sign up for a free account at [ipinfo.io/signup](https://ipinfo.io/signup).
2. Copy your access token from the IPinfo dashboard.
3. Add the token in one of two ways:
   - **In the web UI** (admins): **Settings → Traffic → GeoIP**, paste the token and select
     **Save token**. It is stored encrypted in the database and never shown again. The download
     starts right away; no restart needed.
   - **In the server environment**: put it into `.env` and restart the backend
     (`docker compose up -d backend`):

     ```bash
     IPINFO_TOKEN=your-token
     ```

     A token set here wins over one saved in the web UI, and the GeoIP card only says where it is set.
     Use this when you manage configuration as code or don't want the token in the database.

The backend downloads `ipinfo_lite.mmdb` (IPv4 and IPv6) a few seconds after it starts, or after a
token is saved. The GeoIP card shows whether the database is loaded and why a download failed. The
log says:

```
Downloading IPinfo Lite MMDB from v6.ipinfo.io...
IPinfo Lite MMDB downloaded to /data/geoip/ipinfo_lite.mmdb
```

## Updates

The backend checks once a week and downloads a new copy when the stored file is 7 days old or
older. The file sits on the `geoip_data` volume, so restarts don't download it again. A failed
download leaves the current file in use and is tried again within an hour.

## Without internet access

Download `ipinfo_lite.mmdb` yourself and copy it into the volume, then restart the backend:

```bash
docker compose cp ipinfo_lite.mmdb backend:/data/geoip/ipinfo_lite.mmdb
docker compose restart backend
```

Set no token (neither `IPINFO_TOKEN` nor one in Settings); the backend then never downloads
anything and uses the file as it is.
`GeoIp__MmdbPath` changes where it looks for the file.

## Privacy

- Lookups happen in the backend's memory; private addresses are never looked up.
- The only request to IPinfo is the weekly download, which carries your token over HTTPS. The token
  is never written to the log.

## Troubleshooting

| Log message | Meaning |
|---|---|
| `No IPinfo token (IPINFO_TOKEN or Settings → Traffic) — skipping MMDB download` | No token set |
| `GeoIP database not found at '/data/geoip/ipinfo_lite.mmdb'` | Not downloaded yet, or the download failed |
| `Failed to download IPinfo Lite MMDB: … 403` | Wrong or revoked token |
| `MMDB database is 2.0 days old — next update in 5.0 days` | Everything is fine |
