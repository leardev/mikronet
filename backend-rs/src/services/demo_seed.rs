//! Demo data for E2E tests (SEED_DEMO_DATA=true). Port of DemoSeedService.

use anyhow::Context;
use chrono::{DateTime, Duration, Timelike, Utc};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};
use sqlx::PgPool;
use uuid::Uuid;

use crate::ids::services::PortForward;

/// The seeded UniFi console. Nothing is behind it, and in demo mode it is never contacted: on a real network
/// the name could belong to an actual console.
pub const DEMO_UNIFI_HOST: &str = "https://unifi.home.arpa";

/// Stored as the password of seeded devices (re-encrypted at startup like any legacy value).
pub const DEMO_PASSWORD: &str = "demo";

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

/// A UniFi console with its access points and switch, as a poll of it would leave them: the wireless clients
/// are reported by both the router and UniFi, which knows their access point. Demo mode never polls it.
async fn seed_unifi(tx: &mut sqlx::PgConnection, core: Uuid, wireless: &[(&str, &str, &str)], now: DateTime<Utc>) -> anyhow::Result<()> {
    let console = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","PollingIntervalSeconds","ConnectionStatus","CreatedAt","LastPolledAt")
           VALUES ($1,$2,'','default',true,60,'Connected',$3,$4)"#,
    )
    .bind(console)
    .bind(DEMO_UNIFI_HOST)
    .bind(now - Duration::days(30))
    .bind(now)
    .execute(&mut *tx)
    .await?;

    #[rustfmt::skip]
    let devices = [
        ("Hallway AP", "F4:E2:C6:10:00:01", "192.168.1.20", "U6-Pro", "6.6.77", "AP", "ether14", 12),
        ("Upstairs AP", "F4:E2:C6:10:00:02", "192.168.1.21", "U7-Pro", "7.0.66", "AP", "ether15", 12),
        ("Garden AP", "F4:E2:C6:10:00:03", "192.168.1.22", "U6-Mesh", "6.6.77", "AP", "ether16", 3),
        ("PoE Switch", "F4:E2:C6:10:00:04", "192.168.1.23", "USW-Lite-8-PoE", "7.1.26", "Switch", "ether17", 30),
    ];
    for (i, (name, mac, ip, model, firmware, kind, port, days)) in devices.into_iter().enumerate() {
        sqlx::query(
            r#"INSERT INTO "UnifiDevices" ("UnifiConfigId","UnifiDeviceId","Name","Mac","Model","FirmwareVersion","Status","Ip","UptimeSeconds","DeviceType","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,'ONLINE',$7,$8,$9,$10)"#,
        )
        .bind(console)
        .bind(format!("demo-device-{i}"))
        .bind(name)
        .bind(mac)
        .bind(model)
        .bind(firmware)
        .bind(ip)
        .bind(days * 86_400 + 4_321)
        .bind(kind)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        // Where the topology finds them: on a port of the core switch
        sqlx::query(r#"INSERT INTO "ArpEntries" ("DeviceId","IpAddress","MacAddress","Interface","IsComplete","LastSeenAt") VALUES ($1,$2,$3,$4,true,$5)"#)
            .bind(core)
            .bind(ip)
            .bind(mac)
            .bind(port)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }

    for (i, (mac, ip, hostname)) in wireless.iter().enumerate() {
        let ap = devices[i % 3].1;
        sqlx::query(r#"UPDATE "Clients" SET "Source" = 'Multiple', "UplinkDeviceMac" = $2 WHERE "MacAddress" = $1"#)
            .bind(mac)
            .bind(ap)
            .execute(&mut *tx)
            .await?;
        sqlx::query(r#"INSERT INTO "UnifiClients" ("UnifiConfigId","Hostname","Ip","Mac","IsWired","LastSeenAt") VALUES ($1,$2,$3,$4,false,$5)"#)
            .bind(console)
            .bind(hostname)
            .bind(ip)
            .bind(mac)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }

    for (name, vlan, dhcp) in [("Default", None, true), ("IoT", Some(20), true), ("Guest", Some(30), true), ("Management", Some(99), false)] {
        sqlx::query(r#"INSERT INTO "UnifiNetworks" ("UnifiConfigId","Name","VlanId","Purpose","DhcpEnabled","LastUpdatedAt") VALUES ($1,$2,$3,'UNMANAGED',$4,$5)"#)
            .bind(console)
            .bind(name)
            .bind(vlan)
            .bind(dhcp)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }

    #[rustfmt::skip]
    let broadcasts = [
        ("Home", "WPA2_WPA3", "2.4,5,6", false, false),
        ("Home-IoT", "WPA2", "2.4", true, false),
        ("Guest", "WPA2", "2.4,5", false, true),
    ];
    for (i, (name, security, bands, hidden, isolated)) in broadcasts.into_iter().enumerate() {
        sqlx::query(
            r#"INSERT INTO "UnifiWifiBroadcasts" ("UnifiConfigId","BroadcastId","Name","Enabled","HideName","SecurityType","WifiType","BroadcastingFrequencies",
                 "ClientIsolationEnabled","BroadcastingDeviceFilterType","LastUpdatedAt") VALUES ($1,$2,$3,true,$4,$5,'STANDARD',$6,$7,'ALL',$8)"#,
        )
        .bind(console)
        .bind(format!("demo-wifi-{i}"))
        .bind(name)
        .bind(hidden)
        .bind(security)
        .bind(bands)
        .bind(isolated)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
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
            .bind(rng.random::<f64>() * 30.0)
            .bind((d.memory_total as f64 * (0.2 + rng.random::<f64>() * 0.3)) as i64)
            .bind(rng.random_range(100_000i64..5_000_000))
            .bind(rng.random_range(500_000i64..20_000_000))
            .bind(rng.random_range(10_000i64..500_000))
            .bind(rng.random_range(50_000i64..2_000_000))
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
                .bind(base + rng.random::<f64>() * 10.0 - 2.0)
                .bind(rng.random_range(0..100) < 2)
                .execute(&mut *tx)
                .await?;
        }
    }

    // ── Clients ──
    #[rustfmt::skip]
    let defs: [(&str, &str, &str, bool, &str, Option<&str>, Option<i32>); 12] = [
        ("Gaming PC", "DE:AD:BE:EF:00:01", "192.168.1.100", true, "Intel Corporate", None, None),
        ("iPhone 15 Pro", "DE:AD:BE:EF:00:02", "192.168.1.101", false, "Apple, Inc.", Some("wifi6"), Some(36)),
        ("MacBook Pro", "DE:AD:BE:EF:00:03", "192.168.1.102", false, "Apple, Inc.", Some("wifi6e"), Some(149)),
        ("Samsung TV", "DE:AD:BE:EF:00:04", "192.168.1.103", true, "Samsung Electronics", None, None),
        ("iPad Air", "DE:AD:BE:EF:00:05", "192.168.1.104", false, "Apple, Inc.", Some("wifi6"), Some(6)),
        ("Work Laptop", "DE:AD:BE:EF:00:06", "192.168.1.105", true, "Dell Inc.", None, None),
        ("Ring Doorbell", "DE:AD:BE:EF:00:07", "192.168.1.106", false, "Amazon Technologies", Some("wifi4"), Some(1)),
        ("Sonos Speaker", "DE:AD:BE:EF:00:08", "192.168.1.107", false, "Sonos, Inc.", Some("wifi5"), Some(44)),
        ("HP Printer", "DE:AD:BE:EF:00:09", "192.168.1.108", true, "HP Inc.", None, None),
        ("PS5", "DE:AD:BE:EF:00:0A", "192.168.1.109", true, "Sony Interactive Entertainment", None, None),
        ("NAS Server", "DE:AD:BE:EF:00:0B", "192.168.1.110", true, "Synology Incorporated", None, None),
        ("Pixel 8", "DE:AD:BE:EF:00:0C", "192.168.1.111", false, "Google, Inc.", Some("wifi6e"), Some(6)),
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
    for (name, mac, ip, wired, vendor, wifi, channel) in defs {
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
        let rssi = (!wired).then(|| rng.random_range(-75..-30));
        let signal = (!wired).then(|| rng.random_range(-70..-25));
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
        // Automatic: the demo shows the types data/device-types.json gives
        .bind(crate::services::device_types::AUTOMATIC)
        .bind(vendor)
        .bind(iface)
        .bind(wired)
        .bind(wifi)
        .bind(channel)
        .bind(speed)
        .bind(rssi)
        .bind(signal)
        .bind(rng.random_range(10_000_000i64..500_000_000))
        .bind(rng.random_range(50_000_000i64..2_000_000_000))
        .bind(rng.random_range(1000i64..500_000))
        .bind(rng.random_range(5000i64..2_000_000))
        .bind(now - Duration::days(rng.random_range(1..30)))
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        clients.push(C { id, mac, ip, ipv6, hostname, iface, wired, channel });
    }

    // ── Who's home: two devices opted in (Pixel 8 stays off, the e2e tests turn it on themselves) ──
    for (mac, person) in [("DE:AD:BE:EF:00:02", "Alex"), ("DE:AD:BE:EF:00:05", "Sam")] {
        sqlx::query(r#"UPDATE "Clients" SET "TrackPresence" = true, "Person" = $2 WHERE "MacAddress" = $1"#)
            .bind(mac)
            .bind(person)
            .execute(&mut *tx)
            .await?;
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

    let wireless: Vec<(&str, &str, &str)> = clients.iter().filter(|c| !c.wired).map(|c| (c.mac, c.ip, c.hostname.as_str())).collect();
    seed_unifi(&mut tx, core.id, &wireless, now).await?;

    // ── Client sessions (2-4 per client) ──
    for c in &clients {
        let count = rng.random_range(2..5);
        let base = now - Duration::days(7);
        for i in 0..count {
            let conn = base + Duration::hours(rng.random_range(0..168));
            let dur = rng.random_range(1..48);
            sqlx::query(
                r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes","IpAddress","Interface","Signal","WifiChannel")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)"#,
            )
            .bind(c.id)
            .bind(conn)
            .bind((i < count - 1).then(|| conn + Duration::hours(dur)))
            .bind(rng.random_range(1_000_000i64..100_000_000))
            .bind(rng.random_range(5_000_000i64..500_000_000))
            .bind(c.ip)
            .bind(c.iface)
            .bind((!c.wired).then(|| rng.random_range(-70..-30)))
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
        let (app, proto, port, domain, asn, country) = apps[rng.random_range(0..apps.len())];
        let c = &clients[rng.random_range(0..clients.len())];
        let dst = format!("{}.{}.{}.{}", rng.random_range(1..255), rng.random_range(0..255), rng.random_range(0..255), rng.random_range(1..255));
        sqlx::query(
            r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationIp",
               "DestinationDomain","DestinationAsn","DestinationCountry") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)"#,
        )
        .bind(router.id)
        .bind(now - Duration::seconds(i * 30))
        .bind(app)
        .bind(proto)
        .bind(port)
        .bind(rng.random_range(1000i64..2_000_000))
        .bind(rng.random_range(5000i64..10_000_000))
        .bind(c.ip)
        .bind(dst)
        .bind(domain)
        .bind(asn)
        .bind(country)
        .execute(&mut *tx)
        .await?;
    }
    // Visitors of a web server on the NAS
    let nas = &clients[10];
    for i in 0..60 {
        let (ip, domain, asn, country) = DEMO_VISITORS[i % DEMO_VISITORS.len()];
        sqlx::query(
            r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","SourceMac",
               "DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","IsInbound") VALUES ($1,$2,'HTTPS','TCP',443,$3,$4,$5,$6,$7,$8,$9,$10,true)"#,
        )
        .bind(router.id)
        .bind(now - Duration::minutes(i as i64 * 4))
        .bind(rng.random_range(50_000i64..2_000_000))
        .bind(rng.random_range(1000i64..100_000))
        .bind(nas.ip)
        .bind(nas.mac)
        .bind(ip)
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
            .bind((rng.random_range(100_000..5_000_000) as f64 * w) as i64)
            .bind((rng.random_range(500_000..20_000_000) as f64 * w) as i64)
            .bind((rng.random_range(10..200) as f64 * w) as i64)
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
    // ── DNS queries (the router's syslog feed) ──
    #[rustfmt::skip]
    let domains: [(&str, &[&str]); 12] = [
        ("www.netflix.com", &["A", "AAAA", "HTTPS"]),
        ("api.spotify.com", &["A", "AAAA"]),
        ("www.google.com", &["A", "AAAA", "HTTPS"]),
        ("github.com", &["A"]),
        ("steamcommunity.com", &["A"]),
        ("cdn.discordapp.com", &["A", "AAAA"]),
        ("graph.facebook.com", &["A", "AAAA"]),
        ("time.apple.com", &["A"]),
        ("updates.example-iot.com", &["A", "TXT"]),
        ("nas.lan", &["A"]),
        ("xkqzvbnmtrwp.com", &["A"]),
        ("ocsp.digicert.com", &["A"]),
    ];
    for (i, c) in clients.iter().enumerate() {
        for (j, (domain, types)) in domains.iter().enumerate() {
            if (i + j) % 3 == 0 {
                continue;
            }
            for k in 0..(1 + (i + j) % 4) {
                let qtype = types[(i + k) % types.len()];
                let at = now - Duration::minutes(((i * 37 + j * 11 + k * 5) % 1400) as i64 + 1);
                sqlx::query(r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES ($1,$2,$3,$4)"#)
                    .bind(at)
                    .bind(c.ip)
                    .bind(domain)
                    .bind(qtype)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }

    // ── Security incidents: open, acknowledged and resolved, across severities ──
    let gaming = &clients[0];
    let laptop = &clients[5];
    let nas = &clients[10];
    #[rustfmt::skip]
    let incidents: [(&str, &str, i32, &str, String, &C, Option<&str>, Option<i32>, i64, i64, Option<i64>, bool); 5] = [
        ("scan|demo-gaming|45.9.148.50", "port-scan", 3, "Possible port scan",
            format!("{} touched 24 ports on 45.9.148.50 without answers", gaming.hostname), gaming, Some("45.9.148.50"), None, 2, 0, None, false),
        ("doh|demo-laptop", "dns-doh", 1, "DNS over HTTPS resolver",
            format!("{} talks to the DoH resolver 1.1.1.1", laptop.hostname), laptop, Some("1.1.1.1"), Some(443), 30, 1, None, true),
        ("smtp|demo-nas", "smtp-outbound", 2, "Outbound SMTP",
            format!("{} sends mail directly to 203.0.113.25:25", nas.hostname), nas, Some("203.0.113.25"), Some(25), 600, 180, Some(170), false),
        ("risky|demo-nas|3389", "risky-port", 3, "Risky service exposed: RDP",
            format!("RDP on {} is reachable from 198.51.100.7", nas.hostname), nas, Some("198.51.100.7"), Some(3389), 1500, 1440, Some(1430), false),
        ("lateral|demo-laptop", "lateral-movement", 2, "Admin ports on many LAN hosts",
            format!("{} connected to SSH on 12 LAN hosts", laptop.hostname), laptop, Some("192.168.1.110"), Some(22), 90, 5, None, false),
    ];
    for (key, rule, severity, title, detail, c, peer, port, first_min, last_min, resolved_min, acked) in incidents {
        let evidence = serde_json::json!([{
            "time": now - Duration::minutes(last_min),
            "clientIp": c.ip,
            "peerIp": peer,
            "port": port,
            "protocol": "TCP",
            "note": format!("{title} (demo)"),
        }]);
        sqlx::query(
            r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","ClientKey","ClientIp","ClientMac","PeerIp","Port","Protocol",
                   "FirstSeenAt","LastSeenAt","ResolvedAt","HitCount","PeakMetric","EvidenceJson","AcknowledgedAt","AcknowledgedBy","Inbound")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,'TCP',$11,$12,$13,$14,$15,$16,$17,$18,false)"#,
        )
        .bind(key)
        .bind(rule)
        .bind(severity)
        .bind(title)
        .bind(&detail)
        .bind(c.mac)
        .bind(c.ip)
        .bind(c.mac)
        .bind(peer)
        .bind(port)
        .bind(now - Duration::minutes(first_min))
        .bind(now - Duration::minutes(last_min))
        .bind(resolved_min.map(|m| now - Duration::minutes(m)))
        .bind(((first_min - last_min) / 5 + 1) as i32)
        .bind(Some(24.0))
        .bind(evidence.to_string())
        .bind(acked.then_some(now - Duration::minutes(1)))
        .bind(acked.then_some("demo-admin"))
        .execute(&mut *tx)
        .await?;
    }

    // ── Firmware feed: the Office Switch (7.15.3) is behind stable ──
    for (channel, version, hours_ago) in [("stable", "7.16.2", 2), ("long-term", "7.16.1", 2), ("stable", "7.16.1", 200)] {
        sqlx::query(r#"INSERT INTO "FirmwareReleases" ("Channel","Version","CheckedAt") VALUES ($1,$2,$3)"#)
            .bind(channel)
            .bind(version)
            .bind(now - Duration::hours(hours_ago))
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
    // The policies only cover recent buckets and run on their own schedule, so the backdated demo
    // rows would otherwise be missing from the charts and the DNS page
    for rollup in ["TrafficEntries1Min", "TrafficTalkers5Min", "TrafficDestinations1Hour", "DnsQueries5Min"] {
        if let Err(e) = sqlx::query(sqlx::AssertSqlSafe(format!(r#"CALL refresh_continuous_aggregate('"{rollup}"', NULL, NULL)"#))).execute(db).await {
            tracing::warn!("[DemoSeed] Refreshing {rollup} failed: {e}");
        }
    }
    Ok(())
}

/// Demo mode only: the Connections and Logs pages show live router state, which the demo devices
/// cannot provide. This keeps a connection snapshot for the seeded router fresh (and runs it through the
/// IDS like a poll would) and appends router log lines.
pub async fn run_live(ctx: crate::state::AppCtx) {
    if let Err(e) = crate::services::demo_insights::seed(&ctx).await {
        tracing::warn!("[DemoSeed] Seeding device insights failed: {e:#}");
    }
    let router: Option<Uuid> = sqlx::query_scalar(r#"SELECT "Id" FROM "Devices" WHERE "Name" = 'Main Router'"#)
        .fetch_optional(&ctx.db)
        .await
        .ok()
        .flatten();
    let Some(router) = router else { return };
    let clients: Vec<(String, String, String)> =
        sqlx::query_as(r#"SELECT "IpAddress", "MacAddress", COALESCE("DisplayName", "Hostname", "MacAddress") FROM "Clients" ORDER BY "Id""#)
            .fetch_all(&ctx.db)
            .await
            .unwrap_or_default();
    if clients.is_empty() {
        return;
    }
    let routers: Vec<Uuid> =
        sqlx::query_scalar(r#"SELECT "Id" FROM "Devices" WHERE "DeviceType" = 'RouterOsRouter'"#).fetch_all(&ctx.db).await.unwrap_or_default();
    for id in routers {
        ctx.ext.ids.observe_port_forwards(id, if id == router { demo_port_forwards() } else { vec![] });
    }
    let mut tick: u64 = 0;
    loop {
        let now = Utc::now();
        let rows = demo_connections(router, &clients, tick);
        let modules = ctx.modules.get().await;
        if modules.security() {
            ctx.ext.ids.evaluate_connections(&ctx, router, &rows, now);
        }
        if modules.connections() {
            ctx.ext.polling.publish_connections(router, rows);
        }
        if modules.logs() {
            for entry in demo_log_lines(&clients, tick, now) {
                ctx.ext.router_logs.push(&ctx, entry);
            }
        }
        // The seeded insights stand in for live readings: keep online devices fresh like polling would
        if tick.is_multiple_of(6) {
            let _ = sqlx::query(
                r#"UPDATE "DeviceInsightAreas" a SET "UpdatedAt" = now() FROM "Devices" d WHERE d."Id" = a."DeviceId" AND d."Status" = 'Online'"#,
            )
            .execute(&ctx.db)
            .await;
            let _ = sqlx::query(r#"UPDATE "Devices" SET "LastSeenAt" = now() WHERE "Status" = 'Online'"#).execute(&ctx.db).await;
        }
        tick += 1;
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

/// (address, name, network, country) of the hosts that visit the demo's web server
#[rustfmt::skip]
const DEMO_VISITORS: [(&str, Option<&str>, &str, &str); 3] = [
    ("203.0.113.24", Some("dsl-24.example.net"), "AS64500 Example Broadband", "DE"),
    ("198.51.100.77", None, "AS64501 Example Mobile", "FR"),
    ("2001:db8:77::1", None, "AS64502 Example Fiber", "US"),
];

fn demo_port_forwards() -> Vec<PortForward> {
    let forward = |protocol: Option<&str>, ports: &str, client_ports: Option<&str>, client_ip: &str, sources: Option<&str>, comment: &str, dynamic| PortForward {
        protocol: protocol.map(str::to_string),
        external_address: None,
        external_ports: Some(ports.into()),
        client_ip: client_ip.into(),
        client_ports: client_ports.map(str::to_string),
        sources: sources.map(str::to_string),
        comment: Some(comment.into()),
        dynamic,
    };
    vec![
        forward(Some("TCP"), "443", Some("8443"), "192.168.1.110", None, "Photo gallery", false),
        forward(Some("TCP"), "25", None, "192.168.1.110", None, "Mail server", false),
        forward(Some("TCP"), "465", None, "192.168.1.110", None, "Mail server", false),
        forward(Some("TCP"), "993", None, "192.168.1.110", None, "Mail server", false),
        forward(None, "27015-27030", None, "192.168.1.100", Some("friends"), "Game server", false),
        forward(Some("UDP"), "9308", None, "192.168.1.109", None, "192.168.1.109:9308 to 9308 (UDP)", true),
    ]
}

/// (application, protocol, port, peer, domain, AS name, country code, country name)
#[rustfmt::skip]
const DEMO_FLOWS: [(&str, &str, Option<i32>, &str, Option<&str>, Option<&str>, Option<&str>, Option<&str>); 10] = [
    ("Netflix", "TCP", Some(443), "45.57.40.1", Some("ipv4-c001.fra001.ix.nflxvideo.net"), Some("NETFLIX-ASN"), Some("US"), Some("United States")),
    ("YouTube", "UDP", Some(443), "142.250.185.78", Some("rr1---sn-4g5e6nez.googlevideo.com"), Some("GOOGLE"), Some("US"), Some("United States")),
    ("DNS", "UDP", Some(53), "9.9.9.9", Some("dns9.quad9.net"), Some("QUAD9-AS-1"), Some("CH"), Some("Switzerland")),
    ("Spotify", "TCP", Some(443), "35.186.224.25", Some("api.spotify.com"), Some("GOOGLE-CLOUD-PLATFORM"), Some("DE"), Some("Germany")),
    ("SSH", "TCP", Some(22), "192.168.1.110", None, None, None, None),
    ("Steam", "UDP", Some(27015), "155.133.248.38", None, Some("Valve Corporation"), Some("NL"), Some("Netherlands")),
    ("WireGuard", "UDP", Some(51820), "185.65.135.10", None, Some("M247 Europe SRL"), Some("SE"), Some("Sweden")),
    ("HTTPS", "TCP", Some(443), "1.1.1.1", Some("cloudflare-dns.com"), Some("CLOUDFLARENET"), Some("AU"), Some("Australia")),
    ("NTP", "UDP", Some(123), "162.159.200.1", Some("ntp.example.test"), Some("CLOUDFLARENET"), Some("US"), Some("United States")),
    ("TCP/8443", "TCP", Some(8443), "203.0.113.80", None, None, Some("FR"), Some("France")),
];

/// CNAME targets behind some demo domains: one where the queried name decides the app, one where
/// the target does.
fn demo_cname_target(domain: Option<&str>) -> Option<String> {
    match domain? {
        "api.spotify.com" => Some("edge-web.dual-gslb.spotify.com".into()),
        "ntp.example.test" => Some("time.cloudflare.com".into()),
        _ => None,
    }
}

fn demo_connections(router: Uuid, clients: &[(String, String, String)], tick: u64) -> Vec<crate::polling::dto::ActiveConnectionDto> {
    let mut rows = vec![];
    for (ci, (ip, mac, name)) in clients.iter().enumerate() {
        for (fi, (app, proto, port, peer, domain, as_name, cc, country)) in DEMO_FLOWS.iter().enumerate() {
            if (ci + fi) % 3 != 0 {
                continue;
            }
            let base = ((ci * 31 + fi * 17) as i64 + 1) * 40_000;
            let grow = tick as i64 * (fi as i64 + 1) * 3_000;
            let idle = (ci + fi + tick as usize).is_multiple_of(4);
            let closed = (ci + fi) % 11 == 5;
            rows.push(crate::polling::dto::ActiveConnectionDto {
                id: format!("{router}|{ip}|{peer}|{}|{proto}", port.map(|p| p.to_string()).unwrap_or_default()),
                device_id: router,
                device_name: "Main Router".into(),
                protocol: proto.to_string(),
                client_ip: ip.clone(),
                client_mac: Some(mac.clone()),
                client_name: Some(name.clone()),
                client_icon: None,
                client_id: None,
                peer_ip: peer.to_string(),
                port: *port,
                source_port: Some(40000 + ((ci * 97 + fi * 13) % 20000) as i32),
                domain: domain.map(str::to_string),
                cname_target: demo_cname_target(*domain),
                application: app.to_string(),
                as_name: as_name.map(str::to_string),
                as_domain: None,
                country_code: cc.map(str::to_string),
                country_name: country.map(str::to_string),
                tx_bytes: base / 8 + grow / 4,
                rx_bytes: base + grow,
                total_bytes: base + base / 8 + grow + grow / 4,
                tx_rate: if idle { 0 } else { 2_000 + (fi as i64) * 500 },
                rx_rate: if idle { 0 } else { 40_000 + (ci as i64) * 1_000 },
                connection_count: 1 + (fi % 3) as i32,
                tcp_state: (*proto == "TCP").then(|| if closed { "time-wait".to_string() } else { "established".to_string() }),
                is_router_originated: false,
                is_active: !idle,
                idle_seconds: Some(if idle { 45.0 } else { 0.0 }),
                is_open: !closed,
                closed_seconds: closed.then_some(5.0),
                timeout_seconds: Some(3600.0),
                is_inbound: false,
            });
        }
    }
    if let Some((ip, mac, name)) = clients.iter().find(|c| c.2 == "NAS Server") {
        let (peer, domain, as_name, cc) = DEMO_VISITORS[0];
        let grow = tick as i64 * 9_000;
        rows.push(crate::polling::dto::ActiveConnectionDto {
            id: format!("{router}|{peer}|{ip}|443|TCP"),
            device_id: router,
            device_name: "Main Router".into(),
            protocol: "TCP".into(),
            client_ip: ip.clone(),
            client_mac: Some(mac.clone()),
            client_name: Some(name.clone()),
            client_icon: None,
            client_id: None,
            peer_ip: peer.into(),
            port: Some(443),
            source_port: Some(51234),
            domain: domain.map(str::to_string),
            cname_target: None,
            application: "HTTPS".into(),
            as_name: Some(as_name.into()),
            as_domain: None,
            country_code: Some(cc.into()),
            country_name: Some("Germany".into()),
            tx_bytes: 400_000 + grow,
            rx_bytes: 30_000 + grow / 10,
            total_bytes: 430_000 + grow + grow / 10,
            tx_rate: 18_000,
            rx_rate: 1_800,
            connection_count: 1,
            tcp_state: Some("established".into()),
            is_router_originated: false,
            is_active: true,
            idle_seconds: Some(0.0),
            is_open: true,
            closed_seconds: None,
            timeout_seconds: Some(3600.0),
            is_inbound: true,
        });
    }
    rows.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
    rows
}

fn demo_log_lines(clients: &[(String, String, String)], tick: u64, now: DateTime<Utc>) -> Vec<crate::services::router_logs::RouterLogEntry> {
    let c = &clients[tick as usize % clients.len()];
    #[rustfmt::skip]
    let lines: [(&str, String); 4] = [
        ("dhcp,info", format!("defconf assigned {} for {} {}", c.0, c.1, c.2)),
        ("firewall,info", format!("WAN-DROP input: in:ether1 out:(unknown 0), proto TCP (SYN), 45.9.148.{}:51234->93.184.216.34:22, len 60", tick % 250 + 1)),
        ("system,info,account", "user admin logged in from 192.168.1.105 via winbox".to_string()),
        ("wireless,info", format!("{}@wlan1: connected, signal strength -{}", c.1, 40 + tick % 30)),
    ];
    let entry = |(topics, message): &(&str, String)| crate::services::router_logs::RouterLogEntry {
        timestamp: now,
        time: now.format("%H:%M:%S").to_string(),
        topics: topics.to_string(),
        message: message.clone(),
    };
    // A backlog of every topic first, then one line per tick
    if tick == 0 { lines.iter().map(entry).collect() } else { vec![entry(&lines[tick as usize % lines.len()])] }
}

/// Background reclassification of traffic rows still labelled "PROTO/port" (Program.cs startup task).
pub async fn reclassify_traffic(db: &PgPool) -> anyhow::Result<u64> {
    let updated = relabel_traffic(db).await;
    // Its policy only covers the last day. Also without updated rows, to catch up after a run that failed
    // halfway: only changed buckets are rebuilt. Not "TrafficEntries1Min": it outlives the raw rows, so
    // rebuilding it would delete its history.
    let refresh = r#"CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL)"#;
    let refreshed = crate::db::execute_when_unlocked(&mut *db.acquire().await?, refresh, false).await;
    let updated = updated?;
    refreshed.with_context(|| format!("relabelled {updated} rows, but refreshing TrafficDestinations1Hour failed"))?;
    Ok(updated)
}

async fn relabel_traffic(db: &PgPool) -> anyhow::Result<u64> {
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
