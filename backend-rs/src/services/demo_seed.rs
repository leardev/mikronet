//! Demo data for E2E tests (SEED_DEMO_DATA=true). Port of DemoSeedService.

use chrono::{DateTime, Duration, Timelike, Utc};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use sqlx::PgPool;
use uuid::Uuid;

struct DemoDevice {
    id: Uuid,
    memory_total: i64,
}

#[allow(clippy::too_many_arguments)]
async fn insert_device(
    tx: &mut sqlx::PgConnection,
    name: &str,
    host: &str,
    device_type: &str,
    status: &str,
    model: &str,
    fw: &str,
    mac: &str,
    serial: Option<&str>,
    cpu: f64,
    mem_used: i64,
    mem_total: i64,
    uptime: i64,
    created: DateTime<Utc>,
    last_seen: DateTime<Utc>,
    lists: Option<(&str, &str)>,
) -> anyhow::Result<DemoDevice> {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","Model","FirmwareVersion","MacAddress",
           "SerialNumber","CpuUsage","MemoryUsed","MemoryTotal","UptimeSeconds","CreatedAt","LastSeenAt","LanInterfaceList","WanInterfaceList")
           VALUES ($1,$2,$3,8728,'admin','demo',$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)"#,
    )
    .bind(id)
    .bind(name)
    .bind(host)
    .bind(device_type)
    .bind(status)
    .bind(model)
    .bind(fw)
    .bind(mac)
    .bind(serial)
    .bind(cpu)
    .bind(mem_used)
    .bind(mem_total)
    .bind(uptime)
    .bind(created)
    .bind(last_seen)
    .bind(lists.map(|l| l.0))
    .bind(lists.map(|l| l.1))
    .execute(&mut *tx)
    .await?;
    Ok(DemoDevice { id, memory_total: mem_total })
}

async fn monitored_host(tx: &mut sqlx::PgConnection, label: &str, host: &str, order: i32) -> anyhow::Result<(Uuid, String)> {
    if let Some(r) = sqlx::query_as::<_, (Uuid, String)>(r#"SELECT "Id","Label" FROM "MonitoredHosts" WHERE "Host" = $1 LIMIT 1"#)
        .bind(host)
        .fetch_optional(&mut *tx)
        .await?
    {
        return Ok(r);
    }
    let id = Uuid::new_v4();
    sqlx::query(r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ($1,$2,$3,true,$4)"#)
        .bind(id)
        .bind(label)
        .bind(host)
        .bind(order)
        .execute(&mut *tx)
        .await?;
    Ok((id, label.to_string()))
}

pub async fn seed(db: &PgPool) -> anyhow::Result<()> {
    let has: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Devices") OR EXISTS(SELECT 1 FROM "Clients")"#).fetch_one(db).await?;
    if has {
        return Ok(());
    }
    let now = Utc::now();
    let mut rng = StdRng::seed_from_u64(42);
    let mut tx = db.begin().await?;

    // ── Devices ──
    let router = insert_device(
        &mut tx, "Main Router", "192.168.1.1", "RouterOsRouter", "Online", "RB4011iGS+", "7.16.2", "AA:BB:CC:00:11:22", Some("HFG10ABC1234"),
        12.5, 256_000_000, 1_073_741_824, 1_234_567, now - Duration::days(30), now, Some(("LAN", "WAN")),
    )
    .await?;
    let core = insert_device(
        &mut tx, "Core Switch", "192.168.1.2", "RouterOsSwitch", "Online", "CRS326-24G-2S+", "7.16.2", "AA:BB:CC:00:33:44", Some("HFG20DEF5678"),
        3.2, 64_000_000, 268_435_456, 2_345_678, now - Duration::days(30), now, None,
    )
    .await?;
    let office = insert_device(
        &mut tx, "Office Switch", "192.168.1.3", "RouterOsSwitch", "Offline", "CRS312-4C+8XG", "7.15.3", "AA:BB:CC:00:55:66", None,
        0.0, 0, 268_435_456, 0, now - Duration::days(20), now - Duration::minutes(45), None,
    )
    .await?;

    // ── WAN info ──
    sqlx::query(
        r#"INSERT INTO "WanInfos" ("Id","DeviceId","IpAddress","Gateway","Ipv6Address","Ipv6Gateway","Dns1","Dns2","IspName","Interface","UptimeSeconds","UpdatedAt")
           VALUES ($1,$2,'203.0.113.42','203.0.113.1','2001:db8:1234:5678::1','fe80::1','1.1.1.1','8.8.8.8','Demo ISP','ether1',1234567,$3)"#,
    )
    .bind(Uuid::new_v4())
    .bind(router.id)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    // ── Device metrics (2h, every 30s) ──
    for d in [&router, &core] {
        for i in 0..240 {
            sqlx::query(
                r#"INSERT INTO "DeviceMetrics" ("DeviceId","Timestamp","CpuUsage","MemoryUsed","TxBytes","RxBytes","TxRate","RxRate") VALUES ($1,$2,$3,$4,$5,$6,$7,$8)"#,
            )
            .bind(d.id)
            .bind(now - Duration::seconds(i * 30))
            .bind(rng.r#gen::<f64>() * 30.0)
            .bind((d.memory_total as f64 * (0.2 + rng.r#gen::<f64>() * 0.3)) as i64)
            .bind(rng.gen_range(100_000i64..5_000_000))
            .bind(rng.gen_range(500_000i64..20_000_000))
            .bind(rng.gen_range(10_000i64..500_000))
            .bind(rng.gen_range(50_000i64..2_000_000))
            .execute(&mut *tx)
            .await?;
        }
    }

    // ── Monitored hosts + latency ──
    let hosts = [
        monitored_host(&mut tx, "Google DNS", "8.8.8.8", 0).await?,
        monitored_host(&mut tx, "Cloudflare", "1.1.1.1", 1).await?,
        monitored_host(&mut tx, "Facebook", "facebook.com", 2).await?,
    ];
    for (id, label) in &hosts {
        let base = match label.as_str() {
            "Google DNS" => 12.0,
            "Cloudflare" => 8.0,
            _ => 25.0,
        };
        for i in 0..240 {
            sqlx::query(r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout") VALUES ($1,$2,$3,$4)"#)
                .bind(id)
                .bind(now - Duration::seconds(i * 30))
                .bind(base + rng.r#gen::<f64>() * 10.0 - 2.0)
                .bind(rng.gen_range(0..100) < 2)
                .execute(&mut *tx)
                .await?;
        }
    }

    // ── Clients ──
    #[rustfmt::skip]
    let defs: [(&str, &str, &str, &str, bool, &str, Option<&str>, Option<i32>); 12] = [
        ("Gaming PC", "DE:AD:BE:EF:00:01", "192.168.1.100", "desktop", true, "Intel Corporate", None, None),
        ("iPhone 15 Pro", "DE:AD:BE:EF:00:02", "192.168.1.101", "phone", false, "Apple, Inc.", Some("wifi6"), Some(36)),
        ("MacBook Pro", "DE:AD:BE:EF:00:03", "192.168.1.102", "laptop", false, "Apple, Inc.", Some("wifi6e"), Some(149)),
        ("Samsung TV", "DE:AD:BE:EF:00:04", "192.168.1.103", "tv", true, "Samsung Electronics", None, None),
        ("iPad Air", "DE:AD:BE:EF:00:05", "192.168.1.104", "tablet", false, "Apple, Inc.", Some("wifi6"), Some(6)),
        ("Work Laptop", "DE:AD:BE:EF:00:06", "192.168.1.105", "laptop", true, "Dell Inc.", None, None),
        ("Ring Doorbell", "DE:AD:BE:EF:00:07", "192.168.1.106", "camera", false, "Amazon Technologies", Some("wifi4"), Some(1)),
        ("Sonos Speaker", "DE:AD:BE:EF:00:08", "192.168.1.107", "speaker", false, "Sonos, Inc.", Some("wifi5"), Some(44)),
        ("HP Printer", "DE:AD:BE:EF:00:09", "192.168.1.108", "printer", true, "HP Inc.", None, None),
        ("PS5", "DE:AD:BE:EF:00:0A", "192.168.1.109", "console", true, "Sony Interactive Entertainment", None, None),
        ("NAS Server", "DE:AD:BE:EF:00:0B", "192.168.1.110", "server", true, "Synology Incorporated", None, None),
        ("Pixel 8", "DE:AD:BE:EF:00:0C", "192.168.1.111", "phone", false, "Google, Inc.", Some("wifi6e"), Some(6)),
    ];
    struct C {
        id: i64,
        mac: &'static str,
        ip: &'static str,
        ipv6: Option<String>,
        hostname: String,
        iface: &'static str,
        wired: bool,
        channel: Option<i32>,
    }
    let mut clients: Vec<C> = vec![];
    for (name, mac, ip, icon, wired, vendor, wifi, channel) in defs {
        let ipv6 = wired.then(|| format!("fd00::1:{}", ip.rsplit('.').next().unwrap_or("")));
        let hostname = name.to_lowercase().replace(' ', "-");
        let iface = if wired { "ether2" } else { "wlan1" };
        let speed = if wired {
            1000
        } else {
            match wifi {
                Some("wifi6e") => 2400,
                Some("wifi6") => 1200,
                Some("wifi5") => 866,
                _ => 300,
            }
        };
        let rssi = (!wired).then(|| rng.gen_range(-75..-30));
        let signal = (!wired).then(|| rng.gen_range(-70..-25));
        let id: i64 = sqlx::query_scalar(
            r#"INSERT INTO "Clients" ("MacAddress","IpAddress","Ipv6Address","Hostname","DisplayName","Icon","MacVendor","Source","Interface","IsWired",
               "WifiTechnology","WifiChannel","LinkSpeedMbps","Rssi","Signal","IsConnected","TxBytes","RxBytes","TxRate","RxRate","PrevTxBytes","PrevRxBytes",
               "FirstSeenAt","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,'Mikrotik',$8,$9,$10,$11,$12,$13,$14,true,$15,$16,$17,$18,0,0,$19,$20) RETURNING "Id""#,
        )
        .bind(mac)
        .bind(ip)
        .bind(&ipv6)
        .bind(&hostname)
        .bind(name)
        .bind(icon)
        .bind(vendor)
        .bind(iface)
        .bind(wired)
        .bind(wifi)
        .bind(channel)
        .bind(speed)
        .bind(rssi)
        .bind(signal)
        .bind(rng.gen_range(10_000_000i64..500_000_000))
        .bind(rng.gen_range(50_000_000i64..2_000_000_000))
        .bind(rng.gen_range(1000i64..500_000))
        .bind(rng.gen_range(5000i64..2_000_000))
        .bind(now - Duration::days(rng.gen_range(1..30)))
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        clients.push(C { id, mac, ip, ipv6, hostname, iface, wired, channel });
    }

    // ── ARP entries (wired clients on their physical switch) ──
    let assignment = |mac: &str| -> Option<(Uuid, &'static str)> {
        Some(match mac {
            "DE:AD:BE:EF:00:01" => (core.id, "ether3"),
            "DE:AD:BE:EF:00:04" => (core.id, "ether5"),
            "DE:AD:BE:EF:00:06" => (office.id, "ether2"),
            "DE:AD:BE:EF:00:09" => (core.id, "ether8"),
            "DE:AD:BE:EF:00:0A" => (core.id, "ether4"),
            "DE:AD:BE:EF:00:0B" => (core.id, "ether6"),
            _ => return None,
        })
    };
    for c in &clients {
        let (dev, iface) = assignment(c.mac).unwrap_or((router.id, c.iface));
        sqlx::query(
            r#"INSERT INTO "ArpEntries" ("DeviceId","IpAddress","MacAddress","Ipv6Address","Interface","Hostname","IsComplete","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,true,$7)"#,
        )
        .bind(dev)
        .bind(c.ip)
        .bind(c.mac)
        .bind(&c.ipv6)
        .bind(iface)
        .bind(&c.hostname)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }

    // ── Client sessions (2-4 per client) ──
    for c in &clients {
        let count = rng.gen_range(2..5);
        let base = now - Duration::days(7);
        for i in 0..count {
            let conn = base + Duration::hours(rng.gen_range(0..168));
            let dur = rng.gen_range(1..48);
            sqlx::query(
                r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes","IpAddress","Interface","Signal","WifiChannel")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)"#,
            )
            .bind(c.id)
            .bind(conn)
            .bind((i < count - 1).then(|| conn + Duration::hours(dur)))
            .bind(rng.gen_range(1_000_000i64..100_000_000))
            .bind(rng.gen_range(5_000_000i64..500_000_000))
            .bind(c.ip)
            .bind(c.iface)
            .bind((!c.wired).then(|| rng.gen_range(-70..-30)))
            .bind(c.channel)
            .execute(&mut *tx)
            .await?;
        }
    }

    // ── Traffic entries (last 4h) ──
    #[rustfmt::skip]
    let apps: [(&str, &str, i32, Option<&str>, Option<&str>, Option<&str>); 15] = [
        ("HTTPS", "TCP", 443, Some("www.google.com"), Some("AS15169 Google LLC"), Some("US")),
        ("HTTPS", "TCP", 443, Some("www.youtube.com"), Some("AS15169 Google LLC"), Some("US")),
        ("HTTPS", "TCP", 443, Some("www.netflix.com"), Some("AS2906 Netflix Inc"), Some("US")),
        ("DNS", "UDP", 53, None, None, None),
        ("HTTP", "TCP", 80, Some("example.com"), Some("AS13335 Cloudflare"), Some("US")),
        ("Steam", "TCP", 27015, Some("steampowered.com"), Some("AS32590 Valve Corporation"), Some("US")),
        ("Discord", "UDP", 50000, Some("discord.gg"), Some("AS13335 Cloudflare"), Some("US")),
        ("Teamspeak", "UDP", 9987, Some("ts3.example.com"), None, Some("DE")),
        ("HTTPS", "TCP", 443, Some("www.twitch.tv"), Some("AS46489 Twitch Interactive"), Some("US")),
        ("HTTPS", "TCP", 443, Some("github.com"), Some("AS36459 GitHub Inc"), Some("US")),
        ("HTTPS", "TCP", 443, Some("facebook.com"), Some("AS32934 Facebook Inc"), Some("US")),
        ("Battle.net", "TCP", 1119, Some("blizzard.com"), Some("AS57976 Blizzard Entertainment"), Some("US")),
        ("HTTPS", "TCP", 443, Some("reddit.com"), Some("AS54113 Fastly Inc"), Some("US")),
        ("HTTPS", "TCP", 443, Some("amazon.de"), Some("AS16509 Amazon.com Inc"), Some("DE")),
        ("HTTPS", "TCP", 443, Some("outlook.office365.com"), Some("AS8075 Microsoft Corporation"), Some("NL")),
    ];
    for i in 0..480 {
        let (app, proto, port, domain, asn, country) = apps[rng.gen_range(0..apps.len())];
        let c = &clients[rng.gen_range(0..clients.len())];
        let dst = format!("{}.{}.{}.{}", rng.gen_range(1..255), rng.gen_range(0..255), rng.gen_range(0..255), rng.gen_range(1..255));
        sqlx::query(
            r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationIp",
               "DestinationDomain","DestinationAsn","DestinationCountry") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)"#,
        )
        .bind(router.id)
        .bind(now - Duration::seconds(i * 30))
        .bind(app)
        .bind(proto)
        .bind(port)
        .bind(rng.gen_range(1000i64..2_000_000))
        .bind(rng.gen_range(5000i64..10_000_000))
        .bind(c.ip)
        .bind(dst)
        .bind(domain)
        .bind(asn)
        .bind(country)
        .execute(&mut *tx)
        .await?;
    }

    // ── Geo traffic summaries ──
    let countries = [
        ("US", "United States"), ("DE", "Germany"), ("NL", "Netherlands"), ("GB", "United Kingdom"), ("FR", "France"),
        ("JP", "Japan"), ("AU", "Australia"), ("CA", "Canada"), ("BR", "Brazil"), ("SE", "Sweden"),
    ];
    for hour in 0..4 {
        let t = now - Duration::hours(hour);
        let bucket = t.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(t);
        for (code, name) in countries {
            let w = match code {
                "US" => 10.0,
                "DE" => 5.0,
                _ => 1.0,
            };
            sqlx::query(
                r#"INSERT INTO "GeoTrafficSummaries" ("BucketTime","CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount") VALUES ($1,$2,$3,$4,$5,$6)"#,
            )
            .bind(bucket)
            .bind(code)
            .bind(name)
            .bind((rng.gen_range(100_000..5_000_000) as f64 * w) as i64)
            .bind((rng.gen_range(500_000..20_000_000) as f64 * w) as i64)
            .bind((rng.gen_range(10..200) as f64 * w) as i64)
            .execute(&mut *tx)
            .await?;
        }
    }

    // ── Topology links ──
    let links = [
        (router.id, "sfp-sfpplus1", Some(core.id), "Core Switch", "192.168.1.2", "sfp-sfpplus1", "MikroTik"),
        (core.id, "ether24", Some(office.id), "Office Switch", "192.168.1.3", "ether1", "MikroTik"),
        (router.id, "ether5", None, "Living Room AP", "192.168.1.10", "ether0", "MikroTik cAP ac"),
        (core.id, "ether12", None, "Office AP", "192.168.1.11", "ether0", "MikroTik wAP ac"),
    ];
    for (dev, local, remote, ident, ip, riface, platform) in links {
        sqlx::query(
            r#"INSERT INTO "TopologyLinks" ("DeviceId","LocalInterface","RemoteDeviceId","RemoteIdentity","RemoteIp","RemoteInterface","RemotePlatform","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8)"#,
        )
        .bind(dev)
        .bind(local)
        .bind(remote)
        .bind(ident)
        .bind(ip)
        .bind(riface)
        .bind(platform)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    let (d, c, t, g): (i64, i64, i64, i64) = sqlx::query_as(
        r#"SELECT (SELECT COUNT(*) FROM "Devices"), (SELECT COUNT(*) FROM "Clients"), (SELECT COUNT(*) FROM "TrafficEntries"), (SELECT COUNT(*) FROM "GeoTrafficSummaries")"#,
    )
    .fetch_one(db)
    .await?;
    tracing::info!("[DemoSeed] Inserted {d} devices, {c} clients, {t} traffic entries, {g} geo summaries");
    Ok(())
}

/// Background reclassification of traffic rows still labelled "PROTO/port" (Program.cs startup task).
pub async fn reclassify_traffic(db: &PgPool) -> anyhow::Result<u64> {
    let combos: Vec<(String, i32)> = sqlx::query_as(
        r#"SELECT DISTINCT "Protocol", "Port" FROM "TrafficEntries" WHERE "Port" IS NOT NULL AND "Application" = "Protocol" || '/' || "Port"::text"#,
    )
    .fetch_all(db)
    .await?;
    let mut updated = 0;
    for (proto, port) in combos {
        let old = format!("{proto}/{port}");
        let new = crate::services::classifier::classify(&proto, Some(port), None, None, None, false, None);
        if new != old {
            updated += sqlx::query(r#"UPDATE "TrafficEntries" SET "Application" = $2 WHERE "Application" = $1"#)
                .bind(&old)
                .bind(&new)
                .execute(db)
                .await?
                .rows_affected();
        }
    }
    Ok(updated)
}
