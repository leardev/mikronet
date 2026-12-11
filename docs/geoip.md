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
3. Put it into `.env`:

   ```bash
   IPINFO_TOKEN=your-token
   ```

4. Restart the backend: `docker compose up -d backend`.

The backend downloads `ipinfo_lite.mmdb` (IPv4 and IPv6) a few seconds after it starts. The log
says:

```
Downloading IPinfo Lite MMDB from v6.ipinfo.io...
IPinfo Lite MMDB downloaded to /data/geoip/ipinfo_lite.mmdb
```

## Updates

The backend checks once a week and downloads a new copy when the stored file is 7 days old or
older. The file sits on the `geoip_data` volume, so restarts don't download it again. A failed
download leaves the current file in use.

## Without internet access

Download `ipinfo_lite.mmdb` yourself and copy it into the volume, then restart the backend:

```bash
docker compose cp ipinfo_lite.mmdb backend:/data/geoip/ipinfo_lite.mmdb
docker compose restart backend
```

Leave `IPINFO_TOKEN` empty; the backend then never downloads anything and uses the file as it is.
`GeoIp__MmdbPath` changes where it looks for the file.

## Privacy

- Lookups happen in the backend's memory; private addresses are never looked up.
- The only request to IPinfo is the weekly download, which carries your token over HTTPS. The token
  is never written to the log.

## Troubleshooting

| Log message | Meaning |
|---|---|
| `GeoIp:Token (IPINFO_TOKEN) not configured — skipping MMDB download` | No token set |
| `GeoIP database not found at '/data/geoip/ipinfo_lite.mmdb'` | Not downloaded yet, or the download failed |
| `Failed to download IPinfo Lite MMDB: … 403` | Wrong or revoked token |
| `MMDB database is 2.0 days old — next update in 5.0 days` | Everything is fine |
