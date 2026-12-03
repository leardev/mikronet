use axum::http::{Method, StatusCode};
use chrono::{Duration, Utc};
use serde_json::{Value, json};

use crate::common::{As, TestApp, device};

fn window(start_min: i64, end_min: i64, rest: Value) -> Value {
    let mut v = json!({ "name": "Work", "startsAt": Utc::now() + Duration::minutes(start_min), "endsAt": Utc::now() + Duration::minutes(end_min) });
    v.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
    v
}

#[tokio::test]
async fn create_update_end_and_delete() {
    let app = TestApp::new().await;
    let d = device(&app, "Router").await;
    let r = app.post("/api/v1/maintenance", window(-1, 60, json!({ "deviceIds": [d, d] }))).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let w = r.json();
    assert_eq!(w["deviceIds"], json!([d]));
    assert_eq!(w["createdBy"], "test-admin");
    let path = format!("/api/v1/maintenance/{}", w["id"].as_str().unwrap());
    let u = app.put(&path, window(-1, 120, json!({ "allDevices": true, "deviceIds": [d] }))).await.ok();
    assert_eq!((u["allDevices"].clone(), u["deviceIds"].clone()), (json!(true), json!([])));
    app.post_empty(&format!("{path}/end")).await.ok();
    assert_eq!(app.post_empty(&format!("{path}/end")).await.status, StatusCode::NOT_FOUND, "already over");
    assert_eq!(app.delete(&path).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get("/api/v1/maintenance").await.ok(), json!([]));
}

#[tokio::test]
async fn invalid_windows_are_rejected_and_viewers_only_read() {
    let app = TestApp::new().await;
    for body in [
        window(60, 30, json!({ "allDevices": true })),
        window(-60, -30, json!({ "allDevices": true })),
        window(0, 60 * 24 * 31, json!({ "allDevices": true })),
        window(0, 60, json!({})),
        window(0, 60, json!({ "deviceIds": [uuid::Uuid::new_v4()] })),
        window(0, 60, json!({ "allDevices": true, "name": " " })),
    ] {
        assert_eq!(app.post("/api/v1/maintenance", body.clone()).await.status, StatusCode::BAD_REQUEST, "{body}");
    }
    let r = app.request(Method::POST, "/api/v1/maintenance", Some(window(0, 60, json!({ "allDevices": true }))), As::Viewer).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    app.get_as("/api/v1/maintenance", As::Viewer).await.ok();
}
