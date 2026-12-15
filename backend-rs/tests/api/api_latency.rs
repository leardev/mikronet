use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use crate::common::TestApp;

const GOOGLE: &str = "a1000000-0000-0000-0000-000000000001";

async fn measurement(app: &TestApp, host: &str, seconds_ago: i32, latency_ms: f64) {
    sqlx::query(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           VALUES ($1::uuid, now() - make_interval(secs => $2), $3, false)"#,
    )
    .bind(host)
    .bind(seconds_ago as f64)
    .bind(latency_ms)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn host(app: &TestApp) -> Uuid {
    let id = Uuid::new_v4();
    app.sql(&format!(r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ('{id}','Test','1.2.3.4',true,1)"#)).await;
    id
}

#[tokio::test]
async fn seeded_hosts_in_sort_order() {
    let app = TestApp::new().await;
    let hosts = app.get("/api/v1/latency/hosts").await.ok();
    let labels: Vec<&str> = hosts.as_array().unwrap().iter().map(|h| h["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["Google", "Cloudflare", "Facebook"]);
}

#[tokio::test]
async fn hosts_include_the_latest_latency() {
    let app = TestApp::new().await;
    measurement(&app, GOOGLE, 300, 10.5).await;
    measurement(&app, GOOGLE, 0, 12.3).await;
    assert_eq!(app.get("/api/v1/latency/hosts").await.ok()[0]["latestLatencyMs"], 12.3);
}

#[tokio::test]
async fn host_detail_returns_measurements() {
    let app = TestApp::new().await;
    assert_eq!(app.get(&format!("/api/v1/latency/hosts/{}", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
    for i in 0..10 {
        measurement(&app, GOOGLE, i * 60, 10.0 + i as f64).await;
    }
    let detail = app.get(&format!("/api/v1/latency/hosts/{GOOGLE}?hours=1")).await.ok();
    assert_eq!(detail["measurements"].as_array().unwrap().len(), 10);
    assert_eq!(detail["host"]["label"], "Google");
}

#[tokio::test]
async fn host_detail_averages_time_slots() {
    let app = TestApp::new().await;
    let id = host(&app).await;
    app.sql(&format!(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           SELECT '{id}', now() - make_interval(secs => i * 10), i % 50, false FROM generate_series(0, 499) i"#
    ))
    .await;
    // 2 h in 200 slots of 36 s: the 500 pings, 10 s apart, fill 139 slots of 3 or 4 pings each
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?hours=2")).await.ok();
    let points = detail["measurements"].as_array().unwrap();
    assert!((130..=200).contains(&points.len()), "{}", points.len());
    for p in points {
        let (avg, max) = (p["latencyMs"].as_f64().unwrap(), p["maxLatencyMs"].as_f64().unwrap());
        assert!(avg <= max, "{p}");
    }
    assert!(points.iter().any(|p| p["latencyMs"].as_f64() < p["maxLatencyMs"].as_f64()));
    // Median and p95 come from all 500 pings (values 0..49, ten of each)
    assert_eq!(detail["medianMs"], 24.0);
    assert_eq!(detail["p95Ms"], 47.0);
}

#[tokio::test]
async fn host_detail_spread_needs_three_answers() {
    let app = TestApp::new().await;
    let id = host(&app).await;
    measurement(&app, &id.to_string(), 0, 10.0).await;
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?hours=1")).await.ok();
    assert!(detail["medianMs"].is_null());
    assert!(detail["p95Ms"].is_null());
}

#[tokio::test]
async fn host_detail_timeout_slots_have_no_latency() {
    let app = TestApp::new().await;
    let id = host(&app).await;
    app.sql(&format!(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           VALUES ('{id}', now() - interval '30 minutes', NULL, true)"#
    ))
    .await;
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?hours=1")).await.ok();
    let p = &detail["measurements"][0];
    assert!(p["latencyMs"].is_null() && p["maxLatencyMs"].is_null(), "{p}");
    assert_eq!(p["isTimeout"], true);
    assert!(detail["host"]["latestLatencyMs"].is_null());
}

#[tokio::test]
async fn host_detail_slots_span_from_and_to() {
    let app = TestApp::new().await;
    let id = host(&app).await;
    // One ping a minute for 10 days; a short `hours` with an early `from` still gives about 200 slots
    app.sql(&format!(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           SELECT '{id}', now() - make_interval(mins => i), 10, false FROM generate_series(0, 14399) i"#
    ))
    .await;
    let from = (chrono::Utc::now() - chrono::Duration::days(10)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let to = (chrono::Utc::now() - chrono::Duration::days(5)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?hours=0.02&from={from}")).await.ok();
    let n = detail["measurements"].as_array().unwrap().len();
    assert!((190..=202).contains(&n), "{n}");
    // `to` ends the range
    let detail = app.get(&format!("/api/v1/latency/hosts/{id}?from={from}&to={to}")).await.ok();
    let last = detail["measurements"].as_array().unwrap().last().unwrap()["timestamp"].as_str().unwrap();
    let last = chrono::DateTime::parse_from_rfc3339(last).unwrap();
    assert!(last <= chrono::DateTime::parse_from_rfc3339(&to).unwrap(), "{last} > {to}");
}

#[tokio::test]
async fn create_host() {
    let app = TestApp::new().await;
    let r = app.post("/api/v1/latency/hosts", json!({ "label": "Custom", "host": "example.com", "sortOrder": 5 })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let h = r.json();
    assert_eq!(h["label"], "Custom");
    assert_eq!(h["host"], "example.com");
    assert_eq!(h["sortOrder"], 5);
}

#[tokio::test]
async fn delete_host() {
    let app = TestApp::new().await;
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{}", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
    let id = host(&app).await;
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{id}")).await.status, StatusCode::NO_CONTENT);
    let left: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "MonitoredHosts" WHERE "Id" = $1"#).bind(id).fetch_one(&app.db).await.unwrap();
    assert_eq!(left, 0);
}

#[tokio::test]
async fn adding_a_target_validates_and_appends_it() {
    let app = TestApp::new().await;
    let r = app.post("/api/v1/latency/hosts", json!({ "host": " DNS.Quad9.net. " })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let created = r.json();
    // Normalized, labelled with the host, placed after the seeded targets
    assert_eq!(created["host"], "dns.quad9.net");
    assert_eq!(created["label"], "dns.quad9.net");
    assert_eq!(created["sortOrder"], 4);
    let v6 = app.post("/api/v1/latency/hosts", json!({ "label": "Quad9 v6", "host": "2620:fe::fe" })).await.json();
    assert_eq!((v6["label"].as_str(), v6["sortOrder"].as_i64()), (Some("Quad9 v6"), Some(5)));

    for bad in ["", "bad host", "-x.example", "a..b", "http://x.example"] {
        let r = app.post("/api/v1/latency/hosts", json!({ "host": bad })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{bad}");
        assert_eq!(r.json()["field"], "host", "{bad}");
    }
    let long = app.post("/api/v1/latency/hosts", json!({ "label": "x".repeat(201), "host": "9.9.9.9" })).await;
    assert_eq!(long.json()["field"], "label");

    let dup = app.post("/api/v1/latency/hosts", json!({ "host": "8.8.8.8" })).await;
    assert_eq!(dup.status, StatusCode::BAD_REQUEST);
    assert_eq!(dup.json()["message"], "This target is already monitored.");
}

#[tokio::test]
async fn targets_can_be_deleted() {
    let app = TestApp::new().await;
    let id = app.post("/api/v1/latency/hosts", json!({ "host": "9.9.9.9" })).await.json()["id"].as_str().unwrap().to_string();
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{id}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.delete(&format!("/api/v1/latency/hosts/{id}")).await.status, StatusCode::NOT_FOUND);
    let hosts = app.get("/api/v1/latency/hosts").await.ok();
    assert!(hosts.as_array().unwrap().iter().all(|h| h["host"] != "9.9.9.9"));
}

/// A minimal MMDB whose single record answers for every IPv4 and IPv6 address.
fn quad9_mmdb() -> Vec<u8> {
    let s = |v: &str| [&[0x40 | v.len() as u8], v.as_bytes()].concat();
    let u16 = |v: u8| vec![0xa1, v];
    let map = |pairs: &[(&str, Vec<u8>)]| {
        let mut m = vec![0xe0 | pairs.len() as u8];
        for (k, v) in pairs {
            m.extend(s(k));
            m.extend(v);
        }
        m
    };
    // One tree node; both branches point at the start of the data section (node count + 16)
    let mut db = vec![0, 0, 17, 0, 0, 17];
    db.extend([0; 16]);
    db.extend(map(&[("country_code", s("US")), ("as_name", s("Quad9")), ("as_domain", s("quad9.net"))]));
    db.extend(b"\xab\xcd\xefMaxMind.com");
    db.extend(map(&[
        ("binary_format_major_version", u16(2)),
        ("binary_format_minor_version", u16(0)),
        ("build_epoch", vec![0x01, 0x02, 1]),
        ("database_type", s("test")),
        ("description", map(&[])),
        ("ip_version", u16(6)),
        ("languages", vec![0x00, 0x04]),
        ("node_count", vec![0xc1, 1]),
        ("record_size", u16(24)),
    ]));
    db
}

#[tokio::test]
async fn ip_targets_carry_their_as_organisation() {
    let path = std::env::temp_dir().join(format!("mn-test-{}.mmdb", Uuid::new_v4()));
    std::fs::write(&path, quad9_mmdb()).unwrap();
    let app = TestApp::with_config_and_tokens(|c| c.geoip_mmdb_path = Some(path.to_string_lossy().into_owned())).await;
    // Loaded into memory at startup
    std::fs::remove_file(&path).unwrap();

    let quad9 = json!(["Quad9", "quad9.net"]);
    let none = json!([null, null]);
    let org = |h: &serde_json::Value| json!([h["asName"], h["asDomain"]]);
    let cases = [("9.9.9.9", &quad9), ("2620:fe::fe", &quad9), ("192.168.1.1", &none), ("fd00::1", &none), ("dns.quad9.net", &none)];
    for (host, expected) in cases {
        let created = app.post("/api/v1/latency/hosts", json!({ "host": host })).await;
        assert_eq!(created.status, StatusCode::CREATED, "{}", created.text());
        let created = created.json();
        assert_eq!(org(&created), *expected, "created {host}");
        let detail = app.get(&format!("/api/v1/latency/hosts/{}", created["id"].as_str().unwrap())).await.ok();
        assert_eq!(org(&detail["host"]), *expected, "detail {host}");
    }
    let hosts = app.get("/api/v1/latency/hosts").await.ok();
    let dashboard = app.get("/api/v1/dashboard").await.ok();
    for (name, list) in [("hosts", &hosts), ("dashboard", &dashboard["latency"])] {
        for (host, expected) in cases {
            let h = list.as_array().unwrap().iter().find(|h| h["host"] == host).unwrap();
            assert_eq!(org(h), *expected, "{name} {host}");
        }
    }
}
