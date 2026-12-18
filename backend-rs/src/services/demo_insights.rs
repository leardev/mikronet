//! Demo insights for E2E tests (SEED_DEMO_DATA=true): hardware health, ports, VPN, routing, queues
//! and firewall for the seeded devices, fed through the real persistence and evaluation code.
//!
//! History (sensor readings, port and counter samples) is inserted directly with past timestamps
//! first, then each device's current reading is persisted twice so debounced states settle.

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::models::{DEVICE_COLUMNS, Device, Ts};
use crate::polling::health::HealthSensor;
use crate::polling::insights::*;
use crate::services::insights::persist;
use crate::state::AppCtx;

/// A real CA certificate (no private key anywhere) for the CA-mode demo device.
const DEMO_CA_PEM: &str = "-----BEGIN CERTIFICATE-----
MIIBaTCCARCgAwIBAgIUEjWJr4E+GSPjCWMjpphkwm8M7T4wCgYIKoZIzj0EAwIw
GzEZMBcGA1UEAwwQTWlrcm9OZXQgRGVtbyBDQTAeFw0yNjEyMDExNTU2MzRaFw0z
NjExMjgxNTU2MzRaMBsxGTAXBgNVBAMMEE1pa3JvTmV0IERlbW8gQ0EwWTATBgcq
hkjOPQIBBggqhkjOPQMBBwNCAARRIZz141xaIjqgqMi5CPnAUM9VPfyEhxyRU+Zm
/aJCQlFPGULr+nC0XnHJZoMuC7RTO0QGkWTtAye1P1vwIpQRozIwMDAdBgNVHQ4E
FgQUThMr3r2TmFQQKsdtXkaJiiWi5hkwDwYDVR0TAQH/BAUwAwEB/zAKBggqhkjO
PQQDAgNHADBEAiBKLNIwO0ngUidta9dYT2haxc2RnlvKEkGl2y6gUcWUOgIgKQNk
8fq0tevjM453/QQmcXQ27hzdDf8h8anBsedQt8g=
-----END CERTIFICATE-----";

const MAIN_FINGERPRINT: &str = "3f8a1c0d9e2b47a6c5d8e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0";
const OFFICE_PINNED: &str = "1f2e3d4c5b6a79880716253443526170819fa0b1c2d3e4f5a6b7c8d9e0f1a2b3";
const OFFICE_PRESENTED: &str = "9a0b1c2d3e4f5061728394a5b6c7d8e9f0a1b2c3d4e5f60718293a4b5c6d7e8f";

async fn device(ctx: &AppCtx, name: &str) -> anyhow::Result<Option<Device>> {
    Ok(sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "Name" = $1"#))).bind(name).fetch_optional(&ctx.db).await?)
}

fn num(name: &str, v: f64, unit: &str) -> HealthSensor {
    HealthSensor { name: name.into(), value: Some(v), text: None, unit: unit.into() }
}

fn state(name: &str, v: &str) -> HealthSensor {
    HealthSensor { name: name.into(), value: None, text: Some(v.into()), unit: String::new() }
}

fn ether(name: &str, comment: Option<&str>, running: bool, rx_bytes: i64) -> Port {
    Port {
        name: name.into(),
        kind: "ether".into(),
        comment: comment.map(str::to_string),
        running,
        rate: running.then(|| "1Gbps".to_string()),
        full_duplex: running.then_some(true),
        link_downs: Some(1),
        rx_bytes: Some(rx_bytes),
        tx_bytes: Some(rx_bytes / 5),
        rx_errors: Some(0),
        tx_errors: Some(0),
        rx_drops: Some(0),
        tx_drops: Some(0),
        fcs_errors: Some(0),
        ..Default::default()
    }
}

fn poe(iface: &str, status: &str, power: Option<f64>) -> PoePort {
    PoePort {
        interface: iface.into(),
        mode: Some("auto-on".into()),
        status: Some(status.into()),
        voltage: power.map(|_| 53.1),
        current_ma: power.map(|p| (p / 53.1 * 1000.0).round()),
        power_w: power,
    }
}

/// Seeds once (skipped when the Main Router already has insight data).
pub async fn seed(ctx: &AppCtx) -> anyhow::Result<()> {
    let Some(main) = device(ctx, "Main Router").await? else { return Ok(()) };
    let seeded: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "DeviceInsightAreas" WHERE "DeviceId" = $1)"#).bind(main.id).fetch_one(&ctx.db).await?;
    if seeded {
        return Ok(());
    }
    let now = Utc::now();
    let pw = crate::services::demo_seed::DEMO_PASSWORD;

    // Two more devices: a virtual router verified against a CA, and a SwitchOS switch
    for (name, host, kind, model, fw) in [("Lab CHR", "10.0.0.9", "RouterOsRouter", "CHR", "7.16.2"), ("Desk SwOS", "10.8.100.5", "SwitchOsSwitch", "CSS610-8G-2S+", "2.17")] {
        sqlx::query(
            r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","Model","FirmwareVersion","CpuUsage",
               "MemoryUsed","MemoryTotal","UptimeSeconds","CreatedAt","LastSeenAt") VALUES ($1,$2,$3,$4,'admin',$5,$6,'Online',$7,$8,4.0,90000000,1073741824,86400,$9,$9)"#,
        )
        .bind(Uuid::new_v4())
        .bind(name)
        .bind(host)
        .bind(if kind == "SwitchOsSwitch" { 80 } else { 8729 })
        .bind(pw)
        .bind(kind)
        .bind(model)
        .bind(fw)
        .bind(now)
        .execute(&ctx.db)
        .await?;
    }
    // Connection security per device
    sqlx::query(r#"UPDATE "Devices" SET "Port"=8729,"UseTls"=true,"TlsVerifyMode"='Pinned',"TlsFingerprint"=$2,"TlsPinnedAt"=$3,"TlsPinnedBy"='auto',"TlsVersion"='TLS 1.3' WHERE "Id"=$1"#)
        .bind(main.id)
        .bind(MAIN_FINGERPRINT)
        .bind(now - Duration::days(30))
        .execute(&ctx.db)
        .await?;
    sqlx::query(r#"UPDATE "Devices" SET "UseTls"=true,"TlsVerifyMode"='Ca',"TlsCaCertificate"=$1,"TlsVersion"='TLS 1.3' WHERE "Name"='Lab CHR'"#)
        .bind(DEMO_CA_PEM)
        .execute(&ctx.db)
        .await?;

    let main = device(ctx, "Main Router").await?.unwrap_or(main);
    seed_config_history(ctx, main.id, now).await?;
    seed_main(ctx, &main).await?;
    if let Some(core) = device(ctx, "Core Switch").await? {
        seed_core(ctx, &core).await?;
    }
    if let Some(lab) = device(ctx, "Lab CHR").await? {
        seed_lab(ctx, &lab).await?;
    }
    if let Some(office) = device(ctx, "Office Switch").await? {
        seed_office(ctx, &office).await?;
    }
    tracing::info!("[DemoSeed] Inserted device insights");
    Ok(())
}

/// A baseline three days ago and one set of changes, found two hours ago.
async fn seed_config_history(ctx: &AppCtx, device: Uuid, now: Ts) -> anyhow::Result<()> {
    use crate::services::config_history::{Config, store};
    let item = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let config = |dns: &str, rules: Vec<std::collections::BTreeMap<String, String>>| -> Config {
        Config::from([("/ip/dns".to_string(), vec![item(&[("servers", dns), ("allow-remote-requests", "true")])]), ("/ip/firewall/filter".to_string(), rules)])
    };
    let accept = item(&[(".id", "*1"), ("chain", "input"), ("action", "accept"), ("connection-state", "established,related")]);
    let guest = item(&[(".id", "*2"), ("chain", "forward"), ("action", "drop"), ("comment", "guest to LAN"), ("src-address-list", "guests")]);
    store(ctx, device, config("1.1.1.1", vec![accept.clone()]), &[], now - Duration::days(3)).await?;
    sqlx::query(r#"UPDATE "DeviceConfigs" SET "CheckedAt" = $2 WHERE "DeviceId" = $1"#).bind(device).bind(now - Duration::minutes(135)).execute(&ctx.db).await?;
    store(ctx, device, config("1.1.1.1,9.9.9.9", vec![accept, guest]), &["PPP users".to_string()], now - Duration::hours(2)).await?;
    Ok(())
}

/// Moves the previous reading one interval into the past, so rates come out per minute.
async fn backdate(ctx: &AppCtx, device: Uuid) -> anyhow::Result<()> {
    sqlx::query(r#"UPDATE "DeviceInsightAreas" SET "UpdatedAt" = "UpdatedAt" - interval '60 seconds' WHERE "DeviceId" = $1"#).bind(device).execute(&ctx.db).await?;
    Ok(())
}

async fn health_history(ctx: &AppCtx, device: Uuid, series: &[(&str, f64, f64)]) -> anyhow::Result<()> {
    let now = Utc::now();
    for (name, base, wobble) in series {
        let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(r#"INSERT INTO "DeviceHealthReadings" ("DeviceId","Name","Timestamp","Value") "#);
        qb.push_values(1..=360, |mut b, i: i64| {
            let v = base + wobble * ((i as f64) / 17.0).sin();
            b.push_bind(device).push_bind(*name).push_bind(now - Duration::minutes(i)).push_bind((v * 10.0).round() / 10.0);
        });
        qb.push(" ON CONFLICT DO NOTHING");
        qb.build().execute(&ctx.db).await?;
    }
    Ok(())
}

/// Port samples every minute for the last 61 minutes; `f(port, minutes_ago)` returns the sample.
async fn port_history(ctx: &AppCtx, device: Uuid, ports: &[Port], f: impl Fn(&Port, i64) -> Port) -> anyhow::Result<()> {
    let now = Utc::now();
    for p in ports {
        let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(
            r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","RxBytes","TxBytes","RxErrors","TxErrors","FcsErrors","RxDrops","TxDrops","LinkDowns","RxPowerDbm","TxPowerDbm") "#,
        );
        qb.push_values(1..=61, |mut b, m: i64| {
            let s = f(p, m);
            b.push_bind(device)
                .push_bind(s.name.clone())
                .push_bind(now - Duration::minutes(m))
                .push_bind(s.rx_bytes)
                .push_bind(s.tx_bytes)
                .push_bind(s.rx_errors)
                .push_bind(s.tx_errors)
                .push_bind(s.fcs_errors)
                .push_bind(s.rx_drops)
                .push_bind(s.tx_drops)
                .push_bind(s.link_downs)
                .push_bind(s.sfp.as_ref().and_then(|x| x.rx_power_dbm))
                .push_bind(s.sfp.as_ref().and_then(|x| x.tx_power_dbm));
        });
        qb.push(" ON CONFLICT DO NOTHING");
        qb.build().execute(&ctx.db).await?;
    }
    Ok(())
}

async fn counter_history(ctx: &AppCtx, device: Uuid, area: &str, items: &[(String, [i64; 4], [i64; 4])], minutes: i64, step: i64) -> anyhow::Result<()> {
    // items: (id, current values, increase per step)
    let now = Utc::now();
    for (id, cur, per) in items {
        let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(r#"INSERT INTO "DeviceCounterSamples" ("DeviceId","Area","Item","Timestamp","A","B","C","D") "#);
        let steps: Vec<i64> = (1..=minutes / step).collect();
        qb.push_values(steps, |mut b, k| {
            let v = |i: usize| (cur[i] - per[i] * k).max(0);
            b.push_bind(device).push_bind(area).push_bind(id.clone()).push_bind(now - Duration::minutes(k * step)).push_bind(v(0)).push_bind(v(1)).push_bind(v(2)).push_bind(v(3));
        });
        qb.push(" ON CONFLICT DO NOTHING");
        qb.build().execute(&ctx.db).await?;
    }
    Ok(())
}

fn main_ports(pass: i64) -> Vec<Port> {
    let mut ports = vec![
        ether("ether1", Some("WAN"), true, 900_000_000_000 + pass * 9_000_000_000),
        ether("ether2", Some("AP-Hall"), true, 40_000_000_000 + pass * 340_000_000),
        ether("ether3", Some("Core Switch"), true, 300_000_000_000 + pass * 2_000_000_000),
        ether("ether4", Some("NAS"), true, 120_000_000_000 + pass * 500_000_000),
        ether("ether5", None, true, 2_000_000_000 + pass * 1_000_000),
        ether("ether6", None, false, 0),
        ether("ether7", Some("Office"), true, 8_000_000_000 + pass * 15_000_000),
        ether("ether8", None, false, 0),
        ether("ether9", None, false, 0),
        ether("ether10", Some("Cam-Gate"), true, 3_000_000_000 + pass * 40_000_000),
    ];
    // ether7: errors climbing (312 in the last hour) and a flapping link
    ports[6].rate = Some("100Mbps".into());
    ports[6].full_duplex = Some(false);
    // Passes 1 and 2 read 1295 and 1300: 300 RX errors since the baseline, plus 12 FCS
    ports[6].rx_errors = Some(1290 + pass * 5);
    ports[6].fcs_errors = Some(12);
    ports[6].link_downs = Some(14);
    ports[6].last_link_down = Some("2026-12-01 09:41:02".into());
    let mut sfp = ether("sfp-sfpplus1", Some("uplink"), true, 2_000_000_000_000 + pass * 9_000_000_000);
    sfp.rate = Some("10Gbps".into());
    sfp.sfp = Some(SfpModule {
        vendor: Some("FS".into()),
        part_number: Some("SFP-10GLR-31".into()),
        serial: Some("F2310A0042".into()),
        module_type: Some("SFP/SFP+/SFP28".into()),
        wavelength_nm: Some(1310.0),
        temperature_c: Some(41.0),
        supply_voltage: Some(3.29),
        tx_bias_ma: Some(32.1),
        tx_power_dbm: Some(-2.1),
        rx_power_dbm: Some(-21.4),
    });
    ports.push(sfp);
    for (name, kind) in [("bridge", "bridge"), ("vlan10", "vlan"), ("wg-s2s", "wg"), ("wg-rw", "wg")] {
        ports.push(Port { name: name.into(), kind: kind.into(), running: true, rx_bytes: Some(1_000_000 + pass), tx_bytes: Some(500_000), ..Default::default() });
    }
    ports
}

fn wg_peer(id: &str, name: &str, endpoint: Option<&str>, handshake: Option<f64>, rx: i64) -> WireGuardPeer {
    WireGuardPeer {
        id: id.into(),
        interface: Some(if endpoint.is_some() { "wg-s2s" } else { "wg-rw" }.into()),
        name: Some(name.into()),
        public_key: Some(format!("{name}AbCdEfGhIjKlMnOpQrStUvWxYz0123456789+/=").replace(' ', "")),
        endpoint: endpoint.map(str::to_string),
        endpoint_configured: endpoint.is_some(),
        allowed_address: Some(if endpoint.is_some() { "10.20.0.0/24".into() } else { "10.99.0.5/32".into() }),
        last_handshake_secs: handshake,
        rx_bytes: (rx > 0).then_some(rx),
        tx_bytes: (rx > 0).then_some(rx / 2),
        disabled: false,
    }
}

fn simple_queue(id: &str, name: &str, target: &str, limits: (i64, i64), rates: (i64, i64)) -> Queue {
    Queue {
        id: id.into(),
        name: name.into(),
        kind: "simple".into(),
        target: Some(target.into()),
        comment: None,
        max_limit_up: (limits.0 > 0).then_some(limits.0),
        max_limit_down: (limits.1 > 0).then_some(limits.1),
        rate_up: Some(rates.0),
        rate_down: Some(rates.1),
        bytes_up: Some(1_000_000_000),
        bytes_down: Some(9_000_000_000),
        dropped_up: Some(10),
        dropped_down: Some(1204),
        queued_packets: Some(if rates.1 * 100 >= limits.1 * 90 && limits.1 > 0 { 12 } else { 0 }),
        disabled: false,
    }
}

fn tree_queue(id: &str, name: &str, parent: &str, limit: i64, rate: i64, dropped: i64) -> Queue {
    Queue {
        id: id.into(),
        name: name.into(),
        kind: "tree".into(),
        target: Some(parent.into()),
        comment: None,
        max_limit_up: None,
        max_limit_down: (limit > 0).then_some(limit),
        rate_up: None,
        rate_down: Some(rate),
        bytes_up: None,
        bytes_down: Some(50_000_000_000),
        dropped_up: None,
        dropped_down: Some(dropped),
        queued_packets: Some(if dropped > 0 { 84 } else { 0 }),
        disabled: false,
    }
}

fn rule(id: &str, pos: usize, chain: &str, action: &str, summary: &str, comment: Option<&str>, packets: i64) -> FirewallRule {
    FirewallRule {
        id: id.into(),
        position: pos,
        chain: chain.into(),
        action: action.into(),
        jump_target: None,
        comment: comment.map(str::to_string),
        summary: summary.into(),
        packets: Some(packets),
        bytes: Some(packets * 120),
        disabled: false,
        dynamic: false,
    }
}

fn main_firewall() -> Vec<FirewallRule> {
    let mut r = vec![
        rule("*1", 1, "input", "accept", "state established,related", Some("accept est/rel"), 81_220_004),
        rule("*2", 2, "input", "drop", "state invalid", Some("drop invalid"), 19_044),
        rule("*3", 3, "input", "accept", "icmp", None, 301_220),
        rule("*4", 4, "input", "accept", "tcp · dport 22 · src-list mgmt", Some("ssh from mgmt"), 0),
        rule("*5", 5, "input", "accept", "udp · dport 13231", Some("wireguard"), 4_120_331),
        rule("*6", 6, "input", "drop", "in-list WAN", Some("drop all from WAN"), 7_004_991),
        rule("*7", 7, "forward", "fasttrack-connection", "state established,related", None, 99_120_000),
        rule("*8", 8, "forward", "accept", "state established,related", None, 3_204_110),
        rule("*9", 9, "forward", "drop", "state invalid", None, 2_004),
        rule("*A", 10, "forward", "accept", "dst 10.9.0.0/24", Some("old lab"), 0),
        rule("*B", 11, "forward", "drop", "src-list blocked", Some("blocklist"), 0),
        rule("*C", 12, "forward", "drop", "in-list WAN · nat-state !dstnat", Some("drop WAN not DSTNATed"), 0),
    ];
    r[6].dynamic = true;
    r[6].summary = "state established,related".into();
    r[9].disabled = true;
    r
}

async fn seed_main(ctx: &AppCtx, d: &Device) -> anyhow::Result<()> {
    health_history(ctx, d.id, &[("cpu-temperature", 66.0, 6.0), ("board-temperature1", 47.0, 2.0), ("sfp-temperature", 40.0, 1.0), ("voltage", 24.1, 0.05), ("fan1-speed", 4300.0, 40.0), ("fan2-speed", 4280.0, 40.0), ("poe-out-consumption", 12.0, 0.4)]).await?;
    port_history(ctx, d.id, &main_ports(0), |p, m| {
        let mut s = p.clone();
        s.rx_bytes = p.rx_bytes.map(|b| (b - m * 300_000_000).max(0));
        s.tx_bytes = p.tx_bytes.map(|b| (b - m * 60_000_000).max(0));
        if p.name == "ether7" {
            // A burst in the last ten minutes, so the hourly totals stay put while a test run lasts:
            // 1000 → 1290 RX errors, 0 → 12 FCS errors, 10 → 14 link downs
            s.rx_errors = Some(if m > 10 { 1000 } else { 1000 + (11 - m) * 29 });
            s.fcs_errors = Some(if m > 5 { 0 } else { 12 });
            s.link_downs = Some(if m > 10 { 10 } else { 10 + (11 - m) * 4 / 10 });
        }
        if let Some(sfp) = s.sfp.as_mut() {
            sfp.rx_power_dbm = Some(-21.0 - (m as f64 / 120.0));
        }
        s
    })
    .await?;
    let fw = main_firewall();
    let items: Vec<(String, [i64; 4], [i64; 4])> =
        fw.iter().map(|r| (r.id.clone(), [r.packets.unwrap_or(0), r.bytes.unwrap_or(0), 0, 0], [r.packets.unwrap_or(0) / 2000, r.bytes.unwrap_or(0) / 2000, 0, 0])).collect();
    counter_history(ctx, d.id, "firewall", &items, 24 * 60, 10).await?;

    let simple = [
        simple_queue("*Q1", "guest-wifi", "10.50.0.0/24", (10_000_000, 50_000_000), (3_000_000, 46_100_000)),
        simple_queue("*Q2", "office", "10.10.0.0/24", (50_000_000, 200_000_000), (4_000_000, 61_000_000)),
        simple_queue("*Q3", "cams", "10.60.0.0/24", (0, 0), (1_000_000, 12_000_000)),
        simple_queue("*Q4", "iot", "10.70.0.0/24", (2_000_000, 5_000_000), (100_000, 400_000)),
        simple_queue("*Q5", "lab", "10.0.0.0/24", (20_000_000, 20_000_000), (1_000_000, 2_000_000)),
        simple_queue("*Q6", "voip-phones", "10.80.0.0/24", (1_000_000, 1_000_000), (80_000, 90_000)),
    ];
    let tree = [
        tree_queue("*T1", "wan-down", "global", 500_000_000, 310_000_000, 0),
        tree_queue("*T2", "voip", "wan-down", 20_000_000, 4_000_000, 0),
        tree_queue("*T3", "bulk", "wan-down", 200_000_000, 199_000_000, 3410),
        tree_queue("*T4", "bulk-backup", "bulk", 50_000_000, 12_000_000, 0),
    ];
    let queue_items: Vec<(String, [i64; 4], [i64; 4])> =
        simple.iter().chain(tree.iter()).map(|q| (q.id.clone(), [q.bytes_up.unwrap_or(0), q.bytes_down.unwrap_or(0), q.dropped_up.unwrap_or(0), q.dropped_down.unwrap_or(0)], [1_000_000, 9_000_000, 0, q.dropped_down.unwrap_or(0) / 60])).collect();
    counter_history(ctx, d.id, "queue", &queue_items, 60, 1).await?;

    let ppp: Vec<PppSession> = (1..=33)
        .map(|i| PppSession {
            name: if i == 1 { "anna".into() } else { format!("user{i:02}") },
            service: Some(["sstp", "l2tp", "ovpn"][i % 3].into()),
            caller_id: Some(format!("198.51.100.{}", 19 + i)),
            address: Some(format!("10.99.1.{}", i + 1)),
            uptime_secs: Some(4320.0 + i as f64 * 600.0),
        })
        .collect();

    for pass in 0..3i64 {
        if pass > 0 {
            backdate(ctx, d.id).await?;
        }
        let sensors = vec![
            num("cpu-temperature", 74.0, "C"),
            num("board-temperature1", 48.0, "C"),
            num("sfp-temperature", 41.0, "C"),
            state("psu1-state", "ok"),
            num("voltage", 24.1, "V"),
            num("poe-out-consumption", 12.3, "W"),
            num("fan1-speed", 4320.0, "RPM"),
            num("fan2-speed", 4290.0, "RPM"),
        ];
        // upstream-b was established on the first reading, then dropped: an alerting session
        let b_state = if pass == 0 { "established" } else { "active" };
        let mut ins = Insights {
            ports: Some(Area::Ok(main_ports(pass))),
            poe: Some(Area::Ok(vec![poe("ether10", "powered-on", Some(12.3)), poe("ether9", "waiting-for-load", None), poe("ether8", "waiting-for-load", None)])),
            firewall: Some(Area::Ok(main_firewall())),
            wireguard: Some(Area::Ok(vec![
                wg_peer("*1", "Branch Berlin", Some("203.0.113.7:13231"), Some(720.0 + pass as f64 * 30.0), 1_200_000_000),
                wg_peer("*2", "Branch Munich", Some("198.51.100.4:13231"), Some(41.0), 4_400_000_000),
                wg_peer("*3", "Laptop Anna", None, Some(172_800.0), 310_000_000),
                wg_peer("*4", "Phone Ben", None, None, 0),
            ])),
            ipsec: Some(Area::Ok(vec![
                IpsecPeer {
                    name: "hq-tunnel".into(),
                    remote_address: Some("192.0.2.10".into()),
                    local_address: Some("192.168.1.1".into()),
                    state: Some("established".into()),
                    uptime_secs: Some(273_600.0),
                    rx_bytes: Some(9_100_000_000),
                    tx_bytes: Some(7_700_000_000),
                    configured: true,
                    passive: false,
                },
                IpsecPeer { name: "dc-backup".into(), remote_address: Some("192.0.2.99".into()), local_address: None, state: None, uptime_secs: None, rx_bytes: None, tx_bytes: None, configured: true, passive: false },
            ])),
            ppp: Some(Area::Ok(ppp.clone())),
            bgp: Some(Area::Ok(vec![
                BgpSession { name: "upstream-a".into(), remote_address: Some("192.0.2.1".into()), remote_as: Some("64500".into()), state: "established".into(), uptime_secs: Some(1_043_000.0), prefixes_received: Some(912_004), prefixes_sent: Some(3), disabled: false },
                BgpSession { name: "upstream-b".into(), remote_address: Some("198.51.100.1".into()), remote_as: Some("64501".into()), state: b_state.into(), uptime_secs: None, prefixes_received: None, prefixes_sent: None, disabled: false },
            ])),
            ospf: Some(Area::Ok(vec![
                OspfNeighbor { router_id: "10.0.0.2".into(), address: Some("10.0.12.2".into()), interface: Some("ether3".into()), state: "Full".into(), adjacency_secs: Some(262_800.0), state_changes: Some(4) },
                OspfNeighbor { router_id: "10.0.0.3".into(), address: Some("10.0.12.3".into()), interface: Some("ether3".into()), state: "2-Way".into(), adjacency_secs: Some(262_800.0), state_changes: Some(2) },
            ])),
            queues: Some(Area::Ok(simple.iter().chain(tree.iter()).cloned().collect())),
            dhcp_alerts: None,
        };
        if pass == 0 {
            // Only the routing reading matters on the first pass (upstream-b ever established)
            ins.ports = None;
        }
        persist(ctx, d, Some(&Area::Ok(sensors)), &ins).await;
    }
    // Firewall counters watched for a month
    sqlx::query(r#"UPDATE "DeviceInsightAreas" SET "FirstReadAt" = now() - interval '30 days' WHERE "DeviceId" = $1 AND "Area" = 'firewall'"#).bind(d.id).execute(&ctx.db).await?;
    Ok(())
}

async fn seed_core(ctx: &AppCtx, d: &Device) -> anyhow::Result<()> {
    health_history(ctx, d.id, &[("cpu-temperature", 52.0, 2.0), ("voltage", 48.2, 0.1), ("poe-out-consumption", 41.0, 1.5)]).await?;
    let ports: Vec<Port> = (1..=8)
        .map(|i| ether(&format!("ether{i}"), match i {
            2 => Some("AP-Hall"),
            3 => Some("AP-Office"),
            5 => Some("Cam-Gate"),
            _ => None,
        }, i <= 6, 10_000_000_000 * i as i64))
        .collect();
    port_history(ctx, d.id, &ports, |p, m| {
        let mut s = p.clone();
        s.rx_bytes = p.rx_bytes.map(|b| (b - m * 100_000_000).max(0));
        s
    })
    .await?;
    for pass in 0..2 {
        if pass > 0 {
            backdate(ctx, d.id).await?;
        }
        let sensors = vec![num("cpu-temperature", 52.0, "C"), state("psu1-state", "ok"), state("psu2-state", "fail"), num("voltage", 48.2, "V"), num("poe-out-consumption", 42.1, "W")];
        let mut ports = ports.clone();
        for p in ports.iter_mut() {
            p.rx_bytes = p.rx_bytes.map(|b| b + pass * 200_000_000);
        }
        let ins = Insights {
            ports: Some(Area::Ok(ports)),
            poe: Some(Area::Ok(vec![
                poe("ether2", "powered-on", Some(12.3)),
                poe("ether3", "powered-on", Some(29.8)),
                poe("ether4", "waiting-for-load", None),
                poe("ether5", "short-circuit", None),
            ])),
            ..Default::default()
        };
        persist(ctx, d, Some(&Area::Ok(sensors)), &ins).await;
    }
    Ok(())
}

async fn seed_lab(ctx: &AppCtx, d: &Device) -> anyhow::Result<()> {
    let mut e1 = ether("ether1", None, true, 50_000_000_000);
    e1.rate = Some("10Gbps".into());
    let rules = vec![
        rule("*1", 1, "input", "accept", "state established,related", None, 120_331),
        rule("*2", 2, "input", "accept", "icmp", None, 2_001),
        rule("*3", 3, "input", "drop", "any", Some("drop the rest"), 15_002),
    ];
    let items: Vec<(String, [i64; 4], [i64; 4])> = rules.iter().map(|r| (r.id.clone(), [r.packets.unwrap_or(0), r.bytes.unwrap_or(0), 0, 0], [5, 600, 0, 0])).collect();
    counter_history(ctx, d.id, "firewall", &items, 24 * 60, 10).await?;
    for pass in 0..2 {
        if pass > 0 {
            backdate(ctx, d.id).await?;
        }
        let mut e = e1.clone();
        e.rx_bytes = e.rx_bytes.map(|b| b + pass * 50_000_000);
        let ins = Insights {
            ports: Some(Area::Ok(vec![e])),
            poe: Some(Area::Ok(vec![])),
            firewall: Some(Area::Ok(rules.clone())),
            wireguard: Some(Area::Ok(vec![])),
            ipsec: Some(Area::Ok(vec![])),
            ppp: Some(Area::Ok(vec![])),
            bgp: Some(Area::Ok(vec![])),
            ospf: Some(Area::Ok(vec![])),
            queues: Some(Area::Ok(vec![])),
            dhcp_alerts: None,
        };
        persist(ctx, d, Some(&Area::Ok(vec![])), &ins).await;
    }
    Ok(())
}

async fn seed_office(ctx: &AppCtx, d: &Device) -> anyhow::Result<()> {
    let ins = Insights {
        ports: Some(Area::Ok((1..=4).map(|i| ether(&format!("ether{i}"), None, i <= 2, 1_000_000_000)).collect())),
        poe: Some(Area::Ok(vec![])),
        ..Default::default()
    };
    persist(ctx, d, Some(&Area::Ok(vec![num("cpu-temperature", 45.0, "C"), state("psu1-state", "ok")])), &ins).await;
    // Last data two hours old; the router presents a new certificate since
    let two_hours_ago = Utc::now() - Duration::hours(2);
    sqlx::query(r#"UPDATE "DeviceInsightAreas" SET "UpdatedAt"=$2 WHERE "DeviceId"=$1"#).bind(d.id).bind(two_hours_ago).execute(&ctx.db).await?;
    sqlx::query(
        r#"UPDATE "Devices" SET "Port"=8729,"Status"='Error',"UseTls"=true,"TlsVerifyMode"='Pinned',"TlsFingerprint"=$2,"TlsPinnedAt"=$3,"TlsPinnedBy"='user',
           "TlsPresentedFingerprint"=$4,"TlsPresentedAt"=$5,"LastErrorKind"='TlsCertificateChanged',
           "LastError"='TLS certificate changed: the device presented a different certificate than the trusted one' WHERE "Id"=$1"#,
    )
    .bind(d.id)
    .bind(OFFICE_PINNED)
    .bind(Utc::now() - Duration::days(273))
    .bind(OFFICE_PRESENTED)
    .bind(two_hours_ago)
    .execute(&ctx.db)
    .await?;
    Ok(())
}
