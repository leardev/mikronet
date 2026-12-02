use serde_json::{Value, json};

use crate::common::TestApp;

fn feed<'a>(feeds: &'a Value, id: &str) -> &'a Value {
    feeds.as_array().unwrap().iter().find(|f| f["id"] == id).unwrap()
}

#[tokio::test]
async fn feed_toggle_is_reflected_in_the_response() {
    let app = TestApp::new().await;
    let on = app.put("/api/v1/ids/feeds/feodo?enabled=true", json!({})).await.ok();
    assert_eq!(feed(&on, "feodo")["enabled"], true);
    let off = app.put("/api/v1/ids/feeds/feodo?enabled=false", json!({})).await.ok();
    assert_eq!(feed(&off, "feodo")["enabled"], false);
    assert_eq!(feed(&app.get("/api/v1/ids/feeds").await.ok(), "feodo")["enabled"], false);
}

#[tokio::test]
async fn auth_key_is_reflected_in_the_response() {
    let app = TestApp::new().await;
    let set = app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "abc123" })).await.ok();
    assert_eq!(feed(&set, "urlhaus")["hasAuthKey"], true);
    let removed = app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "" })).await.ok();
    assert_eq!(feed(&removed, "urlhaus")["hasAuthKey"], false);
}

async fn incident(app: &TestApp, key: &str) {
    app.sql(&format!(
        r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","FirstSeenAt","LastSeenAt","HitCount","Inbound")
           VALUES ('{key}','test-rule',2,'{key}','detail',now(),now(),1,false)"#
    ))
    .await;
}

async fn acknowledged(app: &TestApp) -> Vec<(String, bool)> {
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let mut v: Vec<_> =
        list["items"].as_array().unwrap().iter().map(|i| (i["title"].as_str().unwrap().to_string(), !i["acknowledgedAt"].is_null())).collect();
    v.sort();
    v
}

#[tokio::test]
async fn acknowledged_incidents_leave_the_open_counts() {
    let app = TestApp::new().await;
    for k in ["a", "b"] {
        incident(&app, k).await;
    }
    let open = async || app.get("/api/v1/ids/summary?hours=24").await.ok()["openWarning"].as_i64().unwrap();
    assert_eq!(open().await, 2);
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let id = list["items"][0]["id"].as_i64().unwrap();
    app.post_empty(&format!("/api/v1/ids/incidents/{id}/acknowledge")).await.ok();
    assert_eq!(open().await, 1);
    app.delete(&format!("/api/v1/ids/incidents/{id}/acknowledge")).await;
    assert_eq!(open().await, 2);
}

#[tokio::test]
async fn undoing_a_bulk_acknowledgement_leaves_earlier_ones_alone() {
    let app = TestApp::new().await;
    for k in ["a", "b", "c"] {
        incident(&app, k).await;
    }
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let a = list["items"].as_array().unwrap().iter().find(|i| i["title"] == "a").unwrap()["id"].as_i64().unwrap();
    app.post_empty(&format!("/api/v1/ids/incidents/{a}/acknowledge")).await.ok();

    let bulk = app.post_empty("/api/v1/ids/incidents/acknowledge").await.ok();
    assert_eq!(bulk["count"], 2);
    assert!(acknowledged(&app).await.iter().all(|(_, ack)| *ack));

    let at = bulk["acknowledgedAt"].as_str().unwrap();
    assert_eq!(app.delete(&format!("/api/v1/ids/incidents/acknowledge?at={at}")).await.ok(), 2);
    assert_eq!(acknowledged(&app).await, [("a".into(), true), ("b".into(), false), ("c".into(), false)]);

    // A single one can be taken back too
    let r = app.delete(&format!("/api/v1/ids/incidents/{a}/acknowledge")).await;
    assert!(r.status.is_success());
    assert!(acknowledged(&app).await.iter().all(|(_, ack)| !*ack));
    assert_eq!(app.delete("/api/v1/ids/incidents/999999/acknowledge").await.status, 404);
}
