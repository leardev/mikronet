use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::common::{As, TestApp, device};

async fn update(app: &TestApp, body: Value) -> Value {
    app.put("/api/v1/settings", body).await.ok()
}

#[tokio::test]
async fn seeded_defaults() {
    let app = TestApp::new().await;
    let s = app.get("/api/v1/settings").await.ok();
    assert_eq!(s["dnsEnrichment"], true);
    assert_eq!(s["retentionDeviceMetricsDays"], 30);
    assert_eq!(s["retentionLatencyDays"], 30);
    assert_eq!(s["retentionTrafficDays"], 14); // seeded as 14
    assert_eq!(s["retentionGeoTrafficDays"], 30);
    assert_eq!(s["retentionArpEntriesDays"], 7);
    assert_eq!(s["retentionClientSessionsDays"], 30); // not seeded: default
    assert_eq!(s["retentionLogsDays"], 30);
    assert_eq!(app.get_as("/api/v1/settings", As::Viewer).await.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn update_overrides_values() {
    let app = TestApp::new().await;
    let s = update(&app, json!({ "dnsEnrichment": false, "retentionDeviceMetricsDays": 60 })).await;
    assert_eq!(s["dnsEnrichment"], false);
    assert_eq!(s["retentionDeviceMetricsDays"], 60);
    // Only the given fields change; the seeded latency value is updated in place
    assert_eq!(update(&app, json!({ "retentionLatencyDays": 45 })).await["retentionLatencyDays"], 45);
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionDeviceMetricsDays"], 60);
}

#[tokio::test]
async fn retention_is_clamped_to_one_day_and_ten_years() {
    let app = TestApp::new().await;
    assert_eq!(update(&app, json!({ "retentionDeviceMetricsDays": 0 })).await["retentionDeviceMetricsDays"], 1);
    assert_eq!(update(&app, json!({ "retentionDeviceMetricsDays": 99999 })).await["retentionDeviceMetricsDays"], 3650);
    assert_eq!(update(&app, json!({ "retentionLogsDays": 14 })).await["retentionLogsDays"], 14);
    assert_eq!(update(&app, json!({ "retentionLogsDays": 0 })).await["retentionLogsDays"], 1);
    assert_eq!(update(&app, json!({ "retentionLogsDays": 9999 })).await["retentionLogsDays"], 3650);
}

#[tokio::test]
async fn dns_enrichment_toggles() {
    let app = TestApp::new().await;
    update(&app, json!({ "dnsEnrichment": false })).await;
    assert_eq!(app.get("/api/v1/settings").await.ok()["dnsEnrichment"], false);
    update(&app, json!({ "dnsEnrichment": true })).await;
    assert_eq!(app.get("/api/v1/settings").await.ok()["dnsEnrichment"], true);
}

#[tokio::test]
async fn purge_all_deletes_the_time_series() {
    let app = TestApp::new().await;
    let id = device(&app, "Test").await;
    app.sql(&format!(r#"INSERT INTO "DeviceMetrics" ("DeviceId","Timestamp") VALUES ('{id}', now())"#)).await;
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","SourceIp") VALUES ('{id}', now() - INTERVAL '2 hours', 'HTTPS', 'TCP', 0, 0, '10.0.0.1')"#
    ))
    .await;
    app.sql(r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES (now() - INTERVAL '2 hours', '10.0.0.1', 'a.example.com', 'A')"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL)"#).await;
    assert_eq!(app.count("DnsQueries5Min").await, 1);
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficEntries1Min"', NULL, NULL)"#).await;
    assert_eq!(app.count("TrafficEntries1Min").await, 1);
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficTalkers5Min"', NULL, NULL)"#).await;
    assert_eq!(app.count("TrafficTalkers5Min").await, 1);
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL)"#).await;
    assert_eq!(app.count("TrafficDestinations1Hour").await, 1);
    let r = app.post_empty("/api/v1/settings/purge/all").await.ok();
    assert_eq!(r["deviceMetricsDeleted"], 1);
    assert_eq!(r["trafficDeleted"], 1);
    assert_eq!(r["dnsQueriesDeleted"], 1);
    assert_eq!(app.count("TrafficEntries").await, 0);
    // The DNS rollup is emptied with the lookups it summarizes
    assert_eq!(app.count("DnsQueries5Min").await, 0);
    // So are the traffic rollups behind the Traffic page
    assert_eq!((app.count("TrafficEntries1Min").await, app.count("TrafficTalkers5Min").await, app.count("TrafficDestinations1Hour").await), (0, 0, 0));
}

/// Five days of traffic in compressed chunks, more than TimescaleDB decompresses per statement by default.
async fn compressed_traffic(app: &TestApp) {
    let id = device(app, "Busy").await;
    app.sql(&format!(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","SourceIp")
           SELECT '{id}', now() - INTERVAL '5 days' + i * INTERVAL '2 seconds', 'HTTPS', 'TCP', 1, 1, '10.0.0.1' FROM generate_series(0, 215999) i"#
    ))
    .await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficEntries1Min"', NULL, NULL)"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficTalkers5Min"', NULL, NULL)"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"TrafficDestinations1Hour"', NULL, NULL)"#).await;
    app.sql(r#"SELECT compress_chunk(c, if_not_compressed => true) FROM show_chunks('"TrafficEntries"') c"#).await;
}

#[tokio::test]
async fn expired_rows_are_purged_from_large_compressed_chunks() {
    let app = TestApp::new().await;
    compressed_traffic(&app).await;
    let rollup = app.count("TrafficEntries1Min").await;
    update(&app, json!({ "retentionTrafficDays": 1 })).await;
    let deleted = app.post_empty("/api/v1/settings/purge").await.ok()["trafficDeleted"].as_i64().unwrap();
    let left = app.count("TrafficEntries").await;
    assert_eq!(deleted + left, 216_000);
    assert!((43_000..=43_200).contains(&left), "{left} rows left of one day");
    let expired: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "TrafficEntries" WHERE "Timestamp" < now() - INTERVAL '1 day 1 minute'"#).fetch_one(&app.db).await.unwrap();
    assert_eq!(expired, 0);
    // The totals per client and per destination expire with the traffic
    for rollup in ["TrafficTalkers5Min", "TrafficDestinations1Hour"] {
        let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(r#"SELECT COALESCE(SUM("TxBytes"), 0)::bigint FROM "{rollup}""#))).fetch_one(&app.db).await.unwrap();
        assert_eq!(total, left, "{rollup}");
    }
    // The per-minute totals have a longer retention of their own
    assert_eq!(app.count("TrafficEntries1Min").await, rollup);
}

#[tokio::test]
async fn purge_all_empties_large_compressed_history() {
    let app = TestApp::new().await;
    compressed_traffic(&app).await;
    assert_eq!(app.post_empty("/api/v1/settings/purge/all").await.ok()["trafficDeleted"], 216_000);
    assert_eq!((app.count("TrafficEntries").await, app.count("TrafficEntries1Min").await), (0, 0));
}

#[tokio::test]
async fn a_table_that_fails_does_not_keep_the_others_from_being_purged() {
    let app = TestApp::new().await;
    app.sql(r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES (now() - INTERVAL '2 hours', '10.0.0.1', 'a.example.com', 'A')"#).await;
    app.sql(r#"ALTER TABLE "ArpEntries" RENAME TO "ArpEntriesGone""#).await;
    let r = app.post_empty("/api/v1/settings/purge/all").await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(r.json()["message"].as_str().unwrap().contains("couldn't be deleted"));
    assert_eq!(app.count("DnsQueries").await, 0);
    let details: String = sqlx::query_scalar(r#"SELECT "Details" FROM "AuditLogEntries" WHERE "Action" = 'PurgeAll'"#).fetch_one(&app.db).await.unwrap();
    assert!(details.contains("failed: ArpEntries"), "{details}");
}

#[tokio::test]
async fn purging_expired_lookups_removes_them_from_the_dns_rollup() {
    let app = TestApp::new().await;
    update(&app, json!({ "retentionDnsQueriesDays": 1 })).await;
    // Expired, kept, and expired at the start of the 5-minute bucket that holds the cutoff
    for at in ["now() - INTERVAL '3 days'", "now() - INTERVAL '2 hours'", "time_bucket(INTERVAL '5 minutes', now() - INTERVAL '1 day')"] {
        app.sql(&format!(
            r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES ({at}, '10.0.0.1', 'a.example.com', 'A')"#
        ))
        .await;
    }
    app.sql(r#"CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL)"#).await;
    // As the compression policy leaves it: the old chunk is compressed, and purging still deletes from it
    app.sql(r#"SELECT compress_chunk(c) FROM show_chunks('"DnsQueries"', older_than => INTERVAL '1 day') c"#).await;
    assert_eq!(app.post_empty("/api/v1/settings/purge").await.ok()["dnsQueriesDeleted"], 2);
    let left: Vec<i64> = sqlx::query_scalar(r#"SELECT "Queries" FROM "DnsQueries5Min""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(left, [1]);
}

#[tokio::test]
async fn local_domains_are_normalised_and_validated() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/api/v1/settings").await.ok()["dnsLocalDomains"], json!([]));
    let s = update(&app, json!({ "dnsLocalDomains": [" Example.ORG ", "*.home.example.net", "example.org", ""] })).await;
    assert_eq!(s["dnsLocalDomains"], json!(["example.org", "home.example.net"]));
    for bad in ["exa mple.org", "a'b.org", "-x.org", "%.org"] {
        let r = app.put("/api/v1/settings", json!({ "dnsLocalDomains": [bad] })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let too_many: Vec<String> = (0..51).map(|i| format!("d{i}.example.org")).collect();
    assert_eq!(app.put("/api/v1/settings", json!({ "dnsLocalDomains": too_many })).await.status, StatusCode::BAD_REQUEST);
    // A rejected update leaves the list as it was; an empty list clears it
    assert_eq!(app.get("/api/v1/settings").await.ok()["dnsLocalDomains"], json!(["example.org", "home.example.net"]));
    assert_eq!(update(&app, json!({ "dnsLocalDomains": [] })).await["dnsLocalDomains"], json!([]));
}

async fn saved_geoip_token(app: &TestApp) -> Option<String> {
    sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'geoip.token'"#).fetch_optional(&app.db).await.unwrap()
}

#[tokio::test]
async fn geoip_token_is_saved_encrypted_and_never_returned() {
    let app = TestApp::new().await;
    let s = app.get("/api/v1/settings/geoip").await.ok();
    assert_eq!(s["tokenSource"], "none");
    assert_eq!(s["databaseLoaded"], false);
    assert_eq!(app.get_as("/api/v1/settings/geoip", As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.request(Method::PUT, "/api/v1/settings/geoip", Some(json!({ "token": "abc123" })), As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get_as("/api/v1/settings/geoip", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.request(Method::PUT, "/api/v1/settings/geoip", Some(json!({ "token": "abc123" })), As::Anonymous).await.status, StatusCode::UNAUTHORIZED);

    let saved = app.put("/api/v1/settings/geoip", json!({ "token": " 0123abcdef4567 " })).await; // gitleaks:allow (test value)
    assert_eq!(saved.ok()["tokenSource"], "settings");
    assert!(!saved.text().contains("0123abcdef4567"));
    let stored = saved_geoip_token(&app).await.expect("token saved");
    assert!(!stored.contains("0123abcdef4567"), "stored in plain text");
    assert_eq!(app.ctx.creds.unprotect(&stored), "0123abcdef4567");

    for bad in ["abc&x=1", "has space", "tok/../en"] {
        assert_eq!(app.put("/api/v1/settings/geoip", json!({ "token": bad })).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(app.get("/api/v1/settings/geoip").await.ok()["tokenSource"], "settings");

    assert_eq!(app.put("/api/v1/settings/geoip", json!({ "token": "" })).await.ok()["tokenSource"], "none");
    assert_eq!(saved_geoip_token(&app).await, None);
}

#[tokio::test]
async fn geoip_token_from_the_environment_cannot_be_changed_in_the_ui() {
    let app = TestApp::with_config_and_tokens(|c| c.geoip_token = Some("envtoken".into())).await;
    assert_eq!(app.get("/api/v1/settings/geoip").await.ok()["tokenSource"], "env");
    let r = app.put("/api/v1/settings/geoip", json!({ "token": "other1" })).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert!(r.json()["error"].as_str().unwrap().contains("IPINFO_TOKEN"));
    assert_eq!(saved_geoip_token(&app).await, None);
}

#[tokio::test]
async fn setup_state_is_pending_until_completed_or_put_off() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/api/v1/settings/setup").await.ok()["state"], "pending");
    assert_eq!(app.get_as("/api/v1/settings/setup", As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.request(Method::PUT, "/api/v1/settings/setup", Some(json!({ "state": "completed" })), As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.get_as("/api/v1/settings/setup", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);

    assert_eq!(app.put("/api/v1/settings/setup", json!({ "state": "dismissed" })).await.ok()["state"], "dismissed");
    assert_eq!(app.get("/api/v1/settings/setup").await.ok()["state"], "dismissed");
    assert_eq!(app.put("/api/v1/settings/setup", json!({ "state": "completed" })).await.ok()["state"], "completed");
    assert_eq!(app.get("/api/v1/settings/setup").await.ok()["state"], "completed");

    for bad in [json!({ "state": "done" }), json!({}), json!({ "state": 1 })] {
        assert_eq!(app.put("/api/v1/settings/setup", bad.clone()).await.status, StatusCode::BAD_REQUEST, "{bad}");
    }
    assert_eq!(app.get("/api/v1/settings/setup").await.ok()["state"], "completed");

    // Pending again removes the stored value
    assert_eq!(app.put("/api/v1/settings/setup", json!({ "state": "pending" })).await.ok()["state"], "pending");
    let stored: Option<String> = sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'app.setupState'"#)
        .fetch_optional(&app.db).await.unwrap();
    assert_eq!(stored, None);

    let audit = app.get("/api/v1/audit").await.ok();
    assert!(audit.to_string().contains("Guided setup completed"), "audited: {audit}");
}
