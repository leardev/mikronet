use axum::http::StatusCode;
use mikrotik_network::services::modules;
use serde_json::{Value, json};

use crate::common::{As, TestApp};

fn enabled(list: &Value, id: &str) -> bool {
    list.as_array().unwrap().iter().find(|m| m["id"] == id).unwrap_or_else(|| panic!("no module {id}"))["enabled"].as_bool().unwrap()
}

#[tokio::test]
async fn all_modules_are_enabled_by_default() {
    let app = TestApp::new().await;
    let list = app.get_as("/api/v1/modules", As::Viewer).await.ok();
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
    assert_eq!(ids, modules::ALL);
    assert!(list.as_array().unwrap().iter().all(|m| m["enabled"] == true));
}

#[tokio::test]
async fn update_persists_and_updates_the_cached_state() {
    let app = TestApp::new().await;
    let list = app.put("/api/v1/modules", json!({ "modules": { "dns": false, "map": false } })).await.ok();
    assert!(!enabled(&list, modules::DNS));
    assert!(!enabled(&list, modules::MAP));
    assert!(enabled(&list, modules::SECURITY));
    assert!(!app.ctx.modules.get().await.dns());
    assert!(!modules::load(&app.db).await.unwrap().map());

    app.put("/api/v1/modules", json!({ "modules": { "dns": true } })).await.ok();
    let stored = modules::load(&app.db).await.unwrap();
    assert!(stored.dns());
    assert!(!stored.map());
}

#[tokio::test]
async fn unknown_module_is_a_bad_request() {
    let app = TestApp::new().await;
    let r = app.put("/api/v1/modules", json!({ "modules": { "dashboard": false } })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.put("/api/v1/modules", json!({ "modules": { "dns": false } })).await.status, StatusCode::OK);
    assert_eq!(app.request(axum::http::Method::PUT, "/api/v1/modules", Some(json!({ "modules": {} })), As::Viewer).await.status, StatusCode::FORBIDDEN);
}
