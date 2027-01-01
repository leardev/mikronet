use std::sync::Arc;

use axum::http::StatusCode;
use mikrotik_network::services::watchdog;
use parking_lot::Mutex;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::TestApp;

async fn create(app: &TestApp, body: Value) -> crate::common::Resp {
    app.post("/api/v1/watchdog/targets", body).await
}

async fn created(app: &TestApp, body: Value) -> Value {
    let r = create(app, body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    r.json()
}

struct Target<'a> {
    label: &'a str,
    hostname: &'a str,
    check_type: &'a str,
    enabled: bool,
    last_value: Option<&'a str>,
    last_checked: bool,
    last_success: bool,
}

fn target<'a>(label: &'a str, hostname: &'a str, check_type: &'a str) -> Target<'a> {
    Target { label, hostname, check_type, enabled: true, last_value: None, last_checked: false, last_success: false }
}

async fn insert(app: &TestApp, t: Target<'_>) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "WatchdogTargets" ("Id","Label","Hostname","CheckType","CheckIntervalSeconds","Enabled","SortOrder","LatencyWindowMinutes",
               "LatencyChangePercent","LastValue","LastSuccess","LastCheckedAt")
           VALUES ($1,$2,$3,$4,300,$5,0,60,50,$6,$7,CASE WHEN $8 THEN now() END)"#,
    )
    .bind(id)
    .bind(t.label)
    .bind(t.hostname)
    .bind(t.check_type)
    .bind(t.enabled)
    .bind(t.last_value)
    .bind(t.last_success)
    .bind(t.last_checked)
    .execute(&app.db)
    .await
    .unwrap();
    id
}

async fn event(app: &TestApp, target: Uuid, minutes_ago: i32, kind: &str, message: &str) {
    sqlx::query(
        r#"INSERT INTO "WatchdogEvents" ("WatchdogTargetId","Timestamp","CheckType","Kind","Message")
           VALUES ($1, now() - make_interval(mins => $2), 'Dns', $3, $4)"#,
    )
    .bind(target)
    .bind(minutes_ago)
    .bind(kind)
    .bind(message)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn targets_start_empty() {
    let app = TestApp::new().await;
    assert!(app.get("/api/v1/watchdog/targets").await.ok().as_array().unwrap().is_empty());
}

#[tokio::test]
async fn create_target_returns_created() {
    let app = TestApp::new().await;
    let t = created(&app, json!({ "label": "Home", "hostname": "home.example.com", "checkType": "dns", "checkIntervalSeconds": 300, "sortOrder": 1 })).await;
    assert_eq!(t["label"], "Home");
    assert_eq!(t["hostname"], "home.example.com");
    assert_eq!(t["checkType"], "Dns");
    assert_eq!(t["checkIntervalSeconds"], 300);
    assert_eq!(t["enabled"], true);
}

#[tokio::test]
async fn create_rejects_invalid_check_type_and_missing_hostname() {
    let app = TestApp::new().await;
    assert_eq!(create(&app, json!({ "label": "Bad", "hostname": "example.com", "checkType": "Smoke" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(create(&app, json!({ "label": "Bad", "hostname": "  ", "checkType": "Dns" })).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn labels_and_hostnames_have_a_maximum_length() {
    let app = TestApp::new().await;
    let id = created(&app, json!({ "label": "L".repeat(200), "hostname": "h".repeat(253), "checkType": "Dns" })).await["id"].as_str().unwrap().to_string();
    for (field, value) in [("label", "L".repeat(201)), ("hostname", "h".repeat(254))] {
        let mut body = json!({ "label": "Site", "hostname": "example.com", "checkType": "Dns" });
        body[field] = json!(value);
        assert_eq!(create(&app, body).await.status, StatusCode::BAD_REQUEST, "{field}");
        assert_eq!(app.put(&format!("/api/v1/watchdog/targets/{id}"), json!({ field: value })).await.status, StatusCode::BAD_REQUEST, "{field}");
    }
}

#[tokio::test]
async fn create_normalizes_the_dns_server() {
    let app = TestApp::new().await;
    let cases = [
        ("a.example.com", "1.1.1.1", json!("1.1.1.1")),
        ("b.example.com", " 8.8.8.8:5353 ", json!("8.8.8.8:5353")),
        ("c.example.com", "2606:4700:4700::1111", json!("2606:4700:4700::1111")),
        ("d.example.com", "", Value::Null),
    ];
    for (host, input, expected) in cases {
        let t = created(&app, json!({ "label": "Home", "hostname": host, "checkType": "Dns", "dnsServer": input })).await;
        assert_eq!(t["dnsServer"], expected, "{input:?}");
    }
    let bad = create(&app, json!({ "label": "Home", "hostname": "e.example.com", "checkType": "Dns", "dnsServer": "not-an-ip" })).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn interval_below_the_minimum_is_clamped() {
    let app = TestApp::new().await;
    let t = created(&app, json!({ "label": "Fast", "hostname": "example.com", "checkType": "Ping", "checkIntervalSeconds": 1 })).await;
    assert_eq!(t["checkIntervalSeconds"], 10);
}

#[tokio::test]
async fn duplicate_host_and_type_is_a_conflict_other_types_are_fine() {
    let app = TestApp::new().await;
    created(&app, json!({ "label": "A", "hostname": "example.com", "checkType": "Dns" })).await;
    assert_eq!(create(&app, json!({ "label": "B", "hostname": "example.com", "checkType": "Dns" })).await.status, StatusCode::CONFLICT);
    created(&app, json!({ "label": "B", "hostname": "example.com", "checkType": "Ping" })).await;
}

#[tokio::test]
async fn changing_hostname_or_dns_server_resets_the_baseline() {
    let app = TestApp::new().await;
    for change in [json!({ "hostname": "new.example.com" }), json!({ "dnsServer": "9.9.9.9" })] {
        let id = insert(&app, Target { last_value: Some("A: 1.2.3.4"), last_checked: true, ..target("Home", &format!("{}.example.com", Uuid::new_v4().simple()), "Dns") }).await;
        let t = app.put(&format!("/api/v1/watchdog/targets/{id}"), change.clone()).await.ok();
        assert_eq!(t["lastValue"], Value::Null, "{change}");
        assert_eq!(t["lastCheckedAt"], Value::Null, "{change}");
        if let Some(host) = change.get("hostname") {
            assert_eq!(&t["hostname"], host);
        } else {
            assert_eq!(t["dnsServer"], "9.9.9.9");
        }
    }
}

#[tokio::test]
async fn update_unknown_target_is_not_found() {
    let app = TestApp::new().await;
    assert_eq!(app.put(&format!("/api/v1/watchdog/targets/{}", Uuid::new_v4()), json!({ "enabled": false })).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_removes_the_target() {
    let app = TestApp::new().await;
    let id = created(&app, json!({ "label": "Home", "hostname": "example.com", "checkType": "Dns" })).await["id"].clone();
    assert_eq!(app.delete(&format!("/api/v1/watchdog/targets/{}", id.as_str().unwrap())).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.count("WatchdogTargets").await, 0);
}

#[tokio::test]
async fn events_filter_by_target_and_time_range() {
    let app = TestApp::new().await;
    let a = insert(&app, target("A", "a.example.com", "Dns")).await;
    let b = insert(&app, target("B", "b.example.com", "Dns")).await;
    event(&app, a, 5, "DnsChanged", "recent").await;
    event(&app, a, 3 * 24 * 60, "DnsChanged", "old").await;
    event(&app, b, 5, "DnsChanged", "other target").await;
    let events = app.get(&format!("/api/v1/watchdog/events?hours=24&targetId={a}")).await.ok();
    let events = events.as_array().unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["message"], "recent");
    assert_eq!(events[0]["targetLabel"], "A");
}

#[tokio::test]
async fn overview_summarises_targets_and_changes() {
    let app = TestApp::new().await;
    let down = insert(&app, Target { last_checked: true, last_success: false, ..target("Down", "down.example.com", "Ping") }).await;
    insert(&app, Target { last_checked: true, last_success: true, ..target("Up", "up.example.com", "Ping") }).await;
    insert(&app, Target { enabled: false, ..target("Paused", "paused.example.com", "Dns") }).await;
    event(&app, down, 0, "Baseline", "baseline").await;
    event(&app, down, 0, "Unreachable", "down").await;
    let summary = app.get("/api/v1/watchdog").await.ok()["summary"].clone();
    assert_eq!(summary["totalTargets"], 3);
    assert_eq!(summary["enabledTargets"], 2);
    assert_eq!(summary["failingTargets"], 1);
    assert_eq!(summary["changesInRange"], 1, "baseline entries are not changes");
}

#[tokio::test]
async fn checks_in_range_ordered_by_time() {
    let app = TestApp::new().await;
    assert_eq!(app.get(&format!("/api/v1/watchdog/targets/{}/checks", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
    let id = insert(&app, target("A", "a.example.com", "Ping")).await;
    app.sql(&format!(
        r#"INSERT INTO "WatchdogChecks" ("WatchdogTargetId","Timestamp","Success","LatencyMs","Error") VALUES
           ('{id}', now() - interval '10 minutes', true, 20, NULL),
           ('{id}', now() - interval '5 minutes', true, 30, NULL),
           ('{id}', now() - interval '2 days', false, NULL, 'timeout')"#
    ))
    .await;
    let points = app.get(&format!("/api/v1/watchdog/targets/{id}/checks?hours=1")).await.ok();
    let latencies: Vec<f64> = points.as_array().unwrap().iter().map(|p| p["latencyMs"].as_f64().unwrap()).collect();
    assert_eq!(latencies, [20.0, 30.0]);
}

/// A DNS server whose one name has the address in `address`, or no answer while that is empty.
async fn dns_server(address: Arc<Mutex<&'static str>>) -> u16 {
    use hickory_proto::op::{Message, OpCode};
    use hickory_proto::rr::{RData, Record, RecordType};
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok((len, from)) = socket.recv_from(&mut buf).await {
            let query = Message::from_vec(&buf[..len]).unwrap();
            let mut answer = Message::response(query.metadata.id, OpCode::Query);
            let question = query.queries[0].clone();
            let ip = *address.lock();
            if ip.is_empty() {
                answer.metadata.response_code = hickory_proto::op::ResponseCode::ServFail;
            } else if question.query_type() == RecordType::A {
                answer.add_answer(Record::from_rdata(question.name().clone(), 60, RData::A(ip.parse::<std::net::Ipv4Addr>().unwrap().into())));
            }
            answer.add_query(question);
            socket.send_to(&answer.to_vec().unwrap(), from).await.unwrap();
        }
    });
    port
}

#[tokio::test]
async fn a_dns_target_reports_changes_outages_and_recoveries() {
    let app = TestApp::new().await;
    let address = Arc::new(Mutex::new("192.0.2.1"));
    let server = format!("127.0.0.1:{}", dns_server(address.clone()).await);
    let t = created(&app, json!({ "label": "Web", "hostname": "web.example", "checkType": "Dns", "dnsServer": server })).await;
    let id: Uuid = t["id"].as_str().unwrap().parse().unwrap();

    let mut kinds = vec![];
    for (now, expected) in [("192.0.2.1", "Baseline"), ("192.0.2.1", "Baseline"), ("192.0.2.2", "DnsChanged"), ("", "Unreachable"), ("192.0.2.2", "Recovered")] {
        *address.lock() = now;
        assert!(watchdog::run_single(&app.ctx, id).await.unwrap());
        kinds = sqlx::query_scalar::<_, String>(r#"SELECT "Kind" FROM "WatchdogEvents" ORDER BY "Timestamp""#).fetch_all(&app.db).await.unwrap();
        assert_eq!(kinds.last().unwrap(), expected, "{now}: {kinds:?}");
    }
    assert_eq!(kinds.len(), 4, "nothing new is no event: {kinds:?}");
    assert_eq!(app.count("WatchdogChecks").await, 5);
    let (value, up): (String, bool) = sqlx::query_as(r#"SELECT "LastValue","LastSuccess" FROM "WatchdogTargets""#).fetch_one(&app.db).await.unwrap();
    assert_eq!((value.as_str(), up), ("A: 192.0.2.2", true));
    assert!(!watchdog::run_single(&app.ctx, Uuid::new_v4()).await.unwrap());
}
