use std::collections::BTreeMap;

use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use mikrotik_network::services::config_history::{Config, store};

use crate::common::{As, TestApp, device};

fn pool(ranges: &str) -> Config {
    let item = BTreeMap::from([(".id", "*1"), ("name", "lan"), ("ranges", ranges)].map(|(k, v)| (k.to_string(), v.to_string())));
    Config::from([("/ip/pool".to_string(), vec![item])])
}

#[tokio::test]
async fn the_first_reading_is_the_baseline_and_later_differences_are_recorded() {
    let app = TestApp::new().await;
    let d = device(&app, "Router").await;
    let t = Utc::now() - Duration::minutes(40);
    assert_eq!(store(&app.ctx, d, pool("10.0.0.2-10.0.0.9"), &[], t).await.unwrap(), 0);
    // Unreadable for once: neither "removed" now nor "added" afterwards
    let unreadable = ["IP pools".to_string()];
    assert_eq!(store(&app.ctx, d, Config::new(), &unreadable, t + Duration::minutes(15)).await.unwrap(), 0);
    assert_eq!(app.get(&format!("/api/v1/devices/{d}/config")).await.ok()["unreadable"][0], "IP pools");
    assert_eq!(store(&app.ctx, d, pool("10.0.0.2-10.0.0.99"), &[], t + Duration::minutes(30)).await.unwrap(), 1);

    let sets = app.get("/api/v1/config-changes?hours=1").await.ok();
    assert_eq!(sets[0]["deviceName"], "Router");
    let c = &sets[0]["changes"][0];
    assert_eq!((c["menu"].as_str(), c["kind"].as_str(), c["item"].as_str()), (Some("IP pools"), Some("changed"), Some("lan")));
    assert_eq!(c["fields"][0]["to"], "10.0.0.2-10.0.0.99");

    // An incident right after it shows the change
    app.sql(&format!(r#"UPDATE "Devices" SET "Status" = 'Offline', "LastSeenAt" = now() WHERE "Id" = '{d}'"#)).await;
    mikrotik_network::services::incidents::reconcile(&app.ctx, Utc::now()).await.unwrap();
    let id = app.get("/api/v1/incidents").await.ok()["items"][0]["id"].as_i64().unwrap();
    assert_eq!(app.get(&format!("/api/v1/incidents/{id}")).await.ok()["configChanges"][0]["changeCount"], 1);
}

#[tokio::test]
async fn checking_now_needs_admin_and_reports_unreachable_devices() {
    let app = TestApp::new().await;
    let d = device(&app, "Router").await;
    let path = format!("/api/v1/devices/{d}/config/check");
    assert_eq!(app.request(Method::POST, &path, None, As::Viewer).await.status, StatusCode::FORBIDDEN);
    let r = app.post_empty(&path).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.text().contains("Could not read the configuration"));
    assert_eq!(app.count("DeviceConfigs").await, 0);
}
