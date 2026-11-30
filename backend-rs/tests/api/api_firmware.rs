use serde_json::Value;
use uuid::Uuid;

use crate::common::TestApp;

async fn release(app: &TestApp, channel: &str, version: &str, hours_ago: i32) {
    sqlx::query(r#"INSERT INTO "FirmwareReleases" ("Channel","Version","CheckedAt") VALUES ($1,$2,now() - make_interval(hours => $3))"#)
        .bind(channel)
        .bind(version)
        .bind(hours_ago)
        .execute(&app.db)
        .await
        .unwrap();
}

async fn device(app: &TestApp, name: &str, device_type: &str, firmware: Option<&str>) {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","FirmwareVersion","CreatedAt")
           VALUES ($1,$2,$3,1,'admin','x',$4,'Online',$5,now())"#,
    )
    .bind(id)
    .bind(name)
    .bind(format!("127.0.0.{}", id.as_bytes()[0].max(1)))
    .bind(device_type)
    .bind(firmware)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn status(app: &TestApp) -> Value {
    app.get("/api/v1/firmware").await.ok()
}

fn names(v: &Value) -> Vec<String> {
    v["outdatedDevices"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn empty_status() {
    let app = TestApp::new().await;
    let s = status(&app).await;
    assert_eq!(s["latestStable"], Value::Null);
    assert_eq!(s["latestLts"], Value::Null);
    assert!(s["releases"].as_array().unwrap().is_empty());
    assert!(s["outdatedDevices"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn latest_versions_per_channel() {
    let app = TestApp::new().await;
    release(&app, "stable", "7.16", 0).await;
    release(&app, "long-term", "7.15.3", 1).await;
    release(&app, "stable", "7.15", 24).await;
    let s = status(&app).await;
    assert_eq!(s["latestStable"], "7.16");
    assert_eq!(s["latestLts"], "7.15.3");
    assert_eq!(s["releases"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn newest_version_wins_not_newest_row() {
    // The RSS feed is not ordered by version, so insert order must not decide the winner
    let app = TestApp::new().await;
    release(&app, "stable", "7.24.1", 48).await;
    release(&app, "stable", "7.23.3", 0).await;
    release(&app, "long-term", "7.21.5", 0).await;
    let s = status(&app).await;
    assert_eq!(s["latestStable"], "7.24.1");
    assert_eq!(s["latestLts"], "7.21.5");
}

#[tokio::test]
async fn releases_are_listed_newest_first() {
    let app = TestApp::new().await;
    release(&app, "stable", "7.14", 72).await;
    release(&app, "stable", "7.16", 0).await;
    release(&app, "stable", "7.15", 24).await;
    let s = status(&app).await;
    assert_eq!(s["releases"][0]["version"], "7.16");
    assert_eq!(s["releases"][2]["version"], "7.14");
}

#[tokio::test]
async fn outdated_devices_are_detected() {
    let app = TestApp::new().await;
    release(&app, "stable", "7.16", 0).await;
    release(&app, "long-term", "7.15.3", 0).await;
    device(&app, "Outdated Router", "RouterOsRouter", Some("7.14")).await;
    device(&app, "Up-to-date Router", "RouterOsRouter", Some("7.16")).await;
    device(&app, "LTS Router", "RouterOsRouter", Some("7.15.3")).await;
    device(&app, "No FW", "RouterOsRouter", None).await;
    let s = status(&app).await;
    assert_eq!(names(&s), ["Outdated Router"]);
    assert_eq!(s["outdatedDevices"][0]["currentVersion"], "7.14");
}

#[tokio::test]
async fn rc_and_beta_versions_are_not_outdated() {
    let app = TestApp::new().await;
    release(&app, "stable", "7.22.3", 0).await;
    release(&app, "long-term", "7.21.4", 0).await;
    device(&app, "RC Router", "RouterOsRouter", Some("7.23rc2")).await;
    device(&app, "Beta Router", "RouterOsRouter", Some("7.23beta1")).await;
    device(&app, "Outdated Router", "RouterOsRouter", Some("7.20")).await;
    assert_eq!(names(&status(&app).await), ["Outdated Router"]);
}

#[tokio::test]
async fn outdated_devices_routers_first_then_by_name() {
    let app = TestApp::new().await;
    release(&app, "stable", "7.22.3", 0).await;
    device(&app, "ZSwitch", "RouterOsSwitch", Some("7.20")).await;
    device(&app, "ARouter", "RouterOsRouter", Some("7.20")).await;
    device(&app, "BRouter", "RouterOsRouter", Some("7.20")).await;
    assert_eq!(names(&status(&app).await), ["ARouter", "BRouter", "ZSwitch"]);
}
