use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{As, TestApp};

const PATH: &str = "/api/v1/shared-addresses";

#[tokio::test]
async fn an_entry_is_saved_normalized_changed_and_removed() {
    let app = TestApp::new().await;
    let addresses = json!([" 10.0.0.200/27 ", "2001:DB8::10 -  2001:DB8:0::1F", "", "2001:db8::10-2001:db8::1f", "10.0.0.7/32"]);
    let created = app.post(PATH, json!({ "name": " Ingress ", "addresses": addresses })).await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
    let entry = created.json();
    assert_eq!(entry["name"], "Ingress");
    assert_eq!(entry["addresses"], json!(["10.0.0.192/27", "2001:db8::10-2001:db8::1f", "10.0.0.7"]));
    assert_eq!((&entry["holders"], &entry["holderCount"]), (&json!([]), &json!(0)));
    assert!(app.ctx.ext.shared_addresses.contains("10.0.0.200"));

    let path = format!("{PATH}/{}", entry["id"].as_str().unwrap());
    app.put(&path, json!({ "name": "API", "addresses": ["10.0.0.5"] })).await.ok();
    app.post(PATH, json!({ "name": "aaa", "addresses": ["10.0.0.6"] })).await;
    let names: Vec<Value> = app.get(PATH).await.ok().as_array().unwrap().iter().map(|e| e["name"].clone()).collect();
    assert_eq!(names, ["aaa", "API"]);
    let shared = &app.ctx.ext.shared_addresses;
    assert_eq!((shared.contains("10.0.0.200"), shared.name_of("10.0.0.5").as_deref()), (false, Some("API")));

    assert_eq!(app.delete(&path).await.status, StatusCode::NO_CONTENT);
    assert!(!shared.contains("10.0.0.5"));
    assert_eq!(app.delete(&path).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.put(&path, json!({ "name": "API", "addresses": ["10.0.0.5"] })).await.status, StatusCode::NOT_FOUND);
    let audited: Vec<String> = sqlx::query_scalar(r#"SELECT "Action" FROM "AuditLogEntries" WHERE "EntityType" = 'SharedAddress' ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(audited, ["Create", "Update", "Create", "Delete"]);
}

#[tokio::test]
async fn nonsense_and_networks_that_are_too_large_are_refused() {
    let app = TestApp::new().await;
    let many: Vec<String> = (0..101).map(|i| format!("10.0.0.{i}")).collect();
    for (name, addresses, field) in [
        ("", json!(["10.0.0.5"]), "name"),
        (&"x".repeat(101), json!(["10.0.0.5"]), "name"),
        ("VIP", json!([]), "addresses"),
        ("VIP", json!([" "]), "addresses"),
        ("VIP", json!(["nas"]), "addresses"),
        ("VIP", json!(["10.0.0.9-10.0.0.5"]), "addresses"),
        ("VIP", json!(["10.0.0.0/15"]), "addresses"),
        ("VIP", json!(["0.0.0.0/0"]), "addresses"),
        ("VIP", json!(["::/0"]), "addresses"),
        ("VIP", json!(["2001:db8::/63"]), "addresses"),
        // All of IPv4, or a part of it, written as IPv6
        ("VIP", json!(["::/64"]), "addresses"),
        ("VIP", json!(["::ffff:0:0/96"]), "addresses"),
        ("VIP", json!(["::ffff:10.0.0.0/104"]), "addresses"),
        ("VIP", json!(["::fffe:0:0-::ffff:0:0"]), "addresses"),
        ("VIP", json!(many), "addresses"),
    ] {
        let r = app.post(PATH, json!({ "name": name, "addresses": addresses })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some(field)), "{name} {addresses}");
    }
    assert_eq!(app.count("SharedAddresses").await, 0);
    let r = app.post(PATH, json!({ "name": "VIP", "addresses": ["10.0.0.0/16", "2001:db8::/64"] })).await;
    assert_eq!(r.status, StatusCode::CREATED);
}

#[tokio::test]
async fn the_number_of_entries_is_limited() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "SharedAddresses" SELECT gen_random_uuid(), 'VIP ' || i, ARRAY['10.0.0.5'] FROM generate_series(1, 100) i"#).await;
    assert_eq!(app.post(PATH, json!({ "name": "VIP", "addresses": ["10.0.0.6"] })).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn only_admins_see_and_change_them() {
    let app = TestApp::new().await;
    let id = uuid::Uuid::new_v4();
    let body = || Some(json!({ "name": "VIP", "addresses": ["10.0.0.5"] }));
    for (method, path, body) in [
        (Method::GET, PATH.to_string(), None),
        (Method::POST, PATH.to_string(), body()),
        (Method::PUT, format!("{PATH}/{id}"), body()),
        (Method::DELETE, format!("{PATH}/{id}"), None),
    ] {
        assert_eq!(app.request(method.clone(), &path, body.clone(), As::Viewer).await.status, StatusCode::FORBIDDEN, "{method}");
        assert_eq!(app.request(method.clone(), &path, body, As::Anonymous).await.status, StatusCode::UNAUTHORIZED, "{method}");
    }
}

#[tokio::test]
async fn entries_are_in_effect_after_a_restart() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "SharedAddresses" VALUES (gen_random_uuid(), 'VIP', ARRAY['10.0.0.5'])"#).await;
    assert!(!app.ctx.ext.shared_addresses.contains("10.0.0.5"));
    mikrotik_network::state_ext::startup(&app.ctx).await.unwrap();
    assert!(app.ctx.ext.shared_addresses.contains("10.0.0.5"));
}
