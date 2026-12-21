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

async fn stays(app: &TestApp, query: &str) -> Value {
    app.get_as(&format!("/api/v1/presence/stays{query}"), As::Viewer).await.ok()
}

/// Inserts a session by how many minutes ago it started and ended (`None`: still open).
async fn session(app: &TestApp, client: i64, from: i64, to: Option<i64>) {
    let to = to.map_or("NULL".into(), |m| format!("now() - interval '{m} minutes'"));
    app.sql(&format!(
        r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes")
           VALUES ({client}, now() - interval '{from} minutes', {to}, 0, 0)"#
    ))
    .await;
}

async fn last_seen(app: &TestApp, client: i64, minutes_ago: i64) {
    app.sql(&format!(r#"UPDATE "Clients" SET "LastSeenAt" = now() - interval '{minutes_ago} minutes' WHERE "Id" = {client}"#)).await;
}

fn minutes_ago(ts: &Value) -> i64 {
    let t = chrono::DateTime::parse_from_rfc3339(ts.as_str().unwrap()).unwrap();
    ((chrono::Utc::now() - t.to_utc()).num_seconds() as f64 / 60.0).round() as i64
}

#[tokio::test]
async fn the_history_lists_tracked_devices_or_every_known_one() {
    let app = TestApp::new().await;
    let alex = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", true).await;
    let printer = phone(&app, "AA:BB:CC:00:00:02", "office-printer", false).await;
    app.put(&format!("/api/v1/clients/{alex}"), json!({ "trackPresence": true, "person": "Alex" })).await.ok();
    last_seen(&app, printer, 200).await;
    session(&app, alex, 60, None).await;
    session(&app, alex, 600, Some(300)).await;
    session(&app, printer, 400, Some(200)).await;

    let tracked = stays(&app, "").await;
    assert_eq!(tracked["total"], 2);
    let first = &tracked["items"][0];
    assert_eq!((first["clientId"].as_i64(), first["person"].as_str(), first["icon"].as_str()), (Some(alex), Some("Alex"), Some("phone")));
    assert_eq!((minutes_ago(&first["from"]), &first["to"]), (60, &Value::Null), "still home, latest arrival first");
    let earlier = &tracked["items"][1];
    assert_eq!((minutes_ago(&earlier["from"]), minutes_ago(&earlier["to"])), (600, 300));

    let all = stays(&app, "?scope=all").await;
    let names: Vec<_> = all["items"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alexs-iphone", "office-printer", "alexs-iphone"]);
    assert_eq!(all["items"][1]["person"], Value::Null);

    for (search, total) in [("ALEX", 2), ("printer", 1), ("cc:00:00:02", 1), ("%25", 0), ("nobody", 0)] {
        assert_eq!(stays(&app, &format!("?scope=all&search={search}")).await["total"], total, "search {search}");
    }
    assert_eq!(stays(&app, "?search=printer").await["total"], 0, "a search stays within the tracked devices");
    assert_eq!(app.get("/api/v1/presence/stays?scope=other").await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get_as("/api/v1/presence/stays", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_history_joins_short_gaps_like_the_timeline() {
    let app = TestApp::new().await;
    let id = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", false).await;
    app.put(&format!("/api/v1/clients/{id}"), json!({ "trackPresence": true })).await.ok();
    // 5 minutes apart: joined. 30 minutes apart: left in between. An overlapping short one changes nothing
    session(&app, id, 300, Some(200)).await;
    session(&app, id, 280, Some(270)).await;
    session(&app, id, 195, Some(100)).await;
    session(&app, id, 70, Some(5)).await;
    last_seen(&app, id, 5).await;

    let h = stays(&app, "").await;
    assert_eq!(h["total"], 2);
    assert_eq!((minutes_ago(&h["items"][0]["from"]), &h["items"][0]["to"]), (70, &Value::Null), "last seen within the away time is still home");
    assert_eq!((minutes_ago(&h["items"][1]["from"]), minutes_ago(&h["items"][1]["to"])), (300, 100));
    let timeline = presence(&app, "").await;
    let intervals = timeline["people"][0]["intervals"].as_array().unwrap();
    assert_eq!(intervals.len(), 2, "the timeline shows the same stays");
    assert_eq!(intervals[0]["from"], h["items"][1]["from"]);
    assert_eq!(intervals[0]["to"], h["items"][1]["to"]);

    // The away setting applies to the history too
    app.put("/api/v1/presence/settings", json!({ "awayAfterMinutes": 35 })).await.ok();
    let h = stays(&app, "").await;
    assert_eq!((h["total"].as_i64(), minutes_ago(&h["items"][0]["from"])), (Some(1), 300));

    // Away: the open stay ends when the device was last seen
    app.sql(r#"UPDATE "ClientSessions" SET "DisconnectedAt" = NULL WHERE "DisconnectedAt" > now() - interval '10 minutes'"#).await;
    last_seen(&app, id, 40).await;
    assert_eq!(minutes_ago(&stays(&app, "").await["items"][0]["to"]), 40);
}

#[tokio::test]
async fn a_device_that_is_always_on_keeps_its_arrival_when_old_sessions_are_purged() {
    let app = TestApp::new().await;
    let nas = phone(&app, "AA:BB:CC:00:00:01", "nas", true).await;
    let day = 24 * 60;
    session(&app, nas, 100 * day, Some(50 * day)).await;
    session(&app, nas, 45 * day, None).await;
    assert_eq!(app.post_empty("/api/v1/settings/purge").await.ok()["clientSessionsDeleted"], 1, "only the ended session expires");
    let h = stays(&app, "?scope=all").await;
    assert_eq!((h["total"].as_i64(), minutes_ago(&h["items"][0]["from"])), (Some(1), 45 * day));
}

#[tokio::test]
async fn the_history_is_limited_to_the_range_and_paged() {
    let app = TestApp::new().await;
    let id = phone(&app, "AA:BB:CC:00:00:01", "alexs-iphone", false).await;
    app.put(&format!("/api/v1/clients/{id}"), json!({ "trackPresence": true })).await.ok();
    last_seen(&app, id, 100).await;
    session(&app, id, 200, Some(100)).await;
    // Reconnected during a stay that began before the range: the arrival stays the real one
    session(&app, id, 2000, Some(1450)).await;
    session(&app, id, 1445, Some(1300)).await;
    session(&app, id, 5000, Some(4000)).await;

    let day = stays(&app, "?hours=24").await;
    assert_eq!(day["total"], 2);
    assert_eq!(minutes_ago(&day["items"][1]["from"]), 2000);
    assert_eq!(stays(&app, "").await["total"], 3, "seven days by default");

    let page = stays(&app, "?page=2&pageSize=2").await;
    assert_eq!((page["total"].as_i64(), page["page"].as_i64(), page["items"].as_array().unwrap().len()), (Some(3), Some(2), 1));
    let past_the_end = stays(&app, "?page=9&pageSize=2").await;
    assert_eq!((past_the_end["total"].as_i64(), past_the_end["items"].as_array().unwrap().len()), (Some(3), 0));

    let at = |minutes: i64| (chrono::Utc::now() - chrono::Duration::minutes(minutes)).format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let window = stays(&app, &format!("?from={}&to={}", at(4500), at(3000))).await;
    assert_eq!((window["total"].as_i64(), minutes_ago(&window["items"][0]["from"])), (Some(1), 5000));
}
