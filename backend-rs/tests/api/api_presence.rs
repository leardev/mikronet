use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{As, NewClient, TestApp, client};

async fn phone(app: &TestApp, mac: &str, name: &str, connected: bool) -> i64 {
    let id = client(app, NewClient { hostname: Some(name), connected, ..NewClient::new(mac) }).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "Icon" = 'unknown' WHERE "Id" = {id}"#)).await;
    id
}

async fn presence(app: &TestApp, query: &str) -> Value {
    app.get_as(&format!("/api/v1/presence{query}"), As::Viewer).await.ok()
}

async fn audits(app: &TestApp, entity: &str) -> i64 {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AuditLogEntries" WHERE "EntityType" = $1"#).bind(entity).fetch_one(&app.db).await.unwrap()
}

#[tokio::test]
async fn only_clients_marked_by_an_admin_are_shown_grouped_by_person() {
    let app = TestApp::new().await;
    assert_eq!(presence(&app, "").await["people"], json!([]), "nobody is tracked until an admin opts a device in");
    let alex_phone = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", true).await;
    let alex_watch = phone(&app, "AA:BB:CC:00:00:02", "alexs-watch", false).await;
    let bea = phone(&app, "AA:BB:CC:00:00:03", "bea-pixel", false).await;
    phone(&app, "AA:BB:CC:00:00:04", "not-tracked", true).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "LastSeenAt" = now() - interval '3 hours' WHERE "Id" IN ({alex_watch}, {bea})"#)).await;
    app.sql(&format!(
        r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes") VALUES
           ({alex_phone}, now() - interval '2 hours', NULL, 0, 0),
           ({bea}, now() - interval '6 hours', now() - interval '3 hours', 0, 0)"#
    ))
    .await;
    for (id, person) in [(alex_phone, "Alex"), (alex_watch, "Alex"), (bea, "")] {
        app.put(&format!("/api/v1/clients/{id}"), json!({ "trackPresence": true, "person": person })).await.ok();
    }

    let p = presence(&app, "?hours=24").await;
    assert_eq!(p["awayAfterMinutes"], 10);
    let people = p["people"].as_array().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!((people[0]["name"].as_str(), people[0]["home"].as_bool()), (Some("Alex"), Some(true)), "people at home first");
    assert_eq!(people[0]["key"], "person:alex");
    assert_eq!(people[0]["devices"].as_array().unwrap().len(), 2);
    assert_eq!(people[0]["devices"][0]["home"], true);
    assert_eq!(people[0]["devices"][0]["icon"], "phone", "the device type comes from data/device-types.json");
    // Without a person, the device stands alone under its own name; away with the time it left
    assert_eq!((people[1]["name"].as_str(), people[1]["home"].as_bool()), (Some("bea-pixel"), Some(false)));
    assert!(people[1]["key"].as_str().unwrap().starts_with("client:"), "a device without a person is keyed by its client");
    assert!(people[1]["since"].is_string());
    assert_eq!(people[1]["intervals"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_admins_choose_who_is_tracked_and_changes_are_audited() {
    let app = TestApp::new().await;
    let id = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", true).await;
    let as_viewer = app.request(Method::PUT, &format!("/api/v1/clients/{id}"), Some(json!({ "trackPresence": true })), As::Viewer).await;
    assert_eq!(as_viewer.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get_as("/api/v1/presence", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);

    let before = audits(&app, "Client").await;
    let c = app.put(&format!("/api/v1/clients/{id}"), json!({ "trackPresence": true, "person": "  Alex  " })).await.ok();
    assert_eq!((c["trackPresence"].as_bool(), c["person"].as_str()), (Some(true), Some("Alex")));
    assert_eq!(audits(&app, "Client").await, before + 1);
    // A rename alone leaves presence (and the audit log) alone
    app.put(&format!("/api/v1/clients/{id}"), json!({ "displayName": "Alex's phone" })).await.ok();
    assert_eq!(audits(&app, "Client").await, before + 1);

    let long = "x".repeat(101);
    assert_eq!(app.put(&format!("/api/v1/clients/{id}"), json!({ "person": long })).await.status, StatusCode::BAD_REQUEST);
    // Only the person changes on a tracked device: audited without the name
    app.put(&format!("/api/v1/clients/{id}"), json!({ "person": "Sam" })).await.ok();
    let detail: String = sqlx::query_scalar(r#"SELECT "Details" FROM "AuditLogEntries" WHERE "EntityType" = 'Client' ORDER BY "Id" DESC LIMIT 1"#)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(detail, "Presence person changed");
    assert_eq!(app.put(&format!("/api/v1/clients/{id}"), json!({ "person": "a\u{7}b" })).await.status, StatusCode::BAD_REQUEST);
    // Turning it off clears the person too, without sending one
    let off = app.put(&format!("/api/v1/clients/{id}"), json!({ "trackPresence": false })).await.ok();
    assert_eq!((off["trackPresence"].as_bool(), off["person"].clone()), (Some(false), Value::Null));
    assert_eq!(presence(&app, "").await["people"], json!([]));
}

#[tokio::test]
async fn the_away_grace_period_is_an_admin_setting() {
    let app = TestApp::new().await;
    let id = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", false).await;
    app.sql(&format!(r#"UPDATE "Clients" SET "TrackPresence" = true, "LastSeenAt" = now() - interval '20 minutes' WHERE "Id" = {id}"#)).await;
    assert_eq!(presence(&app, "").await["people"][0]["home"], false, "away after the default 10 minutes");

    let as_viewer = app.request(Method::PUT, "/api/v1/presence/settings", Some(json!({ "awayAfterMinutes": 30 })), As::Viewer).await;
    assert_eq!(as_viewer.status, StatusCode::FORBIDDEN);
    for bad in [0, 241] {
        assert_eq!(app.put("/api/v1/presence/settings", json!({ "awayAfterMinutes": bad })).await.status, StatusCode::BAD_REQUEST);
    }
    app.put("/api/v1/presence/settings", json!({ "awayAfterMinutes": 30 })).await.ok();
    let p = presence(&app, "").await;
    assert_eq!(p["awayAfterMinutes"], 30);
    assert_eq!(p["people"][0]["home"], true, "last seen 20 minutes ago is still home with 30 minutes");
}

#[tokio::test]
async fn the_range_is_clamped_to_between_an_hour_and_seven_days() {
    let app = TestApp::new().await;
    let span = |p: Value| {
        let from = chrono::DateTime::parse_from_rfc3339(p["from"].as_str().unwrap()).unwrap();
        let to = chrono::DateTime::parse_from_rfc3339(p["to"].as_str().unwrap()).unwrap();
        (to - from).num_hours()
    };
    assert_eq!(span(presence(&app, "?hours=0").await), 1);
    assert_eq!(span(presence(&app, "?hours=99999").await), 168);
    assert_eq!(span(presence(&app, "").await), 24);
}
