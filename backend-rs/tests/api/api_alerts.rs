use axum::http::StatusCode;
use serde_json::{Value, json};

use mikrotik_network::services::alerts::{alert_settings, seal_stored_secrets};

use crate::common::{As, TestApp};

async fn create(app: &TestApp, body: Value) -> Value {
    let r = app.post("/api/v1/alerts/rules", body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    r.json()
}

async fn rules(app: &TestApp) -> Vec<Value> {
    app.get("/api/v1/alerts/rules").await.ok().as_array().unwrap().clone()
}

#[tokio::test]
async fn rules_start_empty_and_need_admin() {
    let app = TestApp::new().await;
    assert!(rules(&app).await.is_empty());
    assert_eq!(app.get_as("/api/v1/alerts/rules", As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get_as("/api/v1/alerts/rules", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn create_rule_returns_created() {
    let app = TestApp::new().await;
    let rule = create(&app, json!({ "name": "Test Rule", "eventType": "DeviceOffline", "channel": "Email", "cooldownMinutes": 10 })).await;
    assert_eq!(rule["name"], "Test Rule");
    assert_eq!(rule["eventType"], "DeviceOffline");
    assert_eq!(rule["channel"], "Email");
    assert_eq!(rule["cooldownMinutes"], 10);
    assert_eq!(rule["enabled"], true);
    assert_ne!(rule["id"], "00000000-0000-0000-0000-000000000000");
}

#[tokio::test]
async fn create_rule_with_invalid_event_type_or_channel_is_bad_request() {
    let app = TestApp::new().await;
    let bad_type = app.post("/api/v1/alerts/rules", json!({ "name": "Bad", "eventType": "InvalidType", "channel": "Email" })).await;
    assert_eq!(bad_type.status, StatusCode::BAD_REQUEST);
    let bad_channel = app.post("/api/v1/alerts/rules", json!({ "name": "Bad", "eventType": "DeviceOffline", "channel": "Pigeon" })).await;
    assert_eq!(bad_channel.status, StatusCode::BAD_REQUEST);
    for name in [" ", &"x".repeat(201)] {
        let r = app.post("/api/v1/alerts/rules", json!({ "name": name, "eventType": "HighCpu", "channel": "Email" })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{name}");
    }
    assert!(rules(&app).await.is_empty());
}

#[tokio::test]
async fn settings_too_long_to_store_are_refused() {
    let app = TestApp::new().await;
    // The password only gets too long once it is encrypted
    for (key, value, message) in [
        ("alert.smtp.password".to_string(), "x".repeat(500), "The SMTP password is too long to be saved."),
        ("alert.email.to".into(), "x".repeat(501), "The list of email recipients is too long to be saved. Use at most 500 characters."),
        (format!("alert.{}", "x".repeat(100)), "x".into(), "is too long to be saved."),
    ] {
        let r = app.put("/api/v1/alerts/settings", json!({ key.as_str(): value })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some(key.as_str())));
        assert!(r.json()["error"].as_str().unwrap().contains(message), "{}", r.text());
    }
}

#[tokio::test]
async fn create_rule_default_cooldown_is_five() {
    let app = TestApp::new().await;
    let rule = create(&app, json!({ "name": "Rule", "eventType": "HighCpu", "channel": "Webhook", "threshold": 90.0 })).await;
    assert_eq!(rule["cooldownMinutes"], 5);
    assert_eq!(rule["threshold"], 90.0);
}

#[tokio::test]
async fn rules_are_listed_ordered_by_name() {
    let app = TestApp::new().await;
    create(&app, json!({ "name": "Zeta", "eventType": "DeviceOffline", "channel": "Email" })).await;
    create(&app, json!({ "name": "Alpha", "eventType": "HighCpu", "channel": "Telegram", "threshold": 80.0, "cooldownMinutes": 15 })).await;
    let all = rules(&app).await;
    assert_eq!(all.len(), 2);
    assert_eq!(all[0]["name"], "Alpha");
    assert_eq!(all[1]["name"], "Zeta");
}

#[tokio::test]
async fn update_rule_changes_all_given_fields() {
    let app = TestApp::new().await;
    let id = create(&app, json!({ "name": "Original", "eventType": "DeviceOffline", "channel": "Email", "cooldownMinutes": 5 })).await["id"].clone();
    let updated = app
        .put(
            &format!("/api/v1/alerts/rules/{}", id.as_str().unwrap()),
            json!({ "name": "Updated", "eventType": "HighCpu", "channel": "Webhook", "threshold": 95.0, "cooldownMinutes": 30, "enabled": false }),
        )
        .await
        .ok();
    assert_eq!(updated["name"], "Updated");
    assert_eq!(updated["eventType"], "HighCpu");
    assert_eq!(updated["channel"], "Webhook");
    assert_eq!(updated["threshold"], 95.0);
    assert_eq!(updated["cooldownMinutes"], 30);
    assert_eq!(updated["enabled"], false);
}

#[tokio::test]
async fn partial_update_only_changes_specified_fields() {
    let app = TestApp::new().await;
    let id = create(&app, json!({ "name": "Original", "eventType": "DeviceOffline", "channel": "Email", "cooldownMinutes": 10 })).await["id"].clone();
    let updated = app.put(&format!("/api/v1/alerts/rules/{}", id.as_str().unwrap()), json!({ "enabled": false })).await.ok();
    assert_eq!(updated["name"], "Original");
    assert_eq!(updated["eventType"], "DeviceOffline");
    assert_eq!(updated["channel"], "Email");
    assert_eq!(updated["cooldownMinutes"], 10);
    assert_eq!(updated["enabled"], false);
}

#[tokio::test]
async fn clear_threshold_removes_it() {
    let app = TestApp::new().await;
    let id = create(&app, json!({ "name": "Cpu", "eventType": "HighCpu", "channel": "Email", "threshold": 90, "cooldownMinutes": 5 })).await["id"].clone();
    let updated = app
        .put(&format!("/api/v1/alerts/rules/{}", id.as_str().unwrap()), json!({ "eventType": "DeviceOffline", "clearThreshold": true }))
        .await
        .ok();
    assert_eq!(updated["threshold"], Value::Null);
    assert_eq!(updated["eventType"], "DeviceOffline");
}

#[tokio::test]
async fn update_with_invalid_event_type_is_bad_request_and_keeps_the_rule() {
    let app = TestApp::new().await;
    let id = create(&app, json!({ "name": "Cpu", "eventType": "HighCpu", "channel": "Email", "threshold": 90, "cooldownMinutes": 5 })).await["id"].clone();
    let r = app.put(&format!("/api/v1/alerts/rules/{}", id.as_str().unwrap()), json!({ "name": "Renamed", "eventType": "Bogus" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(rules(&app).await[0]["name"], "Cpu");
}

#[tokio::test]
async fn update_or_delete_unknown_rule_is_not_found() {
    let app = TestApp::new().await;
    let missing = "/api/v1/alerts/rules/6f1f0c1e-7d43-4d3b-9a33-0a4c1f6d0b11";
    assert_eq!(app.put(missing, json!({ "name": "X" })).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.delete(missing).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_rule_removes_it() {
    let app = TestApp::new().await;
    let id = create(&app, json!({ "name": "ToDelete", "eventType": "DeviceOnline", "channel": "Telegram" })).await["id"].clone();
    let r = app.delete(&format!("/api/v1/alerts/rules/{}", id.as_str().unwrap())).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(rules(&app).await.is_empty());
}

#[tokio::test]
async fn alert_settings_are_stored_and_read_back() {
    let app = TestApp::new().await;
    assert!(app.get("/api/v1/alerts/settings").await.ok().is_object());
    let r = app
        .put(
            "/api/v1/alerts/settings",
            json!({ "alert.smtp.host": "smtp.example.com", "alert.smtp.port": "587", "alert.email.to": "admin@example.com" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let stored = app.get("/api/v1/alerts/settings").await.ok();
    assert_eq!(stored["alert.smtp.host"], "smtp.example.com");
    assert_eq!(stored["alert.smtp.port"], "587");
    assert_eq!(stored["alert.email.to"], "admin@example.com");
}

#[tokio::test]
async fn alert_settings_mask_passwords_and_tokens() {
    let app = TestApp::new().await;
    let secrets = json!({ "alert.smtp.password": "secretpass", "alert.telegram.botToken": "123:ABC", "alert.webhook.url": "https://hooks.example.org/x" });
    app.put("/api/v1/alerts/settings", secrets.clone()).await;
    let stored = app.get("/api/v1/alerts/settings").await.ok();
    for (key, secret) in secrets.as_object().unwrap() {
        assert_eq!(stored[key], "***", "{key}");
        let raw = raw_setting(&app, key).await;
        assert!(!raw.contains(secret.as_str().unwrap()), "{key} is readable in the database");
    }
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.webhook.url"], "https://hooks.example.org/x");
    // A removed secret reads as empty, not as a masked one
    app.put("/api/v1/alerts/settings", json!({ "alert.webhook.url": "" })).await;
    assert_eq!(app.get("/api/v1/alerts/settings").await.ok()["alert.webhook.url"], "");
}

async fn raw_setting(app: &TestApp, key: &str) -> String {
    sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = $1"#).bind(key).fetch_one(&app.db).await.unwrap()
}

#[tokio::test]
async fn secrets_from_earlier_versions_are_encrypted_at_startup() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('alert.smtp.password','old-pass'), ('alert.smtp.host','smtp.example.org'), ('alert.telegram.botToken','')"#).await;
    // Readable before and after
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.smtp.password"], "old-pass");
    assert_eq!(seal_stored_secrets(&app.db, &app.ctx.creds).await.unwrap(), 1);
    assert!(raw_setting(&app, "alert.smtp.password").await.starts_with("enc:"));
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.smtp.password"], "old-pass");
    assert_eq!(raw_setting(&app, "alert.smtp.host").await, "smtp.example.org");
    assert_eq!(seal_stored_secrets(&app.db, &app.ctx.creds).await.unwrap(), 0);

    // A password that looks like an encrypted one
    app.sql(r#"UPDATE "AppSettings" SET "Value" = 'enc:abc' WHERE "Key" = 'alert.smtp.password'"#).await;
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.smtp.password"], "enc:abc");
    assert_eq!(seal_stored_secrets(&app.db, &app.ctx.creds).await.unwrap(), 1);
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.smtp.password"], "enc:abc");
    assert_eq!(seal_stored_secrets(&app.db, &app.ctx.creds).await.unwrap(), 0);
}

#[tokio::test]
async fn the_smtp_password_stays_with_its_server() {
    let app = TestApp::new().await;
    let save = |body: serde_json::Value| app.put("/api/v1/alerts/settings", body);
    assert_eq!(save(json!({ "alert.smtp.host": "smtp.example.org", "alert.smtp.password": "pass" })).await.status, StatusCode::NO_CONTENT);
    for change in [json!({ "alert.smtp.host": "evil.example.net", "alert.smtp.password": "***" }), json!({ "alert.smtp.encryption": "none" })] {
        let r = save(change.clone()).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("alert.smtp.password")), "{change}");
    }
    assert_eq!(app.get("/api/v1/alerts/settings").await.ok()["alert.smtp.host"], "smtp.example.org");
    assert_eq!(save(json!({ "alert.smtp.encryption": "tls", "alert.smtp.from": "a@example.org", "alert.smtp.password": "***" })).await.status, StatusCode::NO_CONTENT);
    assert_eq!(save(json!({ "alert.smtp.host": "mail.example.net", "alert.smtp.password": "new" })).await.status, StatusCode::NO_CONTENT);
    // Unencrypted, another port may be anybody's on that host
    assert_eq!(save(json!({ "alert.smtp.encryption": "none", "alert.smtp.port": "25", "alert.smtp.password": "new" })).await.status, StatusCode::NO_CONTENT);
    assert_eq!(save(json!({ "alert.smtp.port": "2525" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(save(json!({ "alert.smtp.encryption": "starttls", "alert.smtp.port": "587" })).await.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn alert_settings_ignore_non_alert_keys() {
    let app = TestApp::new().await;
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.host": "smtp.example.com", "malicious.key": "should-be-ignored" })).await;
    assert!(app.get("/api/v1/alerts/settings").await.ok().get("malicious.key").is_none());
    let stored: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AppSettings" WHERE "Key" = 'malicious.key'"#)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn alert_settings_skip_masked_values() {
    let app = TestApp::new().await;
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.password": "realpassword" })).await;
    // Saving the form again sends the mask back; it must not overwrite the real value
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.password": "***" })).await;
    assert_eq!(alert_settings(&app.db, &app.ctx.creds).await.unwrap()["alert.smtp.password"], "realpassword");
}

async fn notification(app: &TestApp, message: &str, minutes_ago: i32) {
    sqlx::query(
        r#"INSERT INTO "AlertNotifications" ("EventType","Channel","Message","Delivered","CreatedAt")
           VALUES ('DeviceOffline','Email',$1,true,now() - make_interval(mins => $2))"#,
    )
    .bind(message)
    .bind(minutes_ago)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn notifications_newest_first_with_limit() {
    let app = TestApp::new().await;
    assert!(app.get("/api/v1/alerts/notifications").await.ok().as_array().unwrap().is_empty());
    notification(&app, "First", 10).await;
    notification(&app, "Second", 0).await;
    let all = app.get_as("/api/v1/alerts/notifications", As::Viewer).await.ok();
    assert_eq!(all[0]["message"], "Second");
    assert_eq!(all[1]["message"], "First");

    for i in 0..10 {
        notification(&app, &format!("Alert {i}"), 20 + i).await;
    }
    assert_eq!(app.get("/api/v1/alerts/notifications?limit=3").await.ok().as_array().unwrap().len(), 3);
    // Large limits are capped (at 200), not rejected
    assert_eq!(app.get("/api/v1/alerts/notifications?limit=500").await.ok().as_array().unwrap().len(), 12);
}
