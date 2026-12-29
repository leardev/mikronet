//! Network alerts end to end against the database: readings → issues → alert notifications.

use std::collections::HashMap;

use axum::http::StatusCode;
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use mikrotik_network::api::devices::load_device;
use mikrotik_network::models::Device;
use mikrotik_network::polling::insights::{Area, Insights, Port};
use mikrotik_network::polling::types::{CiSet, PolledArpEntry};
use mikrotik_network::services::insights::{apply_link_speed, persist};
use mikrotik_network::services::network_alerts::rogue_dhcp::{DhcpAlert, parse_unknown_servers};
use mikrotik_network::services::network_alerts::{ip_conflict, upload};
use mikrotik_network::services::problems::reconcile;

use crate::common::{NewClient, TestApp, Traffic, client, device, traffic};

/// A rule on a channel without settings: every match is recorded as a (failed) notification.
async fn rule(app: &TestApp, event_type: &str) {
    let r = app.post("/api/v1/alerts/rules", json!({ "name": event_type, "eventType": event_type, "channel": "Webhook", "cooldownMinutes": 0 })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
}

/// Messages of the recorded notifications of one event type.
async fn alerts(app: &TestApp, event_type: &str) -> Vec<String> {
    app.ctx.alerts.process_queue().await.unwrap();
    sqlx::query_scalar(r#"SELECT "Message" FROM "AlertNotifications" WHERE "EventType" = $1 ORDER BY "Id""#)
        .bind(event_type)
        .fetch_all(&app.db)
        .await
        .unwrap()
}

async fn issues(app: &TestApp, id: Uuid) -> Vec<Value> {
    app.get(&format!("/api/v1/devices/{id}/issues")).await.ok().as_array().unwrap().clone()
}

async fn router(app: &TestApp) -> Device {
    let id = device(app, "gw").await;
    load_device(&app.ctx, id).await.unwrap().unwrap()
}

fn ether(name: &str, rate: &str, fcs: i64) -> Port {
    Port { name: name.into(), kind: "ether".into(), running: true, rate: Some(rate.into()), fcs_errors: Some(fcs), link_downs: Some(0), ..Default::default() }
}

fn with_ports(ports: Vec<Port>) -> Insights {
    Insights { ports: Some(Area::Ok(ports)), ..Default::default() }
}

/// Makes the device's port samples two hours older. Not with an UPDATE: a hypertable can't move a row to
/// another day's chunk, which failed in the first hours after midnight UTC.
async fn age_port_samples(app: &TestApp, d: &Device) {
    app.sql(&format!(
        r#"WITH aged AS (DELETE FROM "DevicePortSamples" WHERE "DeviceId" = '{}' RETURNING *)
           INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","FcsErrors","LinkDowns","LinkMbps")
           SELECT "DeviceId", "Port", "Timestamp" - interval '2 hours', "FcsErrors", "LinkDowns", "LinkMbps" FROM aged"#,
        d.id
    ))
    .await;
}

#[tokio::test]
async fn rising_fcs_errors_raise_interface_errors_and_recover() {
    let app = TestApp::new().await;
    rule(&app, "InterfaceErrors").await;
    let d = router(&app).await;
    // Half an hour ago the counter was 0; now it is 2000: critical (default 1000 per hour)
    app.sql(&format!(
        r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","FcsErrors","LinkDowns") VALUES ('{}','ether1',now() - interval '30 minutes',0,0)"#,
        d.id
    ))
    .await;
    for _ in 0..2 {
        persist(&app.ctx, &d, None, &with_ports(vec![ether("ether1", "1Gbps", 2000)])).await;
    }
    let sent = alerts(&app, "InterfaceErrors").await;
    assert_eq!(sent, ["gw: ether1 2000 errors in the last hour"]);
    assert!(issues(&app, d.id).await.iter().any(|i| i["area"] == "port_errors" && i["severity"] == "critical"));

    // A counter reset (the device rebooted) is not counted as new errors, and the old ones age out
    age_port_samples(&app, &d).await;
    for _ in 0..3 {
        persist(&app.ctx, &d, None, &with_ports(vec![ether("ether1", "1Gbps", 0)])).await;
    }
    let sent = alerts(&app, "InterfaceErrors").await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1], "gw: ether1 errors back to normal");
}

#[tokio::test]
async fn a_port_going_down_often_raises_link_flap_and_recovers() {
    let app = TestApp::new().await;
    rule(&app, "LinkFlap").await;
    let d = router(&app).await;
    let flapped = || with_ports(vec![Port { link_downs: Some(4), ..ether("ether1", "1Gbps", 0) }]);
    // Half an hour ago the port had never gone down; now 4 times: a warning (default from 3 an hour)
    app.sql(&format!(
        r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","FcsErrors","LinkDowns") VALUES ('{}','ether1',now() - interval '30 minutes',0,0)"#,
        d.id
    ))
    .await;
    for _ in 0..2 {
        persist(&app.ctx, &d, None, &flapped()).await;
    }
    assert_eq!(alerts(&app, "LinkFlap").await, ["gw: ether1 link went down 4× in the last hour"]);
    assert!(issues(&app, d.id).await.iter().any(|i| i["area"] == "link_flap" && i["severity"] == "warning"));

    // An hour later without new flaps: stable again (two readings)
    age_port_samples(&app, &d).await;
    for _ in 0..3 {
        persist(&app.ctx, &d, None, &flapped()).await;
    }
    let sent = alerts(&app, "LinkFlap").await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1], "gw: ether1 link stable again");
    assert!(issues(&app, d.id).await.iter().all(|i| i["area"] != "link_flap"));
}

#[tokio::test]
async fn a_port_below_its_usual_speed_for_15_minutes_raises_link_speed_drop() {
    let app = TestApp::new().await;
    rule(&app, "LinkSpeedDrop").await;
    rule(&app, "LinkFlap").await;
    let d = router(&app).await;
    // Two hours at 1 Gbps
    app.sql(&format!(
        r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","LinkMbps","FcsErrors","LinkDowns")
           SELECT '{}', 'ether2', now() - make_interval(mins => m), 1000, 0, 0 FROM generate_series(5, 125) m"#,
        d.id
    ))
    .await;
    for _ in 0..2 {
        persist(&app.ctx, &d, None, &with_ports(vec![ether("ether2", "100Mbps", 0)])).await;
    }
    assert!(alerts(&app, "LinkSpeedDrop").await.is_empty(), "not slower for 15 minutes yet");
    app.ctx.ext.polling.network_alerts.usual_speeds.backdate_holds(d.id, Duration::minutes(15));
    persist(&app.ctx, &d, None, &with_ports(vec![ether("ether2", "100Mbps", 0)])).await;
    assert_eq!(alerts(&app, "LinkSpeedDrop").await, ["gw: ether2 runs at 100 Mbps instead of 1 Gbps"]);
    assert!(alerts(&app, "LinkFlap").await.is_empty(), "a slower link is not a flapping one");
    let speed = issues(&app, d.id).await.into_iter().find(|i| i["area"] == "link_speed").expect("issue");
    assert_eq!(speed["tab"], "ports");
    // The Ports tab shows it on the port the issue links to
    let ports = app.get(&format!("/api/v1/devices/{}/ports", d.id)).await.ok();
    let port = ports["ports"].as_array().unwrap().iter().find(|p| p["name"] == "ether2").expect("port");
    assert_eq!(port["state"], "warning", "{port}");
    // The reading itself is stored for the usual speed
    let stored: Option<i32> = sqlx::query_scalar(r#"SELECT "LinkMbps" FROM "DevicePortSamples" WHERE "DeviceId" = $1 ORDER BY "Timestamp" DESC LIMIT 1"#)
        .bind(d.id)
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(stored, Some(100));
}

#[tokio::test]
async fn an_unknown_dhcp_server_is_critical_at_once_and_recovers() {
    let app = TestApp::new().await;
    rule(&app, "RogueDhcp").await;
    let d = router(&app).await;
    let seen = Insights {
        dhcp_alerts: Some(Area::Ok(vec![DhcpAlert {
            interface: "bridge".into(),
            disabled: false,
            unknown_servers: parse_unknown_servers("6C:3B:6B:00:00:01,192.168.88.2"),
        }])),
        ..Default::default()
    };
    persist(&app.ctx, &d, None, &seen).await;
    let sent = alerts(&app, "RogueDhcp").await;
    assert_eq!(sent, ["gw: Unknown DHCP server on bridge: 6C:3B:6B:00:00:01 (Mikrotik) at 192.168.88.2"]);
    let issue = issues(&app, d.id).await.into_iter().find(|i| i["area"] == "dhcp").expect("issue");
    assert_eq!(issue["severity"], "critical");
    assert_eq!(issue["tab"], "overview");

    let gone = Insights { dhcp_alerts: Some(Area::Ok(vec![])), ..Default::default() };
    persist(&app.ctx, &d, None, &gone).await;
    assert_eq!(alerts(&app, "RogueDhcp").await.len(), 1, "recovery waits for a second reading");
    persist(&app.ctx, &d, None, &gone).await;
    let sent = alerts(&app, "RogueDhcp").await;
    assert_eq!(sent.len(), 2);
    assert!(sent[1].ends_with("no longer seen"), "{sent:?}");
    assert!(issues(&app, d.id).await.iter().all(|i| i["area"] != "dhcp"));

    // A router without the menu (older RouterOS) changes nothing
    let missing = Insights { dhcp_alerts: Some(Area::Unavailable("no such command".into())), ..Default::default() };
    persist(&app.ctx, &d, None, &missing).await;
    assert_eq!(alerts(&app, "RogueDhcp").await.len(), 2);
}

fn arp(mac: &str, ip: &str) -> PolledArpEntry {
    let mut all = CiSet::new();
    all.insert(ip);
    PolledArpEntry {
        mac_address: mac.into(),
        ip_address: Some(ip.into()),
        ipv6_addresses: None,
        interface: Some("bridge".into()),
        hostname: None,
        is_complete: true,
        all_ipv4_addresses: all,
        link_local_ipv6: None,
    }
}

#[tokio::test]
async fn an_address_switching_between_two_macs_raises_duplicate_ip() {
    let app = TestApp::new().await;
    rule(&app, "DuplicateIp").await;
    let d = router(&app).await;
    client(&app, NewClient { display_name: Some("NAS"), ..NewClient::new("AA:AA:AA:AA:AA:01") }).await;
    app.ctx.clients.invalidate();
    let (a, b, ip) = ("AA:AA:AA:AA:AA:01", "AA:AA:AA:AA:AA:02", "192.168.1.20");
    let start = Utc::now();
    // A → B (moved: fine) → A (back: conflict, pending) → A (second reading: issue and alert)
    for (i, mac) in [a, b, a, a].iter().enumerate() {
        ip_conflict::evaluate(&app.ctx, &d, &[arp(mac, ip)], start + Duration::seconds(40 * i as i64)).await;
        if i == 2 {
            assert!(alerts(&app, "DuplicateIp").await.is_empty(), "debounced");
        }
    }
    let sent = alerts(&app, "DuplicateIp").await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("gw: 192.168.1.20 is used by 2 devices: "), "{sent:?}");
    assert!(sent[0].contains("AA:AA:AA:AA:AA:02"), "{sent:?}");
    let issue = issues(&app, d.id).await.into_iter().find(|i| i["area"] == "ip_conflict").expect("issue");
    assert_eq!(issue["severity"], "warning");
    assert_eq!(issue["tab"], "overview");

    // Read every 40 s with one MAC: once the window has passed, it recovers (two readings)
    for i in 4..22 {
        ip_conflict::evaluate(&app.ctx, &d, &[arp(a, ip)], start + Duration::seconds(40 * i)).await;
    }
    let sent = alerts(&app, "DuplicateIp").await;
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1], "gw: 192.168.1.20 is used by one device again");
}

#[tokio::test]
async fn a_shared_address_raises_no_duplicate_ip() {
    let app = TestApp::new().await;
    rule(&app, "DuplicateIp").await;
    let d = router(&app).await;
    let (a, b) = ("AA:AA:AA:AA:AA:01", "AA:AA:AA:AA:AA:02");
    let start = Utc::now();
    let swap = async |from: i64, ip: &str| {
        for i in from..from + 4 {
            ip_conflict::evaluate(&app.ctx, &d, &[arp(if i % 2 == 0 { a } else { b }, ip)], start + Duration::seconds(40 * i)).await;
        }
    };
    let list = async |name: &str, ip: &str| assert_eq!(app.post("/api/v1/shared-addresses", json!({ "name": name, "addresses": [ip] })).await.status, StatusCode::CREATED);
    list("VIP", "192.168.1.20").await;
    swap(0, "192.168.1.20").await;
    assert!(alerts(&app, "DuplicateIp").await.is_empty());
    assert!(issues(&app, d.id).await.is_empty());

    // Listed only after the alert, while the address goes on moving: the issue is closed and says why
    swap(4, "192.168.1.30").await;
    assert_eq!(alerts(&app, "DuplicateIp").await.len(), 1);
    list("Second VIP", "192.168.1.30").await;
    swap(8, "192.168.1.30").await;
    let sent = alerts(&app, "DuplicateIp").await;
    assert_eq!(sent[1..], ["gw: 192.168.1.30 is listed as a shared address"]);
    assert!(issues(&app, d.id).await.is_empty());
}

#[tokio::test]
async fn a_client_uploading_far_more_than_usual_raises_upload_anomaly() {
    let app = TestApp::new().await;
    rule(&app, "UploadAnomaly").await;
    let d = device(&app, "gw").await;
    let (heavy, new, quiet) = ("AA:AA:AA:AA:AA:01", "AA:AA:AA:AA:AA:02", "AA:AA:AA:AA:AA:03");
    client(&app, NewClient { display_name: Some("Camera"), ..NewClient::new(heavy) }).await;
    app.ctx.clients.invalidate();
    // Two days of about 10 MB an hour for the heavy and the quiet client; nothing known about the new one
    for mac in [heavy, quiet] {
        app.sql(&format!(
            r#"INSERT INTO "ClientUploadHours" ("MacAddress","Hour","TxBytes")
               SELECT '{mac}', date_trunc('hour', now()) - make_interval(hours => h), 10485760 FROM generate_series(3, 50) h"#
        ))
        .await;
    }
    let gb = 1024 * upload::MB;
    for (mac, bytes) in [(heavy, 2 * gb), (new, 2 * gb), (quiet, 50 * upload::MB)] {
        traffic(&app, Traffic { source_mac: Some(mac), minutes_ago: 20, ..Traffic::new(d, "HTTPS", bytes, 1000) }).await;
    }

    let mut alerted = HashMap::new();
    let now = Utc::now();
    assert_eq!(upload::check(&app.ctx, now, &mut alerted).await.unwrap(), 1);
    let sent = alerts(&app, "UploadAnomaly").await;
    assert_eq!(sent, ["AA:AA:AA:AA:AA:01 (Camera) uploaded 2 GB in the last hour, 205× its usual 10 MB per hour"]);
    // Once per hour of unusual upload
    assert_eq!(upload::check(&app.ctx, now + Duration::minutes(10), &mut alerted).await.unwrap(), 0);

    // The hourly totals were rolled up from the traffic rows
    let rolled: i64 = sqlx::query_scalar(r#"SELECT count(*) FROM "ClientUploadHours" WHERE "MacAddress" = $1"#).bind(new).fetch_one(&app.db).await.unwrap();
    assert!(rolled >= 1);
    // Purging all data clears them too
    app.post_empty("/api/v1/settings/purge/all").await.ok();
    assert_eq!(app.count("ClientUploadHours").await, 0);
}

#[tokio::test]
async fn what_visitors_of_a_public_service_download_is_no_unusual_upload() {
    let app = TestApp::new().await;
    rule(&app, "UploadAnomaly").await;
    let d = device(&app, "gw").await;
    let mac = |i: usize| format!("AA:AA:AA:AA:AA:0{i}");
    // Two gigabytes in the last hour: address, port, application and whether a visitor opened the connection
    let spikes = [
        ("10.9.0.1", 443, "HTTPS", true),
        ("2001:db8:9::1", 443, "HTTPS", true),
        // The small visitors of the marked service, added up
        ("10.9.0.1", 443, "Other connections", true),
        // Taken out through a forward nobody marked, from the marked server's other port, and sent by the server itself
        ("10.9.0.3", 443, "HTTPS", true),
        ("10.9.0.1", 8443, "HTTPS", true),
        ("10.9.0.1", 443, "HTTPS", false),
        // Added up, so nobody knows which service that isn't marked
        ("10.9.0.1", 0, "Other connections", true),
    ];
    for (i, (ip, port, application, inbound)) in spikes.into_iter().enumerate() {
        app.sql(&format!(
            r#"INSERT INTO "ClientUploadHours" ("MacAddress","Hour","TxBytes")
               SELECT '{}', date_trunc('hour', now()) - make_interval(hours => h), 10485760 FROM generate_series(3, 50) h"#,
            mac(i)
        ))
        .await;
        let of = Traffic { source_mac: Some(&mac(i)), source_ip: Some(ip), port: Some(port), minutes_ago: 20, ..Traffic::new(d, application, 2048 * upload::MB, 1000) };
        traffic(&app, of).await;
        app.sql(&format!(r#"UPDATE "TrafficEntries" SET "IsInbound" = {inbound} WHERE "SourceMac" = '{}'"#, mac(i))).await;
    }
    for ip in ["10.9.0.1", "2001:db8:9::1"] {
        app.put("/api/v1/ids/services/public", json!({ "client": ip, "protocol": "TCP", "port": 443, "public": true })).await.ok();
    }
    assert_eq!(upload::check(&app.ctx, Utc::now(), &mut HashMap::new()).await.unwrap(), 4);
    let mut sent: Vec<String> = alerts(&app, "UploadAnomaly").await.iter().map(|m| m[..17].to_string()).collect();
    sent.sort();
    assert_eq!(sent, [mac(3), mac(4), mac(5), mac(6)]);
    let hours: Vec<String> =
        sqlx::query_scalar(r#"SELECT DISTINCT "MacAddress" FROM "ClientUploadHours" WHERE "TxBytes" > 1e9 ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(hours, [mac(3), mac(4), mac(5), mac(6)], "nor does it count as usual");
}

#[tokio::test]
async fn upload_rules_without_a_threshold_start_at_1000_mb() {
    let app = TestApp::new().await;
    rule(&app, "UploadAnomaly").await;
    let d = device(&app, "gw").await;
    app.ctx.alerts.enqueue("UploadAnomaly", "small", Some(format!("{d}:upload:A")), None, None, Some(500.0));
    app.ctx.alerts.enqueue("UploadAnomaly", "big", Some(format!("{d}:upload:B")), None, None, Some(1500.0));
    assert_eq!(alerts(&app, "UploadAnomaly").await, ["big"]);
}

#[tokio::test]
async fn rules_accept_the_network_alert_types() {
    let app = TestApp::new().await;
    for t in ["InterfaceErrors", "LinkFlap", "DuplicateIp", "RogueDhcp", "UploadAnomaly", "LinkSpeedDrop"] {
        rule(&app, t).await;
    }
    let r = app.get("/api/v1/alerts/rules").await.ok();
    assert_eq!(r.as_array().unwrap().len(), 6);
}

#[tokio::test]
async fn network_issues_found_during_maintenance_alert_after_the_window() {
    let app = TestApp::new().await;
    rule(&app, "DuplicateIp").await;
    rule(&app, "RogueDhcp").await;
    let d = router(&app).await;
    let w = app
        .post("/api/v1/maintenance", json!({ "name": "Rewire", "startsAt": Utc::now() - Duration::minutes(5), "endsAt": Utc::now() + Duration::hours(1), "deviceIds": [d.id] }))
        .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.text());
    let seen = Insights {
        dhcp_alerts: Some(Area::Ok(vec![DhcpAlert { interface: "bridge".into(), disabled: false, unknown_servers: parse_unknown_servers("6C:3B:6B:00:00:01") }])),
        ..Default::default()
    };
    persist(&app.ctx, &d, None, &seen).await;
    // Two MACs for one address in the same reading: a conflict at once, an issue after two evaluations
    let start = Utc::now();
    for i in 0..2 {
        ip_conflict::evaluate(&app.ctx, &d, &[arp("AA:AA:AA:AA:AA:01", "192.168.1.20"), arp("AA:AA:AA:AA:AA:02", "192.168.1.20")], start + Duration::seconds(40 * i)).await;
    }
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert!(alerts(&app, "DuplicateIp").await.is_empty() && alerts(&app, "RogueDhcp").await.is_empty(), "held during maintenance");
    let open = app.get("/api/v1/incidents").await.ok()["items"].as_array().unwrap().clone();
    assert_eq!(open.len(), 2, "{open:?}");
    assert!(open.iter().all(|p| p["inMaintenance"] == true), "{open:?}");

    let id = w.json()["id"].as_str().unwrap().to_string();
    app.post_empty(&format!("/api/v1/maintenance/{id}/end")).await.ok();
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(alerts(&app, "DuplicateIp").await.len(), 1);
    assert_eq!(alerts(&app, "RogueDhcp").await.len(), 1);
}

#[tokio::test]
async fn upload_hours_follow_the_traffic_retention_and_module() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "ClientUploadHours" ("MacAddress","Hour","TxBytes")
           SELECT 'AA:AA:AA:AA:AA:01', date_trunc('hour', now()) - make_interval(hours => h), 1 FROM generate_series(0, 200) h"#,
    )
    .await;
    // Traffic kept 2 days: the baseline doesn't outlive it
    upload::prune(&app.db, 2, Utc::now()).await.unwrap();
    let oldest: Option<chrono::DateTime<Utc>> = sqlx::query_scalar(r#"SELECT min("Hour") FROM "ClientUploadHours""#).fetch_one(&app.db).await.unwrap();
    assert!(oldest.unwrap() >= Utc::now() - Duration::days(2));
    // A longer traffic retention still keeps no more than a week and a day
    upload::prune(&app.db, 30, Utc::now()).await.unwrap();
    assert!(app.count("ClientUploadHours").await > 0);

    // Switching the traffic module off deletes the baseline; without it, the check doesn't run
    let r = app.put("/api/v1/modules", json!({ "modules": { "traffic": false } })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    assert_eq!(app.count("ClientUploadHours").await, 0);
}

#[tokio::test]
async fn the_upload_check_is_skipped_while_the_traffic_module_is_off() {
    let app = TestApp::new().await;
    rule(&app, "UploadAnomaly").await;
    let d = device(&app, "gw").await;
    let mac = "AA:AA:AA:AA:AA:01";
    app.sql(&format!(
        r#"INSERT INTO "ClientUploadHours" ("MacAddress","Hour","TxBytes")
           SELECT '{mac}', date_trunc('hour', now()) - make_interval(hours => h), 10485760 FROM generate_series(3, 50) h"#
    ))
    .await;
    traffic(&app, Traffic { source_mac: Some(mac), minutes_ago: 20, ..Traffic::new(d, "HTTPS", 2 * 1024 * upload::MB, 1000) }).await;

    let r = app.put("/api/v1/modules", json!({ "modules": { "traffic": false } })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let mut alerted = HashMap::new();
    assert_eq!(upload::check_if_enabled(&app.ctx, Utc::now(), &mut alerted).await.unwrap(), None);
    assert_eq!(app.count("ClientUploadHours").await, 0, "nothing rolled up");
    assert!(alerts(&app, "UploadAnomaly").await.is_empty());

    // On again: the same pass runs (no baseline yet, so it judges nobody)
    app.put("/api/v1/modules", json!({ "modules": { "traffic": true } })).await.ok();
    assert_eq!(upload::check_if_enabled(&app.ctx, Utc::now(), &mut alerted).await.unwrap(), Some(0));
    assert!(app.count("ClientUploadHours").await > 0);
}

#[tokio::test]
async fn a_failed_usual_speed_read_leaves_issues_and_holds_alone() {
    let app = TestApp::new().await;
    rule(&app, "LinkSpeedDrop").await;
    let d = router(&app).await;
    app.sql(&format!(
        r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","LinkMbps","FcsErrors","LinkDowns")
           SELECT '{}', p, now() - make_interval(mins => m), 1000, 0, 0 FROM generate_series(5, 125) m, unnest(ARRAY['ether2','ether3']) p"#,
        d.id
    ))
    .await;
    let slow2 = || with_ports(vec![ether("ether2", "100Mbps", 0)]);
    let both = || with_ports(vec![ether("ether2", "100Mbps", 0), ether("ether3", "100Mbps", 0)]);
    let holds = &app.ctx.ext.polling.network_alerts.usual_speeds;
    persist(&app.ctx, &d, None, &slow2()).await;
    holds.backdate_holds(d.id, Duration::minutes(15));
    persist(&app.ctx, &d, None, &slow2()).await;
    assert_eq!(alerts(&app, "LinkSpeedDrop").await.len(), 1, "ether2 is an open issue");
    // ether3's hold starts
    persist(&app.ctx, &d, None, &both()).await;

    // Two failed reads: no false recovery of ether2, and ether3's hold goes on
    let ports = [ether("ether2", "100Mbps", 0), ether("ether3", "100Mbps", 0)];
    for _ in 0..2 {
        apply_link_speed(&app.ctx, &d, &ports, Err(anyhow::anyhow!("decompression limit")), Utc::now()).await.unwrap();
    }
    assert_eq!(alerts(&app, "LinkSpeedDrop").await.len(), 1);
    assert!(issues(&app, d.id).await.iter().any(|i| i["area"] == "link_speed" && i["item"] == "ether2"));
    holds.backdate_holds(d.id, Duration::minutes(15));
    persist(&app.ctx, &d, None, &both()).await;
    let sent = alerts(&app, "LinkSpeedDrop").await;
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[1], "gw: ether3 runs at 100 Mbps instead of 1 Gbps");
}

#[tokio::test]
async fn an_open_duplicate_ip_survives_a_restart_until_the_tracker_has_watched_long_enough() {
    let app = TestApp::new().await;
    rule(&app, "DuplicateIp").await;
    let d = router(&app).await;
    // Raised before the restart: the new tracker has no history of it
    app.sql(&format!(
        r#"INSERT INTO "DeviceItemStates" ("DeviceId","Area","Item","Label","State","Since","Title","LastSeenAt")
           VALUES ('{}','ip_conflict','192.168.1.20','192.168.1.20','warning',now() - interval '1 hour','192.168.1.20 is used by 2 devices',now())"#,
        d.id
    ))
    .await;
    let start = Utc::now();
    for i in 0..3 {
        ip_conflict::evaluate(&app.ctx, &d, &[arp("AA:AA:AA:AA:AA:01", "192.168.1.20")], start + Duration::seconds(40 * i)).await;
    }
    assert!(alerts(&app, "DuplicateIp").await.is_empty(), "no false recovery right after the restart");
    assert!(issues(&app, d.id).await.iter().any(|i| i["area"] == "ip_conflict"));

    // One device alone for a whole window: now it recovers
    let later = start + Duration::seconds(ip_conflict::WINDOW_SECS + 40);
    for i in 0..2 {
        ip_conflict::evaluate(&app.ctx, &d, &[arp("AA:AA:AA:AA:AA:01", "192.168.1.20")], later + Duration::seconds(40 * i)).await;
    }
    assert_eq!(alerts(&app, "DuplicateIp").await, ["gw: 192.168.1.20 is used by one device again"]);
}

