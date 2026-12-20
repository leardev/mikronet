use axum::http::{Method, StatusCode};
use serde_json::json;

use crate::common::*;

async fn metrics_app() -> TestApp {
    TestApp::with_config_and_tokens(|c| c.metrics_enabled = true).await
}

async fn api_key(app: &TestApp, role: &str) -> String {
    let r = app.post("/api/v1/api-keys", json!({ "name": format!("prometheus {role}"), "role": role, "expiresInHours": 24 })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    r.json()["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn metrics_are_off_unless_enabled() {
    let app = TestApp::new().await;
    let key = api_key(&app, "viewer").await;
    assert_eq!(app.request_with(Method::GET, "/metrics", None, Some(&key)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get_as("/metrics", As::Anonymous).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn metrics_need_a_viewer_token() {
    let app = metrics_app().await;
    assert_eq!(app.get_as("/metrics", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.request_with(Method::GET, "/metrics", None, Some("mnk_not-a-real-key")).await.status, StatusCode::UNAUTHORIZED);
    // Signed in, but without a role
    let nobody = app.token("nobody", "none").await;
    assert_eq!(app.request_with(Method::GET, "/metrics", None, Some(&nobody)).await.status, StatusCode::FORBIDDEN);

    for key in [api_key(&app, "viewer").await, api_key(&app, "admin").await] {
        let r = app.request_with(Method::GET, "/metrics", None, Some(&key)).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        assert_eq!(r.content_type(), "text/plain; version=0.0.4; charset=utf-8");
    }
    assert_eq!(app.get_as("/metrics", As::Viewer).await.status, StatusCode::OK);
}

#[tokio::test]
async fn metrics_are_never_public_while_sign_in_is_off() {
    // No test issuer and no accounts: every caller is a bootstrap admin
    let app = TestApp::with_config(|c| {
        c.metrics_enabled = true;
        c.test_jwt_key = None;
    })
    .await;
    assert_eq!(app.request_with(Method::GET, "/api/v1/settings", None, None).await.status, StatusCode::OK);
    assert_eq!(app.request_with(Method::GET, "/metrics", None, None).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn metrics_describe_devices_interfaces_latency_and_incidents() {
    let app = metrics_app().await;
    let id = device(&app, "core \"router\"").await;
    let offline = device_with_status(&app, "edge", "Offline").await;
    sqlx::query(r#"UPDATE "Devices" SET "CpuUsage"=12.5,"MemoryUsed"=1024,"MemoryTotal"=4096,"UptimeSeconds"=3600 WHERE "Id"=$1"#)
        .bind(id)
        .execute(&app.db)
        .await
        .unwrap();
    sqlx::query(r#"UPDATE "Devices" SET "LastError"='timeout' WHERE "Id"=$1"#).bind(offline).execute(&app.db).await.unwrap();
    sqlx::query(
        r#"INSERT INTO "DeviceHealthSensors" ("DeviceId","Name","Value","TextValue","Unit","UpdatedAt") VALUES
           ($1,'cpu-temperature',48,NULL,'C',now()), ($1,'psu1-state',NULL,'ok','',now()), ($1,'fan1-speed',3200,NULL,'RPM',now())"#,
    )
    .bind(id)
    .execute(&app.db)
    .await
    .unwrap();
    let ports = json!({ "ports": [
        { "name": "ether1", "kind": "ether", "running": true, "disabled": false, "rxBytes": 1000, "txBytes": 2000,
          "rxErrors": 1, "txErrors": 0, "fcsErrors": 3, "linkDowns": 2, "sfp": null },
        { "name": "sfp1", "kind": "ether", "running": false, "disabled": false,
          "sfp": { "rxPowerDbm": -7.5, "txPowerDbm": -2.25 } }
    ]});
    sqlx::query(
        r#"INSERT INTO "DeviceInsightAreas" ("DeviceId","Area","Status","Data","ItemCount","FirstReadAt","UpdatedAt")
           VALUES ($1,'ports','ok',$2,2,now(),now())"#,
    )
    .bind(id)
    .bind(&ports)
    .execute(&app.db)
    .await
    .unwrap();
    sqlx::query(r#"INSERT INTO "WanInfos" ("Id","DeviceId","Interface","UptimeSeconds","UpdatedAt") VALUES (gen_random_uuid(),$1,'pppoe-out1',7200,now())"#)
        .bind(id)
        .execute(&app.db)
        .await
        .unwrap();
    let host: uuid::Uuid = sqlx::query_scalar(r#"SELECT "Id" FROM "MonitoredHosts" WHERE "Enabled" ORDER BY "SortOrder" LIMIT 1"#).fetch_one(&app.db).await.unwrap();
    for (secs_ago, ms, timeout) in [(240, Some(10.0), false), (180, Some(20.0), false), (120, Some(30.0), false), (60, None, true)] {
        sqlx::query(
            r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout") VALUES ($1, now() - make_interval(secs => $2), $3, $4)"#,
        )
        .bind(host)
        .bind(secs_ago as f64)
        .bind(ms)
        .bind(timeout)
        .execute(&app.db)
        .await
        .unwrap();
    }
    client(&app, NewClient::new("AA:BB:CC:00:00:01")).await;
    client(&app, NewClient { connected: false, ..NewClient::new("AA:BB:CC:00:00:02") }).await;
    sqlx::query(r#"INSERT INTO "Incidents" ("Key","Type","Severity","Title","Detail","StartedAt") VALUES ('internet','internet','critical','Internet down','x',now())"#)
        .execute(&app.db)
        .await
        .unwrap();

    let config = uuid::Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","PollingIntervalSeconds","ConnectionStatus","CreatedAt")
           VALUES ($1,'https://10.0.1.1','x','default',true,60,'Connected',now())"#,
    )
    .bind(config)
    .execute(&app.db)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "UnifiDevices" ("UnifiConfigId","Mac","Name","Model","Status","LastSeenAt")
           VALUES ($1,'f0:9f:c2:00:00:01','Office AP','U6-Lite','ONLINE',now()), ($1,'f0:9f:c2:00:00:02','Garage AP','UAP-AC-Lite','OFFLINE',now())"#,
    )
    .bind(config)
    .execute(&app.db)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","FirstSeenAt","LastSeenAt","HitCount","Inbound")
           VALUES ('scan','port-scan',2,'Port scan','detail',now(),now(),1,false)"#,
    )
    .execute(&app.db)
    .await
    .unwrap();

    let text = app.get_as("/metrics", As::Viewer).await.text();
    let has = |line: &str| assert!(text.lines().any(|l| l == line), "missing {line:?} in:\n{text}");
    let core = format!("device=\"core \\\"router\\\"\",device_id=\"{id}\"");
    let edge = format!("device=\"edge\",device_id=\"{offline}\"");
    has("# TYPE mikronet_device_up gauge");
    has(&format!("mikronet_device_up{{{core}}} 1"));
    has(&format!("mikronet_device_up{{{edge}}} 0"));
    has(&format!("mikronet_device_poll_error{{{edge}}} 1"));
    has(&format!("mikronet_device_info{{{core},type=\"RouterOsRouter\"}} 1"));
    has(&format!("mikronet_device_cpu_usage_ratio{{{core}}} 0.125"));
    has(&format!("mikronet_device_memory_total_bytes{{{core}}} 4096"));
    has(&format!("mikronet_device_uptime_seconds{{{core}}} 3600"));
    has(&format!("mikronet_device_temperature_celsius{{{core},sensor=\"cpu-temperature\"}} 48"));
    has(&format!("mikronet_device_fan_speed_rpm{{{core},sensor=\"fan1-speed\"}} 3200"));
    assert!(!text.contains("psu1-state"), "state sensors have no number");
    has("# TYPE mikronet_interface_receive_bytes_total counter");
    has(&format!("mikronet_interface_receive_bytes_total{{{core},interface=\"ether1\"}} 1000"));
    has(&format!("mikronet_interface_fcs_errors_total{{{core},interface=\"ether1\"}} 3"));
    has(&format!("mikronet_interface_link_downs_total{{{core},interface=\"ether1\"}} 2"));
    has(&format!("mikronet_interface_up{{{core},interface=\"sfp1\",type=\"ether\"}} 0"));
    has(&format!("mikronet_interface_sfp_rx_power_dbm{{{core},interface=\"sfp1\"}} -7.5"));
    has(&format!("mikronet_wan_uptime_seconds{{{core},interface=\"pppoe-out1\"}} 7200"));
    assert!(text.contains("mikronet_latency_median_seconds{name="), "{text}");
    assert!(text.lines().any(|l| l.starts_with("mikronet_latency_median_seconds{") && l.ends_with(" 0.02")), "{text}");
    assert!(text.lines().any(|l| l.starts_with("mikronet_latency_loss_ratio{") && l.ends_with(" 0.25")), "{text}");
    has("mikronet_internet_up 0");
    has("mikronet_clients_connected 1");
    has("mikronet_clients_known 2");
    has("mikronet_incidents_open{type=\"internet\",severity=\"critical\"} 1");
    has("mikronet_ids_incidents_open{severity=\"critical\"} 0");
    has("mikronet_ids_incidents_open{severity=\"warning\"} 1");
    has("mikronet_unifi_device_up{name=\"Office AP\",mac=\"f0:9f:c2:00:00:01\",model=\"U6-Lite\"} 1");
    has("mikronet_unifi_device_up{name=\"Garage AP\",mac=\"f0:9f:c2:00:00:02\",model=\"UAP-AC-Lite\"} 0");
    assert!(text.starts_with("# HELP mikronet_build_info "));
    // Tests are built without APP_VERSION (CI passes it to image builds only)
    has("mikronet_build_info{version=\"dev\"} 1");
    // No client addresses or names
    assert!(!text.contains("AA:BB:CC"));
}

#[tokio::test]
async fn metrics_are_cached_briefly() {
    let app = metrics_app().await;
    let first = app.get_as("/metrics", As::Viewer).await.text();
    device(&app, "added later").await;
    let second = app.get_as("/metrics", As::Viewer).await.text();
    assert_eq!(first, second);
    app.ctx.ext.cache.clear();
    assert!(app.get_as("/metrics", As::Viewer).await.text().contains("device=\"added later\""));
}

#[tokio::test]
async fn internet_is_up_while_no_internet_incident_is_open() {
    let app = metrics_app().await;
    let text = app.get_as("/metrics", As::Viewer).await.text();
    assert!(text.lines().any(|l| l == "mikronet_internet_up 1"), "{text}");
}
