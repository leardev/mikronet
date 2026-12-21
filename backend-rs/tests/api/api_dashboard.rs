use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::{As, TestApp, app_with_geoip, device_with_status};

async fn device(app: &TestApp, name: &str, status: &str) -> Uuid {
    device_with_status(app, name, status).await
}

async fn dashboard(app: &TestApp) -> Value {
    app.get_as("/api/v1/dashboard", As::Viewer).await.ok()
}

#[tokio::test]
async fn empty_database_is_zeroed() {
    let app = TestApp::new().await;
    let d = dashboard(&app).await;
    for field in ["totalDevices", "onlineDevices", "totalClients", "totalThroughputTx", "totalThroughputRx", "alertCount"] {
        assert_eq!(d[field], 0, "{field}");
    }
    assert_eq!(d["wanInfo"], Value::Null);
}

#[tokio::test]
async fn devices_are_counted_and_offline_ones_alert() {
    let app = TestApp::new().await;
    device(&app, "Router", "Online").await;
    device(&app, "Switch", "Offline").await;
    let d = dashboard(&app).await;
    assert_eq!(d["totalDevices"], 2);
    assert_eq!(d["onlineDevices"], 1);
    assert_eq!(d["alertCount"], 1);
}

#[tokio::test]
async fn alert_count_covers_error_and_offline() {
    let app = TestApp::new().await;
    for (name, status) in [("R1", "Online"), ("R2", "Error"), ("R3", "Offline"), ("R4", "Pending")] {
        device(&app, name, status).await;
    }
    assert_eq!(dashboard(&app).await["alertCount"], 2);
}

#[tokio::test]
async fn client_throughput_is_summed() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "Clients" ("MacAddress","Icon","Source","TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ('AA:BB:CC:DD:EE:01','laptop','Mikrotik',1000,2000,0,0,0,0,now(),now()),
                  ('AA:BB:CC:DD:EE:02','phone','Mikrotik',500,800,0,0,0,0,now(),now())"#,
    )
    .await;
    let d = dashboard(&app).await;
    assert_eq!(d["totalClients"], 2);
    assert_eq!(d["totalThroughputTx"], 1500);
    assert_eq!(d["totalThroughputRx"], 2800);
}

#[tokio::test]
async fn wan_info_of_the_router_is_included() {
    let app = TestApp::new().await;
    let router = device(&app, "Router", "Online").await;
    app.sql(&format!(
        r#"INSERT INTO "WanInfos" ("Id","DeviceId","IpAddress","Gateway","Interface","UpdatedAt")
           VALUES (gen_random_uuid(),'{router}','1.2.3.4','1.2.3.1','ether1',now())"#
    ))
    .await;
    let d = dashboard(&app).await;
    assert_eq!(d["wanInfo"]["ipAddress"], "1.2.3.4");
    assert_eq!(d["wanInfo"]["interface"], "ether1");
    assert_eq!(d["wanInfo"]["countryCode"], Value::Null, "no GeoIP database");
}

#[tokio::test]
async fn wan_country_comes_from_any_public_address() {
    let app = app_with_geoip().await;
    let router = device(&app, "Router", "Online").await;
    app.sql(&format!(r#"INSERT INTO "WanInfos" ("Id","DeviceId","UpdatedAt") VALUES (gen_random_uuid(),'{router}',now())"#)).await;
    // (public IPv4, WAN IPv4, public IPv6, WAN IPv6)
    let cases = [
        ("NULL,'9.9.9.9',NULL,NULL", json!("US")),
        ("'9.9.9.9','100.64.0.2',NULL,NULL", json!("US")),
        ("NULL,'192.168.1.2','2620:fe::fe',NULL", json!("US")),
        ("NULL,NULL,NULL,'2620:fe::fe'", json!("US")),
        ("NULL,'192.168.1.2',NULL,'fd00::1'", Value::Null),
        ("NULL,NULL,NULL,NULL", Value::Null),
    ];
    for (addresses, expected) in cases {
        app.sql(&format!(r#"UPDATE "WanInfos" SET ("PublicIpv4","IpAddress","PublicIpv6","Ipv6Address") = ({addresses})"#)).await;
        assert_eq!(dashboard(&app).await["wanInfo"]["countryCode"], expected, "{addresses}");
    }
}

#[tokio::test]
async fn latency_of_the_seeded_hosts_is_included() {
    let app = TestApp::new().await;
    // The initial migration seeds Google, Cloudflare and Facebook
    app.sql(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           VALUES ('a1000000-0000-0000-0000-000000000001',now(),5.5,false)"#,
    )
    .await;
    let latency = dashboard(&app).await["latency"].clone();
    assert_eq!(latency.as_array().unwrap().len(), 3);
    assert_eq!(latency[0]["label"], "Google");
    assert_eq!(latency[0]["latencyMs"], 5.5);
}

// ── Per-user layout ──

async fn layout(app: &TestApp, token: &str) -> String {
    let r = app.request_with(Method::GET, "/api/v1/dashboard/layout", None, Some(token)).await;
    r.ok()["layoutJson"].as_str().unwrap().to_string()
}

async fn save(app: &TestApp, token: &str, json: &str) -> Value {
    app.request_with(Method::PUT, "/api/v1/dashboard/layout", Some(json!({ "layoutJson": json })), Some(token)).await.ok()
}

#[tokio::test]
async fn layout_defaults_until_saved() {
    let app = TestApp::new().await;
    let user = app.token("testuser", "viewer").await;
    let default = layout(&app, &user).await;
    assert!(default.contains("stats") && default.contains("devices"), "{default}");

    let json = r#"[{"id":"stats","type":"stats","x":0,"y":0}]"#;
    assert_eq!(save(&app, &user, json).await["layoutJson"], json);
    assert_eq!(layout(&app, &user).await, json);
}

#[tokio::test]
async fn saving_again_updates_the_single_row() {
    let app = TestApp::new().await;
    let user = app.token("testuser", "viewer").await;
    save(&app, &user, r#"[{"id":"a"}]"#).await;
    assert_eq!(save(&app, &user, r#"[{"id":"b"}]"#).await["layoutJson"], r#"[{"id":"b"}]"#);
    let rows: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "DashboardLayouts" WHERE "Username" = 'testuser'"#).fetch_one(&app.db).await.unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn reset_returns_to_the_default() {
    let app = TestApp::new().await;
    let user = app.token("testuser", "viewer").await;
    // Resetting without a saved layout is fine too
    assert_eq!(app.request_with(Method::DELETE, "/api/v1/dashboard/layout", None, Some(&user)).await.status, StatusCode::NO_CONTENT);
    save(&app, &user, r#"[{"id":"x"}]"#).await;
    assert_eq!(app.request_with(Method::DELETE, "/api/v1/dashboard/layout", None, Some(&user)).await.status, StatusCode::NO_CONTENT);
    assert!(layout(&app, &user).await.contains("stats"));
}

#[tokio::test]
async fn layouts_are_per_user() {
    let app = TestApp::new().await;
    let (alice, bob) = (app.token("alice", "viewer").await, app.token("bob", "viewer").await);
    save(&app, &alice, r#"[{"id":"alice-layout"}]"#).await;
    save(&app, &bob, r#"[{"id":"bob-layout"}]"#).await;
    assert!(layout(&app, &alice).await.contains("alice-layout"));
    assert!(layout(&app, &bob).await.contains("bob-layout"));
}

#[tokio::test]
async fn organisation_default_layout_is_the_fallback() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "DashboardLayouts" ("Username","LayoutJson","UpdatedAt") VALUES ('default','[{"id":"org-default"}]',now())"#).await;
    let newcomer = app.token("newuser", "viewer").await;
    assert!(layout(&app, &newcomer).await.contains("org-default"));
}
