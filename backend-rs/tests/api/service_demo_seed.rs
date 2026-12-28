use mikrotik_network::services::{demo_insights, demo_seed};
use serde_json::{Value, json};

use crate::common::TestApp;

#[tokio::test]
async fn seeds_an_empty_database() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();

    assert_eq!(app.count("Devices").await, 3);
    assert_eq!(app.count("Clients").await, 12);
    assert_eq!(app.count("WanInfos").await, 1);
    for table in ["DeviceMetrics", "TrafficEntries", "LatencyMeasurements", "GeoTrafficSummaries", "MonitoredHosts"] {
        assert!(app.count(table).await > 0, "{table} is empty");
    }
}

#[tokio::test]
async fn seeding_twice_is_idempotent() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();
    let (devices, clients, traffic) = (app.count("Devices").await, app.count("Clients").await, app.count("TrafficEntries").await);

    demo_seed::seed(&app.db).await.unwrap();

    assert_eq!(app.count("Devices").await, devices);
    assert_eq!(app.count("Clients").await, clients);
    assert_eq!(app.count("TrafficEntries").await, traffic);
}

#[tokio::test]
async fn demo_devices_stay_on_the_fixed_demo_subnet() {
    // E2E runs poll the seeded devices; e2e/docker-compose.yml keeps these addresses unreachable
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();
    let hosts: Vec<String> = sqlx::query_scalar(r#"SELECT "Host" FROM "Devices""#).fetch_all(&app.db).await.unwrap();
    assert!(hosts.iter().all(|h| h.starts_with("192.168.1.")), "{hosts:?}");
}

#[tokio::test]
async fn the_demo_has_a_unifi_console_whose_access_points_serve_the_wireless_clients() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();

    assert_eq!(app.get("/api/v1/unifi/config").await.ok()["connectionStatus"], "Connected");
    for (path, count) in [("devices", 4), ("clients", 6), ("networks", 4), ("wifi/broadcasts", 3)] {
        assert_eq!(app.get(&format!("/api/v1/unifi/{path}")).await.ok().as_array().unwrap().len(), count, "{path}");
    }
    let devices = app.get("/api/v1/devices").await.ok();
    let ap = devices.as_array().unwrap().iter().find(|d| d["name"] == "Hallway AP").unwrap();
    assert_eq!((&ap["source"], &ap["status"]), (&json!("UniFi"), &json!("Online")));

    let topology = app.get("/api/v1/topology").await.ok();
    let id = |name: &str| topology["nodes"].as_array().unwrap().iter().find(|n| n["name"] == name).unwrap_or_else(|| panic!("{name}"))["id"].clone();
    let linked = |from: &Value, to: &Value| topology["links"].as_array().unwrap().iter().any(|l| &l["sourceDeviceId"] == from && &l["effectiveTargetId"] == to);
    assert!(linked(&id("Core Switch"), &id("Hallway AP")));
    assert!(linked(&id("Hallway AP"), &id("iPhone 15 Pro")));
}

#[tokio::test]
async fn the_demo_routers_have_something_to_show_on_every_tab() {
    let app = TestApp::new().await;
    demo_seed::seed(&app.db).await.unwrap();
    demo_insights::seed(&app.ctx).await.unwrap();
    let devices = app.get("/api/v1/devices").await.ok();
    let named = |name: &str| devices.as_array().unwrap().iter().find(|d| d["name"] == name).unwrap_or_else(|| panic!("{name}")).clone();
    let main = named("Main Router");
    assert_eq!((&main["useTls"], &main["tlsVersion"]), (&json!(true), &json!("TLS 1.3")));
    let areas = main["areas"].as_object().unwrap();
    assert!(!areas.is_empty() && areas.values().all(|a| a == "available"), "{areas:?}");
    for tab in ["health", "ports", "vpn", "routing", "queues", "firewall/filter"] {
        let shown = app.get(&format!("/api/v1/devices/{}/{tab}", main["id"].as_str().unwrap())).await.ok();
        assert!(shown.to_string().len() > 100, "{tab}: {shown}");
    }
    named("Lab CHR");
    named("Desk SwOS");

    // Once is enough
    let areas = app.count("DeviceInsightAreas").await;
    demo_insights::seed(&app.ctx).await.unwrap();
    assert_eq!((app.count("DeviceInsightAreas").await, app.count("Devices").await), (areas, devices.as_array().unwrap().iter().filter(|d| d["source"] == "Mikrotik").count() as i64));
}
