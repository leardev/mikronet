use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use mikrotik_network::api::devices::load_device;
use mikrotik_network::polling::health::HealthSensor;
use mikrotik_network::polling::insights::{Area, BgpSession, Insights, PoePort, Port, WireGuardPeer};
use mikrotik_network::services::insights::persist;

use crate::common::{TestApp, device};

fn router(name: &str) -> serde_json::Value {
    json!({ "name": name, "host": "127.0.0.9", "port": 1, "username": "u", "password": "p", "deviceType": "RouterOsRouter" })
}

#[tokio::test]
async fn create_validates_fields_and_tls_input() {
    let app = TestApp::new().await;
    let mut body = router("");
    let r = app.post("/api/v1/devices", body.clone()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["field"], "name");

    body["name"] = json!("ca router");
    body["useTls"] = json!(true);
    body["tlsVerifyMode"] = json!("Ca");
    let r = app.post("/api/v1/devices", body.clone()).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["field"], "tlsCaCertificate");

    body["port"] = json!(70000);
    body["tlsVerifyMode"] = json!("Pinned");
    let r = app.post("/api/v1/devices", body).await;
    assert_eq!(r.json()["field"], "port");
}

#[tokio::test]
async fn a_confirmed_fingerprint_is_pinned_by_the_user_and_kept_across_host_changes() {
    let app = TestApp::new().await;
    let fp = "AB:".repeat(31) + "AB";
    let mut body = router("pinned");
    body["useTls"] = json!(true);
    body["expectedFingerprint"] = json!(fp);
    let r = app.post("/api/v1/devices", body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let d = r.json();
    assert_eq!(d["tlsFingerprint"], "ab".repeat(32));
    assert_eq!(d["tlsPinnedBy"], "user");
    let id = d["id"].as_str().unwrap().to_string();

    // A new host keeps the pin (a different certificate there stops polling for review)
    let r = app.put(&format!("/api/v1/devices/{id}"), json!({ "host": "127.0.0.10", "password": "p" })).await.ok();
    assert_eq!(r["tlsFingerprint"], "ab".repeat(32));
    // Forget drops it
    let r = app.put(&format!("/api/v1/devices/{id}"), json!({ "forgetPin": true, "password": "p" })).await.ok();
    assert!(r["tlsFingerprint"].is_null());
    // Plain API: no TLS state left
    app.put(&format!("/api/v1/devices/{id}"), json!({ "expectedFingerprint": "cd".repeat(32) })).await.ok();
    let r = app.put(&format!("/api/v1/devices/{id}"), json!({ "useTls": false, "password": "p" })).await.ok();
    assert_eq!(r["useTls"], false);
    assert!(r["tlsFingerprint"].is_null());
}

#[tokio::test]
async fn the_stored_password_stays_with_the_saved_address_and_encryption() {
    let app = TestApp::new().await;
    // Anything that connects here would be sent the stored password
    let other = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other_port = other.local_addr().unwrap().port();
    let mut body = router("guarded");
    body["useTls"] = json!(true);
    body["expectedFingerprint"] = json!("ab".repeat(32));
    let id = app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().to_string();

    for change in [
        json!({ "host": "127.0.0.1", "port": other_port }),
        json!({ "port": other_port }),
        json!({ "useTls": false }),
        json!({ "forgetPin": true }),
        json!({ "host": "127.0.0.1", "expectedFingerprint": "cd".repeat(32) }),
    ] {
        let r = app.put(&format!("/api/v1/devices/{id}"), change.clone()).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")), "{change}");
    }
    // Refused updates change nothing; other settings still save without the password
    let d = app.put(&format!("/api/v1/devices/{id}"), json!({ "name": "renamed", "host": " 127.0.0.9 ", "port": 1, "useTls": true })).await.ok();
    assert_eq!((d["host"].as_str(), d["port"].as_i64(), d["tlsFingerprint"].as_str()), (Some("127.0.0.9"), Some(1), Some("ab".repeat(32).as_str())));

    let test = |host: &str, port: u16, tls: bool| json!({ "deviceId": id, "host": host, "port": port, "useTls": tls, "username": "u" });
    for body in [test("127.0.0.1", other_port, true), test("127.0.0.1", other_port, false), test("127.0.0.9", 1, false)] {
        let r = app.post("/api/v1/devices/test-connection", body.clone()).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")), "{body}");
    }
    assert!(tokio::time::timeout(std::time::Duration::from_millis(100), other.accept()).await.is_err(), "something connected");
    // The saved connection is tried with the stored password (nothing listens there)
    let r = app.post("/api/v1/devices/test-connection", test("127.0.0.9", 1, true)).await.ok();
    assert_eq!(r["error"]["code"], "connection_refused");
}

#[tokio::test]
async fn turning_encryption_on_keeps_the_stored_password() {
    let app = TestApp::new().await;
    let id = app.post("/api/v1/devices", router("plain")).await.json()["id"].as_str().unwrap().to_string();
    // API-SSL listens on another port of the same router
    let d = app.put(&format!("/api/v1/devices/{id}"), json!({ "useTls": true, "port": 8729 })).await.ok();
    assert_eq!((d["useTls"].as_bool(), d["port"].as_i64()), (Some(true), Some(8729)));
    // Any other port could lead to another machine behind the same address
    let mut body = router("forwarded");
    body["host"] = json!("127.0.0.13");
    let id = app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().to_string();
    let r = app.put(&format!("/api/v1/devices/{id}"), json!({ "useTls": true, "port": 2 })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")));
    let r = app.post("/api/v1/devices/test-connection", json!({ "deviceId": id, "host": "127.0.0.13", "port": 2, "useTls": true, "username": "u" })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")));
    // A device without a password has nothing to protect
    let mut body = router("open");
    body["host"] = json!("127.0.0.11");
    body["password"] = json!("");
    let id = app.post("/api/v1/devices", body).await.json()["id"].as_str().unwrap().to_string();
    assert_eq!(app.put(&format!("/api/v1/devices/{id}"), json!({ "host": "127.0.0.12" })).await.ok()["host"], "127.0.0.12");
}

#[tokio::test]
async fn trusting_a_presented_certificate() {
    let app = TestApp::new().await;
    let id = device(&app, "changed").await;
    let presented = "9a".repeat(32);
    sqlx::query(
        r#"UPDATE "Devices" SET "UseTls"=true,"TlsFingerprint"=$2,"TlsPresentedFingerprint"=$3,"Status"='Error',"LastErrorKind"='TlsCertificateChanged' WHERE "Id"=$1"#,
    )
    .bind(id)
    .bind("1f".repeat(32))
    .bind(&presented)
    .execute(&app.db)
    .await
    .unwrap();

    let tls = app.get(&format!("/api/v1/devices/{id}/tls")).await.ok();
    assert_eq!(tls["presented"]["fingerprintSha256"], presented);
    assert_eq!(tls["pinned"]["fingerprintSha256"], "1f".repeat(32));

    let r = app.post(&format!("/api/v1/devices/{id}/tls/trust"), json!({ "fingerprintSha256": "ab".repeat(32) })).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["code"], "fingerprint_changed");

    let r = app.post(&format!("/api/v1/devices/{id}/tls/trust"), json!({ "fingerprintSha256": presented.to_uppercase() })).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    let d = app.get(&format!("/api/v1/devices/{id}")).await.ok();
    assert_eq!(d["tlsFingerprint"], presented);
    assert_eq!(d["tlsPinnedBy"], "user");
    assert!(d["tlsPresentedFingerprint"].is_null());
    assert!(d["lastErrorKind"].is_null());
}

#[tokio::test]
async fn monitoring_thresholds_are_validated() {
    let app = TestApp::new().await;
    let t = app.get("/api/v1/settings/monitoring-thresholds").await.ok();
    assert_eq!(t["cpuTemp"], json!({ "warn": 70.0, "crit": 85.0 }));
    let mut bad = t.clone();
    bad["rxPowerDbm"] = json!({ "warn": -25, "crit": -20 });
    let r = app.put("/api/v1/settings/monitoring-thresholds", bad).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["field"], "rxPowerDbm");
    let mut good = t;
    good["cpuTemp"] = json!({ "warn": 60, "crit": 75 });
    app.put("/api/v1/settings/monitoring-thresholds", good).await.ok();
    assert_eq!(app.get("/api/v1/settings/monitoring-thresholds").await.ok()["cpuTemp"]["warn"], 60.0);
}

fn sensors(cpu: f64, psu2: &str) -> Area<Vec<HealthSensor>> {
    Area::Ok(vec![
        HealthSensor { name: "cpu-temperature".into(), value: Some(cpu), text: None, unit: "C".into() },
        HealthSensor { name: "psu2-state".into(), value: None, text: Some(psu2.into()), unit: String::new() },
    ])
}

fn insights(bgp_state: &str, handshake: f64) -> Insights {
    Insights {
        ports: Some(Area::Ok(vec![Port { name: "ether1".into(), kind: "ether".into(), running: true, rx_bytes: Some(1), ..Default::default() }])),
        poe: Some(Area::Ok(vec![PoePort { interface: "ether1".into(), mode: Some("auto-on".into()), status: Some("short-circuit".into()), voltage: None, current_ma: None, power_w: None }])),
        wireguard: Some(Area::Ok(vec![WireGuardPeer {
            id: "*1".into(),
            interface: Some("wg0".into()),
            name: Some("Branch".into()),
            public_key: None,
            endpoint: Some("192.0.2.1:13231".into()),
            endpoint_configured: true,
            allowed_address: None,
            last_handshake_secs: Some(handshake),
            rx_bytes: None,
            tx_bytes: None,
            disabled: false,
        }])),
        ipsec: Some(Area::Ok(vec![])),
        ppp: Some(Area::Ok(vec![])),
        bgp: Some(Area::Ok(vec![BgpSession {
            name: "up".into(),
            remote_address: None,
            remote_as: None,
            state: bgp_state.into(),
            uptime_secs: None,
            prefixes_received: None,
            prefixes_sent: None,
            disabled: false,
        }])),
        ospf: Some(Area::Ok(vec![])),
        queues: Some(Area::Ok(vec![])),
        firewall: Some(Area::Ok(vec![])),
        dhcp_alerts: Some(Area::Ok(vec![])),
    }
}

#[tokio::test]
async fn readings_become_issues_events_and_area_envelopes() {
    let app = TestApp::new().await;
    let id: Uuid = device(&app, "r1").await;
    let d = load_device(&app.ctx, id).await.unwrap().unwrap();

    // First reading: PSU failure and PoE short circuit are immediate; the temperature, the WireGuard
    // peer and BGP need a second reading
    persist(&app.ctx, &d, Some(&sensors(90.0, "fail")), &insights("established", 600.0)).await;
    let issues = app.get(&format!("/api/v1/devices/{id}/issues")).await.ok();
    let titles: Vec<&str> = issues.as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"PSU 2 failed"), "{titles:?}");
    assert!(titles.contains(&"ether1 PoE short circuit"));
    assert!(!titles.iter().any(|t| t.contains("CPU")), "debounced: {titles:?}");

    persist(&app.ctx, &d, Some(&sensors(90.0, "fail")), &insights("active", 600.0)).await;
    persist(&app.ctx, &d, Some(&sensors(90.0, "fail")), &insights("active", 600.0)).await;
    let issues = app.get(&format!("/api/v1/devices/{id}/issues")).await.ok();
    let titles: Vec<&str> = issues.as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"CPU temperature 90 °C"), "{titles:?}");
    assert!(titles.contains(&"WireGuard \"Branch\" down"));
    assert!(titles.contains(&"BGP \"up\" not established"));
    let poe = issues.as_array().unwrap().iter().find(|i| i["area"] == "poe").unwrap();
    assert_eq!(poe["tab"], "ports");
    assert_eq!(poe["itemParam"], "port=ether1");

    // Ignoring the PSU removes its issue at once
    app.put(&format!("/api/v1/devices/{id}/health/ignored"), json!({ "sensorKeys": ["psu2-state"] })).await;
    let health = app.get(&format!("/api/v1/devices/{id}/health")).await.ok();
    let psu = health["sensors"].as_array().unwrap().iter().find(|s| s["key"] == "psu2-state").unwrap();
    assert_eq!(psu["state"], "ignored");
    assert_eq!(health["meta"]["status"], "ok");

    // Events were written for the transitions
    let events = app.get(&format!("/api/v1/devices/{id}/events?area=hardware")).await.ok();
    assert!(events.as_array().unwrap().iter().any(|e| e["message"] == "PSU 2 failed"));

    // The device list carries the summary and tab availability
    let list = app.get("/api/v1/devices").await.ok();
    let me = list.as_array().unwrap().iter().find(|x| x["id"] == id.to_string()).unwrap();
    assert_eq!(me["issues"]["worst"], "critical");
    assert_eq!(me["insightsState"], "ok");
    assert_eq!(me["areas"]["vpn"], "available");
    assert_eq!(me["areas"]["queues"], "not_configured");
    let fleet = app.get("/api/v1/issues").await.ok();
    assert!(fleet["issues"].as_array().unwrap().iter().all(|i| i["deviceName"] == "r1"));

    // Area envelopes
    let vpn = app.get(&format!("/api/v1/devices/{id}/vpn")).await.ok();
    assert_eq!(vpn["wireguard"]["peers"][0]["state"], "down");
    assert!(vpn["wireguard"]["peers"][0]["downSince"].is_string());
    assert_eq!(vpn["ipsec"]["meta"]["status"], "not_configured");
    let routing = app.get(&format!("/api/v1/devices/{id}/routing")).await.ok();
    assert_eq!(routing["bgp"]["sessions"][0]["everEstablished"], true);
    let ports = app.get(&format!("/api/v1/devices/{id}/ports")).await.ok();
    assert_eq!(ports["ports"][0]["poe"]["label"], "Short circuit");
    assert_eq!(ports["poe"]["supported"], true);

    // Recovery clears the issue
    let mut ok = insights("established", 30.0);
    ok.poe = Some(Area::Ok(vec![]));
    persist(&app.ctx, &d, Some(&sensors(50.0, "fail")), &ok).await;
    persist(&app.ctx, &d, Some(&sensors(50.0, "fail")), &ok).await;
    let issues = app.get(&format!("/api/v1/devices/{id}/issues")).await.ok();
    assert_eq!(issues.as_array().unwrap().len(), 0, "{issues}");
}

#[tokio::test]
async fn a_switch_does_not_collect_router_areas() {
    let app = TestApp::new().await;
    let id = device(&app, "sw").await;
    sqlx::query(r#"UPDATE "Devices" SET "DeviceType"='RouterOsSwitch' WHERE "Id"=$1"#).bind(id).execute(&app.db).await.unwrap();
    let vpn = app.get(&format!("/api/v1/devices/{id}/vpn")).await.ok();
    assert_eq!(vpn["meta"]["status"], "not_collected");
    let health = app.get(&format!("/api/v1/devices/{id}/health")).await.ok();
    assert_eq!(health["meta"]["status"], "waiting");
}
