//! ntfy, Gotify and Pushover: settings, test messages and delivery, against a local mock server.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use mikrotik_network::services::alerts::{AlertService, alert_settings};

use crate::common::TestApp;

#[derive(Clone, Debug)]
struct Seen {
    path: String,
    authorization: Option<String>,
    gotify_key: Option<String>,
    body: Value,
}

struct Mock {
    url: String,
    seen: Arc<parking_lot::Mutex<Vec<Seen>>>,
}

/// A server that answers every request with `status` (and a redirect target for 3xx) and records it.
async fn mock(status: u16) -> Mock {
    let seen: Arc<parking_lot::Mutex<Vec<Seen>>> = Default::default();
    let log = seen.clone();
    let handler = move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (parts, body) = req.into_parts();
            let header = |n: &str| parts.headers.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
            let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap_or_default();
            log.lock().push(Seen {
                path: parts.uri.path().to_string(),
                authorization: header("authorization"),
                gotify_key: header("x-gotify-key"),
                body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            });
            let status = StatusCode::from_u16(status).unwrap();
            let resp: Response = if status.is_redirection() {
                (status, [("location", "http://127.0.0.1:1/elsewhere")]).into_response()
            } else {
                (status, r#"{"error":"rejected"}"#).into_response()
            };
            resp
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(handler)).await.unwrap();
    });
    Mock { url, seen }
}

async fn save(app: &TestApp, body: Value) -> crate::common::Resp {
    app.put("/api/v1/alerts/settings", body).await
}

async fn rule(app: &TestApp, event_type: &str, channel: &str) {
    app.sql(&format!(
        r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt")
           VALUES (gen_random_uuid(),'r','{event_type}','{channel}',0,true,now())"#
    ))
    .await;
}

#[derive(Debug, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct Notification {
    delivered: bool,
    error: Option<String>,
    next_attempt_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn notifications(app: &TestApp) -> Vec<Notification> {
    sqlx::query_as(r#"SELECT "Delivered","Error","NextAttemptAt" FROM "AlertNotifications" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap()
}

#[tokio::test]
async fn secrets_are_masked_and_encrypted_others_are_shown() {
    let app = TestApp::new().await;
    let secrets = json!({
        "alert.ntfy.topic": "home-alerts-x7",
        "alert.ntfy.token": "tk_secret",
        "alert.ntfy.password": "ntfy-pass",
        "alert.gotify.token": "AbCdEf",
        "alert.pushover.appToken": "app-token",
        "alert.pushover.userKey": "user-key",
    });
    let plain = json!({ "alert.ntfy.url": "https://ntfy.example.org", "alert.ntfy.username": "me", "alert.pushover.device": "phone", "alert.publicUrl": "https://m.example.org" });
    let mut all = secrets.clone();
    all.as_object_mut().unwrap().extend(plain.as_object().unwrap().clone());
    assert_eq!(save(&app, all).await.status, StatusCode::NO_CONTENT);

    let shown = app.get("/api/v1/alerts/settings").await.ok();
    let stored = alert_settings(&app.db, &app.ctx.creds).await.unwrap();
    for (key, secret) in secrets.as_object().unwrap() {
        assert_eq!(shown[key], "***", "{key}");
        let raw: String = sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = $1"#).bind(key).fetch_one(&app.db).await.unwrap();
        assert!(!raw.contains(secret.as_str().unwrap()), "{key} is readable in the database");
        assert_eq!(stored[key], secret.as_str().unwrap());
    }
    for (key, value) in plain.as_object().unwrap() {
        assert_eq!(&shown[key], value, "{key}");
    }
    // Saving the form again sends the masks back and keeps the secrets
    let mut again = secrets.clone();
    again.as_object_mut().unwrap().values_mut().for_each(|v| *v = json!("***"));
    assert_eq!(save(&app, again).await.status, StatusCode::NO_CONTENT);
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.gotify.token"], "AbCdEf");
}

#[tokio::test]
async fn addresses_and_topics_are_checked() {
    let app = TestApp::new().await;
    for (key, bad) in [("alert.ntfy.url", "ftp://x.example.org"), ("alert.gotify.url", "https://u:p@g.example.org"), ("alert.publicUrl", "mikronet"), ("alert.ntfy.topic", "a b")] {
        let r = save(&app, json!({ key: bad })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some(key)), "{bad}");
    }
    assert!(alert_settings(&app.db, &app.ctx.creds).await.unwrap().is_empty(), "nothing saved");
}

#[tokio::test]
async fn a_saved_token_stays_with_its_server() {
    let app = TestApp::new().await;
    assert_eq!(save(&app, json!({ "alert.gotify.url": "https://g.example.org", "alert.gotify.token": "tok" })).await.status, StatusCode::NO_CONTENT);
    let r = save(&app, json!({ "alert.gotify.url": "https://evil.example.net", "alert.gotify.token": "***" })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("alert.gotify.token")));
    assert_eq!(app.get("/api/v1/alerts/settings").await.ok()["alert.gotify.url"], "https://g.example.org");
    assert_eq!(save(&app, json!({ "alert.gotify.url": "https://g2.example.org", "alert.gotify.token": "new" })).await.status, StatusCode::NO_CONTENT);

    // The ntfy topic too: on the public server it is what keeps the messages private
    assert_eq!(save(&app, json!({ "alert.ntfy.topic": "t1" })).await.status, StatusCode::NO_CONTENT);
    assert_eq!(save(&app, json!({ "alert.ntfy.url": "https://ntfy.sh" })).await.status, StatusCode::NO_CONTENT);
    let r = save(&app, json!({ "alert.ntfy.url": "https://ntfy.example.net" })).await;
    assert_eq!(r.json()["field"], "alert.ntfy.topic");
}

#[tokio::test]
async fn ntfy_test_message_posts_json_with_the_token() {
    let app = TestApp::new().await;
    let ntfy = mock(200).await;
    save(&app, json!({ "alert.ntfy.url": format!("{}/", ntfy.url), "alert.ntfy.topic": "alerts", "alert.ntfy.token": "tk_1" })).await;

    let r = app.post("/api/v1/alerts/test", json!({ "channel": "Ntfy" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let seen = ntfy.seen.lock()[0].clone();
    assert_eq!(seen.path, "/");
    assert_eq!(seen.authorization.as_deref(), Some("Bearer tk_1"));
    assert_eq!(seen.body["topic"], "alerts");
    assert_eq!(seen.body["title"], "Test Alert");
    assert_eq!(seen.body["priority"], 2);

    // A user name and password instead of a token
    save(&app, json!({ "alert.ntfy.token": "", "alert.ntfy.username": "me", "alert.ntfy.password": "pw" })).await;
    assert_eq!(app.post("/api/v1/alerts/test", json!({ "channel": "ntfy" })).await.status, StatusCode::OK);
    assert!(ntfy.seen.lock()[1].authorization.as_deref().unwrap().starts_with("Basic "));
}

#[tokio::test]
async fn gotify_test_message_and_its_errors() {
    let app = TestApp::new().await;
    let gotify = mock(200).await;
    save(&app, json!({ "alert.gotify.url": gotify.url, "alert.gotify.token": "AppTok" })).await;
    assert_eq!(app.post("/api/v1/alerts/test", json!({ "channel": "Gotify" })).await.status, StatusCode::OK);
    let seen = gotify.seen.lock()[0].clone();
    assert_eq!((seen.path.as_str(), seen.gotify_key.as_deref()), ("/message", Some("AppTok")));
    assert!(seen.body["message"].as_str().unwrap().starts_with("Test alert from MikroNet"));

    let refused = mock(401).await;
    save(&app, json!({ "alert.gotify.url": refused.url, "alert.gotify.token": "AppTok" })).await;
    let r = app.post("/api/v1/alerts/test", json!({ "channel": "Gotify" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.text().contains("Gotify error (401)"), "{}", r.text());
}

#[tokio::test]
async fn missing_settings_are_reported() {
    let app = TestApp::new().await;
    for (channel, missing) in [("Ntfy", "ntfy topic not configured"), ("Gotify", "Gotify server not configured"), ("Pushover", "Pushover application token not configured")] {
        let r = app.post("/api/v1/alerts/test", json!({ "channel": channel })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        assert!(r.text().contains(missing), "{channel}: {}", r.text());
    }
}

#[tokio::test]
async fn redirects_are_not_followed_or_retried() {
    let app = TestApp::new().await;
    let moved = mock(302).await;
    rule(&app, "DeviceOffline", "Gotify").await;
    save(&app, json!({ "alert.gotify.url": moved.url, "alert.gotify.token": "AppTok" })).await;
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router down", Some("r".into()));
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert!(!n[0].delivered && n[0].next_attempt_at.is_none(), "{n:?}");
    assert!(n[0].error.as_deref().unwrap().contains("redirect"), "{n:?}");
    assert_eq!(moved.seen.lock().len(), 1);
}

#[tokio::test]
async fn pushover_delivers_with_priority_from_the_queued_event() {
    let app = TestApp::new().await;
    let pushover = mock(200).await;
    rule(&app, "InternetDown", "Pushover").await;
    save(&app, json!({ "alert.pushover.appToken": "app", "alert.pushover.userKey": "user", "alert.pushover.emergency": "true" })).await;
    let alerts = AlertService::with_api_bases(
        app.db.clone(),
        reqwest::Client::new(),
        app.ctx.hub.clone(),
        app.ctx.creds.clone(),
        "http://127.0.0.1:1".into(),
        pushover.url.clone(),
    );

    alerts.enqueue_simple("InternetDown", "Internet is down", Some("internet".into()));
    alerts.enqueue_simple("InternetDown", "Internet is back", Some("internet:recovery".into()));
    alerts.process_queue().await.unwrap();

    assert!(notifications(&app).await.iter().all(|n| n.delivered), "{:?}", notifications(&app).await);
    let seen = pushover.seen.lock().clone();
    assert_eq!(seen[0].path, "/1/messages.json");
    assert_eq!((seen[0].body["token"].as_str(), seen[0].body["user"].as_str()), (Some("app"), Some("user")));
    // Saved before delivery, the alert still knows it is critical, and its recovery that it is not
    assert_eq!((seen[0].body["priority"].as_i64(), seen[0].body["retry"].as_i64()), (Some(2), Some(300)));
    assert_eq!(seen[1].body["priority"], -1);
}

#[tokio::test]
async fn ids_incidents_keep_their_level_for_the_priority() {
    let app = TestApp::new().await;
    let ntfy = mock(200).await;
    rule(&app, "IdsIncident", "Ntfy").await;
    save(&app, json!({ "alert.ntfy.url": ntfy.url, "alert.ntfy.topic": "ids" })).await;
    app.ctx.alerts.enqueue("IdsIncident", "Port scan", Some("k".into()), None, None, Some(3.0));
    app.ctx.alerts.process_queue().await.unwrap();
    assert_eq!(ntfy.seen.lock()[0].body["priority"], 5);
}
