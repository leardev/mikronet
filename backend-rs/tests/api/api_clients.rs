use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::common::{As, NewClient, TestApp, client};

async fn add(app: &TestApp, mac: &str, ip: &str, hostname: &str) -> i64 {
    client(app, NewClient { ip: Some(ip), hostname: Some(hostname), first_seen_days_ago: 1, ..NewClient::new(mac) }).await
}

async fn list(app: &TestApp, query: &str) -> Vec<Value> {
    app.get_as(&format!("/api/v1/clients{query}"), As::Viewer).await.ok().as_array().unwrap().clone()
}

#[tokio::test]
async fn list_is_empty_without_clients() {
    let app = TestApp::new().await;
    assert!(list(&app, "").await.is_empty());
    assert_eq!(app.get_as("/api/v1/clients", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn list_returns_all_clients() {
    let app = TestApp::new().await;
    add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "pc1").await;
    add(&app, "AA:BB:CC:DD:EE:02", "192.168.1.2", "pc2").await;
    assert_eq!(list(&app, "").await.len(), 2);
}

#[tokio::test]
async fn list_flags_randomized_macs_but_not_poller_placeholders() {
    let app = TestApp::new().await;
    let private = add(&app, "02:2A:00:60:20:4E", "192.168.1.1", "phone").await;
    app.sql(&format!(r#"UPDATE "Clients" SET "DhcpVendorClass" = 'android-dhcp-14' WHERE "Id" = {private}"#)).await;
    let oui = add(&app, "00:0C:42:12:34:56", "192.168.1.2", "switch").await;
    let ip_only = add(&app, "02:00:C0:A8:01:03", "192.168.1.3", "synthetic").await; // IP-only client
    let router = add(&app, "02:FF:12:34:56:78", "192.168.1.4", "router").await; // router without a MAC

    let by_id: std::collections::HashMap<i64, Value> =
        list(&app, "").await.into_iter().map(|c| (c["id"].as_i64().unwrap(), c)).collect();
    assert_eq!(by_id[&private]["isRandomizedMac"], true);
    assert_eq!(by_id[&private]["dhcpVendorClass"], "android-dhcp-14");
    for id in [oui, ip_only, router] {
        assert_eq!(by_id[&id]["isRandomizedMac"], false, "{}", by_id[&id]["macAddress"]);
    }
}

#[tokio::test]
async fn search_by_hostname_ip_or_mac() {
    let app = TestApp::new().await;
    add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.100", "gaming-pc").await;
    add(&app, "11:22:33:44:55:66", "10.0.0.1", "work-laptop").await;

    let by_name = list(&app, "?search=gaming").await;
    assert_eq!(by_name.len(), 1);
    assert_eq!(by_name[0]["hostname"], "gaming-pc");
    assert_eq!(list(&app, "?search=10.0.0").await.len(), 1);
    assert_eq!(list(&app, "?search=11:22:33").await.len(), 1);
}

#[tokio::test]
async fn filter_by_source() {
    let app = TestApp::new().await;
    add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "a").await;
    let unifi = add(&app, "AA:BB:CC:DD:EE:02", "192.168.1.2", "b").await;
    app.sql(&format!(r#"UPDATE "Clients" SET "Source" = 'UniFi' WHERE "Id" = {unifi}"#)).await;
    assert_eq!(list(&app, "?source=Mikrotik").await.len(), 1);
}

#[tokio::test]
async fn get_by_id() {
    let app = TestApp::new().await;
    let id = add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "my-pc").await;
    assert_eq!(app.get(&format!("/api/v1/clients/{id}")).await.ok()["hostname"], "my-pc");
    assert_eq!(app.get("/api/v1/clients/999").await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn update_name_and_icon() {
    let app = TestApp::new().await;
    let id = add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "pc").await;
    let updated = app.put(&format!("/api/v1/clients/{id}"), json!({ "displayName": "My PC", "icon": "laptop" })).await.ok();
    assert_eq!(updated["displayName"], "My PC");
    assert_eq!(updated["icon"], "laptop");

    let kept = app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "phone" })).await.ok();
    assert_eq!(kept["displayName"], "My PC");
    let cleared = app.put(&format!("/api/v1/clients/{id}"), json!({ "displayName": "  " })).await.ok();
    assert_eq!(cleared["displayName"], serde_json::Value::Null);

    let bad = app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "invalid-icon" })).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.put("/api/v1/clients/999", json!({ "displayName": "Name", "icon": "laptop" })).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn icons_list_the_known_icons() {
    let app = TestApp::new().await;
    let icons = app.get("/api/v1/clients/icons").await.ok();
    let icons: Vec<&str> = icons.as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    for icon in ["laptop", "phone", "router", "unknown"] {
        assert!(icons.contains(&icon), "{icon}");
    }
}

#[tokio::test]
async fn sessions_newest_first_with_limit() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/api/v1/clients/999/sessions").await.status, StatusCode::NOT_FOUND);
    let id = add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "pc").await;
    for hours_ago in [2, 1, 0] {
        app.sql(&format!(
            r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","TxBytes","RxBytes") VALUES ({id}, now() - interval '{hours_ago} hours', 0, 0)"#
        ))
        .await;
    }
    let sessions = app.get(&format!("/api/v1/clients/{id}/sessions?limit=2")).await.ok();
    let sessions = sessions.as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0]["connectedAt"].as_str().unwrap() > sessions[1]["connectedAt"].as_str().unwrap());
}

#[tokio::test]
async fn the_device_type_is_guessed_until_an_admin_picks_one() {
    let app = TestApp::new().await;
    let id = add(&app, "AA:BB:CC:DD:EE:01", "192.168.1.1", "alexs-iphone").await;
    app.sql(&format!(r#"UPDATE "Clients" SET "Icon" = 'unknown' WHERE "Id" = {id}"#)).await;
    let c = app.get(&format!("/api/v1/clients/{id}")).await.ok();
    assert_eq!((c["icon"].as_str(), c["iconSource"].as_str()), (Some("phone"), Some("auto")));

    let c = app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "tablet" })).await.ok();
    assert_eq!((c["icon"].as_str(), c["iconSource"].as_str()), (Some("tablet"), Some("manual")), "the admin's pick wins");
    // "unknown" returns to the guess
    let c = app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "unknown" })).await.ok();
    assert_eq!((c["icon"].as_str(), c["iconSource"].as_str()), (Some("phone"), Some("auto")));
    assert_eq!(app.put(&format!("/api/v1/clients/{id}"), json!({ "icon": "vacuum" })).await.ok()["icon"], "vacuum");

    let nothing = add(&app, "00:11:22:33:44:55", "192.168.1.2", "box").await;
    app.sql(&format!(r#"UPDATE "Clients" SET "Icon" = 'unknown' WHERE "Id" = {nothing}"#)).await;
    let c = app.get(&format!("/api/v1/clients/{nothing}")).await.ok();
    assert_eq!((c["icon"].as_str(), c["iconSource"].as_str()), (Some("unknown"), Some("none")));
}
