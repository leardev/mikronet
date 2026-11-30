use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use crate::common::TestApp;

const GOOGLE: &str = "a1000000-0000-0000-0000-000000000001";

async fn measurement(app: &TestApp, host: &str, seconds_ago: i32, latency_ms: f64) {
    sqlx::query(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           VALUES ($1::uuid, now() - make_interval(secs => $2), $3, false)"#,
    )
    .bind(host)
    .bind(seconds_ago as f64)
    .bind(latency_ms)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn host(app: &TestApp) -> Uuid {
    let id = Uuid::new_v4();
    app.sql(&format!(r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ('{id}','Test','1.2.3.4',true,1)"#)).await;
    id
}

#[tokio::test]
async fn seeded_hosts_in_sort_order() {
    let app = TestApp::new().await;
    let hosts = app.get("/api/v1/latency/hosts").await.ok();
    let labels: Vec<&str> = hosts.as_array().unwrap().iter().map(|h| h["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Google", "Cloudflare", "Facebook"]);
}

#[tokio::test]
async fn hosts_include_the_latest_latency() {
    let app = TestApp::new().await;
    measurement(&app, GOOGLE, 300, 10.5).await;
    measurement(&app, GOOGLE, 0, 12.3).await;
    assert_eq!(app.get("/api/v1/latency/hosts").await.ok()[0]["latestLatencyMs"], 12.3);
}

#[tokio::test]
async fn host_detail_returns_measurements() {
    let app = TestApp::new().await;
    assert_eq!(app.get(&format!("/api/v1/latency/hosts/{}", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
    for i in 0..10 {
        measurement(&app, GOOGLE, i * 60, 10.0 + i as f64).await;
    }
    let detail = app.get(&format!("/api/v1/latency/hosts/{GOOGLE}?hours=1")).await.ok();
    assert_eq!(detail["measurements"].as_array().unwrap().len(), 10);
    assert_eq!(detail["host"]["label"], "Google");
}

#[tokio::test]
async fn host_detail_downsamples_to_200_points() {
    let app = TestApp::new().await;
    let id = host(&app).await;
    app.sql(&format!(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           SELECT '{id}', now() - make_interval(secs => i * 10), i % 50, false FROM generate_series(0, 499) i"#
    ))
    .await;
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?hours=2")).await.ok();
    assert_eq!(detail["measurements"].as_array().unwrap().len(), 200);
}

#[tokio::test]
async fn create_host() {
    let app = TestApp::new().await;
    let r = app.post("/api/v1/latency/hosts", json!({ "label": "Custom", "host": "example.com", "sortOrder": 5 })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let h = r.json();
    assert_eq!(h["label"], "Custom");
    assert_eq!(h["host"], "example.com");
    assert_eq!(h["sortOrder"], 5);
}

#[tokio::test]
async fn delete_host() {
    let app = TestApp::new().await;
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{}", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
    let id = host(&app).await;
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{id}")).await.status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "MonitoredHosts" WHERE "Id" = $1"#).bind(id).fetch_one(&app.db).await.unwrap();
    assert_eq!(left, 0);
}
