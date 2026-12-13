use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use uuid::Uuid;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use mikrotik_network::api::devices::load_device;
use mikrotik_network::polling::routeros_client::encode_sentence;
use mikrotik_network::polling::service::PollingService;

use crate::common::{NewClient, TestApp, client};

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
    let commands = Commands::default();
    let log = commands.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let log = log.clone();
            tokio::spawn(async move {
                let mut command = String::new();
                while let Ok(first) = socket.read_u8().await {
                    let len = if first & 0x80 == 0 { first as usize } else { ((first & 0x3F) as usize) << 8 | socket.read_u8().await.unwrap() as usize };
                    if len > 0 {
                        let mut word = vec![0u8; len];
                        socket.read_exact(&mut word).await.unwrap();
                        if command.is_empty() {
                            command = String::from_utf8(word).unwrap();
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
                    for (_, row) in rows.iter().filter(|(c, _)| *c == command) {
                        socket.write_all(&encode_sentence(row)).await.unwrap();
                    }
                    command.clear();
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
