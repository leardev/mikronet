use axum::http::StatusCode;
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
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes") VALUES ('{id}', now(), 'HTTPS', 'TCP', 0, 0)"#
    ))
    .await;
    app.sql(r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") VALUES (now() - INTERVAL '2 hours', '10.0.0.1', 'a.example.com', 'A')"#).await;
    app.sql(r#"CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL)"#).await;
    assert_eq!(app.count("DnsQueries5Min").await, 1);
    let r = app.post_empty("/api/v1/settings/purge/all").await.ok();
    assert_eq!(r["deviceMetricsDeleted"], 1);
    assert_eq!(r["trafficDeleted"], 1);
    assert_eq!(r["dnsQueriesDeleted"], 1);
    assert_eq!(app.count("TrafficEntries").await, 0);
    // The DNS rollup is emptied with the lookups it summarizes
    assert_eq!(app.count("DnsQueries5Min").await, 0);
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
