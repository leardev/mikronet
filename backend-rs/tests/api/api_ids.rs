use axum::http::StatusCode;
use mikrotik_network::ids::models::IdsFinding;
use mikrotik_network::ids::services::PortForward;
use serde_json::{Value, json};

use crate::common::{As, NewClient, TestApp, client, device};

fn feed<'a>(feeds: &'a Value, id: &str) -> &'a Value {
    feeds.as_array().unwrap().iter().find(|f| f["id"] == id).unwrap()
}

#[tokio::test]
async fn feed_toggle_is_reflected_in_the_response() {
    let app = TestApp::new().await;
    let on = app.put("/api/v1/ids/feeds/feodo?enabled=true", json!({})).await.ok();
    assert_eq!(feed(&on, "feodo")["enabled"], true);
    let off = app.put("/api/v1/ids/feeds/feodo?enabled=false", json!({})).await.ok();
    assert_eq!(feed(&off, "feodo")["enabled"], false);
    assert_eq!(feed(&app.get("/api/v1/ids/feeds").await.ok(), "feodo")["enabled"], false);
}

#[tokio::test]
async fn auth_key_is_reflected_in_the_response() {
    let app = TestApp::new().await;
    let set = app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "abc123" })).await.ok();
    assert_eq!(feed(&set, "urlhaus")["hasAuthKey"], true);
    assert_eq!(feed(&set, "urlhaus")["authKeySource"], "settings");
    let removed = app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "" })).await.ok();
    assert_eq!(feed(&removed, "urlhaus")["hasAuthKey"], false);
    assert_eq!(feed(&removed, "urlhaus")["authKeySource"], "none");
}

#[tokio::test]
async fn auth_key_from_the_environment_cannot_be_changed_in_the_ui() {
    let app = TestApp::with_config_and_tokens(|c| c.abusech_auth_key = Some("envkey".into())).await;
    // The feeds use the key: a reload with every feed off loads it without downloading anything
    for f in mikrotik_network::ids::threat_intel::FEEDS {
        app.sql(&format!(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('ids.feed.{}','false') ON CONFLICT ("Key") DO UPDATE SET "Value" = 'false'"#, f.id)).await;
    }
    app.ctx.ext.ids.intel.refresh(&app.ctx, false).await.unwrap();
    let feeds = app.get("/api/v1/ids/feeds").await.ok();
    assert_eq!(feed(&feeds, "urlhaus")["authKeySource"], "env");
    assert_eq!(feed(&feeds, "urlhaus")["hasAuthKey"], true);
    let r = app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "abc123" })).await;
    assert_eq!(r.status, axum::http::StatusCode::CONFLICT);
    assert!(r.json()["error"].as_str().unwrap().contains("ABUSECH_AUTH_KEY"));
}

async fn incident(app: &TestApp, key: &str) {
    app.sql(&format!(
        r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","FirstSeenAt","LastSeenAt","HitCount","Inbound")
           VALUES ('{key}','test-rule',2,'{key}','detail',now(),now(),1,false)"#
    ))
    .await;
}

async fn acknowledged(app: &TestApp) -> Vec<(String, bool)> {
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let mut v: Vec<_> =
        list["items"].as_array().unwrap().iter().map(|i| (i["title"].as_str().unwrap().to_string(), !i["acknowledgedAt"].is_null())).collect();
    v.sort();
    v
}

#[tokio::test]
async fn acknowledged_incidents_leave_the_open_counts() {
    let app = TestApp::new().await;
    for k in ["a", "b"] {
        incident(&app, k).await;
    }
    let open = async || app.get("/api/v1/ids/summary?hours=24").await.ok()["openWarning"].as_i64().unwrap();
    assert_eq!(open().await, 2);
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let id = list["items"][0]["id"].as_i64().unwrap();
    app.post_empty(&format!("/api/v1/ids/incidents/{id}/acknowledge")).await.ok();
    assert_eq!(open().await, 1);
    app.delete(&format!("/api/v1/ids/incidents/{id}/acknowledge")).await;
    assert_eq!(open().await, 2);
}

#[tokio::test]
async fn open_incidents_are_listed_before_the_resolved_ones() {
    let app = TestApp::new().await;
    // Name, and how many hours ago it was first seen and resolved; the oldest was continued and is open again
    for (key, first, resolved) in [("old-open", 90, None), ("long", 80, Some(1)), ("short", 3, Some(2)), ("new-open", 5, None), ("oldest", 95, Some(94))] {
        incident(&app, key).await;
        let resolved = resolved.map_or("NULL".to_string(), |h| format!("now() - INTERVAL '{h} hours'"));
        app.sql(&format!(r#"UPDATE "IdsIncidents" SET "FirstSeenAt" = now() - INTERVAL '{first} hours', "ResolvedAt" = {resolved} WHERE "Key" = '{key}'"#)).await;
    }
    let mut listed = vec![];
    for page in 1..=3 {
        let list = app.get(&format!("/api/v1/ids/incidents?hours=168&page={page}&pageSize=2")).await.ok();
        listed.extend(list["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap().to_string()));
    }
    assert_eq!(listed, ["new-open", "old-open", "long", "short", "oldest"]);
}

#[tokio::test]
async fn undoing_a_bulk_acknowledgement_leaves_earlier_ones_alone() {
    let app = TestApp::new().await;
    for k in ["a", "b", "c"] {
        incident(&app, k).await;
    }
    let list = app.get("/api/v1/ids/incidents").await.ok();
    let a = list["items"].as_array().unwrap().iter().find(|i| i["title"] == "a").unwrap()["id"].as_i64().unwrap();
    app.post_empty(&format!("/api/v1/ids/incidents/{a}/acknowledge")).await.ok();

    let bulk = app.post_empty("/api/v1/ids/incidents/acknowledge").await.ok();
    assert_eq!(bulk["count"], 2);
    assert!(acknowledged(&app).await.iter().all(|(_, ack)| *ack));

    let at = bulk["acknowledgedAt"].as_str().unwrap();
    assert_eq!(app.delete(&format!("/api/v1/ids/incidents/acknowledge?at={at}")).await.ok(), 2);
    assert_eq!(acknowledged(&app).await, [("a".into(), true), ("b".into(), false), ("c".into(), false)]);

    // A single one can be taken back too
    let r = app.delete(&format!("/api/v1/ids/incidents/{a}/acknowledge")).await;
    assert!(r.status.is_success());
    assert!(acknowledged(&app).await.iter().all(|(_, ack)| !*ack));
    assert_eq!(app.delete("/api/v1/ids/incidents/999999/acknowledge").await.status, 404);
}

const MAC: &str = "AA:BB:CC:00:00:07";

async fn visit(app: &TestApp, router: uuid::Uuid, source: (Option<&str>, &str), protocol: &str, port: i32, peer: (&str, &str), bytes: i64) {
    visit_ago(app, router, source, protocol, port, peer, bytes, 1).await;
}

#[allow(clippy::too_many_arguments)]
async fn visit_ago(app: &TestApp, router: uuid::Uuid, source: (Option<&str>, &str), protocol: &str, port: i32, peer: (&str, &str), bytes: i64, hours: i32) {
    sqlx::query(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceMac","SourceIp","DestinationIp","DestinationCountry","IsInbound")
           VALUES ($1, now() - make_interval(hours => $9), 'HTTPS', $2, $3, $4, 1, $5, $6, $7, $8, true)"#,
    )
    .bind(router)
    .bind(protocol)
    .bind(port)
    .bind(bytes)
    .bind(source.0)
    .bind(source.1)
    .bind(peer.0)
    .bind(peer.1)
    .bind(hours)
    .execute(&app.db)
    .await
    .unwrap();
}

const IP: &str = "10.0.0.7";

fn service<'a>(list: &'a Value, client: &str, port: Value) -> &'a Value {
    let of = |s: &&Value| s["clientIp"] == client && s["port"] == port;
    list["services"].as_array().unwrap().iter().find(of).unwrap_or_else(|| panic!("no {client} {port} in {list}"))
}

#[tokio::test]
async fn published_services_combine_visits_port_forwards_and_marks() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    device(&app, "Backup").await;
    let id = client(&app, NewClient { ip: Some("10.0.0.7"), display_name: Some("Web"), ..NewClient::new(MAC) }).await;
    let web = (Some(MAC), "10.0.0.7");
    visit(&app, router, web, "TCP", 443, ("203.0.113.5", "DE"), 500).await;
    visit(&app, router, web, "tcp", 443, ("203.0.113.5", "DE"), 500).await;
    visit(&app, router, web, "TCP", 443, ("2001:db8::9", "FR"), 100).await;
    visit(&app, router, web, "UDP", 443, ("203.0.113.6", "??"), 50).await;
    // A server nobody knows the MAC of, over IPv6, and visitors whose port wasn't stored
    visit(&app, router, (None, "2001:db8:9::20"), "TCP", 22, ("203.0.113.5", "DE"), 10).await;
    visit(&app, router, web, "TCP", 0, ("203.0.113.7", "DE"), 41).await;
    // Not a service: a connection of the client's own, and one to the router
    app.sql(r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceMac","DestinationIp","IsInbound","IsRouterOriginated")
               SELECT "Id", now(), 'HTTPS', 'TCP', 8443, 1, 1, 'AA:BB:CC:00:00:07', '203.0.113.5', false, false FROM "Devices" WHERE "Name" = 'Edge'
               UNION ALL SELECT "Id", now(), 'WireGuard', 'UDP', 51820, 1, 1, NULL, '203.0.113.5', true, true FROM "Devices" WHERE "Name" = 'Edge'"#)
        .await;
    let forward = |ports: &str, to_ports: Option<&str>, to: &str| PortForward {
        protocol: Some("TCP".into()),
        external_address: None,
        external_ports: Some(ports.into()),
        client_ip: to.into(),
        client_ports: to_ports.map(str::to_string),
        sources: None,
        comment: Some("web".into()),
        dynamic: false,
    };
    app.ctx.ext.ids.observe_port_forwards(router, vec![
        forward("443", Some("8443"), "10.0.0.7"),
        forward("25", None, "10.0.0.7"),
        forward("6000-6010", None, "10.0.0.8"),
        PortForward { external_address: Some("198.51.100.2".into()), ..forward("6000-6010", None, "10.0.0.8") },
        forward("80", None, "10.0.1.0/24"),
    ]);

    let list = app.get_as("/api/v1/ids/services?hours=24", As::Viewer).await.ok();
    assert_eq!(list["services"].as_array().unwrap().len(), 6, "{list}");
    assert_eq!((&list["unreadRouters"], &list["truncated"]), (&json!(["Backup"]), &json!(false)));
    assert_eq!(list["otherBytes"], 42);
    let https = &list["services"][0];
    assert_eq!((&https["clientIp"], &https["clientKey"], &https["clientId"], &https["clientName"], &https["protocol"]), (&json!(IP), &json!(MAC), &json!(id), &json!("Web"), &json!("TCP")));
    assert_eq!((&https["visitors"], &https["txBytes"], &https["rxBytes"], &https["countryCount"]), (&json!(2), &json!(1100), &json!(3), &json!(2)));
    assert_eq!(https["countries"], json!([{ "countryCode": "DE", "totalBytes": 1002 }, { "countryCode": "FR", "totalBytes": 101 }]));
    assert_eq!((&https["portForwards"][0]["comment"], &https["portForwards"][0]["deviceName"], &https["public"]), (&json!("web"), &json!("Edge"), &Value::Null));
    assert_eq!(list["services"][1]["portForwards"], json!([]), "the forward is for TCP only");
    assert_eq!(list["services"][1]["countries"], json!([]));
    assert_eq!(service(&list, "2001:db8:9::20", json!(22))["clientKey"], "2001:db8:9::20");
    assert_eq!((&service(&list, IP, json!(25))["lastSeenAt"], &service(&list, IP, json!(25))["clientKey"]), (&Value::Null, &json!(MAC)));
    let range = service(&list, "10.0.0.8", Value::Null)["portForwards"].as_array().unwrap();
    assert_eq!(range.iter().map(|f| &f["externalAddress"]).collect::<Vec<_>>(), [&Value::Null, &json!("198.51.100.2")], "one row for both addresses");
    assert_eq!(service(&list, "10.0.1.0/24", Value::Null)["portForwards"][0]["externalPorts"], "80", "a network is no client to mark");

    let visitors = app.get_as(&format!("/api/v1/ids/services/visitors?hours=24&client={IP}&protocol=TCP&port=443"), As::Viewer).await.ok();
    let of: Vec<_> = visitors.as_array().unwrap().iter().map(|v| (v["ip"].as_str().unwrap(), v["totalBytes"].as_i64().unwrap(), v["countryCode"].as_str().unwrap())).collect();
    assert_eq!(of, [("203.0.113.5", 1002, "DE"), ("2001:db8::9", 101, "FR")]);
    assert_eq!(app.get("/api/v1/ids/services/visitors?client=web&protocol=TCP&port=443").await.status, 400);
}

#[tokio::test]
async fn only_visitors_with_a_public_address_make_a_published_service() {
    use mikrotik_network::services::net::is_private_ip;
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    let private = [
        "10.0.0.1", "10.255.255.255", "172.16.0.1", "172.31.255.1", "192.168.0.1", "169.254.1.1", "127.0.0.1", "100.64.0.1", "100.99.0.1", "100.127.255.1",
        "fd00::1", "fc00::1", "FE80::1", "febf::1", "fec0::1", "::1", "::ffff:10.0.0.1",
    ];
    let public = [
        "9.255.255.255", "11.0.0.1", "172.15.0.1", "172.32.0.1", "192.167.0.1", "192.169.0.1", "169.253.1.1", "100.63.0.1", "100.128.0.1", "101.64.0.1", "110.0.0.1",
        "2001:db8::1", "2a00:1450::1", "::ffff:8.8.8.8",
    ];
    // Without GeoIP data no address has a country
    let add = async |ip: &str, port: i32| {
        visit(&app, router, (None, IP), "TCP", port, (ip, "DE"), 1).await;
        app.sql(&format!(r#"UPDATE "TrafficEntries" SET "DestinationCountry" = NULL WHERE "Port" = {port}"#)).await;
    };
    for (i, ip) in private.iter().enumerate() {
        assert!(is_private_ip(&ip.parse().unwrap()), "{ip}");
        add(ip, 1000 + i as i32).await;
    }
    for (i, ip) in public.iter().enumerate() {
        assert!(!is_private_ip(&ip.parse().unwrap()), "{ip}");
        add(ip, 2000 + i as i32).await;
    }
    let list = app.get("/api/v1/ids/services").await.ok();
    let mut ports: Vec<i64> = list["services"].as_array().unwrap().iter().map(|s| s["port"].as_i64().unwrap()).collect();
    ports.sort();
    assert_eq!(ports, (0..public.len() as i64).map(|i| 2000 + i).collect::<Vec<_>>());
    // Of a service that both use, only the visitors from the internet are listed
    add("10.0.0.1", 2000).await;
    let visitors = app.get(&format!("/api/v1/ids/services/visitors?client={IP}&protocol=TCP&port=2000")).await.ok();
    assert_eq!(visitors.as_array().unwrap().iter().map(|v| v["ip"].as_str().unwrap()).collect::<Vec<_>>(), ["9.255.255.255"]);
}

#[tokio::test]
async fn services_go_by_their_address_whatever_host_has_it() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    let (node_a, node_b) = ("AA:BB:CC:00:00:0A", "AA:BB:CC:00:00:0B");
    client(&app, NewClient { ip: Some("10.5.0.20"), display_name: Some("Node A"), ..NewClient::new(node_a) }).await;
    client(&app, NewClient { ip: Some("10.5.0.21"), display_name: Some("Node B"), ..NewClient::new(node_b) }).await;
    // Two load balancer addresses on node A; the first has moved to node B since. The IPv6 one is a service of its own
    let mut at = 9;
    let mut visit_at = async |mac, ip, bytes| {
        visit_ago(&app, router, (Some(mac), ip), "TCP", 443, ("203.0.113.5", "DE"), bytes, at).await;
        at -= 1;
    };
    visit_at(node_a, "10.5.0.202", 1_000).await;
    visit_at(node_a, "10.5.0.205", 100).await;
    visit_at(node_a, "2001:db8:9::202", 10).await;
    visit_at(node_b, "10.5.0.202", 2_000).await;
    let forward = |to: &str, ports: Option<&str>| PortForward {
        protocol: ports.map(|_| "TCP".into()), external_address: None, external_ports: ports.map(str::to_string), client_ip: to.into(),
        client_ports: None, sources: None, comment: Some(to.into()), dynamic: false,
    };
    // Everything that arrives for the first address, and one port to an address that nobody used yet
    app.ctx.ext.ids.observe_port_forwards(router, vec![forward("10.5.0.202", None), forward("10.5.0.207", Some("25"))]);
    app.put("/api/v1/ids/services/public", json!({ "client": "10.5.0.202", "protocol": "TCP", "port": 443, "public": true })).await.ok();

    let list = app.get("/api/v1/ids/services").await.ok();
    let of = |s: &Value| (
        s["clientIp"].as_str().unwrap().to_string(), s["clientName"].as_str().map(str::to_string), s["txBytes"].as_i64().unwrap(),
        s["portForwards"].as_array().unwrap().len(), s["public"].is_object(),
    );
    let row = |ip: &str, name: Option<&str>, tx, forwards, public| (ip.to_string(), name.map(str::to_string), tx, forwards, public);
    assert_eq!(
        list["services"].as_array().unwrap().iter().map(of).collect::<Vec<_>>(),
        [
            row("10.5.0.202", Some("Node B"), 3_000, 1, true),
            row("10.5.0.205", Some("Node A"), 100, 0, false),
            row("2001:db8:9::202", Some("Node A"), 10, 0, false),
            row("10.5.0.207", None, 0, 1, false),
        ]
    );
}

#[tokio::test]
async fn services_are_grouped_by_host() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    let (mail, node, other) = ("AA:BB:CC:00:00:0C", "AA:BB:CC:00:00:0A", "AA:BB:CC:00:00:0B");
    let mail_id = client(&app, NewClient { ip: Some("10.5.0.7"), display_name: Some("Mail"), ..NewClient::new(mail) }).await;
    client(&app, NewClient { ip: Some("10.5.0.20"), display_name: Some("Node"), ..NewClient::new(node) }).await;
    let other_id = client(&app, NewClient { ip: Some("10.5.0.21"), display_name: Some("Other"), ..NewClient::new(other) }).await;
    let visit_to = async |mac: Option<&'static str>, ip, port| visit(&app, router, (mac, ip), "TCP", port, ("203.0.113.5", "DE"), 100).await;
    // A server with both families, one with only IPv6 visitors, and a node that has load balancer addresses, too
    for (mac, ip, port) in [
        (Some(mail), "10.5.0.7", 25), (Some(mail), "10.5.0.7", 993), (Some(mail), "2001:db8:9::7", 993),
        (Some(other), "2001:db8:9::21", 443),
        (Some(node), "10.5.0.20", 22), (Some(node), "10.5.0.202", 443), (Some(node), "2001:db8:9::202", 443),
        (None, "10.5.0.99", 80),
    ] {
        visit_to(mac, ip, port).await;
    }
    let forward = |to: &str, port: &str| PortForward {
        protocol: Some("TCP".into()), external_address: None, external_ports: Some(port.into()), client_ip: to.into(),
        client_ports: None, sources: None, comment: None, dynamic: false,
    };
    // Nobody used these yet, so the MAC of the second one's address is only known from its other service
    app.ctx.ext.ids.observe_port_forwards(router, vec![forward("10.5.0.7", "995"), forward("10.5.0.202", "80"), forward("10.5.0.50-10.5.0.59", "80")]);

    let list = app.get("/api/v1/ids/services").await.ok();
    let mut of: Vec<_> = list["services"].as_array().unwrap().iter().map(|s| (s["clientIp"].as_str().unwrap(), s["port"].as_i64(), s["hostKey"].as_str().unwrap().to_string())).collect();
    of.sort();
    let row = |ip, port, host: &str| (ip, port, host.to_string());
    assert_eq!(
        of,
        [
            row("10.5.0.20", Some(22), "10.5.0.20"),
            row("10.5.0.202", Some(80), "10.5.0.202"),
            row("10.5.0.202", Some(443), "10.5.0.202"),
            row("10.5.0.50-10.5.0.59", None, "10.5.0.50-10.5.0.59"),
            row("10.5.0.7", Some(25), &mail_id.to_string()),
            row("10.5.0.7", Some(993), &mail_id.to_string()),
            row("10.5.0.7", Some(995), &mail_id.to_string()),
            row("10.5.0.99", Some(80), "10.5.0.99"),
            row("2001:db8:9::202", Some(443), "2001:db8:9::202"),
            row("2001:db8:9::21", Some(443), &other_id.to_string()),
            row("2001:db8:9::7", Some(993), &mail_id.to_string()),
        ]
    );
}

#[tokio::test]
async fn a_shared_address_is_a_host_of_its_own_with_the_name_of_its_entry() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    let id = client(&app, NewClient { ip: Some("10.5.0.20"), display_name: Some("Node"), ..NewClient::new(MAC) }).await;
    for ip in ["10.5.0.20", "2001:db8:9::20", "10.5.0.202", "2001:db8:9::202"] {
        visit(&app, router, (Some(MAC), ip), "TCP", 443, ("203.0.113.5", "DE"), 100).await;
    }
    app.post("/api/v1/shared-addresses", json!({ "name": "Ingress", "addresses": ["10.5.0.202", "2001:db8:9::202"] })).await;

    let list = app.get("/api/v1/ids/services").await.ok();
    let of = |ip: &str| {
        let s = service(&list, ip, json!(443));
        (s["hostKey"].as_str().unwrap().to_string(), s["sharedName"].clone(), s["clientName"].clone())
    };
    // Without the entry, the node's own two addresses would be two hosts as well
    assert_eq!(of("10.5.0.20"), (id.to_string(), Value::Null, json!("Node")));
    assert_eq!(of("2001:db8:9::20"), (id.to_string(), Value::Null, json!("Node")));
    assert_eq!(of("10.5.0.202"), ("10.5.0.202".into(), json!("Ingress"), json!("Node")));
    assert_eq!(of("2001:db8:9::202"), ("2001:db8:9::202".into(), json!("Ingress"), json!("Node")));
}

#[tokio::test]
async fn a_forward_is_matched_with_whichever_address_it_leads_to() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    let node = "AA:BB:CC:00:00:0A";
    client(&app, NewClient { ip: Some("10.5.0.20"), display_name: Some("Node"), ..NewClient::new(node) }).await;
    // The node serves on its own address, and on another one over both families
    for ip in ["10.5.0.20", "10.5.0.202", "2001:db8:9::202", "10.5.0.60"] {
        visit(&app, router, (Some(node), ip), "TCP", 443, ("203.0.113.5", "DE"), 100).await;
    }
    let forward = |to: &str, ports: Option<&str>| PortForward {
        protocol: None, external_address: None, external_ports: ports.map(str::to_string), client_ip: to.into(),
        client_ports: None, sources: None, comment: Some(to.into()), dynamic: false,
    };
    app.ctx.ext.ids.observe_port_forwards(router, vec![forward("10.5.0.202", None), forward("10.5.0.50-10.5.0.69", Some("443")), forward("2001:db8:9::200/120", None), forward("10.5.1.0/24", None)]);
    let list = app.get("/api/v1/ids/services").await.ok();
    let mut of: Vec<_> = list["services"].as_array().unwrap().iter().map(|s| {
        (s["clientIp"].as_str().unwrap(), s["visitors"].as_i64().unwrap(), s["portForwards"].as_array().unwrap().iter().map(|f| f["comment"].as_str().unwrap()).collect::<Vec<_>>())
    }).collect();
    of.sort();
    assert_eq!(
        of,
        [
            ("10.5.0.20", 1, vec![]),
            ("10.5.0.202", 1, vec!["10.5.0.202"]),
            ("10.5.0.60", 1, vec!["10.5.0.50-10.5.0.69"]),
            ("10.5.1.0/24", 0, vec!["10.5.1.0/24"]),
            ("2001:db8:9::202", 1, vec!["2001:db8:9::200/120"]),
        ]
    );
}

#[tokio::test]
async fn marking_a_service_as_public_answers_its_open_incidents() {
    let app = TestApp::new().await;
    let incident = |key: &str, rule: &str, port: i32, inbound: bool| {
        format!(
            r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","ClientKey","ClientIp","Port","Protocol","Inbound","FirstSeenAt","LastSeenAt","HitCount")
               VALUES ('{key}', '{rule}', 1, 't', 'd', '{MAC}', '{IP}', {port}, 'TCP', {inbound}, now(), now(), 1)"#
        )
    };
    for i in [incident("a", "port-forward", 443, true), incident("b", "port-forward", 80, true), incident("c", "threat-intel", 443, true), incident("d", "risky-port", 443, false), incident("e", "risky-port", 443, true), incident("f", "inbound-transfer", 443, true)] {
        app.sql(&i).await;
    }
    let body = |public: bool| json!({ "client": IP, "protocol": "tcp", "port": 443, "public": public });
    let set = |public: bool| app.put("/api/v1/ids/services/public", body(public));

    assert_eq!(app.request(axum::http::Method::PUT, "/api/v1/ids/services/public", Some(body(true)), As::Viewer).await.status, 403);
    for path in ["/api/v1/ids/services", "/api/v1/ids/services/visitors?client=10.0.0.7&protocol=TCP&port=443"] {
        assert_eq!(app.get_as(path, As::Anonymous).await.status, 401, "{path}");
    }
    assert_eq!(app.count("PublicServices").await, 0);
    let public_of = async |id: i64| app.get(&format!("/api/v1/ids/incidents/{id}")).await.ok()["incident"]["servicePublic"].clone();
    let id_a: i64 = sqlx::query_scalar(r#"SELECT "Id" FROM "IdsIncidents" WHERE "Key" = 'a'"#).fetch_one(&app.db).await.unwrap();
    assert_eq!(public_of(id_a).await, false);
    assert_eq!(set(true).await.ok()["changed"], true);
    assert_eq!(set(true).await.ok()["changed"], false);
    assert_eq!(public_of(id_a).await, true);
    let list = app.get("/api/v1/ids/services").await.ok();
    assert_eq!(service(&list, IP, json!(443))["public"]["by"], "test-admin");
    let acknowledged = || async {
        sqlx::query_scalar::<_, String>(r#"SELECT "Key" FROM "IdsIncidents" WHERE "AcknowledgedAt" IS NOT NULL ORDER BY 1"#).fetch_all(&app.db).await.unwrap()
    };
    assert_eq!(acknowledged().await, ["a", "e", "f"]);
    // Acknowledged by hand; and the answered one has been closed since
    app.sql(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = now() WHERE "Key" = 'b'"#).await;
    app.sql(r#"UPDATE "IdsIncidents" SET "ResolvedAt" = now() WHERE "Key" = 'a'"#).await;

    assert_eq!(set(false).await.ok()["changed"], true);
    assert_eq!(set(false).await.ok()["changed"], false);
    assert_eq!(app.get("/api/v1/ids/services").await.ok()["services"], json!([]));
    assert_eq!(acknowledged().await, ["b"], "only what the mark acknowledged is open again");
    let audit: Vec<String> = sqlx::query_scalar(r#"SELECT "Action" || ' ' || "EntityId" FROM "AuditLogEntries" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(audit, [format!("Create {IP} TCP 443"), format!("Delete {IP} TCP 443")], "only changes are logged");
    assert_eq!(app.put("/api/v1/ids/services/public", json!({ "client": IP, "protocol": "TCP", "port": 0, "public": true })).await.status, 400);
    assert_eq!(app.put("/api/v1/ids/services/public", json!({ "client": MAC, "protocol": "TCP", "port": 443, "public": true })).await.status, 400);
}

#[tokio::test]
async fn a_service_name_counts_for_tcp_and_udp_and_is_no_public_mark() {
    const PATH: &str = "/api/v1/ids/services/name";
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    const IP6: &str = "2001:db8:9::7";
    for (ip, protocol, port) in [(IP, "TCP", 443), (IP, "UDP", 443), (IP, "TCP", 22), (IP6, "TCP", 443)] {
        visit(&app, router, (Some(MAC), ip), protocol, port, ("203.0.113.5", "DE"), 100).await;
    }
    // Nobody used this one yet, and it is open over both
    app.ctx.ext.ids.observe_port_forwards(router, vec![PortForward {
        protocol: None, external_address: None, external_ports: Some("53".into()), client_ip: "10.0.0.8".into(),
        client_ports: None, sources: None, comment: Some("dns".into()), dynamic: false,
    }]);
    let body = |client: &str, port: i32, name: &str| json!({ "client": client, "port": port, "name": name });
    let set = |client: &'static str, port: i32, name: &'static str| app.put(PATH, body(client, port, name));
    let named = async || {
        let list = app.get_as("/api/v1/ids/services", As::Viewer).await.ok();
        let mut of: Vec<_> = list["services"].as_array().unwrap().iter().filter(|s| !s["name"].is_null()).map(|s| {
            assert_eq!(s["public"], Value::Null);
            [&s["clientIp"], &s["protocol"], &s["port"], &s["name"]].map(|v| v.as_str().map_or(v.to_string(), str::to_string)).join(" ")
        }).collect();
        of.sort();
        of
    };

    for (role, status) in [(As::Viewer, 403), (As::Anonymous, 401)] {
        assert_eq!(app.request(axum::http::Method::PUT, PATH, Some(body(IP, 443, "Web")), role).await.status, status);
    }
    assert!(named().await.is_empty());
    assert_eq!(set(IP, 443, " Web shop ").await.ok()["changed"], true);
    assert_eq!(set(IP, 443, "Web shop").await.ok()["changed"], false);
    assert_eq!(set("2001:DB8:9:0::7", 443, "Größe").await.ok()["changed"], true);
    assert_eq!(set("10.0.0.8", 53, "Resolver").await.ok()["changed"], true);
    assert_eq!(named().await, ["10.0.0.7 TCP 443 Web shop", "10.0.0.7 UDP 443 Web shop", "10.0.0.8 null 53 Resolver", "2001:db8:9::7 TCP 443 Größe"]);

    // It outlives the mark, and changes on its own
    for public in [true, false] {
        app.put("/api/v1/ids/services/public", json!({ "client": IP, "protocol": "TCP", "port": 443, "public": public })).await.ok();
    }
    assert_eq!(set(IP, 443, "Shop").await.ok()["changed"], true);
    assert_eq!(set(IP6, 443, " ").await.ok()["changed"], true);
    assert_eq!(set(IP6, 443, "").await.ok()["changed"], false);
    assert_eq!(set("10.0.0.8", 53, "").await.ok()["changed"], true);
    assert_eq!(named().await, ["10.0.0.7 TCP 443 Shop", "10.0.0.7 UDP 443 Shop"]);

    let audit: Vec<String> = sqlx::query_scalar(r#"SELECT "Action" || ' ' || "Details" FROM "AuditLogEntries" WHERE "EntityType" = 'ServiceName' ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(audit, [
        r#"Update Port 443 on 10.0.0.7 named "Web shop""#, r#"Update Port 443 on 2001:db8:9::7 named "Größe""#, r#"Update Port 53 on 10.0.0.8 named "Resolver""#,
        r#"Update Port 443 on 10.0.0.7 named "Shop""#, "Delete Port 443 on 2001:db8:9::7 no longer has a name", "Delete Port 53 on 10.0.0.8 no longer has a name",
    ]);

    let long = "ä".repeat(101);
    for (client, port, name) in [(MAC, 443, "x"), ("10.0.0.0/24", 443, "x"), (IP, 0, "x"), (IP, 65_536, "x"), (IP, 443, &long), (IP, 443, "a\nb")] {
        assert_eq!(app.put(PATH, body(client, port, name)).await.status, 400, "{client} {port} {name}");
    }
    assert_eq!(app.put(PATH, body(IP, 443, &long[2..])).await.status, 200, "100 characters");
}

#[tokio::test]
async fn a_finding_about_a_service_that_was_just_marked_is_not_recorded() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let finding = |port: i32| {
        let mut f = IdsFinding::new(format!("port-forward|{IP}|TCP|{port}"), "port-forward", 1, "exposed", String::new());
        (f.client_key, f.client_ip, f.protocol, f.port, f.inbound) = (Some(MAC.into()), Some(IP.into()), Some("TCP".into()), Some(port), Some(true));
        f
    };
    ids.report(vec![finding(443), finding(80)], chrono::Utc::now());
    app.put("/api/v1/ids/services/public", json!({ "client": IP, "protocol": "TCP", "port": 443, "public": true })).await.ok();
    ids.flush(&app.ctx).await.unwrap();
    let recorded = async || sqlx::query_scalar::<_, i32>(r#"SELECT "Port" FROM "IdsIncidents" WHERE "ResolvedAt" IS NULL ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    assert_eq!(recorded().await, [80]);
    // Marked by mistake: the undo leaves the incident as it was
    for public in [true, false] {
        app.put("/api/v1/ids/services/public", json!({ "client": IP, "protocol": "TCP", "port": 80, "public": public })).await.ok();
    }
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(recorded().await, [80]);
}

#[tokio::test]
async fn a_long_list_of_services_keeps_the_ones_marked_as_public() {
    let app = TestApp::new().await;
    let router = device(&app, "Edge").await;
    visit(&app, router, (None, "10.0.0.7"), "tcp", 1, ("203.0.113.5", "DE"), 1).await;
    visit(&app, router, (None, "10.0.0.7"), "tcp", 2, ("203.0.113.5", "DE"), 2).await;
    sqlx::query(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","DestinationIp","DestinationCountry","IsInbound")
           SELECT $1, now() - INTERVAL '1 hour', 'HTTPS', 'tcp', port, 1000, 1, '10.0.0.7', '203.0.113.5', 'DE', true FROM generate_series(1001, 1499) port"#,
    )
    .bind(router)
    .execute(&app.db)
    .await
    .unwrap();
    app.put("/api/v1/ids/services/public", json!({ "client": "10.0.0.7", "protocol": "TCP", "port": 1, "public": true })).await.ok();
    let list = app.get("/api/v1/ids/services").await.ok();
    let ports: Vec<i64> = list["services"].as_array().unwrap().iter().map(|s| s["port"].as_i64().unwrap()).collect();
    assert_eq!((list["truncated"].as_bool(), ports.len(), ports.contains(&1), ports.contains(&2)), (Some(true), 500, true, false));
}

/// The database keeps microseconds; the answer to a write has more digits.
fn micros(time: &Value) -> i64 {
    chrono::DateTime::parse_from_rfc3339(time.as_str().unwrap()).unwrap().timestamp_micros()
}

#[tokio::test]
async fn a_mute_is_saved_normalized_acknowledges_what_it_matches_and_can_be_removed() {
    let app = TestApp::new().await;
    for (key, rule, peer) in [("a", "port-scan", "203.0.113.5"), ("b", "port-scan", "203.0.113.6"), ("c", "arp-conflict", "203.0.113.5")] {
        incident(&app, key).await;
        app.sql(&format!(r#"UPDATE "IdsIncidents" SET "RuleId" = '{rule}', "PeerIp" = '{peer}' WHERE "Key" = '{key}'"#)).await;
    }
    let body = json!({
        "name": " Scanner ", "ruleIds": ["port-scan", "port-scan", " "], "peer": "203.0.113.5", "protocol": "any", "direction": "both",
        "maxSeverity": "critical", "reason": "Ours", "durationHours": 24
    });
    let r = app.post("/api/v1/ids/suppressions", body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let mute = r.json();
    assert_eq!((&mute["name"], &mute["ruleIds"], &mute["maxSeverity"]), (&json!("Scanner"), &json!(["port-scan"]), &json!("critical")));
    assert_eq!((&mute["protocol"], &mute["direction"]), (&Value::Null, &Value::Null));
    assert!(mute["expiresAt"].is_string());
    let state = |a, b, c| vec![("a".to_string(), a), ("b".to_string(), b), ("c".to_string(), c)];
    assert_eq!(acknowledged(&app).await, state(true, false, false));

    // Editing keeps the expiry when asked to, and applies to what is open now
    let path = format!("/api/v1/ids/suppressions/{}", mute["id"].as_str().unwrap());
    const RANGE: &str = "2001:db8:1234:5678::100-2001:db8:1234:5678::1ff";
    let edited = json!({ "ruleIds": ["port-scan"], "clients": ["aa:bb:cc:00:00:01", "AA:BB:CC:00:00:01", RANGE], "ports": "22, 80-90", "protocol": "tcp", "direction": "Inbound", "keepExpiry": true });
    let saved = app.put(&path, edited).await.ok();
    assert_eq!(micros(&saved["expiresAt"]), micros(&mute["expiresAt"]));
    assert_eq!((&saved["clients"], &saved["protocol"], &saved["direction"]), (&json!(["AA:BB:CC:00:00:01", RANGE]), &json!("TCP"), &json!("inbound")));
    assert_eq!(app.get("/api/v1/ids/suppressions").await.ok()[0]["ports"], "22,80-90");

    let muted = async || {
        let rules = app.get("/api/v1/ids/rules").await.ok();
        rules.as_array().unwrap().iter().find(|r| r["id"] == "port-scan").unwrap()["muted"].clone()
    };
    assert_eq!(muted().await, false, "only for one client");
    app.put(&path, json!({ "ruleIds": ["port-scan"] })).await.ok();
    assert_eq!(muted().await, true);
    assert_eq!(acknowledged(&app).await, state(true, true, false));

    assert_eq!(app.delete(&path).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.delete(&path).await.status, StatusCode::NOT_FOUND);
    assert_eq!(app.put(&path, json!({ "ruleIds": ["port-scan"] })).await.status, StatusCode::NOT_FOUND);
    assert_eq!(muted().await, false);
}

#[tokio::test]
async fn a_mute_that_says_nothing_or_nonsense_is_refused() {
    let app = TestApp::new().await;
    let long = "x".repeat(101);
    for (body, reason) in [
        (json!({}), "at least a rule"),
        (json!({ "name": "Everything" }), "at least a rule"),
        (json!({ "ruleIds": ["no-such-rule"] }), "Unknown rule 'no-such-rule'"),
        (json!({ "peer": "203.0.113.5", "name": long }), "Value too long"),
        (json!({ "ports": "http" }), "Destination port"),
        (json!({ "sourcePorts": "70000" }), "Source port"),
        (json!({ "protocol": "smoke" }), "Protocol must be one of"),
        (json!({ "direction": "up" }), "Direction must be"),
        (json!({ "maxSeverity": "bad" }), "Severity must be"),
        (json!({ "peer": "203.0.113.5", "durationHours": 0 }), "Duration out of range"),
        (json!({ "clients": ["10.0.0.0/33"] }), "Client addresses: '10.0.0.0/33' is not an address"),
        (json!({ "clients": ["10.0.0.9-10.0.0.5"] }), "Client addresses: '10.0.0.9-10.0.0.5' is not an address"),
        (json!({ "clients": ["AA:BB:CC:00:00:01", "10.0.0"] }), "Client addresses: '10.0.0' is not an address"),
        (json!({ "clients": ["10.0.0.300"] }), "Client addresses: '10.0.0.300' is not an address"),
        (json!({ "clients": ["nas"] }), "Client addresses: 'nas' is not an address"),
        (json!({ "clients": (0..101).map(|i| format!("10.0.0.{i}")).collect::<Vec<_>>() }), "At most 100"),
    ] {
        let r = app.post("/api/v1/ids/suppressions", body.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{body}");
        assert!(r.text().contains(reason), "{body}: {}", r.text());
    }
    assert_eq!(app.count("IdsSuppressions").await, 0);
    let viewer = app.request(axum::http::Method::POST, "/api/v1/ids/suppressions", Some(json!({ "peer": "203.0.113.5" })), As::Viewer).await;
    assert_eq!(viewer.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn an_incident_can_be_opened_and_its_acknowledgement_undone() {
    let app = TestApp::new().await;
    incident(&app, "a").await;
    let id = app.get("/api/v1/ids/incidents").await.ok()["items"][0]["id"].as_i64().unwrap();
    let path = format!("/api/v1/ids/incidents/{id}");
    assert_eq!(app.get(&path).await.ok()["incident"]["title"], "a");
    let done = app.post_empty(&format!("{path}/acknowledge")).await.ok();
    assert!(done["acknowledgedAt"].is_string());
    // A second click doesn't move the time
    let again = app.post_empty(&format!("{path}/acknowledge")).await.ok();
    assert_eq!(micros(&again["acknowledgedAt"]), micros(&done["acknowledgedAt"]));
    assert_eq!(app.delete(&format!("{path}/acknowledge")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(acknowledged(&app).await, [("a".to_string(), false)]);
    for r in [app.get("/api/v1/ids/incidents/0").await, app.post_empty("/api/v1/ids/incidents/0/acknowledge").await, app.delete("/api/v1/ids/incidents/0/acknowledge").await] {
        assert_eq!(r.status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn watched_address_lists_are_cleaned_up_and_fall_back_to_the_defaults() {
    let app = TestApp::new().await;
    let defaults = app.get("/api/v1/ids/settings").await.ok()["addressListPatterns"].clone();
    assert!(!defaults.as_array().unwrap().is_empty());
    let save = async |patterns: Value| app.put("/api/v1/ids/settings", json!({ "addressListPatterns": patterns })).await;
    assert_eq!(save(json!([" blocked* ", "", "blocked*", "a,b", "ssh"])).await.ok()["addressListPatterns"], json!(["blocked*", "ssh"]));
    assert_eq!(app.get("/api/v1/ids/settings").await.ok()["addressListPatterns"], json!(["blocked*", "ssh"]));
    assert_eq!(save(json!(["x".repeat(501)])).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(save(json!([])).await.ok()["addressListPatterns"], defaults);
}
