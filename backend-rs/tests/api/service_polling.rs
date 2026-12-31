use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use uuid::Uuid;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use mikrotik_network::api::devices::load_device;
use mikrotik_network::polling::dns_names::DnsName;
use mikrotik_network::polling::routeros_client::encode_sentence;
use mikrotik_network::polling::service::PollingService;
use mikrotik_network::services::net::{PTR_LOOKUP_CONCURRENCY, PTR_LOOKUP_GATE};

use crate::common::{NewClient, TestApp, client, device};

async fn add(app: &TestApp, name: &str, host: &str, port: u16) -> Uuid {
    let body = json!({ "name": name, "host": host, "port": port, "username": "u", "password": "p", "deviceType": "RouterOsSwitch", "pollingIntervalSeconds": 1 });
    app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().parse().unwrap()
}

async fn status(app: &TestApp, id: Uuid) -> (String, Option<String>) {
    let d = load_device(&app.ctx, id).await.unwrap().unwrap();
    (d.status, d.last_error)
}

#[tokio::test]
async fn a_stalled_device_does_not_hold_up_the_others() {
    let app = TestApp::new().await;
    // Accepts connections and never answers
    let stalled = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = stalled.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let seen = connections.clone();
    tokio::spawn(async move {
        let mut open = vec![];
        loop {
            open.push(stalled.accept().await.unwrap());
            seen.fetch_add(1, Ordering::SeqCst);
        }
    });
    let slow = add(&app, "Stalled", "127.0.0.1", port).await;
    let down = add(&app, "Down", "127.0.0.2", 1).await;

    let started = Instant::now();
    let polls = PollingService::start_device_polls(&app.ctx).await.unwrap();
    assert_eq!(polls.len(), 2);
    while status(&app, down).await.0 != "Offline" {
        assert!(started.elapsed() < Duration::from_secs(10), "the unreachable device was not polled");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status(&app, slow).await.0, "Pending");

    // The next round polls the finished device again, but not the one still being polled
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(PollingService::start_device_polls(&app.ctx).await.unwrap().len(), 1);
    assert_eq!(connections.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_poll_that_hangs_or_crashes_is_recorded_on_the_device() {
    let app = TestApp::new().await;
    let hung = add(&app, "Hung", "127.0.0.3", 1).await;
    let crashed = add(&app, "Crashed", "127.0.0.4", 1).await;
    app.sql(r#"UPDATE "Devices" SET "Status" = 'Online'"#).await;

    PollingService::supervise(&app.ctx, hung, Duration::from_millis(20), std::future::pending()).await;
    let (state, error) = status(&app, hung).await;
    assert_eq!(state, "Offline");
    assert!(error.unwrap().contains("timed out"));

    PollingService::supervise(&app.ctx, crashed, Duration::from_secs(5), async { panic!("bad reply") }).await;
    let (state, error) = status(&app, crashed).await;
    assert_eq!(state, "Error");
    assert!(error.unwrap().contains("crashed"));
}

type Commands = Arc<parking_lot::Mutex<Vec<String>>>;

/// Answers every command with an empty list, but hangs up on `fatal`.
async fn router_that_drops(fatal: &'static str) -> u16 {
    router(fatal, &[]).await.0
}

/// A network with one host in its ARP table: 10.9.0.50 belongs to `LAPTOP`. It answers pings after a while.
const LAPTOP: &str = "AA:BB:CC:00:00:02";
const LAN: &[(&str, &[&str])] = &[
    ("/interface/print", &["!re", "=name=bridge", "=type=bridge"]),
    ("/ip/address/print", &["!re", "=address=10.9.0.1/24", "=network=10.9.0.0", "=interface=bridge"]),
    ("/ip/arp/print", &["!re", "=address=10.9.0.50", "=mac-address=AA:BB:CC:00:00:02", "=interface=bridge", "=complete=true"]),
    ("/ping", &["!re", "=received=1", "=time=1ms"]),
];

/// A router with one row for each command in `rows` and none for others, and the commands it got.
async fn router(fatal: &'static str, rows: &'static [(&str, &[&str])]) -> (u16, Commands) {
    let rows = rows.iter().map(|(command, row)| (*command, row.iter().map(|w| w.to_string()).collect())).collect();
    router_with(fatal, Arc::new(parking_lot::Mutex::new(rows))).await
}

/// Rows a test can change between polls. Each `!trap` is the whole answer once, before the rows.
type Rows = Arc<parking_lot::Mutex<Vec<(&'static str, Vec<String>)>>>;

async fn router_with(fatal: &'static str, rows: Rows) -> (u16, Commands) {
    let commands = Commands::default();
    let log = commands.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (log, rows) = (log.clone(), rows.clone());
            tokio::spawn(async move {
                let (mut command, mut proplist) = (String::new(), None);
                while let Ok(first) = socket.read_u8().await {
                    let len = if first & 0x80 == 0 { first as usize } else { ((first & 0x3F) as usize) << 8 | socket.read_u8().await.unwrap() as usize };
                    if len > 0 {
                        let mut word = vec![0u8; len];
                        socket.read_exact(&mut word).await.unwrap();
                        let word = String::from_utf8(word).unwrap();
                        if let Some(names) = word.strip_prefix("=.proplist=") {
                            proplist = Some(names.split(',').map(str::to_string).collect::<Vec<_>>());
                        }
                        if command.is_empty() {
                            command = word;
                        }
                        continue;
                    }
                    if command == fatal {
                        return;
                    }
                    log.lock().push(command.clone());
                    if command == "/ping" {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    let mut replies: Vec<Vec<String>> = vec![];
                    {
                        let mut rows = rows.lock();
                        if let Some(i) = rows.iter().position(|(c, row)| *c == command && row[0] == "!trap") {
                            replies.push(rows.remove(i).1);
                        } else {
                            replies.extend(rows.iter().filter(|(c, _)| *c == command).map(|(_, row)| row.clone()));
                        }
                    }
                    for mut row in replies {
                        // Only what the command asked for
                        if let Some(names) = proplist.as_ref().filter(|_| row[0] == "!re") {
                            row.retain(|w| w == "!re" || names.iter().any(|n| w[1..].split('=').next() == Some(n)));
                        }
                        socket.write_all(&encode_sentence(&row)).await.unwrap();
                    }
                    command.clear();
                    proplist = None;
                    socket.write_all(&encode_sentence(&["!done"])).await.unwrap();
                }
            });
        }
    });
    (port, commands)
}

async fn add_router(app: &TestApp, port: u16) -> Uuid {
    let body = json!({ "name": "Router", "host": "127.0.0.1", "port": port, "username": "u", "password": "p", "deviceType": "RouterOsRouter" });
    app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_client_whose_address_moved_on_is_kept_next_to_the_new_owner() {
    let app = TestApp::new().await;
    let (port, _) = router("", LAN).await;
    let id = add_router(&app, port).await;
    let phone = NewClient { ip: Some("10.9.0.50"), display_name: Some("Phone"), connected: false, ..NewClient::new("AA:BB:CC:00:00:01") };
    client(&app, phone).await;
    // Seen only by its traffic so far; now its real MAC is known
    client(&app, NewClient { ip: Some("10.9.0.50"), ..NewClient::new("02:00:0A:09:00:32") }).await;
    app.sql(r#"UPDATE "Clients" SET "TxBytes" = 7 WHERE "MacAddress" LIKE '02:00:%'"#).await;

    for _ in 0..2 {
        for poll in PollingService::start_device_polls(&app.ctx).await.unwrap() {
            poll.await.unwrap();
        }
        assert_eq!(status(&app, id).await, ("Online".into(), None));
        let clients: Vec<(String, Option<String>, i64, bool)> =
            sqlx::query_as(r#"SELECT "MacAddress","DisplayName","TxBytes","IsConnected" FROM "Clients" ORDER BY "MacAddress""#).fetch_all(&app.db).await.unwrap();
        assert_eq!(clients, [("AA:BB:CC:00:00:01".into(), Some("Phone".into()), 0, false), (LAPTOP.into(), None, 7, true)]);
        app.sql(r#"UPDATE "Devices" SET "PollingIntervalSeconds" = 1"#).await;
        tokio::time::sleep(Duration::from_millis(1100)).await;
    }
}

#[tokio::test]
async fn polls_record_cpu_and_memory_once_a_minute() {
    let app = TestApp::new().await;
    let (port, _) = router("", &[("/system/resource/print", &["!re", "=cpu-load=7", "=free-memory=75", "=total-memory=100"])]).await;
    let id = add_router(&app, port).await;
    let poll = async || {
        app.sql(r#"UPDATE "Devices" SET "PollingIntervalSeconds" = 1"#).await;
        for poll in PollingService::start_device_polls(&app.ctx).await.unwrap() {
            poll.await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(1100)).await;
    };
    let metrics = || async { sqlx::query_as::<_, (f64, i64)>(r#"SELECT "CpuUsage","MemoryUsed" FROM "DeviceMetrics""#).fetch_all(&app.db).await.unwrap() };
    poll().await;
    poll().await;
    assert_eq!(status(&app, id).await, ("Online".into(), None));
    assert_eq!(metrics().await, [(7.0, 25)]);
    // Back after an outage: recorded at once
    app.sql(r#"UPDATE "Devices" SET "Status" = 'Offline'"#).await;
    poll().await;
    assert_eq!(metrics().await.len(), 2);
}

#[tokio::test]
async fn clients_nobody_reports_any_more_go_offline() {
    let app = TestApp::new().await;
    let fresh = client(&app, NewClient::new("AA:BB:CC:00:00:01")).await;
    let idle = client(&app, NewClient::new("AA:BB:CC:00:00:02")).await;
    let gone = client(&app, NewClient::new("AA:BB:CC:00:00:03")).await;
    app.sql(r#"UPDATE "Clients" SET "TxRate" = 100, "RxRate" = 200"#).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "LastSeenAt" = now() - interval '5 minutes' WHERE "Id" = {idle}"#)).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "LastSeenAt" = now() - interval '31 minutes' WHERE "Id" = {gone}"#)).await;
    app.sql(&format!(r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","TxBytes","RxBytes") VALUES ({gone}, now() - interval '2 hours', 0, 0)"#)).await;
    let state = async |id: i64| -> (bool, i64) {
        sqlx::query_as(r#"SELECT "IsConnected","TxRate" + "RxRate" FROM "Clients" WHERE "Id" = $1"#).bind(id).fetch_one(&app.db).await.unwrap()
    };
    let minutes = |m: u64| Duration::from_secs(m * 60);

    // Just started: nobody was polled yet
    PollingService::expire_stale_clients(&app.ctx, minutes(1)).await.unwrap();
    assert_eq!(state(gone).await, (true, 300));
    PollingService::expire_stale_clients(&app.ctx, minutes(10)).await.unwrap();
    assert_eq!((state(fresh).await, state(idle).await, state(gone).await), ((true, 300), (true, 0), (true, 0)));
    PollingService::expire_stale_clients(&app.ctx, minutes(31)).await.unwrap();
    assert_eq!((state(fresh).await, state(idle).await, state(gone).await), ((true, 300), (true, 0), (false, 0)));
    let ended_minutes_ago: f64 = sqlx::query_scalar(r#"SELECT EXTRACT(EPOCH FROM now() - "DisconnectedAt")::float8 / 60 FROM "ClientSessions""#).fetch_one(&app.db).await.unwrap();
    assert!((30.0..33.0).contains(&ended_minutes_ago), "{ended_minutes_ago}");

    // A device polled every ten minutes doesn't refresh its clients more often
    add_router(&app, 1).await;
    app.sql(r#"UPDATE "Devices" SET "PollingIntervalSeconds" = 600"#).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "TxRate" = 100 WHERE "Id" = {idle}"#)).await;
    PollingService::expire_stale_clients(&app.ctx, minutes(60)).await.unwrap();
    assert_eq!(state(idle).await, (true, 100));
}

#[tokio::test]
async fn the_live_map_adds_up_all_devices() {
    use mikrotik_network::polling::dto::ActiveGeoCountryDto;
    let app = TestApp::new().await;
    let country = |code: &str, tx: i64| ActiveGeoCountryDto { country_code: code.into(), country_name: None, connection_count: 1, tx_bytes: tx, rx_bytes: 0 };
    let ids = [add(&app, "A", "127.0.0.5", 1).await, add(&app, "B", "127.0.0.6", 1).await];
    let polling = &app.ctx.ext.polling;
    let devices = [load_device(&app.ctx, ids[0]).await.unwrap().unwrap(), load_device(&app.ctx, ids[1]).await.unwrap().unwrap()];
    polling.publish_geo(&devices[0], vec![country("DE", 5), country("US", 1)]);
    polling.publish_geo(&devices[1], vec![country("US", 10)]);
    let seen: Vec<(String, i64)> = polling.active_geo_countries().into_iter().map(|c| (c.country_code, c.tx_bytes)).collect();
    assert_eq!(seen, [("US".to_string(), 11), ("DE".to_string(), 5)]);
    // A deleted device's traffic leaves the map
    app.sql(&format!(r#"DELETE FROM "Devices" WHERE "Id" = '{}'"#, ids[1])).await;
    drop(PollingService::start_device_polls(&app.ctx).await.unwrap());
    assert_eq!(polling.active_geo_countries().len(), 2);
    assert_eq!(polling.active_geo_countries()[0].country_code, "DE");
}

#[tokio::test]
async fn an_icon_chosen_while_clients_are_synced_is_kept() {
    let app = TestApp::new().await;
    let (port, commands) = router("", LAN).await;
    add_router(&app, port).await;
    let id = client(&app, NewClient { ip: Some("10.9.0.50"), ..NewClient::new(LAPTOP) }).await;
    let polls = PollingService::start_device_polls(&app.ctx).await.unwrap();
    // The sync has loaded the clients and now pings the idle ones
    let started = Instant::now();
    while !commands.lock().iter().any(|c| c == "/ping") {
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", commands.lock());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "laptop" })).await.ok();
    for poll in polls {
        poll.await.unwrap();
    }
    let icon: String = sqlx::query_scalar(r#"SELECT "Icon" FROM "Clients" WHERE "Id" = $1"#).bind(id).fetch_one(&app.db).await.unwrap();
    assert_eq!(icon, "laptop");
}

#[tokio::test]
async fn a_connection_opened_with_old_settings_is_replaced() {
    let app = TestApp::new().await;
    let ((old_port, _), (new_port, commands)) = (router("", LAN).await, router("", LAN).await);
    let id = add_router(&app, old_port).await;
    let before = load_device(&app.ctx, id).await.unwrap().unwrap();
    let poller = mikrotik_network::polling::routeros::RouterOsPoller::default();
    // A poll that started before the edit reconnects after it
    let old = poller.connection(&before, "p").await.unwrap();
    let mut after = before.clone();
    after.port = i32::from(new_port);
    let new = poller.connection(&after, "p").await.unwrap();
    assert!(!Arc::ptr_eq(&old, &new));
    assert_eq!(*commands.lock(), ["/login"]);
    assert!(Arc::ptr_eq(&new, &poller.connection(&after, "p").await.unwrap()));
    assert!(!Arc::ptr_eq(&new, &poller.connection(&after, "changed").await.unwrap()));
}

#[tokio::test]
async fn a_reply_lost_late_in_the_poll_fails_it_and_keeps_the_client_rates() {
    for fatal in ["/ip/firewall/connection/print", "/ipv6/firewall/connection/print"] {
        let app = TestApp::new().await;
        let port = router_that_drops(fatal).await;
        let body = json!({ "name": "Busy", "host": "127.0.0.1", "port": port, "username": "u", "password": "p", "deviceType": "RouterOsRouter" });
        let id: Uuid = app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().parse().unwrap();
        client(&app, NewClient::new("AA:BB:CC:DD:EE:01")).await;
        app.sql(r#"UPDATE "Clients" SET "TxRate" = 1234, "IsConnected" = true, "Source" = 'Mikrotik'"#).await;

        for poll in PollingService::start_device_polls(&app.ctx).await.unwrap() {
            poll.await.unwrap();
        }
        let (state, error) = status(&app, id).await;
        assert_eq!(state, "Offline", "{fatal}: {error:?}");
        assert!(error.unwrap().contains("Connection closed"));
        let rate: i64 = sqlx::query_scalar(r#"SELECT "TxRate" FROM "Clients""#).fetch_one(&app.db).await.unwrap();
        assert_eq!(rate, 1234);
    }
}

const V4: &str = "/ip/firewall/connection/print";
const V6: &str = "/ipv6/firewall/connection/print";

/// One row of a connection table: protocol, from, to, who answers, and the bytes sent by either side.
fn conn(proto: &str, src: &str, dst: &str, reply_src: &str, orig: i64, repl: i64) -> Vec<String> {
    let mut row = vec!["!re".to_string(), format!("=protocol={proto}"), format!("=reply-src-address={reply_src}")];
    row.extend([format!("=src-address={src}"), format!("=dst-address={dst}")]);
    row.extend([format!("=orig-bytes={orig}"), format!("=repl-bytes={repl}")]);
    row
}

fn trap(message: &str) -> Vec<String> {
    vec!["!trap".into(), format!("=message={message}")]
}

/// A hosting setup: servers behind a router whose public addresses are 198.51.100.1 and 2001:db8:ffff::1.
struct Hosting {
    app: TestApp,
    rows: Rows,
}

/// Client, peer, port, sent, received and whether it is the router's own traffic.
type Traffic = (String, Option<String>, i32, i64, i64, bool);

impl Hosting {
    async fn new() -> Hosting {
        Self::on(TestApp::new().await).await
    }

    async fn on(app: TestApp) -> Hosting {
        let rows = Rows::default();
        let (port, _) = router_with("", rows.clone()).await;
        add_router(&app, port).await;
        app.sql(r#"UPDATE "Devices" SET "LanInterfaceList" = 'LAN', "PollingIntervalSeconds" = 1"#).await;
        Hosting { app, rows }
    }

    /// Polls with these connection tables and returns the traffic this poll stored.
    async fn poll(&self, tables: Vec<(&'static str, Vec<String>)>) -> Vec<Traffic> {
        self.app.sql(r#"DELETE FROM "TrafficEntries""#).await;
        self.poll_after(tables).await
    }

    /// The same with what is stored already, for the first poll after a start.
    async fn poll_after(&self, tables: Vec<(&'static str, Vec<String>)>) -> Vec<Traffic> {
        let address = |c, address: &str, interface: &str| (c, vec!["!re".into(), format!("=address={address}"), format!("=interface={interface}")]);
        let mut rows = vec![
            ("/interface/list/member/print", vec!["!re".into(), "=list=LAN".into(), "=interface=servers".into()]),
            address("/ip/address/print", "10.9.0.1/24", "servers"),
            address("/ip/address/print", "198.51.100.1/32", "wan"),
            address("/ipv6/address/print", "2001:db8:9::1/64", "servers"),
            address("/ipv6/address/print", "2001:db8:ffff::1/64", "wan"),
        ];
        rows.extend(tables);
        *self.rows.lock() = rows;
        for poll in PollingService::start_device_polls(&self.app.ctx).await.unwrap() {
            poll.await.unwrap();
        }
        // The next poll is due after a second
        tokio::time::sleep(Duration::from_millis(1100)).await;
        sqlx::query_as(
            r#"SELECT "SourceIp","DestinationIp","Port","TxBytes","RxBytes","IsRouterOriginated" FROM "TrafficEntries" ORDER BY "SourceIp","DestinationIp""#,
        )
        .fetch_all(&self.app.db)
        .await
        .unwrap()
    }

    async fn applications(&self) -> Vec<String> {
        sqlx::query_scalar(r#"SELECT "Application" FROM "TrafficEntries" ORDER BY 1"#).fetch_all(&self.app.db).await.unwrap()
    }
}

fn traffic(client: &str, peer: &str, port: i32, tx: i64, rx: i64, router: bool) -> Traffic {
    (client.into(), Some(peer.into()), port, tx, rx, router)
}

#[tokio::test]
async fn visitors_are_recorded_one_by_one_from_their_first_byte() {
    let hosting = Hosting::new().await;
    let old = |orig, repl| (V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:443", "10.9.0.20:443", orig, repl));
    // Open for who knows how long: its bytes so far don't belong to this poll
    assert_eq!(hosting.poll(vec![old(1_000, 9_000)]).await, []);

    let rows = hosting
        .poll(vec![
            old(1_100, 9_900),
            (V4, conn("tcp", "203.0.113.6:4000", "198.51.100.1:443", "10.9.0.20:443", 300, 700)),
            (V6, conn("tcp", "[2001:db8:5::7]:4000", "[2001:db8:9::20]:443", "[2001:db8:9::20]:443", 30, 70)),
            // To the router itself, and between two networks that are neither its own nor a client's
            (V4, conn("udp", "203.0.113.8:4000", "198.51.100.1:51820", "198.51.100.1:51820", 40, 60)),
            (V4, conn("udp", "203.0.113.9:4000", "192.0.2.1:53", "192.0.2.1:53", 40, 60)),
            // A client's own connection still counts as sent by it
            (V4, conn("tcp", "10.9.0.20:5000", "203.0.113.10:443", "203.0.113.10:443", 11, 22)),
        ])
        .await;
    assert_eq!(
        rows,
        [
            traffic("10.9.0.20", "203.0.113.10", 443, 11, 22, false),
            traffic("10.9.0.20", "203.0.113.5", 443, 900, 100, false),
            traffic("10.9.0.20", "203.0.113.6", 443, 700, 300, false),
            traffic("198.51.100.1", "203.0.113.8", 51820, 60, 40, true),
            traffic("2001:db8:9::20", "2001:db8:5::7", 443, 70, 30, false),
        ]
    );
    let live = hosting.app.ctx.ext.polling.active_connections();
    assert_eq!(hosting.applications().await, ["HTTPS", "HTTPS", "HTTPS", "HTTPS", "WireGuard"]);
    let inbound = |peer: &str| live.iter().find(|c| c.peer_ip == peer).map(|c| (c.is_inbound, c.is_router_originated));
    assert_eq!(inbound("203.0.113.8"), Some((true, true)));
    assert_eq!(inbound("203.0.113.6"), Some((true, false)));
    assert_eq!(inbound("203.0.113.10"), Some((false, false)));
    let mut stored: Vec<(String, Option<bool>)> =
        sqlx::query_as(r#"SELECT "DestinationIp","IsInbound" FROM "TrafficEntries""#).fetch_all(&hosting.app.db).await.unwrap();
    let expected = [("2001:db8:5::7", true), ("203.0.113.10", false), ("203.0.113.5", true), ("203.0.113.6", true), ("203.0.113.8", true)];
    stored.sort();
    assert_eq!(stored, expected.map(|(ip, inbound)| (ip.to_string(), Some(inbound))));
}

#[tokio::test]
async fn visitors_with_a_name_are_stored_under_it_and_do_not_rename_the_service() {
    let hosting = Hosting::new().await;
    let polling = &hosting.app.ctx.ext.polling;
    for ip in ["203.0.113.5", "203.0.113.6"] {
        let name = DnsName { name: "crawler.facebook.com".into(), cname_target: None, from_ptr: false };
        polling.dns_reverse_map.insert(ip.into(), name);
    }
    let visit = |ip: &str| (V4, conn("tcp", &format!("{ip}:4000"), "198.51.100.1:443", "10.9.0.20:443", 10, 20));
    hosting.poll(vec![]).await;
    let rows = hosting.poll(vec![visit("203.0.113.5"), visit("203.0.113.6")]).await;
    // One name, one row
    assert_eq!(rows.iter().map(|r| (r.3, r.4)).collect::<Vec<_>>(), [(40, 20)]);
    assert_eq!(hosting.applications().await, ["HTTPS"]);
    let live = polling.active_connections();
    assert_eq!(live.len(), 2);
    assert!(live.iter().all(|c| c.application == "HTTPS" && c.domain.as_deref() == Some("crawler.facebook.com")), "{live:?}");
}

#[tokio::test]
async fn a_flood_of_visitors_is_stored_in_a_limited_number_of_rows() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let flood = (0..2_000).map(|i| (V4, conn("udp", &format!("198.19.{}.{}:4000", i / 250, i % 250), "198.51.100.1:123", "10.9.0.20:123", 1, 2)));
    let busy = (V4, conn("tcp", "192.0.2.77:4000", "198.51.100.1:443", "10.9.0.20:443", 5_000, 5_000));
    // The servers' own connections are not crowded out
    let own = (0..100).map(|i| (V4, conn("udp", "10.9.0.20:5000", &format!("198.18.0.{i}:53"), &format!("198.18.0.{i}:53"), 1, 0)));
    let rows = hosting.poll(flood.chain([busy]).chain(own).collect()).await;
    assert_eq!(rows.len(), 50 + 1 + 100);
    assert_eq!((rows.iter().map(|r| r.3).sum::<i64>(), rows.iter().map(|r| r.4).sum::<i64>()), (9_100, 7_000));
    assert!(rows.iter().any(|r| r.1.as_deref() == Some("192.0.2.77")), "the busiest visitor keeps its own row");
    let folded: Vec<(Option<String>, i64)> =
        sqlx::query_as(r#"SELECT "DestinationIp","TxBytes" FROM "TrafficEntries" WHERE "Application" = 'Other connections'"#).fetch_all(&hosting.app.db).await.unwrap();
    assert_eq!(folded, [(None, 2 * 1_951)]);
}

#[tokio::test]
async fn small_visitors_of_a_public_service_are_added_up_apart_from_others() {
    let hosting = Hosting::new().await;
    hosting.app.put("/api/v1/ids/services/public", json!({ "client": "10.9.0.20", "protocol": "UDP", "port": 123, "public": true })).await.ok();
    hosting.poll(vec![]).await;
    let visits = |port: i32, n: usize, sent| (0..n).map(move |i| (V4, conn("udp", &format!("198.19.{}.{}:4000", i / 250, i % 250), &format!("198.51.100.1:{port}"), &format!("10.9.0.20:{port}"), 1, sent)));
    // Those stored one by one are others
    hosting.poll(visits(443, 50, 9_000).chain(visits(123, 300, 5)).chain(visits(5000, 200, 7)).collect()).await;
    let sums: Vec<(i32, i64)> =
        sqlx::query_as(r#"SELECT "Port","TxBytes" FROM "TrafficEntries" WHERE "Application" = 'Other connections' ORDER BY 1"#).fetch_all(&hosting.app.db).await.unwrap();
    assert_eq!(sums, [(0, 1_400), (123, 1_500)]);
    // The list of services counts them as before
    let list = hosting.app.get("/api/v1/ids/services").await.ok();
    assert_eq!(list["otherBytes"], 1_600 + 1_800);
    assert!(list["services"].as_array().unwrap().iter().all(|s| s["application"] != "Other connections"), "{list}");
}

#[tokio::test]
async fn own_connections_to_many_unnamed_addresses_are_limited_but_named_ones_never() {
    let hosting = Hosting::new().await;
    for i in 0..20 {
        let name = DnsName { name: format!("host{i}.example"), cname_target: None, from_ptr: false };
        hosting.app.ctx.ext.polling.dns_reverse_map.insert(format!("192.0.2.{i}"), name);
    }
    hosting.poll(vec![]).await;
    let own = |peer: String, sent| (V4, conn("udp", "10.9.0.20:5000", &format!("{peer}:6881"), &format!("{peer}:6881"), sent, 1));
    // The named ones are the smallest
    let named = (0..20).map(|i| own(format!("192.0.2.{i}"), 1));
    let unnamed = (0..600).map(|i| own(format!("198.18.{}.{}", i / 250, i % 250), 10));
    let rows = hosting.poll(named.chain(unnamed).collect()).await;
    assert_eq!((rows.iter().map(|r| r.3).sum::<i64>(), rows.iter().map(|r| r.4).sum::<i64>()), (20 + 6_000, 620));
    let count = |test: fn(&str) -> bool| rows.iter().filter(|r| r.1.as_deref().is_some_and(test)).count();
    assert_eq!(count(|ip| ip.starts_with("192.0.2.")), 20);
    assert_eq!(count(|ip| ip.starts_with("198.18.")), 500);
    let summed: Vec<_> = rows.iter().filter(|r| r.1.is_none()).collect();
    assert_eq!(summed, [&("10.9.0.20".to_string(), None, 0, 1_000, 100, false)]);
}

#[tokio::test]
async fn unanswered_scans_leave_no_traffic_and_no_clients() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let rows = hosting
        .poll(vec![
            (V4, conn("tcp", "203.0.113.5:4000", "10.9.0.77:22", "10.9.0.77:22", 60, 0)),
            (V4, conn("udp", "203.0.113.5:4000", "10.9.0.78:161", "10.9.0.78:161", 60, 0)),
            // Pings a known host doesn't answer
            (V4, conn("icmp", "203.0.113.5", "10.9.0.20", "10.9.0.20", 60, 0)),
            (V6, conn("icmpv6", "2001:db8:5::7", "2001:db8:9::20", "2001:db8:9::20", 60, 0)),
            ("/ipv6/neighbor/print", ["!re", "=address=2001:db8:9::20", "=mac-address=AA:BB:CC:00:00:20", "=interface=servers"].map(String::from).to_vec()),
            ("/ip/arp/print", ["!re", "=address=10.9.0.20", "=mac-address=AA:BB:CC:00:00:20", "=interface=servers", "=complete=true"].map(String::from).to_vec()),
            // Syslog has no answers
            (V4, conn("udp", "203.0.113.5:4000", "10.9.0.20:514", "10.9.0.20:514", 60, 0)),
        ])
        .await;
    assert_eq!(rows, [traffic("10.9.0.20", "203.0.113.5", 514, 0, 60, false)]);
    // An answered ping is traffic, and so are a client's own pings that nobody answers
    let pings = vec![(V4, conn("icmp", "203.0.113.6", "10.9.0.20", "10.9.0.20", 60, 50)), (V4, conn("icmp", "10.9.0.20", "203.0.113.7", "203.0.113.7", 40, 0))];
    assert_eq!(hosting.poll(pings).await, [traffic("10.9.0.20", "203.0.113.6", 0, 50, 60, false), traffic("10.9.0.20", "203.0.113.7", 0, 40, 0, false)]);
    let clients: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "Clients" WHERE "IpAddress" IN ('10.9.0.77','10.9.0.78')"#).fetch_one(&hosting.app.db).await.unwrap();
    assert_eq!(clients, 0);
}

#[tokio::test]
async fn a_connection_that_closes_during_the_read_does_not_cost_the_poll() {
    let hosting = Hosting::new().await;
    let visitor = |table, orig| (table, conn("tcp", "203.0.113.6:4000", "198.51.100.1:443", "10.9.0.20:443", orig, orig / 25));
    hosting.poll(vec![visitor(V4, 100)]).await;
    let vanished = |table, times| std::iter::repeat_n((table, trap("no such item (4)")), times);
    // The last one gives up on IPv6, which leaves IPv4
    for (i, (table, times)) in [(V4, 1), (V6, 1), (V4, 2), (V6, 3)].into_iter().enumerate() {
        let rows = hosting.poll(vanished(table, times).chain([visitor(V4, 150 + 50 * i as i64)]).collect()).await;
        assert_eq!(rows, [traffic("10.9.0.20", "203.0.113.6", 443, 2, 50, false)], "{table} {times}x");
    }
    // Never read: nothing to store, and the next poll makes up for it
    assert_eq!(hosting.poll(vanished(V4, 3).chain([visitor(V4, 350)]).collect()).await, []);
    assert_eq!(hosting.poll(vec![visitor(V4, 400)]).await, [traffic("10.9.0.20", "203.0.113.6", 443, 4, 100, false)]);
}

#[tokio::test]
async fn connections_missed_by_a_failed_ipv6_read_are_not_counted_again() {
    let hosting = Hosting::new().await;
    let visitor = |orig| (V6, conn("tcp", "[2001:db8:5::7]:4000", "[2001:db8:9::20]:443", "[2001:db8:9::20]:443", orig, orig));
    // Not read since the start either: the bytes so far are old
    hosting.poll(vec![(V6, trap("action failed"))]).await;
    assert_eq!(hosting.poll(vec![visitor(1_000)]).await, []);
    assert_eq!(hosting.poll(vec![(V6, trap("action failed"))]).await, []);
    assert_eq!(hosting.poll(vec![visitor(1_010)]).await, [traffic("2001:db8:9::20", "2001:db8:5::7", 443, 10, 10, false)]);
}

#[tokio::test]
async fn pings_between_the_same_two_hosts_are_counted_apart() {
    let hosting = Hosting::new().await;
    let ping = |table, client: &str, peer: &str, id: u16, bytes| {
        let mut row = conn("icmp", client, peer, peer, bytes, bytes);
        row.push(format!("=icmp-id={id}"));
        (table, row)
    };
    let pings = |first, second| {
        [(V4, "10.9.0.20", "203.0.113.6"), (V6, "2001:db8:9::20", "2001:db8:5::7")]
            .into_iter()
            .flat_map(|(table, client, peer)| [ping(table, client, peer, 1, first), ping(table, client, peer, 2, second)])
            .collect()
    };
    let expected = |bytes| [traffic("10.9.0.20", "203.0.113.6", 0, bytes, bytes, false), traffic("2001:db8:9::20", "2001:db8:5::7", 0, bytes, bytes, false)];
    hosting.poll(vec![]).await;
    assert_eq!(hosting.poll(pings(1_000, 50)).await, expected(1_050));
    assert_eq!(hosting.poll(pings(1_010, 60)).await, expected(20));
}

#[tokio::test]
async fn servers_that_connect_to_each_other_have_a_flow_for_each_direction() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    // Mail in both directions, over both families
    let mail = |sent| {
        vec![
            (V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:25", "10.9.0.20:25", sent, 1)),
            (V4, conn("tcp", "10.9.0.20:5000", "203.0.113.5:25", "203.0.113.5:25", 100 * sent, 2)),
            (V6, conn("tcp", "[2001:db8:9::20]:5000", "[2001:db8:5::7]:25", "[2001:db8:5::7]:25", 100 * sent, 2)),
            (V6, conn("tcp", "[2001:db8:5::7]:4000", "[2001:db8:9::20]:25", "[2001:db8:9::20]:25", sent, 1)),
        ]
    };
    hosting.poll(mail(10)).await;
    let mut flows = hosting.app.ctx.ext.polling.active_connections();
    flows.sort_by_key(|c| (c.client_ip.clone(), c.is_inbound));
    let seen: Vec<_> = flows.iter().map(|c| (c.client_ip.as_str(), c.is_inbound, c.tx_bytes, c.rx_bytes, c.connection_count)).collect();
    let expected = |ip| [(ip, false, 1_000, 2, 1), (ip, true, 1, 10, 1)];
    assert_eq!(seen, [expected("10.9.0.20"), expected("2001:db8:9::20")].concat());
    let ids: std::collections::HashSet<_> = flows.iter().map(|c| &c.id).collect();
    assert_eq!(ids.len(), 4);

    // One direction ends, and only that one is closed
    hosting.poll(mail(10).into_iter().step_by(2).collect()).await;
    let mut open: Vec<_> = hosting.app.ctx.ext.polling.active_connections().into_iter().map(|c| (c.client_ip, c.is_inbound, c.is_open)).collect();
    open.sort();
    let of = |ip: &str, inbound, open| (ip.to_string(), inbound, open);
    assert_eq!(open, [of("10.9.0.20", false, false), of("10.9.0.20", true, true), of("2001:db8:9::20", false, true), of("2001:db8:9::20", true, false)]);
}

#[tokio::test]
async fn a_client_that_uses_the_sites_public_address_talks_to_the_server_behind_it() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let rows = hosting
        .poll(vec![
            (V4, conn("tcp", "10.9.0.21:5000", "198.51.100.1:443", "10.9.0.20:8443", 10, 20)),
            (V6, conn("tcp", "[2001:db8:9::21]:5000", "[2001:db8:ffff::1]:443", "[2001:db8:9::20]:8443", 10, 20)),
            // What the router answers itself, and what leads to the internet
            (V4, conn("udp", "10.9.0.21:5000", "10.9.0.1:53", "10.9.0.1:53", 10, 20)),
            (V4, conn("tcp", "10.9.0.21:5000", "203.0.113.5:443", "203.0.113.5:443", 10, 20)),
        ])
        .await;
    assert_eq!(
        rows,
        [
            traffic("10.9.0.21", "10.9.0.1", 53, 10, 20, false),
            traffic("10.9.0.21", "10.9.0.20", 443, 10, 20, false),
            traffic("10.9.0.21", "203.0.113.5", 443, 10, 20, false),
            traffic("2001:db8:9::21", "2001:db8:9::20", 443, 10, 20, false),
        ]
    );
    assert!(hosting.app.ctx.ext.polling.active_connections().iter().all(|c| !c.is_inbound));
}

/// A DNS server that answers every question with one host name after a while.
async fn dns_server(name: &'static str, delay: Duration) -> u16 {
    use hickory_proto::op::{Message, OpCode};
    use hickory_proto::rr::{Name, RData, Record, rdata::PTR};
    let socket = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
    let port = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok((len, from)) = socket.recv_from(&mut buf).await {
            let (query, socket) = (Message::from_vec(&buf[..len]).unwrap(), socket.clone());
            tokio::spawn(async move {
                let mut answer = Message::response(query.metadata.id, OpCode::Query);
                let question = query.queries[0].clone();
                answer.add_answer(Record::from_rdata(question.name().clone(), 60, RData::PTR(PTR(Name::from_ascii(name).unwrap()))));
                answer.add_query(question);
                tokio::time::sleep(delay).await;
                socket.send_to(&answer.to_vec().unwrap(), from).await.unwrap();
            });
        }
    });
    port
}

#[tokio::test]
async fn a_name_that_arrives_after_the_poll_is_used_by_the_next_one() {
    use hickory_resolver::config::{ConnectionConfig, NameServerConfig, ResolverConfig};
    let mut server = NameServerConfig::udp([127, 0, 0, 1].into());
    let mut connection = ConnectionConfig::udp();
    connection.port = dns_server("visitor.example.", Duration::from_secs(3)).await;
    server.connections = vec![connection];
    let config = ResolverConfig::from_parts(None, vec![], vec![server]);
    let resolver = hickory_resolver::TokioResolver::builder_with_config(config, Default::default()).build().unwrap();
    let hosting = Hosting::on(TestApp::with_state_and_tokens(|state| state.ext.resolver = resolver).await).await;

    let visitor = |bytes| (V4, conn("tcp", "203.0.113.6:4000", "198.51.100.1:443", "10.9.0.20:443", bytes, bytes));
    let domains = async || -> Vec<Option<String>> {
        sqlx::query_scalar(r#"SELECT "DestinationDomain" FROM "TrafficEntries""#).fetch_all(&hosting.app.db).await.unwrap()
    };
    hosting.poll(vec![]).await;
    hosting.poll(vec![visitor(10)]).await;
    assert_eq!(domains().await, [None]);
    let started = Instant::now();
    while !hosting.app.ctx.ext.polling.dns_reverse_map.contains_key("203.0.113.6") {
        assert!(started.elapsed() < Duration::from_secs(10), "the late answer was lost");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    hosting.poll(vec![visitor(20)]).await;
    assert_eq!(domains().await, [Some("visitor.example".to_string())]);
}

#[tokio::test]
async fn slow_reverse_dns_does_not_hold_up_the_poll() {
    let hosting = Hosting::new().await;
    // Every lookup slot is taken
    let _permits = PTR_LOOKUP_GATE.acquire_many(PTR_LOOKUP_CONCURRENCY as u32).await.unwrap();
    let started = Instant::now();
    hosting.poll(vec![(V4, conn("tcp", "203.0.113.6:4000", "198.51.100.1:443", "10.9.0.20:443", 1, 1))]).await;
    assert_eq!(hosting.app.ctx.ext.polling.active_connections().len(), 1);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[tokio::test]
async fn a_handshake_state_means_that_none_of_the_connections_got_further() {
    let hosting = Hosting::new().await;
    let with = |source_port: i32, port: i32, state: &str| {
        let mut row = conn("tcp", &format!("203.0.113.5:{source_port}"), &format!("198.51.100.1:{port}"), &format!("10.9.0.20:{port}"), 1, 1);
        row.push(format!("=tcp-state={state}"));
        (V4, row)
    };
    hosting.poll(vec![with(1, 443, "syn-recv"), with(2, 443, "established"), with(3, 443, "syn-sent"), with(4, 80, "syn-sent"), with(5, 80, "syn-recv")]).await;
    let live = hosting.app.ctx.ext.polling.active_connections();
    let state = |port| live.iter().find(|c| c.port == Some(port)).and_then(|c| c.tcp_state.clone()).unwrap();
    assert_eq!(state(443), "established");
    assert!(state(80).starts_with("syn-"));
}

fn with_state((table, mut row): (&'static str, Vec<String>), state: &str) -> (&'static str, Vec<String>) {
    row.push(format!("=tcp-state={state}"));
    (table, row)
}

/// Rule, client address, peer and port of the recorded incidents.
async fn incidents(app: &TestApp) -> Vec<(String, Option<String>, Option<String>, Option<i32>)> {
    app.ctx.ext.ids.flush(&app.ctx).await.unwrap();
    sqlx::query_as(r#"SELECT "RuleId","ClientIp","PeerIp","Port" FROM "IdsIncidents" ORDER BY 1,2,3,4"#).fetch_all(&app.db).await.unwrap()
}

#[tokio::test]
async fn a_flood_of_half_open_connections_is_reported_and_counts_no_visitors() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    // As a server answers them: RouterOS calls the state syn-recv
    let half_open = |i: usize| {
        let v4 = conn("tcp", &format!("198.18.{}.{}:4000", i / 250, i % 250), "198.51.100.1:443", "10.9.0.20:443", 60, 60);
        let v6 = conn("tcp", &format!("[2001:db8:5::{i:x}]:4000"), "[2001:db8:9::20]:443", "[2001:db8:9::20]:443", 80, 80);
        [with_state((V4, v4), "syn-recv"), with_state((V6, v6), "syn-recv")]
    };
    let real = with_state((V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:443", "10.9.0.20:443", 300, 700)), "established");
    let rows = hosting.poll((0..500).flat_map(half_open).chain([real]).collect()).await;
    assert_eq!(rows, [traffic("10.9.0.20", "203.0.113.5", 443, 700, 300, false)]);
    let live = hosting.app.ctx.ext.polling.active_connections();
    assert_eq!(live.iter().filter(|c| c.tcp_state.as_deref() == Some("syn-received")).count(), 1_000);
    let floods: Vec<_> = incidents(&hosting.app).await.into_iter().filter(|i| i.0 == "inbound-flood").map(|i| i.1.unwrap()).collect();
    assert_eq!(floods, ["10.9.0.20", "2001:db8:9::20"]);
}

#[tokio::test]
async fn hosts_of_other_sites_and_vpns_are_no_visitors_from_the_internet() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    // Agents and web interfaces that only other sites reach: no port forward, and nothing the internet could use
    let from = |peer: &str, port: i32| (V4, conn("tcp", &format!("{peer}:40000"), &format!("10.9.0.20:{port}"), &format!("10.9.0.20:{port}"), 300, 700));
    let from_v6 = |peer: &str| (V6, conn("tcp", &format!("[{peer}]:40000"), "[2001:db8:9::20]:8006", "[2001:db8:9::20]:8006", 300, 700));
    let sites = vec![from("10.200.0.9", 6556), from("172.20.1.9", 8006), from("192.168.77.9", 80), from("100.64.3.9", 22), from_v6("fd00:77::9")];
    let rows = hosting.poll(sites.clone()).await;
    assert_eq!(rows.len(), 5, "their traffic is still recorded");
    assert_eq!(services(&hosting.app).await.0, []);
    assert!(hosting.app.ctx.ext.polling.active_connections().iter().all(|c| c.is_inbound), "and they did open the connections");
    // One of them is on the internet, too
    hosting.poll(sites.into_iter().chain([from("203.0.113.5", 8006), from("203.0.113.6", 8006)]).collect()).await;
    assert_eq!(services(&hosting.app).await.0, [("10.9.0.20".to_string(), Some(8006), 2, 0)]);
}

#[tokio::test]
async fn late_answers_of_a_service_are_no_connections_of_its_own() {
    const NAT: &str = "/ip/firewall/nat/print";
    let hosting = Hosting::new().await;
    let forward = ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=443", "=to-ports=8443", "=to-addresses=10.9.0.20"].map(String::from).to_vec();
    let visit_v4 = with_state((V4, conn("tcp", "203.0.113.5:40001", "198.51.100.1:2222", "10.9.0.21:22", 300, 700)), "time-wait");
    // RouterOS 7 has the ports in fields of their own
    let mut visit_v6 = with_state((V6, conn("tcp", "2001:db8:5::7", "2001:db8:9::20", "2001:db8:9::20", 300, 700)), "established");
    visit_v6.1.extend(["=src-port=40001", "=dst-port=80", "=reply-src-port=8080"].map(String::from));
    let refused = with_state((V4, conn("tcp", "203.0.113.5:40009", "198.51.100.1:81", "10.9.0.21:81", 60, 40)), "close");
    let upnp = ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=8999", "=to-addresses=10.9.0.21", "=dynamic=true"].map(String::from).to_vec();
    hosting.poll(vec![(NAT, forward), (NAT, upnp), visit_v4, visit_v6, refused]).await;

    // The router restarted: it knows none of the connections any more, and the servers go on talking
    let late = |port: usize| with_state((V4, conn("tcp", "10.9.0.20:8443", &format!("203.0.113.5:{port}"), &format!("203.0.113.5:{port}"), 52, 0)), "established");
    let rows = hosting
        .poll((22_000..22_020).map(late).chain([
            with_state((V4, conn("tcp", "10.9.0.21:22", "203.0.113.6:25372", "203.0.113.6:25372", 900, 100)), "established"),
            with_state((V6, conn("tcp", "[2001:db8:9::20]:8080", "[2001:db8:5::7]:40001", "[2001:db8:5::7]:40001", 500, 0)), "established"),
        ]).collect())
        .await;
    assert_eq!(
        rows,
        [
            // Under the ports the visitors used
            traffic("10.9.0.20", "203.0.113.5", 443, 20 * 52, 0, false),
            traffic("10.9.0.21", "203.0.113.6", 2222, 900, 100, false),
            traffic("2001:db8:9::20", "2001:db8:5::7", 80, 500, 0, false),
        ]
    );
    let live = hosting.app.ctx.ext.polling.active_connections();
    let open: Vec<_> = live.iter().filter(|c| c.is_open).map(|c| c.is_inbound).collect();
    assert_eq!(open, [true; 3]);
    let ids = incidents(&hosting.app).await;
    assert!(ids.iter().all(|i| i.0 == "port-forward"), "twenty answered visitors are no port scan: {ids:?}");

    // What the servers open themselves stays theirs
    let own = |table, src: &str, dst: &str, state: &str| with_state((table, conn("tcp", src, dst, dst, 100, 100)), state);
    let mut own = vec![
        own(V4, "10.9.0.20:8443", "203.0.113.70:9001", "syn-sent"),
        own(V4, "10.9.0.20:8443", "203.0.113.69:9001", "syn-recv"),
        // Forwarded with UPnP, and nobody came
        own(V4, "10.9.0.21:8999", "203.0.113.68:9001", "established"),
        // Late answers to clients in the LAN and to the router
        own(V4, "10.9.0.20:8443", "10.9.0.30:51000", "established"),
        own(V6, "[2001:db8:9::20]:8080", "[2001:db8:9::30]:51000", "established"),
        own(V4, "10.9.0.20:8443", "198.51.100.1:51000", "established"),
        own(V4, "10.9.0.20:40000", "203.0.113.71:9001", "established"),
        own(V4, "10.9.0.20:443", "203.0.113.72:9001", "established"),
        own(V4, "10.9.0.21:81", "203.0.113.73:9001", "established"),
        own(V4, "10.9.0.20:8443", "203.0.113.74:443", "established"),
        own(V6, "[2001:db8:9::20]:40000", "[2001:db8:5::9]:9001", "established"),
    ];
    // Peer-to-peer hosts contact others from the port they are reached at
    own.push((V4, conn("udp", "10.9.0.20:8443", "203.0.113.75:9001", "203.0.113.75:9001", 100, 0)));
    hosting.poll(own).await;
    let live = hosting.app.ctx.ext.polling.active_connections();
    let mut outgoing: Vec<_> = live.iter().filter(|c| c.is_open).map(|c| (c.peer_ip.as_str(), c.port, c.is_inbound)).collect();
    outgoing.sort();
    let of = |peer, port| (peer, Some(port), false);
    assert_eq!(
        outgoing,
        [of("10.9.0.30", 51000), of("198.51.100.1", 51000), of("2001:db8:5::9", 9001), of("2001:db8:9::30", 51000), of("203.0.113.68", 9001), of("203.0.113.69", 9001), of("203.0.113.70", 9001), of("203.0.113.71", 9001), of("203.0.113.72", 9001), of("203.0.113.73", 9001), of("203.0.113.74", 443), of("203.0.113.75", 9001)]
    );
}

#[tokio::test]
async fn port_forwards_tell_late_answers_from_the_first_poll_on() {
    // MikroNet was restarted along with the router
    let hosting = Hosting::new().await;
    let forward = ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=443", "=to-ports=8443", "=to-addresses=10.9.0.20"].map(String::from).to_vec();
    let late = |sent| with_state((V4, conn("tcp", "10.9.0.20:8443", "203.0.113.5:22404", "203.0.113.5:22404", sent, 0)), "established");
    hosting.poll(vec![("/ip/firewall/nat/print", forward), late(52)]).await;
    let flows = || hosting.app.ctx.ext.polling.active_connections().into_iter().filter(|c| c.is_open).map(|c| (c.port, c.source_port, c.is_inbound)).collect::<Vec<_>>();
    assert_eq!(flows(), [(Some(443), Some(22404), true)]);
    // The forward is gone from the router now, but the service still answers
    hosting.poll(vec![late(104)]).await;
    assert_eq!(flows(), [(Some(443), Some(22404), true)]);
}

/// Port, whether it is incoming, and peer of the open flows.
fn open_flows(hosting: &Hosting) -> Vec<(i32, bool, String)> {
    let live = hosting.app.ctx.ext.polling.active_connections();
    let mut open: Vec<_> = live.into_iter().filter(|c| c.is_open).map(|c| (c.port.unwrap(), c.is_inbound, c.peer_ip)).collect();
    open.sort();
    open
}

/// The first packet the router sees is the server's.
fn late(proto: &str, src: &str, dst: &str) -> (&'static str, Vec<String>) {
    let row = (if src.starts_with('[') { V6 } else { V4 }, conn(proto, src, dst, dst, 900, 0));
    if proto == "tcp" { with_state(row, "established") } else { row }
}

#[tokio::test]
async fn services_on_high_ports_answer_late_as_well() {
    const NAT: &str = "/ip/firewall/nat/print";
    let hosting = Hosting::new().await;
    let forward = || (NAT, ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=40800", "=to-addresses=10.9.0.20"].map(String::from).to_vec());
    let visit = |table, src: &str, dst: &str| with_state((table, conn("tcp", src, dst, dst, 300, 700)), "established");
    let setup = || {
        vec![
            forward(),
            visit(V6, "[2001:db8:5::7]:40001", "[2001:db8:9::20]:50000"),
            // A server that answers the client late looks like a visitor of the port the client chose
            visit(V6, "[2001:db8:5::8]:443", "[2001:db8:9::20]:50001"),
        ]
    };
    hosting.poll(setup()).await;
    let answers = (0..20).map(|i| late("tcp", "10.9.0.20:40800", &format!("203.0.113.5:{}", 51_000 + i)));
    let others = [
        late("tcp", "[2001:db8:9::20]:50000", "[2001:db8:5::9]:51000"),
        late("tcp", "[2001:db8:9::20]:50001", "[2001:db8:5::10]:9001"),
        late("tcp", "10.9.0.20:40801", "203.0.113.6:9001"),
    ];
    hosting.poll([forward()].into_iter().chain(answers).chain(others).collect()).await;
    assert_eq!(
        open_flows(&hosting),
        [
            (9001, false, "2001:db8:5::10".to_string()),
            (9001, false, "203.0.113.6".into()),
            (40800, true, "203.0.113.5".into()),
            (50000, true, "2001:db8:5::9".into()),
        ]
    );
    let found = incidents(&hosting.app).await;
    assert!(found.iter().all(|i| i.0 == "port-forward"), "twenty answered visitors are no port scan: {found:?}");
}

#[tokio::test]
async fn a_udp_service_answers_late_only_if_it_is_marked_as_public() {
    let hosting = Hosting::new().await;
    let forward = || ("/ip/firewall/nat/print", ["!re", "=action=dst-nat", "=protocol=udp", "=dst-port=3478", "=to-ports=13478", "=to-addresses=10.9.0.20"].map(String::from).to_vec());
    let answers = || {
        vec![
            forward(),
            late("udp", "10.9.0.20:13478", "203.0.113.5:51000"),
            late("udp", "[2001:db8:9::20]:9987", "[2001:db8:5::7]:51001"),
            // Not the port the client has
            late("udp", "10.9.0.20:3478", "203.0.113.6:51002"),
            // A time server asks others from its own port
            late("udp", "[2001:db8:9::20]:9987", "[2001:db8:5::8]:123"),
        ]
    };
    let peers = |flows: Vec<(i32, bool, String)>| flows.into_iter().filter(|f| f.1).map(|f| (f.0, f.2)).collect::<Vec<_>>();
    hosting.poll(vec![forward()]).await;
    hosting.poll(answers()).await;
    assert_eq!(peers(open_flows(&hosting)), [], "a peer-to-peer client would do the same");
    let mark = async |client: &str, port: i32, public: bool| {
        hosting.app.put("/api/v1/ids/services/public", json!({ "client": client, "protocol": "UDP", "port": port, "public": public })).await.ok();
    };
    mark("10.9.0.20", 3478, true).await;
    mark("2001:db8:9::20", 9987, true).await;
    hosting.poll(answers()).await;
    assert_eq!(peers(open_flows(&hosting)), [(3478, "203.0.113.5".to_string()), (9987, "2001:db8:5::7".into())]);
    mark("2001:db8:9::20", 9987, false).await;
    hosting.poll(answers()).await;
    assert_eq!(peers(open_flows(&hosting)), [(3478, "203.0.113.5".to_string())]);
}

#[tokio::test]
async fn a_service_marked_as_public_answers_late_before_its_first_visitor() {
    let hosting = Hosting::new().await;
    let answers = || vec![late("tcp", "10.9.0.20:8443", "203.0.113.5:51000"), late("tcp", "[2001:db8:9::20]:50000", "[2001:db8:5::7]:51000")];
    hosting.poll(answers()).await;
    assert!(open_flows(&hosting).iter().all(|f| !f.1));
    for (client, port) in [("10.9.0.20", 8443), ("2001:db8:9::20", 50_000)] {
        hosting.app.put("/api/v1/ids/services/public", json!({ "client": client, "protocol": "TCP", "port": port, "public": true })).await.ok();
    }
    hosting.poll(answers()).await;
    assert_eq!(open_flows(&hosting), [(8443, true, "203.0.113.5".to_string()), (50_000, true, "2001:db8:5::7".into())]);
}

#[tokio::test]
async fn services_are_known_from_the_stored_traffic_after_a_start() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    let stored_from = async |peer: &str, client: &str, port: i32, sent: i32, inbound: bool, hours: i32| {
        app.sql(&format!(
            r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationIp","IsRouterOriginated","IsInbound")
               SELECT "Id", now() - interval '{hours} hours', 'x', 'TCP', {port}, {sent}, 50, '{client}', '{peer}', false, {inbound} FROM "Devices""#
        ))
        .await;
    };
    let stored = async |client: &str, port, sent, inbound, hours| stored_from("203.0.113.99", client, port, sent, inbound, hours).await;
    stored("2001:db8:9::20", 443, 100, true, 23).await;
    // Two visitors of a high port. A single one may be a server that answered the client late
    for peer in ["2001:db8:5::98", "2001:db8:5::99"] {
        stored_from(peer, "2001:db8:9::20", 50_000, 100, true, 1).await;
    }
    stored_from("2001:db8:5::99", "2001:db8:9::20", 50_001, 100, true, 1).await;
    stored("10.9.0.20", 8080, 100, true, 1).await;
    // Forwarded to another port of the client
    stored("10.9.0.20", 2222, 100, true, 1).await;
    // Too long ago, never answered, and a connection of its own
    stored("10.9.0.21", 443, 100, true, 25).await;
    stored("10.9.0.22", 443, 0, true, 1).await;
    stored("10.9.0.23", 443, 100, false, 1).await;
    let forward = ("/ip/firewall/nat/print", ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=2222", "=to-ports=22", "=to-addresses=10.9.0.20"].map(String::from).to_vec());
    let v4 = ["10.9.0.20:8080", "10.9.0.20:22", "10.9.0.20:2222", "10.9.0.21:443", "10.9.0.22:443", "10.9.0.23:443"];
    let answers = v4.iter().enumerate().map(|(i, src)| late("tcp", src, &format!("203.0.113.{i}:51000")));
    let v6 = [(443, 7), (50_000, 8), (50_001, 9)].map(|(port, peer)| late("tcp", &format!("[2001:db8:9::20]:{port}"), &format!("[2001:db8:5::{peer}]:51000")));
    hosting.poll_after([forward].into_iter().chain(v6).chain(answers).collect()).await;
    let of = |port, inbound, peer: &str| (port, inbound, peer.to_string());
    assert_eq!(
        open_flows(&hosting),
        [
            of(443, true, "2001:db8:5::7"),
            of(2222, true, "203.0.113.1"),
            of(8080, true, "203.0.113.0"),
            of(50000, true, "2001:db8:5::8"),
            of(51000, false, "2001:db8:5::9"),
            of(51000, false, "203.0.113.2"),
            of(51000, false, "203.0.113.3"),
            of(51000, false, "203.0.113.4"),
            of(51000, false, "203.0.113.5"),
        ]
    );
}

#[tokio::test]
async fn a_client_that_opens_connections_from_the_port_it_is_reached_at_has_no_late_answers() {
    let hosting = Hosting::new().await;
    // A peer-to-peer client: others reach it on 6881, and it connects to them from there
    let visit = || {
        [
            with_state((V4, conn("tcp", "203.0.113.5:40001", "198.51.100.1:6881", "10.9.0.20:6881", 300, 700)), "established"),
            with_state((V6, conn("tcp", "[2001:db8:5::5]:40001", "[2001:db8:9::20]:6881", "[2001:db8:9::20]:6881", 300, 700)), "established"),
        ]
    };
    hosting.poll(visit().to_vec()).await;
    let to = |last: i32, state: &str| {
        let own = |table, src: &str, dst: String| with_state((table, conn("tcp", src, &dst, &dst, 500, 500)), state);
        [own(V4, "10.9.0.20:6881", format!("203.0.113.{last}:6882")), own(V6, "[2001:db8:9::20]:6881", format!("[2001:db8:5::{last}]:6882"))]
    };
    hosting.poll(visit().into_iter().chain(to(6, "syn-sent")).chain(to(7, "established")).collect()).await;
    // The first one gets further
    hosting.poll(visit().into_iter().chain(to(6, "established")).chain(to(8, "established")).collect()).await;
    let outgoing: Vec<_> = open_flows(&hosting).into_iter().filter(|f| f.0 == 6882).map(|f| (f.1, f.2)).collect();
    assert_eq!(outgoing, ["2001:db8:5::6", "2001:db8:5::8", "203.0.113.6", "203.0.113.8"].map(|p| (false, p.to_string())));
}

#[tokio::test]
async fn a_client_that_scans_from_an_unknown_port_is_still_reported() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let scan = |port: usize| with_state((V4, conn("tcp", "10.9.0.20:8443", &format!("203.0.113.5:{port}"), &format!("203.0.113.5:{port}"), 52, 0)), "established");
    hosting.poll((22_000..22_020).map(scan).collect()).await;
    assert_eq!(incidents(&hosting.app).await, [("port-scan".to_string(), Some("10.9.0.20".to_string()), Some("203.0.113.5".to_string()), None)]);
}

#[tokio::test]
async fn a_public_mark_follows_a_load_balancer_address_to_another_node() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    let arp = |ip: &str, node: &str| ("/ip/arp/print", ["!re", "=interface=servers", "=complete=true"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")]).collect());
    let visit = |bytes| {
        move |(outside, ip): (&str, &str)| (V4, conn("tcp", &format!("203.0.113.5:{bytes}"), &format!("{outside}:443"), &format!("{ip}:443"), bytes, bytes))
    };
    let both = [("198.51.100.1", "10.9.0.202"), ("198.51.100.2", "10.9.0.205")];
    let nodes = |of_202: &str| vec![arp("10.9.0.20", "0A"), arp("10.9.0.21", "0B"), arp("10.9.0.202", of_202), arp("10.9.0.205", "0A")];
    let unmarked = async || {
        incidents(app).await;
        sqlx::query_scalar::<_, String>(r#"SELECT "Key" FROM "IdsIncidents" WHERE "AcknowledgedAt" IS NULL AND "RuleId" = 'port-forward' ORDER BY 1"#).fetch_all(&app.db).await.unwrap()
    };
    let on = |ip: &str| (ip.to_string(), Some(443), 1, 0);

    hosting.poll(nodes("0A").into_iter().chain(both.map(visit(1_000))).collect()).await;
    hosting.poll(nodes("0A").into_iter().chain(both.map(visit(2_000))).collect()).await;
    let macs: Vec<Option<String>> = sqlx::query_scalar(r#"SELECT DISTINCT "SourceMac" FROM "TrafficEntries""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(macs, [Some("AA:BB:CC:00:00:0A".to_string())], "both on one node");
    let (mut listed, _) = services(app).await;
    listed.sort();
    assert_eq!(listed, [on("10.9.0.202"), on("10.9.0.205")]);
    assert_eq!(unmarked().await, ["port-forward|10.9.0.202|TCP|443", "port-forward|10.9.0.205|TCP|443"]);

    app.put("/api/v1/ids/services/public", json!({ "client": "10.9.0.202", "protocol": "TCP", "port": 443, "public": true })).await.ok();
    assert_eq!(unmarked().await, ["port-forward|10.9.0.205|TCP|443"], "the other service on that node was not marked");

    // The node goes away, and another one takes over the address
    app.sql(r#"DELETE FROM "ArpEntries" WHERE "IpAddress" = '10.9.0.202'"#).await;
    hosting.poll(nodes("0B").into_iter().chain(both.map(visit(3_000))).collect()).await;
    let list = app.get("/api/v1/ids/services").await.ok();
    let of = |ip: &str| list["services"].as_array().unwrap().iter().find(|s| s["clientIp"] == ip).map(|s| (s["clientKey"].clone(), s["public"].is_object())).unwrap();
    assert_eq!(of("10.9.0.202"), (json!("AA:BB:CC:00:00:0B"), true));
    assert_eq!(of("10.9.0.205"), (json!("AA:BB:CC:00:00:0A"), false));
    assert_eq!(unmarked().await, ["port-forward|10.9.0.205|TCP|443"]);
    let recorded: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "IdsIncidents" WHERE "RuleId" = 'port-forward'"#).fetch_one(&app.db).await.unwrap();
    assert_eq!(recorded, 2, "no new incident after the move");
}

/// Address, port, visitors and number of port forwards of each published service, and how many routers weren't read.
async fn services(app: &TestApp) -> (Vec<(String, Option<i64>, i64, usize)>, usize) {
    let list = app.get("/api/v1/ids/services").await.ok();
    let of = |s: &serde_json::Value| {
        (s["clientIp"].as_str().unwrap().to_string(), s["port"].as_i64(), s["visitors"].as_i64().unwrap(), s["portForwards"].as_array().unwrap().len())
    };
    (list["services"].as_array().unwrap().iter().map(of).collect(), list["unreadRouters"].as_array().unwrap().len())
}

#[tokio::test]
async fn port_forwards_are_matched_with_the_visitors_that_used_them() {
    const NAT: &str = "/ip/firewall/nat/print";
    let hosting = Hosting::new().await;
    let rule = |to: &str, extra: &[&str]| {
        let base = ["!re", "=action=dst-nat", "=protocol=tcp", "=dst-port=2222", "=to-ports=22"].map(str::to_string);
        base.into_iter().chain([format!("=to-addresses={to}")]).chain(extra.iter().map(|w| w.to_string())).collect::<Vec<_>>()
    };
    // A slow or refused read of other tables doesn't matter
    hosting.poll(vec![("/ip/firewall/address-list/print", trap("timeout"))]).await;
    assert_eq!(services(&hosting.app).await, (vec![], 0));

    let hosting = Hosting::new().await;
    assert_eq!(services(&hosting.app).await, (vec![], 1), "not read yet");
    // The router has no IPv6 NAT menu; the second rule redirects the LAN's own traffic
    let nat = vec![(NAT, rule("10.9.0.20", &[])), (NAT, rule("10.9.0.21", &["=in-interface-list=LAN"])), ("/ipv6/firewall/nat/print", trap("no such command prefix"))];
    hosting.poll(nat).await;
    assert_eq!(services(&hosting.app).await, (vec![("10.9.0.20".into(), Some(2222), 0, 1)], 0));
    // The visitor connects to the router's port, and the client answers from its own
    hosting.poll(vec![(V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:2222", "10.9.0.20:22", 300, 700))]).await;
    assert_eq!(services(&hosting.app).await, (vec![("10.9.0.20".into(), Some(2222), 1, 1)], 0));
    // The ServicesByAddress migration writes such keys
    hosting.app.ctx.ext.ids.flush(&hosting.app.ctx).await.unwrap();
    let keys: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "IdsIncidents" WHERE "RuleId" = 'port-forward'"#).fetch_all(&hosting.app.db).await.unwrap();
    assert_eq!(keys, ["port-forward|10.9.0.20|TCP|2222"]);
    // A read that failed isn't an empty list
    let refused = Hosting::new().await;
    let id: uuid::Uuid = sqlx::query_scalar(r#"SELECT "Id" FROM "Devices""#).fetch_one(&refused.app.db).await.unwrap();
    let known = hosting.app.ctx.ext.ids.port_forwards()[0].1.to_vec();
    refused.app.ctx.ext.ids.observe_port_forwards(id, known);
    refused.poll(vec![(NAT, trap("not enough permissions"))]).await;
    assert_eq!(services(&refused.app).await, (vec![("10.9.0.20".into(), Some(2222), 0, 1)], 0));
    // Without lists set for the device, the router's own tell what the LAN is, if it says where the internet is
    for (routes_refused, forwards) in [(false, 1), (true, 2)] {
        let hosting = Hosting::new().await;
        hosting.app.sql(r#"UPDATE "Devices" SET "LanInterfaceList" = NULL"#).await;
        let re = |words: &[&str]| ["!re"].iter().chain(words).map(|w| w.to_string()).collect::<Vec<_>>();
        let mut tables = vec![
            (NAT, rule("10.9.0.20", &[])),
            (NAT, rule("10.9.0.21", &["=in-interface-list=LAN"])),
            ("/interface/list/print", re(&["=name=LAN", "=include=", "=exclude="])),
            ("/interface/print", re(&["=name=servers", "=type=bridge"])),
            ("/interface/print", re(&["=name=wan", "=type=ether"])),
            ("/ip/route/print", re(&["=dst-address=0.0.0.0/0", "=gateway=198.51.100.2", "=immediate-gw=198.51.100.2%wan", "=active=true"])),
        ];
        if routes_refused {
            tables.extend(vec![("/ip/route/print", trap("not enough permissions")); 20]);
        }
        hosting.poll(tables).await;
        assert_eq!(services(&hosting.app).await.0.len(), forwards, "routes refused: {routes_refused}");
    }
    // A removed router takes its forwards along
    let ids = &hosting.app.ctx.ext.ids;
    let router = ids.port_forwards()[0].0;
    ids.forget_device(router);
    assert!(ids.port_forwards().is_empty());
}

#[tokio::test]
async fn ports_that_were_only_probed_are_no_exposed_services() {
    const NAT: &str = "/ip/firewall/nat/print";
    let hosting = Hosting::new().await;
    let forward = |ports: &str| (NAT, ["!re", "=action=dst-nat", "=protocol=udp", "=to-addresses=10.9.0.20"].map(String::from).into_iter().chain([format!("=dst-port={ports}")]).collect());
    let known = |ip: &str, mac: &str| ("/ip/arp/print", ["!re", "=interface=servers", "=complete=true"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address={mac}")]).collect());
    let to_range = || (NAT, ["!re", "=action=dst-nat", "=protocol=udp", "=to-addresses=10.9.0.30-10.9.0.39", "=dst-port=2055"].map(String::from).to_vec());
    let setup = || vec![forward("49152-65535"), forward("514"), to_range(), known("10.9.0.33", "AA:BB:CC:00:00:33"), known("10.9.0.20", "AA:BB:CC:00:00:20"), known("2001:db8:9::20", "AA:BB:CC:00:00:20")];
    hosting.poll(setup()).await;
    let udp = |port: i32, answered| (V4, conn("udp", "203.0.113.5:4000", &format!("198.51.100.1:{port}"), &format!("10.9.0.20:{port}"), 60, answered));
    let probes = (0..20).map(|i| udp(50_000 + i, 0));
    let probe_v6 = (V6, conn("udp", "[2001:db8:5::7]:4000", "[2001:db8:9::20]:161", "[2001:db8:9::20]:161", 60, 0));
    let netflow = (V4, conn("udp", "203.0.113.5:4000", "198.51.100.1:2055", "10.9.0.33:2055", 60, 0));
    // Answered ones, in the open range and beside it. A syslog server never answers, but it has a forward of its own
    let rows = hosting.poll(setup().into_iter().chain(probes).chain([probe_v6, udp(50_100, 80), udp(3478, 80), udp(514, 0), netflow]).collect()).await;
    assert_eq!(rows.len(), 25, "all of it is traffic");
    let exposed: Vec<_> = incidents(&hosting.app).await.into_iter().filter(|i| i.0 == "port-forward").map(|i| (i.1.unwrap(), i.3)).collect();
    assert_eq!(exposed, [("10.9.0.20".to_string(), Some(3478)), ("10.9.0.20".to_string(), Some(50_100))]);
    let (mut listed, _) = services(&hosting.app).await;
    listed.sort();
    let row = |port, forwards| ("10.9.0.20".to_string(), Some(port), 1, forwards);
    assert_eq!(listed, [row(514, 1), row(3478, 0), row(50_100, 1), ("10.9.0.33".to_string(), Some(2055), 1, 1)]);
    // Marked as public, one is listed whatever it sent
    hosting.app.put("/api/v1/ids/services/public", json!({ "client": "10.9.0.20", "protocol": "UDP", "port": 50_007, "public": true })).await.ok();
    assert!(services(&hosting.app).await.0.contains(&row(50_007, 1)));
}

#[tokio::test]
async fn risky_ports_and_vpns_that_never_answered_are_not_exposed() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let v4 = |proto: &str, port: i32, sent| (V4, conn(proto, "203.0.113.5:4000", &format!("198.51.100.1:{port}"), &format!("10.9.0.20:{port}"), 44, sent));
    let v6 = |proto: &str, port: i32, sent| {
        let service = format!("[2001:db8:9::20]:{port}");
        (V6, conn(proto, "[2001:db8:5::7]:4000", &service, &service, 64, sent))
    };
    let attempts = |sent, state: &str| {
        let tcp = [v4("tcp", 3389, sent), v6("tcp", 445, sent)].map(|row| with_state(row, state));
        tcp.into_iter().chain([v4("udp", 1194, sent), v6("udp", 1194, sent)]).collect::<Vec<_>>()
    };
    hosting.poll(attempts(0, "syn-sent")).await;
    assert_eq!(incidents(&hosting.app).await, []);
    hosting.poll(attempts(700, "established")).await;
    let exposed: Vec<_> = incidents(&hosting.app).await.into_iter().map(|i| (i.0, i.1.unwrap(), i.3)).collect();
    let of = |rule: &str, ip: &str, port| (rule.to_string(), ip.to_string(), Some(port));
    assert_eq!(exposed, [of("risky-port", "10.9.0.20", 3389), of("risky-port", "2001:db8:9::20", 445), of("vpn-tunnel", "10.9.0.20", 1194), of("vpn-tunnel", "2001:db8:9::20", 1194)]);
}

#[tokio::test]
async fn an_incident_from_before_the_upgrade_goes_on_with_the_next_visitor() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    // As the ServicesByAddress migration leaves an incident of 1.1.4
    app.sql(
        r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","ClientIp","Protocol","Port","Inbound","FirstSeenAt","LastSeenAt","ResolvedAt","HitCount","AcknowledgedAt","AcknowledgedBy")
           VALUES ('port-forward|10.9.0.20|443', 'port-forward', 1, 't', '', '10.9.0.20', 'TCP', 443, true, now() - interval '3 hours', now() - interval '2 hours', now() - interval '2 hours', 5, now(), 'me')"#,
    )
    .await;
    sqlx::raw_sql(include_str!("../../migrations/20261228200000_ServiceIncidentProtocol.sql")).execute(&app.db).await.unwrap();
    hosting.poll(vec![]).await;
    hosting.poll(vec![(V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:443", "10.9.0.20:443", 300, 700))]).await;
    assert_eq!(incidents(app).await.len(), 1);
    let of: (String, bool, Option<String>) =
        sqlx::query_as(r#"SELECT "Key", "ResolvedAt" IS NULL, "AcknowledgedBy" FROM "IdsIncidents""#).fetch_one(&app.db).await.unwrap();
    assert_eq!(of, ("port-forward|10.9.0.20|TCP|443".into(), true, Some("me".into())));
}

#[tokio::test]
async fn a_visitor_of_several_ports_is_recorded_for_each() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    let visit = |port: i32, sent| (V4, conn("tcp", &format!("203.0.113.5:4{port:04}"), &format!("198.51.100.1:{port}"), &format!("10.9.0.20:{port}"), sent, 10 * sent));
    let own = |port: i32| (V4, conn("tcp", &format!("10.9.0.20:4{port:04}"), &format!("203.0.113.9:{port}"), &format!("203.0.113.9:{port}"), 7, 1));
    let mail = || vec![visit(25, 1), visit(465, 20), visit(587, 300), own(465), own(587)];
    let mut rows = hosting.poll(mail()).await;
    rows.sort_by_key(|r| (r.1.clone(), r.2));
    let visits = [25, 465, 587].into_iter().zip([1, 20, 300]).map(|(port, sent)| traffic("10.9.0.20", "203.0.113.5", port, 10 * sent, sent, false)).collect::<Vec<_>>();
    assert_eq!(rows[..3], visits);
    assert_eq!((rows.len(), rows[3].3, rows[3].4), (4, 14, 2), "what the server itself opens is still one row per application");
    assert_eq!(hosting.applications().await, ["Email (SMTP)"; 4]);
    // Also under a name that is only known after the first look
    let name = DnsName { name: "mail.example".into(), cname_target: None, from_ptr: true };
    hosting.app.ctx.ext.polling.dns_reverse_map.insert("203.0.113.5".into(), name);
    hosting.poll(vec![]).await;
    assert_eq!(hosting.poll(mail()).await.len(), 4);
}

#[tokio::test]
async fn flows_beyond_the_limit_of_the_live_list_are_left_out_but_not_closed() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    // Visitors of a time server: one request each, and the router remembers them for minutes
    let visitor = |i: usize| (V4, conn("udp", &format!("198.18.{}.{}:4000", i / 250, i % 250), "198.51.100.1:123", "10.9.0.20:123", 1_000, 1_000));
    let idle = (V4, conn("tcp", "10.9.0.21:5000", "203.0.113.9:443", "203.0.113.9:443", 10, 10));
    let login = (V4, conn("tcp", "203.0.113.5:4000", "198.51.100.1:22", "10.9.0.20:22", 5, 5));
    let flood = |n: usize| (0..n).map(visitor).chain([idle.clone()]).collect::<Vec<_>>();
    let list = async |query: &str| {
        let r = hosting.app.get(&format!("/api/v1/connections/active?limit=2000&{query}")).await;
        let left_out: usize = r.headers["x-unlisted-connections"].to_str().unwrap().parse().unwrap();
        let rows: Vec<(String, i64, bool)> = r.json().as_array().unwrap().iter().map(|c| (c["clientIp"].as_str().unwrap().into(), c["port"].as_i64().unwrap(), c["isOpen"].as_bool().unwrap())).collect();
        (rows, left_out)
    };
    hosting.poll(flood(1_500)).await;
    let (rows, left_out) = list("").await;
    assert_eq!((rows.len(), left_out), (1_501, 0));

    hosting.poll(flood(2_100)).await;
    hosting.poll(flood(2_100).into_iter().chain([login.clone()]).collect()).await;
    let (rows, left_out) = list("").await;
    assert_eq!((rows.len(), left_out), (2_000, 102));
    assert!(rows.iter().all(|r| r.2), "none of them closed");
    for small in [("10.9.0.21".to_string(), 443, true), ("10.9.0.20".to_string(), 22, true)] {
        assert!(rows.contains(&small), "{small:?} is crowded out");
    }
    // Only those of the chosen client count
    assert_eq!(list("client=10.9.0.21").await, (vec![("10.9.0.21".into(), 443, true)], 0));
    assert_eq!(list("client=10.9.0.20").await.1, 102);

    // The visitors that are really gone did close
    hosting.poll(flood(100)).await;
    let (rows, left_out) = list("maxClosedSeconds=60&client=10.9.0.20").await;
    let open = rows.iter().filter(|r| r.2).count();
    assert_eq!((open, left_out), (100, 0));
    assert!(rows.len() > 1_000, "{}", rows.len());
    let first_ten = hosting.app.get("/api/v1/connections/active?limit=10&client=10.9.0.20").await;
    assert_eq!((first_ten.json().as_array().unwrap().len(), first_ten.headers["x-unlisted-connections"].to_str().unwrap()), (10, "90"));
}

#[tokio::test]
async fn a_short_live_list_keeps_a_quarter_for_flows_with_a_detection() {
    let hosting = Hosting::new().await;
    hosting.poll(vec![]).await;
    // Nobody marked the service as public, so all of its visitors have one
    let visits = (0..20).map(|i| (V4, conn("udp", &format!("198.18.0.{i}:4000"), "198.51.100.1:123", "10.9.0.20:123", 10, 10)));
    let own = (0..20).map(|i| (V4, conn("tcp", "10.9.0.21:5000", &format!("203.0.113.{i}:443"), &format!("203.0.113.{i}:443"), 9_000, 9_000)));
    hosting.poll(visits.chain(own).collect()).await;
    let app = &hosting.app;
    let r = app.request_with_headers(axum::http::Method::GET, "/api/v1/connections/active?limit=8", None, Some(&app.admin_token), &[("origin", "http://localhost:5173")]).await;
    assert_eq!(r.headers["x-unlisted-connections"], "32");
    assert_eq!(r.headers["access-control-expose-headers"], "x-unlisted-connections");
    let rows = r.json();
    let incoming = rows.as_array().unwrap().iter().filter(|c| c["isInbound"] == true).count();
    assert_eq!((rows.as_array().unwrap().len(), incoming), (8, 2));
}

#[tokio::test]
async fn hosts_behind_a_point_to_point_address_or_another_router_are_clients() {
    let hosting = Hosting::new().await;
    let re = |words: &[&str]| ["!re"].iter().chain(words).map(|w| w.to_string()).collect::<Vec<_>>();
    let setup = || {
        vec![
            ("/ip/address/print", re(&["=address=198.51.100.128/32", "=network=198.51.100.129", "=interface=servers"])),
            ("/ip/address/print", re(&["=address=10.66.0.1/24", "=network=10.66.0.0", "=interface=servers", "=disabled=true"])),
            ("/ip/route/print", re(&["=dst-address=0.0.0.0/0", "=gateway=198.51.100.2", "=immediate-gw=198.51.100.2%wan", "=active=true"])),
            ("/ip/route/print", re(&["=dst-address=10.70.0.0/24", "=gateway=10.9.0.2", "=immediate-gw=10.9.0.2%servers", "=active=true"])),
            ("/ip/route/print", re(&["=dst-address=10.77.0.0/24", "=gateway=wireguard1", "=immediate-gw=wireguard1", "=active=true"])),
            ("/ipv6/route/print", re(&["=dst-address=2001:db8:70::/64", "=gateway=fe80::2%servers", "=immediate-gw=fe80::2%servers", "=active=true"])),
        ]
    };
    hosting.poll(setup()).await;
    let visit = |ip: &str| match ip.contains(':') {
        true => (V6, conn("tcp", "[2001:db8:5::7]:4000", &format!("[{ip}]:443"), &format!("[{ip}]:443"), 3, 7)),
        false => (V4, conn("tcp", "203.0.113.5:4000", &format!("{ip}:443"), &format!("{ip}:443"), 3, 7)),
    };
    let visits = ["198.51.100.129", "10.70.0.5", "2001:db8:70::5", "10.66.0.5", "10.77.0.5"].map(visit);
    // The other way, a host behind the other router was no client either
    let own = (V4, conn("tcp", "10.70.0.6:5000", "203.0.113.9:443", "203.0.113.9:443", 7, 3));
    let rows = hosting.poll(setup().into_iter().chain(visits).chain([own]).collect()).await;
    assert_eq!(rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), ["10.70.0.5", "10.70.0.6", "198.51.100.129", "2001:db8:70::5"]);
    let (mut listed, _) = services(&hosting.app).await;
    listed.sort();
    assert_eq!(listed.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), ["10.70.0.5", "198.51.100.129", "2001:db8:70::5"]);
}

#[tokio::test]
async fn load_balancer_addresses_an_admin_muted_are_no_arp_spoofing() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    let arp = |ip: String, node: &str| ("/ip/arp/print", ["!re", "=interface=servers", "=complete=true"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")]).collect());
    // Six load balancer addresses on node A, some of which move to node B
    let nodes = |moved: i32| {
        let pool = (200..206).map(move |i| arp(format!("10.9.0.{i}"), if i < 200 + moved { "0B" } else { "0A" }));
        pool.chain([arp("10.9.0.20".into(), "0A"), arp("10.9.0.21".into(), "0B")]).collect::<Vec<_>>()
    };
    let found = async || incidents(app).await.into_iter().filter(|i| i.0.starts_with("arp-")).map(|i| (i.0, i.1)).collect::<Vec<_>>();
    let pool = json!({ "ruleIds": ["arp-conflict", "arp-multi-ip"], "clients": ["10.9.0.200/29"] });
    let mute = app.post("/api/v1/ids/suppressions", pool).await.json();
    hosting.poll(nodes(0)).await;
    hosting.poll(nodes(2)).await;
    assert_eq!(found().await, []);

    // An address of another host is still reported, and without the mute all of it
    let taken = |rows: Vec<(&'static str, Vec<String>)>| rows.into_iter().chain([arp("10.9.0.30".into(), "0B"), arp("10.9.0.31".into(), "0C")]).collect::<Vec<_>>();
    hosting.poll(taken(nodes(2))).await;
    hosting.poll(nodes(2).into_iter().chain([arp("10.9.0.30".into(), "0C"), arp("10.9.0.31".into(), "0C")]).collect()).await;
    assert_eq!(found().await, [("arp-conflict".to_string(), Some("10.9.0.30".to_string()))]);
    assert_eq!(app.delete(&format!("/api/v1/ids/suppressions/{}", mute["id"].as_str().unwrap())).await.status, 204);
    hosting.poll(nodes(0)).await;
    let rules: Vec<_> = found().await.into_iter().map(|i| i.0).collect();
    assert!(rules.contains(&"arp-multi-ip".to_string()) && rules.iter().filter(|r| *r == "arp-conflict").count() == 3, "{rules:?}");
}

#[tokio::test]
async fn a_mute_for_lesser_findings_does_not_hide_arp_spoofing() {
    for mute in [json!({ "maxSeverity": "info" }), json!({ "maxSeverity": "info", "clients": ["10.9.0.0/24"] })] {
        let hosting = Hosting::new().await;
        assert_eq!(hosting.app.post("/api/v1/ids/suppressions", mute.clone()).await.status, 201);
        let taken = (100..106).map(|i| ("/ip/arp/print", ["!re", "=interface=servers", "=complete=true", "=mac-address=AA:BB:CC:00:00:0A"].map(String::from).into_iter().chain([format!("=address=10.9.0.{i}")]).collect()));
        hosting.poll(taken.collect()).await;
        assert!(incidents(&hosting.app).await.iter().any(|i| i.0 == "arp-multi-ip"), "{mute}");
    }
}

#[tokio::test]
async fn shared_addresses_are_no_ones_own_and_no_arp_spoofing() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    let row = |table: &'static str, ip: &str, node: &str| (table, ["!re", "=interface=servers", "=complete=true", "=status=reachable"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")]).collect::<Vec<_>>());
    let arp = |ip: &str, node: &str| row("/ip/arp/print", ip, node);
    // The router lists the pool before the nodes' own addresses
    let nodes = |moved: i32| {
        let pool = (200..206).map(|i| arp(&format!("10.9.0.{i}"), if i < 200 + moved { "0B" } else { "0A" })).collect::<Vec<_>>();
        pool.into_iter().chain([row("/ipv6/neighbor/print", "2001:db8:9::200", if moved > 0 { "0B" } else { "0A" }), arp("10.9.0.20", "0A"), arp("10.9.0.21", "0B")]).collect::<Vec<_>>()
    };
    let addresses = async || sqlx::query_as::<_, (String, Option<String>)>(r#"SELECT "MacAddress", "IpAddress" FROM "Clients" ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    let of = |a: &str, b: &str| [("AA:BB:CC:00:00:0A".to_string(), Some(a.to_string())), ("AA:BB:CC:00:00:0B".to_string(), Some(b.to_string()))];
    let found = async || incidents(app).await.into_iter().filter(|i| i.0.starts_with("arp-")).map(|i| (i.0, i.1)).collect::<Vec<_>>();
    let entry = app.post("/api/v1/shared-addresses", json!({ "name": "Ingress", "addresses": ["10.9.0.200/29", "2001:db8:9::200"] })).await.json();

    hosting.poll(nodes(0)).await;
    assert_eq!(addresses().await, of("10.9.0.20", "10.9.0.21"));
    hosting.poll(nodes(2)).await;
    assert_eq!(addresses().await, of("10.9.0.20", "10.9.0.21"));
    assert_eq!(found().await, []);
    let listed = app.get("/api/v1/shared-addresses").await.ok();
    let holders: Vec<_> = listed[0]["holders"].as_array().unwrap().iter().map(|h| (h["ip"].as_str().unwrap(), h["mac"].as_str().unwrap().split_at(15).1)).collect();
    assert_eq!(holders, [("10.9.0.200", "0B"), ("10.9.0.201", "0B"), ("10.9.0.202", "0A"), ("10.9.0.203", "0A"), ("10.9.0.204", "0A"), ("10.9.0.205", "0A"), ("2001:db8:9::200", "0B")]);

    // A node whose own address left the ARP table keeps it, also when its row is gone and another router's view counts
    hosting.poll(vec![arp("10.9.0.200", "0B"), arp("10.9.0.20", "0A")]).await;
    assert_eq!(addresses().await, of("10.9.0.20", "10.9.0.21"));
    app.sql(r#"DELETE FROM "ArpEntries""#).await;
    hosting.poll(vec![arp("10.9.0.200", "0B"), arp("10.9.0.20", "0A")]).await;
    assert_eq!(addresses().await, of("10.9.0.20", "10.9.0.21"));

    // Another address that moves is still reported, and so is the pool once it isn't listed any more
    hosting.poll(nodes(0).into_iter().chain([arp("10.9.0.30", "0A")]).collect()).await;
    hosting.poll(nodes(0).into_iter().chain([arp("10.9.0.30", "0B")]).collect()).await;
    assert_eq!(found().await, [("arp-conflict".to_string(), Some("10.9.0.30".to_string()))]);
    assert_eq!(app.delete(&format!("/api/v1/shared-addresses/{}", entry["id"].as_str().unwrap())).await.status, 204);
    hosting.poll(nodes(2)).await;
    let mut moved: Vec<_> = found().await.into_iter().filter(|i| i.0 == "arp-conflict").filter_map(|i| i.1).collect();
    moved.sort();
    assert_eq!(moved, ["10.9.0.200", "10.9.0.201", "10.9.0.30", "2001:db8:9::200"]);
}

#[tokio::test]
async fn a_node_seen_only_with_a_shared_address_and_ipv6_keeps_its_ipv4_and_its_byte_count() {
    let hosting = Hosting::new().await;
    let app = &hosting.app;
    let row = |table: &'static str, ip: &str, node: &str| (table, ["!re", "=interface=servers", "=complete=true", "=status=reachable"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")]).collect::<Vec<_>>());
    let arp = |ip: &str, node: &str| row("/ip/arp/print", ip, node);
    let v6 = || row("/ipv6/neighbor/print", "2001:db8:9::20", "0A");
    let flow = |bytes| (V6, conn("tcp", "[2001:db8:9::20]:40000", "[2001:db8:5::7]:443", "[2001:db8:5::7]:443", bytes, bytes));
    let node = async || sqlx::query_as::<_, (Option<String>, i64)>(r#"SELECT "IpAddress", "TxBytes" FROM "Clients" WHERE "MacAddress" = 'AA:BB:CC:00:00:0A'"#).fetch_one(&app.db).await.unwrap();
    app.post("/api/v1/shared-addresses", json!({ "name": "VIP", "addresses": ["10.9.0.200"] })).await;
    let own = || Some("10.9.0.20".to_string());

    hosting.poll(vec![arp("10.9.0.20", "0A"), v6(), flow(1_000)]).await;
    let (ip, before) = node().await;
    assert_eq!(ip, own());
    // The router forgot the node's own IPv4 address, and MikroNet its ARP row
    app.sql(r#"DELETE FROM "ArpEntries""#).await;
    hosting.poll(vec![arp("10.9.0.200", "0A"), v6(), flow(3_000)]).await;
    assert_eq!(node().await, (own(), before + 2_000));

    // Meanwhile another host got the address: only that one has it in the ARP rows
    hosting.poll(vec![arp("10.9.0.20", "0A"), v6()]).await;
    hosting.poll(vec![arp("10.9.0.200", "0A"), v6(), arp("10.9.0.20", "0B")]).await;
    let rows: Vec<(String, String)> = sqlx::query_as(r#"SELECT "MacAddress", "IpAddress" FROM "ArpEntries" ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(rows, [("AA:BB:CC:00:00:0A".to_string(), "10.9.0.200".to_string()), ("AA:BB:CC:00:00:0B".into(), "10.9.0.20".into())]);
    assert_eq!(node().await.0.as_deref(), Some("10.9.0.200"), "nor does the client list have it twice");
}

#[tokio::test]
async fn an_ipv6_address_that_moves_is_reported_if_the_router_reaches_its_old_host() {
    let hosting = Hosting::new().await;
    let row = |table: &'static str, ip: String, node: &str, more: &[&str]| {
        let words = ["!re".to_string(), "=interface=servers".into(), format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")];
        (table, words.into_iter().chain(more.iter().map(|w| w.to_string())).collect::<Vec<_>>())
    };
    let nd = |ip: String, node: &str, more: &[&str]| row("/ipv6/neighbor/print", ip, node, more);
    let reachable = ["=status=reachable"];
    // What is left of each host in the router's tables once another one has its address, and whether it is reported
    let left = |node: &str| match node {
        "10" => vec![nd("fe80::10".into(), node, &["=status=stale"]), row("/ip/arp/print", "10.9.0.10".into(), node, &["=complete=true", "=status=stale"])],
        "11" => vec![nd("fe80::11".into(), node, &reachable)],
        "12" => vec![row("/ip/arp/print", "10.9.0.12".into(), node, &["=complete=true"])], // RouterOS 6
        "13" => vec![row("/ip/arp/print", "10.9.0.13".into(), node, &["=complete=false"])],
        "14" => vec![nd("fe80::14".into(), node, &[])],
        _ => vec![row("/ip/arp/print", "10.9.0.15".into(), node, &["=complete=true", "=status=reachable"])],
    };
    let nodes = ["10", "11", "12", "13", "14", "15"];
    let taken = || {
        // The new host has many addresses of its own, listed first
        let own = (0..12).map(|i| nd(format!("2001:db8:9::b:{i}"), "0B", &reachable));
        own.chain(nodes.iter().map(|n| nd(format!("2001:db8:9::{n}"), "0B", &reachable))).chain(nodes.iter().flat_map(|n| left(n))).collect::<Vec<_>>()
    };
    let found = async || {
        let mut ips: Vec<_> = incidents(&hosting.app).await.into_iter().filter(|i| i.0 == "arp-conflict").filter_map(|i| i.1).collect();
        ips.sort();
        ips
    };

    hosting.poll(nodes.iter().map(|n| nd(format!("2001:db8:9::{n}"), n, &reachable)).collect()).await;
    hosting.poll(taken()).await;
    assert_eq!(found().await, ["2001:db8:9::11", "2001:db8:9::12", "2001:db8:9::15"]);
    // One that was idle answers again
    hosting.poll(taken().into_iter().chain([nd("fe80::1:10".into(), "10", &reachable)]).collect()).await;
    assert_eq!(found().await, ["2001:db8:9::10", "2001:db8:9::11", "2001:db8:9::12", "2001:db8:9::15"]);
}

#[tokio::test]
async fn a_managed_device_in_a_shared_range_is_still_watched_unless_it_is_listed_itself() {
    for (host, ip, addresses, reported) in [
        ("10.9.0.5", "10.9.0.5", json!(["10.9.0.0/24"]), true),
        ("10.9.0.5", "10.9.0.5", json!(["10.9.0.0/24", "10.9.0.5"]), false),
        ("2001:DB8:9:0::5", "2001:db8:9::5", json!(["2001:db8:9::/64"]), true),
        ("2001:DB8:9:0::5", "2001:db8:9::5", json!(["2001:db8:9::/64", "2001:db8:9::5"]), false),
    ] {
        let hosting = Hosting::new().await;
        let app = &hosting.app;
        // Known to the detection, but gone before the next poll, which would connect to it
        device(app, "Switch").await;
        app.sql(&format!(r#"UPDATE "Devices" SET "Host" = '{host}' WHERE "Name" = 'Switch'"#)).await;
        app.ctx.ext.ids.refresh_roster(&app.ctx).await.unwrap();
        app.sql(r#"DELETE FROM "Devices" WHERE "Name" = 'Switch'"#).await;
        app.post("/api/v1/shared-addresses", json!({ "name": "LAN", "addresses": addresses })).await;
        let arp = |ip: &str, node: &str| (if ip.contains(':') { "/ipv6/neighbor/print" } else { "/ip/arp/print" }, ["!re", "=interface=servers", "=complete=true", "=status=reachable"].map(String::from).into_iter().chain([format!("=address={ip}"), format!("=mac-address=AA:BB:CC:00:00:{node}")]).collect::<Vec<_>>());
        for node in ["0A", "0B"] {
            hosting.poll(vec![arp(ip, node), arp("10.9.0.20", "0A"), arp("10.9.0.21", "0B")]).await;
        }
        let found: Vec<_> = incidents(app).await.into_iter().filter(|i| i.0 == "arp-conflict").map(|i| i.1).collect();
        assert_eq!(found, if reported { vec![Some(ip.to_string())] } else { vec![] }, "{addresses}");
    }
}
