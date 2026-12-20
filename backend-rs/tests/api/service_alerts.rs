use mikrotik_network::services::alerts::{AlertEvent, AlertService};

use crate::common::{Sink, TestApp, sink};

async fn rule(app: &TestApp, name: &str, event_type: &str, channel: &str, cooldown_minutes: i32, enabled: bool) {
    sqlx::query(
        r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt")
           VALUES (gen_random_uuid(),$1,$2,$3,$4,$5,now())"#,
    )
    .bind(name)
    .bind(event_type)
    .bind(channel)
    .bind(cooldown_minutes)
    .bind(enabled)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn setting(app: &TestApp, key: &str, value: &str) {
    sqlx::query(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ($1,$2)"#).bind(key).bind(value).execute(&app.db).await.unwrap();
}

#[derive(Debug, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct Notification {
    channel: String,
    message: String,
    delivered: bool,
    error: Option<String>,
}

async fn notifications(app: &TestApp) -> Vec<Notification> {
    sqlx::query_as(r#"SELECT "Channel","Message","Delivered","Error" FROM "AlertNotifications" ORDER BY "Id""#)
        .fetch_all(&app.db)
        .await
        .unwrap()
}

async fn webhook_to(app: &TestApp, s: &Sink) {
    setting(app, "alert.webhook.url", &format!("{}/hook", s.url)).await;
}

#[tokio::test]
async fn no_rules_create_no_notifications() {
    let app = TestApp::new().await;
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Test alert", Some("device-1".into()));
    app.ctx.alerts.process_queue().await.unwrap();
    assert!(notifications(&app).await.is_empty());
}

#[tokio::test]
async fn matching_rule_delivers_webhook_and_records_notification() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    rule(&app, "Device Down", "DeviceOffline", "Webhook", 0, true).await;
    webhook_to(&app, &hook).await;

    let mut live = app.ctx.hub.subscribe();
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router went offline", None);
    app.ctx.alerts.process_queue().await.unwrap();
    let pushed = live.try_recv().unwrap();
    assert!(pushed.contains("AlertTriggered") && pushed.contains(r#""severity":"critical""#), "{pushed}");

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].message, "Router went offline");
    assert!(n[0].delivered);
    assert_eq!(n[0].error, None);
    let requests = hook.requests.lock();
    assert_eq!(requests.len(), 1);
    assert_eq!((requests[0].0.as_str(), requests[0].1.as_str()), ("POST", "/hook"));
    assert_eq!(requests[0].2["eventType"], "DeviceOffline");
    assert_eq!(requests[0].2["message"], "Router went offline");
    // No link without MikroNet's address
    assert!(requests[0].2["url"].is_null());
}

#[tokio::test]
async fn messages_link_to_the_alerts_details() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    let telegram = sink(200).await;
    rule(&app, "Hook", "IdsIncident", "Webhook", 0, true).await;
    rule(&app, "Chat", "IdsIncident", "Telegram", 0, true).await;
    webhook_to(&app, &hook).await;
    setting(&app, "alert.telegram.botToken", "123456:ABC-DEF").await;
    setting(&app, "alert.telegram.chatId", "1").await;
    setting(&app, "alert.publicUrl", "https://mikronet.example.org/").await;
    let alerts = AlertService::with_telegram_api(app.db.clone(), reqwest::Client::new(), app.ctx.hub.clone(), app.ctx.creds.clone(), &telegram.url);

    // The link is saved with the notification and read back for delivery
    alerts.enqueue_event(AlertEvent {
        event_type: "IdsIncident",
        message: "Connection to a known C2 server".into(),
        target_id: Some("rule|client".into()),
        timestamp: chrono::Utc::now(),
        details: Some("Peer: 203.0.113.9:443".into()),
        title: None,
        level: Some(3.0),
        link: Some("/security?incident=42".into()),
    });
    alerts.process_queue().await.unwrap();

    let url = "https://mikronet.example.org/security?incident=42";
    assert_eq!(hook.requests.lock()[0].2["url"], url);
    let text = telegram.requests.lock()[0].2["text"].as_str().unwrap().to_string();
    assert!(text.ends_with(&format!(r#"<a href="{url}">Show details in MikroNet</a>"#)), "{text}");
}

#[tokio::test]
async fn disabled_rule_creates_no_notification() {
    let app = TestApp::new().await;
    rule(&app, "Disabled Rule", "DeviceOffline", "Email", 0, false).await;
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Should be ignored", None);
    app.ctx.alerts.process_queue().await.unwrap();
    assert!(notifications(&app).await.is_empty());
}

#[tokio::test]
async fn non_matching_event_type_creates_no_notification() {
    let app = TestApp::new().await;
    rule(&app, "CPU Only", "HighCpu", "Email", 0, true).await;
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Wrong event type", None);
    app.ctx.alerts.process_queue().await.unwrap();
    assert!(notifications(&app).await.is_empty());
}

#[tokio::test]
async fn cooldown_prevents_repeat_for_the_same_target() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    rule(&app, "Cooldown Rule", "DeviceOffline", "Webhook", 60, true).await;
    webhook_to(&app, &hook).await;

    app.ctx.alerts.enqueue_simple("DeviceOffline", "First alert", Some("router-1".into()));
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Second alert", Some("router-1".into()));
    app.ctx.alerts.process_queue().await.unwrap();
    // Also across passes
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Third alert", Some("router-1".into()));
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert_eq!(n[0].message, "First alert");
}

#[tokio::test]
async fn different_targets_have_separate_cooldowns() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    rule(&app, "Per-Target Rule", "DeviceOffline", "Webhook", 60, true).await;
    webhook_to(&app, &hook).await;

    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router 1 down", Some("router-1".into()));
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router 2 down", Some("router-2".into()));
    app.ctx.alerts.process_queue().await.unwrap();

    assert_eq!(notifications(&app).await.len(), 2);
}

#[tokio::test]
async fn telegram_channel_dispatches_to_the_bot_api() {
    let app = TestApp::new().await;
    let telegram = sink(200).await;
    rule(&app, "Telegram Alert", "HighMemory", "Telegram", 0, true).await;
    setting(&app, "alert.telegram.botToken", "123456:ABC-DEF").await;
    setting(&app, "alert.telegram.chatId", "-1001234567890").await;
    let alerts = AlertService::with_telegram_api(app.db.clone(), reqwest::Client::new(), app.ctx.hub.clone(), app.ctx.creds.clone(), &telegram.url);

    alerts.enqueue_simple("HighMemory", "Memory at 92%", None);
    alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert!(n[0].delivered, "{:?}", n[0].error);
    assert_eq!(n[0].channel, "Telegram");
    let requests = telegram.requests.lock();
    assert_eq!(requests[0].1, "/bot123456:ABC-DEF/sendMessage");
    assert_eq!(requests[0].2["chat_id"], "-1001234567890");
    assert_eq!(requests[0].2["parse_mode"], "HTML");
    assert!(requests[0].2["text"].as_str().unwrap().contains("Memory at 92%"));
}

#[tokio::test]
async fn dispatch_failure_records_the_error() {
    let app = TestApp::new().await;
    rule(&app, "Failing Webhook", "DeviceOffline", "Webhook", 0, true).await;
    // Nothing listens on port 1
    setting(&app, "alert.webhook.url", "http://127.0.0.1:1/hook").await;

    app.ctx.alerts.enqueue_simple("DeviceOffline", "Device down", None);
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert!(!n[0].delivered);
    assert!(n[0].error.is_some());
}

#[tokio::test]
async fn webhook_error_status_is_a_failed_delivery() {
    let app = TestApp::new().await;
    let hook = sink(500).await;
    rule(&app, "Webhook 500", "DeviceOffline", "Webhook", 0, true).await;
    webhook_to(&app, &hook).await;

    app.ctx.alerts.enqueue_simple("DeviceOffline", "Device down", None);
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert!(!n[0].delivered);
    assert!(n[0].error.as_deref().unwrap().contains("500"), "{:?}", n[0].error);
}

#[tokio::test]
async fn email_without_smtp_settings_records_the_error() {
    let app = TestApp::new().await;
    rule(&app, "Email No Config", "HighLatency", "Email", 0, true).await;
    app.ctx.alerts.enqueue_simple("HighLatency", "Latency spike", None);
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert!(!n[0].delivered);
    assert!(n[0].error.as_deref().unwrap().contains("SMTP host not configured"));
}

#[tokio::test]
async fn telegram_without_token_records_the_error() {
    let app = TestApp::new().await;
    rule(&app, "Telegram No Token", "HighCpu", "Telegram", 0, true).await;
    app.ctx.alerts.enqueue_simple("HighCpu", "CPU overload", None);
    app.ctx.alerts.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert_eq!(n.len(), 1);
    assert!(!n[0].delivered);
    assert!(n[0].error.as_deref().unwrap().contains("Telegram bot token not configured"));
}

#[tokio::test]
async fn undelivered_alerts_survive_a_restart_and_say_they_are_late() {
    let app = TestApp::new().await;
    rule(&app, "Webhook", "DeviceOffline", "Webhook", 60, true).await;
    setting(&app, "alert.webhook.url", "http://127.0.0.1:1/hook").await;
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router went offline", Some("r".into()));
    app.ctx.alerts.process_queue().await.unwrap();
    // Still down on the next poll: the cooldown keeps it to one notification
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Router went offline", Some("r".into()));
    app.ctx.alerts.process_queue().await.unwrap();
    assert_eq!(app.count("AlertNotifications").await, 1);
    let pending = app.get("/api/v1/alerts/notifications").await.ok();
    assert_eq!(pending[0]["attempts"], 1);
    assert!(pending[0]["nextAttemptAt"].is_string());

    let hook = sink(200).await;
    app.sql(&format!(r#"UPDATE "AppSettings" SET "Value" = '{}/hook' WHERE "Key" = 'alert.webhook.url'"#, hook.url)).await;
    app.sql(r#"UPDATE "AlertNotifications" SET "NextAttemptAt" = now() - interval '1 second', "CreatedAt" = now() - interval '10 minutes'"#).await;
    let restarted = AlertService::new(app.db.clone(), reqwest::Client::new(), app.ctx.hub.clone(), app.ctx.creds.clone());
    restarted.process_queue().await.unwrap();
    restarted.process_queue().await.unwrap();

    let n = notifications(&app).await;
    assert!(n[0].delivered, "{:?}", n[0].error);
    let requests = hook.requests.lock();
    assert_eq!(requests.len(), 1, "delivered exactly once");
    assert_eq!(requests[0].2["message"], "Router went offline");
    assert!(requests[0].2["details"].as_str().unwrap().starts_with("Delayed alert: this happened at "));
}

#[tokio::test]
async fn missing_settings_and_rejected_requests_are_not_retried() {
    let app = TestApp::new().await;
    let hook = sink(400).await;
    rule(&app, "Mail", "HighCpu", "Email", 0, true).await;
    rule(&app, "Hook", "HighCpu", "Webhook", 0, true).await;
    webhook_to(&app, &hook).await;
    app.ctx.alerts.enqueue_simple("HighCpu", "CPU", None);
    app.ctx.alerts.process_queue().await.unwrap();
    let open: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AlertNotifications" WHERE "NextAttemptAt" IS NOT NULL"#).fetch_one(&app.db).await.unwrap();
    assert_eq!((app.count("AlertNotifications").await, open), (2, 0));
}

#[tokio::test]
async fn high_latency_without_a_threshold_starts_at_100_ms() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    rule(&app, "Slow", "HighLatency", "Webhook", 0, true).await;
    webhook_to(&app, &hook).await;
    for ms in [40.0, 140.0] {
        app.ctx.alerts.enqueue("HighLatency", format!("{ms} ms"), None, None, None, Some(ms));
    }
    app.ctx.alerts.process_queue().await.unwrap();
    assert_eq!(notifications(&app).await.iter().map(|n| n.message.as_str()).collect::<Vec<_>>(), ["140 ms"]);
}

#[tokio::test]
async fn new_clients_alert_with_their_identity() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    rule(&app, "New", "NewClient", "Webhook", 60, true).await;
    webhook_to(&app, &hook).await;
    let c = mikrotik_network::models::Client { mac_address: "3C:22:FB:00:00:01".into(), ip_address: Some("10.0.0.9".into()), hostname: Some("laptop".into()), ..Default::default() };
    mikrotik_network::polling::service::alert_new_clients(&app.ctx, &[c]);
    app.ctx.alerts.process_queue().await.unwrap();
    let requests = hook.requests.lock();
    assert_eq!(requests[0].2["message"], "New client on the network: laptop (10.0.0.9)");
    assert!(requests[0].2["details"].as_str().unwrap().contains("MAC: 3C:22:FB:00:00:01"));
}
