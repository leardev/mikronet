use axum::http::StatusCode;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::Value;
use uuid::Uuid;

use crate::common::{NewClient, TestApp, Traffic, client, device, traffic};

struct Row<'a> {
    device: Uuid,
    minutes_ago: i64,
    app: &'a str,
    protocol: &'a str,
    tx: i64,
    rx: i64,
    domain: Option<&'a str>,
    ip: Option<&'a str>,
    source_mac: Option<&'a str>,
}

fn row<'a>(device: Uuid, minutes_ago: i64, app: &'a str, protocol: &'a str, tx: i64, rx: i64) -> Row<'a> {
    Row { device, minutes_ago, app, protocol, tx, rx, domain: None, ip: None, source_mac: None }
}

async fn insert(app: &TestApp, r: Row<'_>) {
    sqlx::query(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","DestinationDomain","DestinationIp","SourceMac")
           VALUES ($1, now() - make_interval(mins => $2::int), $3, $4, $5, $6, $7, $8, $9)"#,
    )
    .bind(r.device)
    .bind(r.minutes_ago as i32)
    .bind(r.app)
    .bind(r.protocol)
    .bind(r.tx)
    .bind(r.rx)
    .bind(r.domain)
    .bind(r.ip)
    .bind(r.source_mac)
    .execute(&app.db)
    .await
    .unwrap();
}

fn apps(summary: &Value) -> Vec<&str> {
    summary["applications"].as_array().unwrap().iter().map(|a| a["application"].as_str().unwrap()).collect()
}

#[tokio::test]
async fn by_application_without_traffic_is_empty() {
    let app = TestApp::new().await;
    let s = app.get("/api/v1/traffic/applications?hours=24").await.ok();
    assert_eq!(s["totalTxBytes"], 0);
    assert_eq!(s["totalRxBytes"], 0);
    assert!(apps(&s).is_empty());
}

#[tokio::test]
async fn by_application_groups_by_app() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 5, "HTTPS", "TCP", 1000, 2000)).await;
    insert(&app, row(r1, 3, "HTTPS", "TCP", 500, 1000)).await;
    insert(&app, row(r1, 2, "DNS", "UDP", 100, 200)).await;
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    assert_eq!(s["totalTxBytes"], 1600);
    assert_eq!(s["totalRxBytes"], 3200);
    assert_eq!(apps(&s), ["HTTPS", "DNS"]);
}

#[tokio::test]
async fn by_application_merges_unclassified_tcp_ports() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 1, "TCP/40800", "TCP", 1000, 500)).await;
    insert(&app, row(r1, 1, "TCP/12345", "TCP", 2000, 1000)).await;
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    assert_eq!(apps(&s), ["TCP"]);
    let tcp = &s["applications"][0];
    assert_eq!(tcp["txBytes"], 3000);
    assert_eq!(tcp["portBreakdown"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn by_application_filters_by_device() {
    let app = TestApp::new().await;
    let (r1, r2) = (device(&app, "R1").await, device(&app, "R2").await);
    insert(&app, row(r1, 1, "HTTPS", "TCP", 1000, 500)).await;
    insert(&app, row(r2, 1, "DNS", "UDP", 100, 50)).await;
    let s = app.get(&format!("/api/v1/traffic/applications?hours=1&deviceId={r1}")).await.ok();
    assert_eq!(apps(&s), ["HTTPS"]);
}

#[tokio::test]
async fn by_application_excludes_old_data() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    insert(&app, row(r1, 25 * 60, "HTTPS", "TCP", 9000, 9000)).await;
    insert(&app, row(r1, 1, "DNS", "UDP", 100, 50)).await;
    let s = app.get("/api/v1/traffic/applications?hours=24").await.ok();
    assert_eq!(apps(&s), ["DNS"]);
}

#[tokio::test]
async fn top_destinations_are_ranked_and_limited_to_five_per_app() {
    let app = TestApp::new().await;
    let r1 = device(&app, "R1").await;
    // 6 destinations for HTTPS (one without a domain): only the top 5 by bytes come back
    let domains: Vec<String> = (0..6).map(|i| format!("dest{i}.example.com")).collect();
    let ips: Vec<String> = (0..6).map(|i| format!("10.0.1.{i}")).collect();
    for i in 0..6 {
        let bytes = (i as i64 + 1) * 100;
        let domain = (i != 0).then(|| domains[i].as_str());
        insert(&app, Row { domain, ip: Some(&ips[i]), ..row(r1, 1, "HTTPS", "TCP", bytes, bytes) }).await;
    }
    let s = app.get("/api/v1/traffic/applications?hours=1").await.ok();
    let dests = s["applications"][0]["topDestinations"].as_array().unwrap();
    assert_eq!(dests.len(), 5);
    assert_eq!(dests[0]["domain"], "dest5.example.com");
    assert!(dests.iter().all(|d| !d["domain"].is_null()), "the smallest (domainless) destination is dropped");
}

#[tokio::test]
async fn search_ignores_short_queries_and_matches_app_names() {
    let app = TestApp::new().await;
    assert!(app.get("/api/v1/traffic/search?q=a&hours=24").await.ok()["applications"].as_array().unwrap().is_empty());
    let r1 = device(&app, "R1").await;
    insert(&app, Row { domain: Some("steamcommunity.com"), ..row(r1, 1, "Steam", "TCP", 5000, 10000) }).await;
    insert(&app, row(r1, 1, "HTTPS", "TCP", 1000, 2000)).await;
    let s = app.get("/api/v1/traffic/search?q=steam&hours=1").await.ok();
    assert_eq!(apps(&s), ["Steam"]);
}

/// A client with Steam 3 h ago, HTTPS 90 min ago and DNS 5 min ago.
async fn client_window(app: &TestApp) -> i64 {
    let r1 = device(app, "R1").await;
    let id = client(app, NewClient { ip: Some("10.0.0.50"), ..NewClient::new("AA:BB:CC:DD:EE:01") }).await;
    let mac = Some("AA:BB:CC:DD:EE:01");
    insert(app, Row { source_mac: mac, ..row(r1, 180, "Steam", "TCP", 100, 9000) }).await;
    insert(app, Row { source_mac: mac, ..row(r1, 90, "HTTPS", "TCP", 10, 20) }).await;
    insert(app, Row { source_mac: mac, ..row(r1, 5, "DNS", "UDP", 1, 2) }).await;
    id
}

fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

#[tokio::test]
async fn client_applications_in_a_from_to_window() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let now = Utc::now();
    let url = format!("/api/v1/traffic/clients/{id}/applications?hours=24&from={}&to={}", iso(now - Duration::hours(2)), iso(now - Duration::hours(1)));
    let s = app.get(&url).await.ok();
    assert_eq!(apps(&s), ["HTTPS"]);
    assert_eq!(s["totalTxBytes"], 10);
    assert_eq!(s["totalRxBytes"], 20);
}

#[tokio::test]
async fn client_applications_without_window_use_rolling_hours() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let s = app.get(&format!("/api/v1/traffic/clients/{id}/applications?hours=2")).await.ok();
    assert_eq!(apps(&s), ["HTTPS", "DNS"]);
}

#[tokio::test]
async fn client_applications_with_from_after_to_is_a_bad_request() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    let now = Utc::now();
    let url = format!("/api/v1/traffic/clients/{id}/applications?from={}&to={}", iso(now), iso(now - Duration::hours(1)));
    assert_eq!(app.get(&url).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn client_activity_splits_traffic_into_aligned_slots_per_application() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    // 2 h in 12 slots: 10-minute slots; the 3 h old Steam entry is outside the range
    let a = app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=2&slots=12")).await.ok();
    assert_eq!(a["slotMs"], 600_000);
    let slots = a["slots"].as_array().unwrap();
    let names: Vec<&str> = slots
        .iter()
        .map(|s| {
            let apps = s["applications"].as_array().unwrap();
            assert_eq!(apps.len(), 1, "{s}");
            apps[0]["name"].as_str().unwrap()
        })
        .collect();
    assert_eq!(names, ["HTTPS", "DNS"]);
    for s in slots {
        let start: DateTime<Utc> = s["start"].as_str().unwrap().parse().unwrap();
        assert_eq!(start.timestamp_millis() % 600_000, 0, "{start} is not slot-aligned");
    }
    let https_start: DateTime<Utc> = slots[0]["start"].as_str().unwrap().parse().unwrap();
    let age = Utc::now() - https_start;
    assert!(age >= Duration::minutes(90) && age <= Duration::minutes(100), "{age}");
    assert_eq!(slots[0]["applications"][0]["txBytes"], 10);
}

#[tokio::test]
async fn client_activity_rejects_invalid_slot_counts() {
    let app = TestApp::new().await;
    let id = client_window(&app).await;
    assert_eq!(app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=1&slots=0")).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get(&format!("/api/v1/traffic/clients/{id}/activity?hours=0.000000001")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn talkers_are_added_up_per_bucket_and_the_rest_is_other() {
    let app = TestApp::new().await;
    let router = device(&app, "Router").await;
    client(&app, NewClient { display_name: Some("Laptop"), ..NewClient::new("AA:BB:CC:00:00:01") }).await;
    for (mac, ip, tx) in [(Some("AA:BB:CC:00:00:01"), "10.0.0.1", 6000), (Some("aa:bb:cc:00:00:01"), "10.0.0.1", 3000), (None, "10.0.0.2", 600), (None, "10.0.0.3", 300)] {
        // Ten minutes apart from the other bucket
        for minutes_ago in [5, 15] {
            traffic(&app, Traffic { source_mac: mac, source_ip: Some(ip), minutes_ago, ..Traffic::new(router, "HTTPS", tx, 0) }).await;
        }
    }
    let r = app.get("/api/v1/traffic/timeseries/talkers?hours=1&topN=1").await.ok();
    assert_eq!(r["bucketSeconds"], 30);
    assert_eq!((r["talkers"][0]["hostname"].as_str(), r["talkers"][0]["totalBytes"].as_i64()), (Some("Laptop"), Some(18000)));
    let points = r["points"].as_array().unwrap();
    // Usually two, but the inserts may straddle a bucket's end
    assert!((2..=4).contains(&points.len()), "{points:?}");
    let mut per_name = std::collections::BTreeMap::new();
    for s in points.iter().flat_map(|p| p["series"].as_array().unwrap()) {
        *per_name.entry(s["name"].as_str().unwrap()).or_insert(0) += s["txBytes"].as_i64().unwrap();
    }
    assert_eq!(per_name, [("Laptop", 600), ("Other", 60)].into());
    for (top_n, named) in [("-5", 1), ("0", 1), ("1000", 3)] {
        let r = app.get(&format!("/api/v1/traffic/timeseries/talkers?hours=1&topN={top_n}")).await.ok();
        assert_eq!(r["talkers"].as_array().unwrap().len(), named, "topN={top_n}");
    }
}

#[tokio::test]
async fn out_of_range_hours_are_clamped() {
    let app = TestApp::new().await;
    for hours in ["1e15", "-5", "0"] {
        for path in ["applications", "geo", "timeseries", "timeseries/talkers"] {
            assert_eq!(app.get(&format!("/api/v1/traffic/{path}?hours={hours}")).await.status, StatusCode::OK, "{path}?hours={hours}");
        }
    }
    assert_eq!(app.get("/api/v1/traffic/applications?hours=abc").await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn classify_prefers_the_queried_name_and_falls_back_to_the_cname_target() {
    let app = TestApp::new().await;
    // The queried name has its own signature: it names the service, the target only the hoster.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=formulae.brew.sh&cnameTarget=homebrew.github.io").await.ok();
    assert_eq!(r["app"], "Homebrew");
    assert_eq!(r["matchedName"], "formulae.brew.sh");
    assert_eq!(r["cnameTarget"], "homebrew.github.io");
    // No signature for the queried name: the CNAME target decides, as without CNAME resolution.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=www.schemastore.org&cnameTarget=schemastore.github.io").await.ok();
    assert_eq!(r["app"], "GitHub");
    assert_eq!(r["matchedName"], "schemastore.github.io");
    // Without a CNAME target, or a blank one, nothing changes.
    for q in ["", "&cnameTarget=", "&cnameTarget=%20"] {
        let r = app.get(&format!("/api/v1/traffic/classify?protocol=TCP&port=443&hostname=homebrew.github.io{q}")).await.ok();
        assert_eq!(r["app"], "GitHub", "{q}");
        assert_eq!(r["matchedName"], "homebrew.github.io", "{q}");
        assert_eq!(r["cnameTarget"], Value::Null, "{q}");
    }
    // IPv6 peer: the queried name still decides.
    let r = app.get("/api/v1/traffic/classify?protocol=TCP&port=443&ip=2001:db8::1&hostname=formulae.brew.sh&cnameTarget=homebrew.github.io").await.ok();
    assert_eq!(r["app"], "Homebrew");
}
