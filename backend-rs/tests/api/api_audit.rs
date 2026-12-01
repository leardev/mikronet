use axum::http::StatusCode;

use crate::common::{As, TestApp};

async fn entry(app: &TestApp, action: &str, entity_type: &str, entity_id: &str, minutes_ago: i32) {
    sqlx::query(
        r#"INSERT INTO "AuditLogEntries" ("Username","Action","EntityType","EntityId","Timestamp")
           VALUES ('admin',$1,$2,$3,now() - make_interval(mins => $4))"#,
    )
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(minutes_ago)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn empty_log_is_an_empty_first_page() {
    let app = TestApp::new().await;
    let page = app.get("/api/v1/audit").await.ok();
    assert!(page["items"].as_array().unwrap().is_empty());
    assert_eq!(page["total"], 0);
    assert_eq!(page["page"], 1);
    assert_eq!(page["pageSize"], 50);
    assert_eq!(app.get_as("/api/v1/audit", As::Viewer).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn entries_are_newest_first() {
    let app = TestApp::new().await;
    entry(&app, "Create", "Device", "1", 5).await;
    entry(&app, "Update", "Device", "1", 2).await;
    entry(&app, "Delete", "AlertRule", "2", 0).await;
    let page = app.get("/api/v1/audit").await.ok();
    assert_eq!(page["total"], 3);
    let entries = page["items"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["action"], "Delete");
    assert_eq!(entries[2]["action"], "Create");
}

#[tokio::test]
async fn pagination() {
    let app = TestApp::new().await;
    for i in 0..10 {
        entry(&app, "Update", "Device", &i.to_string(), i).await;
    }
    let p1 = app.get("/api/v1/audit?page=1&pageSize=3").await.ok();
    assert_eq!(p1["total"], 10);
    assert_eq!(p1["items"].as_array().unwrap().len(), 3);
    assert_eq!(p1["page"], 1);
    let p2 = app.get("/api/v1/audit?page=2&pageSize=3").await.ok();
    assert_eq!(p2["items"].as_array().unwrap().len(), 3);
    assert_eq!(p2["page"], 2);
    assert_ne!(p1["items"][0]["entityId"], p2["items"][0]["entityId"]);
    let p4 = app.get("/api/v1/audit?page=4&pageSize=3").await.ok();
    assert_eq!(p4["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn filter_by_action_and_entity_type() {
    let app = TestApp::new().await;
    entry(&app, "Create", "Device", "1", 0).await;
    entry(&app, "Delete", "Device", "2", 0).await;
    entry(&app, "Create", "AlertRule", "3", 0).await;

    let creates = app.get("/api/v1/audit?action=Create").await.ok();
    assert_eq!(creates["total"], 2);
    assert!(creates["items"].as_array().unwrap().iter().all(|e| e["action"] == "Create"));

    let rules = app.get("/api/v1/audit?entityType=AlertRule").await.ok();
    assert_eq!(rules["items"].as_array().unwrap().len(), 1);
    assert_eq!(rules["items"][0]["entityType"], "AlertRule");
}

#[tokio::test]
async fn page_size_is_capped_at_200() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "AuditLogEntries" ("Action","EntityType","Timestamp") SELECT 'Test','Device',now() FROM generate_series(1,250)"#)
        .await;
    let page = app.get("/api/v1/audit?page=1&pageSize=500").await.ok();
    assert_eq!(page["items"].as_array().unwrap().len(), 200);
    assert_eq!(page["total"], 250);
    assert_eq!(page["pageSize"], 200);
}
