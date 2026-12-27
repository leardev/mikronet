use crate::common::{NewClient, TestApp, Traffic, client, device, traffic};

fn lines(body: &str) -> Vec<&str> {
    body.split('\n').filter(|l| !l.trim().is_empty()).collect()
}

#[tokio::test]
async fn clients_csv_without_clients_is_header_only() {
    let app = TestApp::new().await;
    let r = app.get("/api/v1/export/clients/csv").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.content_type(), "text/csv");
    let disposition = r.headers["content-disposition"].to_str().unwrap();
    assert!(disposition.contains("filename=clients.csv"), "{disposition}");
    let text = r.text();
    let l = lines(&text);
    assert_eq!(l.len(), 1);
    assert!(l[0].contains("MacAddress"));
}

#[tokio::test]
async fn clients_csv_contains_the_clients() {
    let app = TestApp::new().await;
    client(&app, NewClient { ip: Some("192.168.1.10"), hostname: Some("laptop"), ..NewClient::new("AA:BB:CC:DD:EE:01") }).await;
    let text = app.get("/api/v1/export/clients/csv").await.text();
    let l = lines(&text);
    assert_eq!(l.len(), 2);
    assert!(l[1].contains("AA:BB:CC:DD:EE:01") && l[1].contains("laptop"), "{}", l[1]);
}

#[tokio::test]
async fn clients_csv_quotes_fields_with_commas() {
    let app = TestApp::new().await;
    client(&app, NewClient { hostname: Some("device,with,commas"), ..NewClient::new("AA:BB:CC:DD:EE:01") }).await;
    assert!(app.get("/api/v1/export/clients/csv").await.text().contains("\"device,with,commas\""));
}

#[tokio::test]
async fn clients_json_is_an_array() {
    let app = TestApp::new().await;
    client(&app, NewClient::new("AA:BB:CC:DD:EE:01")).await;
    assert_eq!(app.get("/api/v1/export/clients/json").await.ok().as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn traffic_csv_respects_the_hours_filter() {
    let app = TestApp::new().await;
    let router = device(&app, "R1").await;
    traffic(&app, Traffic { minutes_ago: 0, source_ip: Some("10.0.0.1"), destination_ip: Some("1.1.1.1"), ..Traffic::new(router, "HTTP", 100, 200) }).await;
    traffic(&app, Traffic { minutes_ago: 48 * 60, source_ip: Some("10.0.0.1"), destination_ip: Some("8.8.8.8"), ..Traffic::new(router, "DNS", 50, 60) })
        .await;
    let text = app.get("/api/v1/export/traffic/csv?hours=24").await.text();
    let l = lines(&text);
    assert_eq!(l.len(), 2, "{text}");
    assert!(l[1].contains("HTTP"));
}

#[tokio::test]
async fn traffic_exports_spell_out_an_unknown_country() {
    let app = TestApp::new().await;
    let router = device(&app, "R1").await;
    traffic(&app, Traffic::new(router, "Other connections", 100, 200)).await;
    app.sql(r#"UPDATE "TrafficEntries" SET "DestinationCountry" = '??'"#).await;
    let text = app.get("/api/v1/export/traffic/csv?hours=24").await.text();
    assert!(lines(&text)[1].ends_with(",unknown,100,200,"), "{text}");
    assert_eq!(app.get("/api/v1/export/traffic/json?hours=24").await.ok()[0]["destinationCountry"], "unknown");
}

#[tokio::test]
async fn traffic_exports_say_who_connected() {
    let app = TestApp::new().await;
    let router = device(&app, "R1").await;
    for (name, inbound) in [("In", "true"), ("Old", "NULL"), ("Out", "false")] {
        traffic(&app, Traffic::new(router, name, 100, 200)).await;
        app.sql(&format!(r#"UPDATE "TrafficEntries" SET "IsInbound" = {inbound} WHERE "Application" = '{name}'"#)).await;
    }
    let text = app.get("/api/v1/export/traffic/csv?hours=24").await.text();
    let l = lines(&text);
    assert!(l[0].ends_with(",Direction"), "{text}");
    let json = app.get("/api/v1/export/traffic/json?hours=24").await.ok();
    for (name, csv, direction) in [("In", ",inbound", Some("inbound")), ("Old", ",200,", None), ("Out", ",outbound", Some("outbound"))] {
        assert!(l.iter().any(|l| l.contains(&format!(",{name},")) && l.ends_with(csv)), "{name}: {text}");
        let row = json.as_array().unwrap().iter().find(|r| r["application"] == name).unwrap();
        assert_eq!(row["direction"].as_str(), direction, "{name}");
    }
}

#[tokio::test]
async fn latency_csv_contains_the_measurements() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
           VALUES ('a1000000-0000-0000-0000-000000000001',now(),5.5,false)"#,
    )
    .await;
    let text = app.get("/api/v1/export/latency/csv?hours=24").await.text();
    assert!(text.contains("Google") && text.contains("5.5"), "{text}");
}

#[tokio::test]
async fn audit_csv_contains_the_entries() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "AuditLogEntries" ("Username","Action","EntityType","EntityId","IpAddress","Timestamp")
           VALUES ('admin','Create','Device','abc','127.0.0.1',now())"#,
    )
    .await;
    let r = app.get("/api/v1/export/audit/csv?days=30").await;
    assert!(r.headers["content-disposition"].to_str().unwrap().contains("filename=audit.csv"));
    let text = r.text();
    for s in ["admin", "Create", "Device"] {
        assert!(text.contains(s), "{s} missing: {text}");
    }
}
