use axum::http::StatusCode;
use chrono::{Duration, Utc};
use mikrotik_network::services::insights::{AREA_VPN, Finding, Level, apply};
use mikrotik_network::services::problems::{reconcile, refresh_uplinks};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::{As, NewClient, Sink, TestApp, client, device, device_with_status, sink};

async fn hook_for(app: &TestApp, types: &[&str]) -> Sink {
    let hook = sink(200).await;
    app.sql(&format!(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('alert.webhook.url','{}/hook')"#, hook.url)).await;
    for t in types {
        app.sql(&format!(
            r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt") VALUES (gen_random_uuid(),'{t}','{t}','Webhook',5,true,now())"#
        ))
        .await;
    }
    hook
}

async fn sent(app: &TestApp, hook: &Sink) -> Vec<String> {
    app.ctx.alerts.process_queue().await.unwrap();
    let mut v: Vec<String> = hook.requests.lock().iter().map(|r| r.2["eventType"].as_str().unwrap().to_string()).collect();
    v.sort();
    v
}

async fn open(app: &TestApp) -> Vec<Value> {
    app.get("/api/v1/incidents").await.ok()["items"].as_array().unwrap().clone()
}

async fn status(app: &TestApp, id: Uuid, s: &str) {
    app.sql(&format!(r#"UPDATE "Devices" SET "Status" = '{s}' WHERE "Id" = '{id}'"#)).await;
}

/// Readings 5 s apart, newest last; `None` is a timeout.
async fn pings(app: &TestApp, host: Uuid, ms: &[Option<f64>]) {
    app.sql(&format!(r#"DELETE FROM "LatencyMeasurements" WHERE "MonitoredHostId" = '{host}'"#)).await;
    for (i, v) in ms.iter().rev().enumerate() {
        sqlx::query(r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout") VALUES ($1,$2,$3,$4)"#)
            .bind(host)
            .bind(Utc::now() - Duration::seconds(5 * i as i64))
            .bind(v)
            .bind(v.is_none())
            .execute(&app.db)
            .await
            .unwrap();
    }
}

async fn hosts(app: &TestApp, addresses: &[&str]) -> Vec<Uuid> {
    app.sql(r#"DELETE FROM "MonitoredHosts""#).await;
    let mut out = vec![];
    for a in addresses {
        let id = Uuid::new_v4();
        app.sql(&format!(r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ('{id}','{a}','{a}',true,0)"#)).await;
        out.push(id);
    }
    out
}

#[tokio::test]
async fn a_device_outage_opens_resolves_and_reopens_one_problem() {
    let app = TestApp::new().await;
    let d = device_with_status(&app, "Switch", "Offline").await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    let items = open(&app).await;
    assert_eq!(items.len(), 1);
    assert_eq!((items[0]["title"].as_str(), items[0]["severity"].as_str()), (Some("Switch is offline"), Some("critical")));

    status(&app, d, "Online").await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert!(open(&app).await.is_empty());
    let resolved = app.get("/api/v1/incidents?status=resolved").await.ok();
    assert_eq!(resolved["items"].as_array().unwrap().len(), 1);

    // Flapping continues the same problem; much later it is a new one
    status(&app, d, "Offline").await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(open(&app).await[0]["occurrences"], 2);
    status(&app, d, "Online").await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    status(&app, d, "Offline").await;
    reconcile(&app.ctx, Utc::now() + Duration::hours(1)).await.unwrap();
    assert_eq!(app.count("Incidents").await, 2);
}

#[tokio::test]
async fn devices_and_clients_behind_a_failed_switch_are_grouped_under_it() {
    let app = TestApp::new().await;
    let (router, core, edge) = (device(&app, "Router").await, device(&app, "Core").await, device(&app, "Edge").await);
    app.sql(&format!(r#"UPDATE "Devices" SET "DeviceType" = 'RouterOsSwitch' WHERE "Id" IN ('{core}','{edge}')"#)).await;
    for (from, port, to) in [(router, "ether2", core), (core, "ether24", edge)] {
        app.sql(&format!(r#"INSERT INTO "TopologyLinks" ("DeviceId","LocalInterface","RemoteDeviceId","LastSeenAt") VALUES ('{from}','{port}','{to}',now())"#)).await;
    }
    refresh_uplinks(&app.ctx).await.unwrap();
    // The neighbours are forgotten during the outage; the remembered uplinks still group it
    app.sql(r#"DELETE FROM "TopologyLinks""#).await;
    let c = client(&app, NewClient { hostname: Some("printer"), ..NewClient::new("AA:00:00:00:00:01") }).await;
    app.sql(&format!(r#"INSERT INTO "BridgeHostEntries" ("DeviceId","MacAddress","Interface","LastSeenAt") VALUES ('{core}','aa:00:00:00:00:01','ether5',now())"#)).await;
    app.sql(&format!(
        r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes") VALUES ({c},now() - interval '1 day',now() - interval '1 second',0,0)"#
    ))
    .await;
    app.sql(&format!(r#"UPDATE "Devices" SET "Status" = 'Offline', "LastSeenAt" = now() - interval '1 minute' WHERE "Id" IN ('{core}','{edge}')"#)).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();

    let items = open(&app).await;
    assert_eq!(items.len(), 1, "{items:#?}");
    assert_eq!(items[0]["title"], "Core is offline");
    assert_eq!(items[0]["children"][0]["title"], "Edge is offline");
    assert_eq!(items[0]["affectedClients"], 1);
    assert_eq!(app.get("/api/v1/incidents/summary").await.ok(), json!({ "critical": 1, "warning": 0 }));
    let id = items[0]["id"].as_i64().unwrap();
    let detail = app.get(&format!("/api/v1/incidents/{id}")).await.ok();
    assert_eq!(detail["affectedClients"][0]["name"], "printer");

    // Acknowledging the cause covers its effects
    let path = format!("/api/v1/incidents/{id}/acknowledge");
    assert_eq!(app.request(axum::http::Method::POST, &path, None, As::Viewer).await.status, StatusCode::FORBIDDEN);
    assert_eq!(app.post_empty(&path).await.status, StatusCode::NO_CONTENT);
    let items = open(&app).await;
    assert_eq!(items[0]["acknowledgedBy"], "test-admin");
    assert!(items[0]["children"][0]["acknowledgedAt"].is_string());
    assert_eq!(app.get("/api/v1/incidents/summary").await.ok(), json!({ "critical": 0, "warning": 0 }));

    // The edge switch staying down after the core is back is a problem of its own
    status(&app, core, "Online").await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    reconcile(&app.ctx, Utc::now() + Duration::minutes(6)).await.unwrap();
    assert_eq!(open(&app).await[0]["parentId"], Value::Null);
}

#[tokio::test]
async fn all_external_targets_silent_is_an_internet_outage() {
    let app = TestApp::new().await;
    let hook = hook_for(&app, &["LatencyTimeout", "InternetDown"]).await;
    let h = hosts(&app, &["1.1.1.1", "8.8.8.8", "192.168.1.1"]).await;
    pings(&app, h[0], &[Some(5.0), None, None, None]).await;
    pings(&app, h[1], &[Some(5.0), Some(5.0), Some(5.0), Some(5.0)]).await;
    pings(&app, h[2], &[Some(1.0), Some(1.0), Some(1.0), Some(1.0)]).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["LatencyTimeout"], "one silent host is not an outage");

    pings(&app, h[1], &[Some(5.0), None, None, None]).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["InternetDown", "LatencyTimeout", "LatencyTimeout"]);
    let items = open(&app).await;
    assert_eq!(items.len(), 1);
    assert_eq!((items[0]["type"].as_str(), items[0]["children"].as_array().unwrap().len()), (Some("internet"), 2));

    for x in &h {
        pings(&app, *x, &[Some(5.0); 4]).await;
    }
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    sent(&app, &hook).await;
    let last = hook.requests.lock().last().unwrap().2.clone();
    assert!(last["message"].as_str().unwrap().starts_with("The internet connection was down from "), "{last}");
}

#[tokio::test]
async fn without_recent_readings_latency_problems_stay_as_they_are() {
    let app = TestApp::new().await;
    let h = hosts(&app, &["1.1.1.1"]).await;
    pings(&app, h[0], &[None, None, None]).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    app.sql(r#"DELETE FROM "LatencyMeasurements""#).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(open(&app).await.len(), 1);
}

#[tokio::test]
async fn sustained_high_latency_alerts_by_rule_threshold() {
    let app = TestApp::new().await;
    let hook = hook_for(&app, &["HighLatency"]).await;
    let h = hosts(&app, &["1.1.1.1"]).await;
    pings(&app, h[0], &[Some(5.0), Some(5.0), Some(5.0), Some(5.0), Some(5.0), Some(200.0)]).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert!(sent(&app, &hook).await.is_empty(), "a single slow reply");
    pings(&app, h[0], &[Some(180.0); 6]).await;
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["HighLatency"]);
}

#[tokio::test]
async fn an_alerts_link_opens_the_problem_it_is_about() {
    let app = TestApp::new().await;
    let hook = hook_for(&app, &["VpnPeerDown"]).await;
    app.sql(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('alert.publicUrl','https://mikronet.example.org')"#).await;
    let d = device(&app, "Router").await;
    app.sql(&format!(
        r#"INSERT INTO "DeviceItemStates" ("DeviceId","Area","Item","Label","State","Since","Title","LastSeenAt") VALUES ('{d}','vpn','wg home','wg home','critical',now(),'VPN peer wg home is down',now())"#
    ))
    .await;
    // The detector alerts before the problem is recorded
    app.ctx.alerts.enqueue_simple("VpnPeerDown", "Router: VPN peer wg home is down", Some(format!("{d}:vpn:wg home")));
    assert_eq!(sent(&app, &hook).await, ["VpnPeerDown"]);
    reconcile(&app.ctx, Utc::now()).await.unwrap();

    let url = hook.requests.lock()[0].2["url"].as_str().unwrap().to_string();
    let query = url.strip_prefix("https://mikronet.example.org/problems?").expect(&url);
    let found = app.get_as(&format!("/api/v1/incidents/lookup?{query}"), As::Viewer).await.ok();
    let items = open(&app).await;
    assert_eq!((&found["id"], &found["resolved"]), (&items[0]["id"], &json!(false)));
    // The problem leads on to the peer on the device's VPN tab
    assert_eq!((items[0]["tab"].as_str(), items[0]["itemParam"].as_str()), (Some("vpn"), Some("peer=wg%20home")));
    let detail = app.get(&format!("/api/v1/incidents/{}", found["id"])).await.ok();
    assert_eq!(detail["incident"]["itemParam"], "peer=wg%20home");

    // Not a problem that started after the alert, nor an unknown one
    let earlier = (Utc::now() - Duration::hours(1)).timestamp();
    let key = urlencoding::encode(&format!("{d}:vpn:wg home")).into_owned();
    assert_eq!(app.get(&format!("/api/v1/incidents/lookup?key={key}&at={earlier}")).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.get("/api/v1/incidents/lookup?key=internet").await.status, StatusCode::NOT_FOUND);
    // A time out of range counts as none
    for at in [i64::MAX, 8_210_298_412_799, i64::MIN, -300_000_000_000] {
        assert_eq!(app.get(&format!("/api/v1/incidents/lookup?key={key}&at={at}")).await.ok()["id"], found["id"], "{at}");
    }
    assert_eq!(app.get_as(&format!("/api/v1/incidents/lookup?{query}"), As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_link_of_an_issue_with_a_long_name_finds_its_problem() {
    let app = TestApp::new().await;
    let hook = hook_for(&app, &["VpnPeerDown"]).await;
    app.sql(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('alert.publicUrl','https://mikronet.example.org')"#).await;
    let d = device(&app, "Router").await;
    let router = mikrotik_network::api::devices::load_device(&app.ctx, d).await.unwrap().unwrap();
    // Stored items are cut to 128 characters
    let peer = "p".repeat(200);
    let down = Finding::new(AREA_VPN, peer.clone(), "Peer", Level::Critical).immediate(true).alert("VpnPeerDown", true);
    apply(&app.ctx, &router, &[AREA_VPN], vec![down], Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["VpnPeerDown"]);
    reconcile(&app.ctx, Utc::now()).await.unwrap();

    let url = hook.requests.lock()[0].2["url"].as_str().unwrap().to_string();
    let query = url.strip_prefix("https://mikronet.example.org/problems?").expect(&url);
    assert!(query.contains(&"p".repeat(128)) && !query.contains(&"p".repeat(129)), "{query}");
    let found = app.get(&format!("/api/v1/incidents/lookup?{query}")).await.ok();
    assert_eq!(found["id"], open(&app).await[0]["id"]);
}

#[tokio::test]
async fn a_problem_that_outlives_its_maintenance_window_alerts_afterwards() {
    let app = TestApp::new().await;
    let hook = hook_for(&app, &["HardwareHealth", "DeviceOffline", "IdsIncident"]).await;
    let (d, other) = (device(&app, "Switch").await, device(&app, "Other").await);
    let w = app
        .post("/api/v1/maintenance", json!({ "name": "Swap PSU", "startsAt": Utc::now() - Duration::minutes(5), "endsAt": Utc::now() + Duration::hours(1), "deviceIds": [d] }))
        .await;
    assert_eq!(w.status, StatusCode::CREATED, "{}", w.text());
    app.sql(&format!(
        r#"INSERT INTO "DeviceItemStates" ("DeviceId","Area","Item","Label","State","Since","Title","LastSeenAt") VALUES ('{d}','hardware','psu2','PSU 2','critical',now(),'PSU 2 failed',now())"#
    ))
    .await;
    // As the detector raises it
    app.ctx.alerts.enqueue_simple("HardwareHealth", "Switch: PSU 2 failed", Some(format!("{d}:hardware:psu2")));
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Switch offline", Some(d.to_string()));
    app.ctx.alerts.enqueue_simple("DeviceOffline", "Other offline", Some(other.to_string()));
    app.ctx.alerts.enqueue_simple("IdsIncident", "Port scan", Some("scan".into()));
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["DeviceOffline", "IdsIncident"], "only the other device and security");
    assert_eq!(open(&app).await[0]["inMaintenance"], true);
    assert_eq!(app.get("/api/v1/incidents/summary").await.ok()["critical"], 0);

    let id = w.json()["id"].as_str().unwrap().to_string();
    app.post_empty(&format!("/api/v1/maintenance/{id}/end")).await.ok();
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    reconcile(&app.ctx, Utc::now()).await.unwrap();
    assert_eq!(sent(&app, &hook).await, ["DeviceOffline", "HardwareHealth", "IdsIncident"]);
}

#[tokio::test]
async fn security_incidents_stay_on_the_security_page() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","FirstSeenAt","LastSeenAt","HitCount","Inbound")
           VALUES ('scan','test-rule',3,'Port scan','detail',now(),now(),1,false)"#,
    )
    .await;
    assert_eq!(app.get("/api/v1/ids/incidents").await.ok()["total"], 1);
    assert!(open(&app).await.is_empty());
    assert_eq!(app.get("/api/v1/incidents/summary").await.ok(), json!({ "critical": 0, "warning": 0 }));
}
