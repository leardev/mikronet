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

/// Answers every command with an empty list, but hangs up on `fatal`.
async fn router_that_drops(fatal: &'static str) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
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
                    command.clear();
                    socket.write_all(&encode_sentence(&["!done"])).await.unwrap();
                }
            });
        }
    });
    port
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
