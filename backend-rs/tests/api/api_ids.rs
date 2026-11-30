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
