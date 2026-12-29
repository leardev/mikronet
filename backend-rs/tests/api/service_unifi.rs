//! Reading a UniFi console, against a simulated one.

use axum::Router;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use mikrotik_network::polling::service::PollingService;
use serde_json::{Value, json};

use crate::common::{NewClient, TestApp, client};

/// Answers with `pages`, keyed by the path below the site.
async fn console(pages: Value) -> String {
    let site = move |Path(path): Path<String>| async move {
        pages.get(&path).map_or(StatusCode::NOT_FOUND.into_response(), |page| axum::Json(page.clone()).into_response())
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/proxy/network/integration/v1/sites/s1/{*path}", axum::routing::get(site));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

async fn connect(app: &TestApp, url: &str) {
    sqlx::query(
        r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","PollingIntervalSeconds","ConnectionStatus","CreatedAt")
           VALUES ($1,$2,$3,'s1',true,60,'Unknown',now())
           ON CONFLICT ("Id") DO UPDATE SET "ApiHost" = $2"#,
    )
    .bind(uuid::Uuid::from_u128(1))
    .bind(url)
    .bind(app.ctx.creds.protect("key"))
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_console_adds_its_devices_networks_and_clients_to_the_known_ones() {
    let app = TestApp::new().await;
    client(&app, NewClient { ip: Some("10.9.0.50"), display_name: Some("Phone"), ..NewClient::new("AA:BB:CC:00:00:01") }).await;
    app.sql(r#"UPDATE "Clients" SET "Source" = 'Mikrotik'"#).await;
    let url = console(json!({
        "devices": { "data": [
            { "id": "d1", "macAddress": "aa:bb:cc:00:01:01", "ipAddress": "10.9.0.5", "name": "Hallway", "model": "U6", "state": "ONLINE", "firmwareVersion": "6.6", "features": ["accessPoint"] },
            { "id": "d2", "macAddress": "aa:bb:cc:00:01:02", "name": "Desk", "features": ["switching"] },
        ] },
        "devices/d1/statistics/latest": { "uptimeSec": 3600 },
        "clients": { "data": [
            { "type": "WIRELESS", "id": "c1", "name": "phone", "ipAddress": "10.9.0.51", "macAddress": "aa:bb:cc:00:00:01" },
            { "type": "WIRED", "id": "c2", "name": "printer", "ipAddress": "10.9.0.52", "macAddress": "aa:bb:cc:00:00:02" },
        ] },
        "clients/c1": { "uplinkDeviceId": "d1", "wifiTechnology": "802.11ax", "channel": 36, "rssi": 40, "signal": -55, "uptime": 60 },
        "clients/c2": { "uplinkDeviceId": "d2", "wiredRateMbps": 1000, "txBytes": 100, "rxBytes": 200, "txRate": 1, "rxRate": 2 },
        "networks": { "data": [{ "name": "Default", "enabled": true, "vlanId": 1, "management": "GATEWAY" }] },
    }))
    .await;
    connect(&app, &url).await;
    PollingService::poll_unifi(&app.ctx).await;

    let status: String = sqlx::query_scalar(r#"SELECT "ConnectionStatus" FROM "UnifiConfigs""#).fetch_one(&app.db).await.unwrap();
    assert_eq!(status, "Connected");
    let devices: Vec<(String, Option<String>, Option<i64>)> =
        sqlx::query_as(r#"SELECT "Name","DeviceType","UptimeSeconds"::bigint FROM "UnifiDevices" ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(devices, [("Desk".into(), Some("Switch".into()), None), ("Hallway".into(), Some("AP".into()), Some(3600))]);
    assert_eq!(app.count("UnifiNetworks").await, 1);
    type Row = (String, Option<String>, String, Option<bool>, Option<String>, Option<i32>, Option<i32>);
    let clients = async || -> Vec<Row> {
        sqlx::query_as(r#"SELECT upper("MacAddress"),"IpAddress","Source","IsWired","UplinkDeviceMac","WifiChannel","LinkSpeedMbps" FROM "Clients" ORDER BY 1"#)
            .fetch_all(&app.db)
            .await
            .unwrap()
    };
    let phone = ("AA:BB:CC:00:00:01".into(), Some("10.9.0.51".into()), "Multiple".into(), Some(false), Some("AA:BB:CC:00:01:01".into()), Some(36), None);
    let printer = ("AA:BB:CC:00:00:02".into(), Some("10.9.0.52".into()), "UniFi".into(), Some(true), Some("AA:BB:CC:00:01:02".into()), None, Some(1000));
    assert_eq!(clients().await, [phone, printer]);

    // Gone from the console: the client only UniFi knew is offline, the other one is the router's to judge
    let empty = json!({ "data": [] });
    connect(&app, &console(json!({ "devices": empty, "clients": empty, "networks": empty })).await).await;
    PollingService::poll_unifi(&app.ctx).await;
    let online: Vec<bool> = sqlx::query_scalar(r#"SELECT "IsConnected" FROM "Clients" ORDER BY upper("MacAddress")"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(online, [true, false]);
}

#[tokio::test]
async fn a_console_that_fails_changes_only_its_status() {
    let app = TestApp::new().await;
    client(&app, NewClient::new("AA:BB:CC:00:00:01")).await;
    connect(&app, &console(json!({})).await).await;
    PollingService::poll_unifi(&app.ctx).await;
    let status: String = sqlx::query_scalar(r#"SELECT "ConnectionStatus" FROM "UnifiConfigs""#).fetch_one(&app.db).await.unwrap();
    assert_ne!(status, "Connected");
    assert_eq!(app.count("Clients").await, 1);
}

#[tokio::test]
async fn a_shared_address_the_console_reports_does_not_replace_a_clients_own() {
    let app = TestApp::new().await;
    client(&app, NewClient { ip: Some("10.9.0.20"), ..NewClient::new("AA:BB:CC:00:00:01") }).await;
    client(&app, NewClient { ip: Some("10.9.0.200"), ..NewClient::new("AA:BB:CC:00:00:02") }).await;
    app.post("/api/v1/shared-addresses", json!({ "name": "VIP", "addresses": ["10.9.0.200"] })).await;
    let url = console(json!({
        "devices": { "data": [] },
        "clients": { "data": [
            { "type": "WIRED", "id": "c1", "ipAddress": "10.9.0.200", "macAddress": "aa:bb:cc:00:00:01" },
            { "type": "WIRED", "id": "c2", "ipAddress": "10.9.0.21", "macAddress": "aa:bb:cc:00:00:02" },
        ] },
        "networks": { "data": [] },
    }))
    .await;
    connect(&app, &url).await;
    PollingService::poll_unifi(&app.ctx).await;
    let ips: Vec<Option<String>> = sqlx::query_scalar(r#"SELECT "IpAddress" FROM "Clients" ORDER BY upper("MacAddress")"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(ips, [Some("10.9.0.20".to_string()), Some("10.9.0.21".to_string())]);
}
