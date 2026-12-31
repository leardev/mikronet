//! Against a real RouterOS (MikroTik's Cloud Hosted Router) instead of a simulated one: `build.sh chr` starts it with
//! a visitor on its internet side and a server on its LAN side (see `chr/`). The three talk all the time.

use std::time::{Duration, Instant};

use mikrotik_network::polling::routeros_client::RouterOsClient;
use mikrotik_network::polling::routeros_tls::TlsSettings;
use mikrotik_network::polling::service::PollingService;
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::common::TestApp;

/// As in the "Prepare router" dialog (PrepareRouterView.tsx) and docs/devices.md.
const PREPARE: &str = r#"
/user group add name=mikronet-read policy=read,api,test comment="MikroNet read-only"
/user add name=mikronet group=mikronet-read password="chr-first" comment="MikroNet monitoring"
/certificate add name=mikronet-api common-name=192.0.2.1 subject-alt-name=IP:192.0.2.1 key-size=2048 days-valid=3650 key-usage=digital-signature,key-encipherment,key-cert-sign,tls-server
/certificate sign mikronet-api
/ip service set api-ssl certificate=mikronet-api tls-version=only-1.2 disabled=no
"#;

/// What earlier versions had instead: RouterOS doesn't sign this certificate.
const PREPARE_EARLIER: &str = r#"
/certificate add name=mikronet-api common-name=192.0.2.1 subject-alt-name=IP:192.0.2.1 key-size=2048 days-valid=3650 key-usage=digital-signature,key-encipherment,tls-server
/certificate sign mikronet-api
/ip service set api-ssl certificate=mikronet-api tls-version=only-1.2 disabled=no
"#;

/// The addresses are in chr/visitor.sh and chr/server.sh. Port 2222 leads to a host that is gone, 3390 comes in over
/// a standby line, and 4001 from both sides. ether1 has the DHCP client, so it counts as a WAN, too.
const NETWORK: &str = r#"
/ip dhcp-client set [find] add-default-route=no use-peer-dns=no
/interface list add name=LAN
/interface list add name=WAN
/interface list add name=BOTH include=WAN
/interface bridge add name=standby protocol-mode=none
/interface bridge add name=bridge protocol-mode=none
/interface vlan add name=guests interface=bridge vlan-id=60
/interface bridge port add bridge=bridge interface=ether3
/interface list member add list=WAN interface=ether1
/interface list member add list=WAN interface=ether2
/interface list member add list=WAN interface=standby
/interface list member add list=LAN interface=bridge
/interface list member add list=BOTH interface=bridge
/ip address add address=198.51.100.1/30 interface=ether2
/ip address add address=192.0.2.10/24 interface=standby
/ip address add address=10.9.0.1/24 interface=bridge
/ip address add address=10.9.60.1/24 interface=guests
/ip dhcp-server add name=guests interface=guests address-pool=static-only disabled=no
/ipv6 address add address=2001:db8:ffff::1/64 interface=ether2 advertise=no
/ipv6 address add address=2001:db8:9::1/64 interface=bridge advertise=no
/ip address add address=198.51.100.128/32 network=198.51.100.129 interface=bridge
/ip address add address=10.9.80.1/24 interface=bridge disabled=yes
/ip route add dst-address=10.9.70.0/24 gateway=10.9.0.20
/ipv6 route add dst-address=2001:db8:70::/64 gateway=2001:db8:9::20
/ip route add dst-address=0.0.0.0/0 gateway=198.51.100.2
/ip route add dst-address=0.0.0.0/0 gateway=192.0.2.9 distance=2
/ipv6 route add dst-address=::/0 gateway=2001:db8:ffff::2
/ip firewall nat add chain=srcnat action=masquerade out-interface-list=WAN
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=WAN protocol=tcp dst-port=443 to-addresses=10.9.0.20 to-ports=8443 comment=web
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=WAN protocol=tcp dst-port=2222 to-addresses=10.9.0.99 to-ports=22
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=WAN protocol=tcp dst-port=3389 to-addresses=10.9.0.20 disabled=yes
/ip firewall nat add chain=dstnat action=dst-nat in-interface=standby protocol=tcp dst-port=3390 to-addresses=10.9.0.20
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=BOTH protocol=tcp dst-port=4001 to-addresses=10.9.0.20
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=LAN protocol=tcp dst-port=5301 to-addresses=10.9.0.20
/ip firewall nat add chain=dstnat action=dst-nat in-interface-list=!WAN protocol=tcp dst-port=5302 to-addresses=10.9.0.20
/ip firewall nat add chain=dstnat action=dst-nat in-interface=bridge protocol=tcp dst-port=5303 to-addresses=10.9.0.20
/ip firewall nat add chain=dstnat action=dst-nat in-interface=guests protocol=tcp dst-port=5304 to-addresses=10.9.0.20
/ipv6 firewall nat add chain=dstnat action=dst-nat in-interface-list=WAN protocol=tcp dst-port=443 to-address=2001:db8:9::20/128 to-ports=8443
/ipv6 firewall filter add chain=forward action=accept
"#;

/// The ports of the connections that have a test of their own.
const ELSEWHERE: [Option<i32>; 4] = [Some(4001), Some(8444), Some(8445), Some(8446)];

/// The router's host name, once it is set up.
async fn router() -> &'static str {
    static HOST: OnceCell<Result<String, String>> = OnceCell::const_new();
    // A failure is kept, too: the other tests would only wait for the same
    HOST.get_or_init(|| async { tokio::spawn(set_up()).await.map_err(|e| e.to_string()) }).await.as_deref().unwrap()
}

async fn admin(host: &str) -> RouterOsClient {
    let started = Instant::now();
    loop {
        let opened = async {
            let mut c = RouterOsClient::connect(host, 8728, Duration::from_secs(5), &TlsSettings::Off).await?;
            tokio::time::timeout(Duration::from_secs(5), c.login("admin", "")).await??;
            anyhow::Ok(c)
        };
        match opened.await {
            Ok(c) => return c,
            Err(e) => assert!(started.elapsed() < Duration::from_secs(240), "the router doesn't answer: {e:#}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// What the router's terminal says to it: nothing, if all is well.
async fn run(admin: &mut RouterOsClient, command: &str) -> String {
    let output = admin.execute("/execute", &[("script", command), ("as-string", "")]).await.unwrap();
    let output = output.first().and_then(|r| r.get("ret")).cloned().unwrap_or_default();
    if output.ends_with("progress: done") { String::new() } else { output }
}

fn lines(script: &str) -> impl Iterator<Item = &str> {
    script.lines().filter(|l| !l.is_empty())
}

async fn set_up() -> String {
    const NOT_SIGNED: &str = "does not match any value of certificate";
    let host = std::env::var("CHR_HOST").expect("CHR_HOST: run these tests with build.sh chr");
    let mut admin = admin(&host).await;
    // Its answers to this container go back the way they came, not to the visitor
    let own = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    own.connect((host.as_str(), 8728)).unwrap();
    let back = format!("/ip route add dst-address={}/32 gateway=10.0.2.2", own.local_addr().unwrap().ip());
    for command in [back.as_str()].into_iter().chain(lines(NETWORK)) {
        assert_eq!(run(&mut admin, command).await, "", "{command}");
    }

    // The way back from the earlier script
    let mut output = String::new();
    for command in lines(PREPARE_EARLIER) {
        output = run(&mut admin, command).await;
    }
    assert!(output.contains(NOT_SIGNED), "{output}");
    assert_eq!(run(&mut admin, "/certificate remove mikronet-api").await, "");

    for command in lines(PREPARE) {
        let started = Instant::now();
        let mut output = run(&mut admin, command).await;
        // Once in a while a certificate that was just signed isn't known yet
        while output.contains(NOT_SIGNED) && started.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(200)).await;
            output = run(&mut admin, command).await;
        }
        assert_eq!(output, "", "{command}");
    }
    // Again: nothing is lost, and the user keeps its password
    for command in lines(PREPARE) {
        let output = run(&mut admin, command).await;
        let known = output.contains("exists") || output.contains("CA not found");
        assert!(if command.starts_with("/ip service") { output.is_empty() } else { known }, "{command}: {output}");
    }
    assert_eq!(run(&mut admin, r#"/user set mikronet password="chr-test""#).await, "");
    host
}

/// A MikroNet that has the router as its only device, added as the docs say.
async fn app() -> (TestApp, String) {
    let host = router().await;
    let app = TestApp::new().await;
    let device = json!({
        "name": "CHR", "host": host, "port": 8729, "useTls": true, "username": "mikronet", "password": "chr-test",
        "deviceType": "RouterOsRouter", "pollingIntervalSeconds": 1
    });
    let id = app.post("/api/v1/devices", device).await.json()["id"].as_str().unwrap().to_string();
    (app, id)
}

async fn poll(app: &TestApp) {
    tokio::time::sleep(Duration::from_millis(1100)).await;
    for poll in PollingService::start_device_polls(&app.ctx).await.unwrap() {
        poll.await.unwrap();
    }
}

/// Polls until `check` finds what it looks for in the answer: the router was just set up, and the hosts retry.
async fn poll_until<T>(app: &TestApp, path: &str, check: impl Fn(&Value) -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        poll(app).await;
        let answer = app.get(path).await.ok();
        if let Some(found) = check(&answer) {
            return found;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{path}: {answer:#}");
    }
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn the_documented_setup_is_enough_to_read_everything() {
    let (app, id) = app().await;
    let device = poll_until(&app, &format!("/api/v1/devices/{id}"), |d| (d["insightsState"] == "ok").then(|| d.clone())).await;
    assert_eq!((&device["status"], &device["lastError"]), (&json!("Online"), &Value::Null));
    assert!(device["model"].as_str().unwrap().starts_with("CHR"), "{device:#}");
    assert!(device["firmwareVersion"].as_str().unwrap().starts_with("7."), "{device:#}");
    assert!(device["uptimeSeconds"].as_i64().unwrap() > 0 && device["memoryTotal"].as_i64().unwrap() > 0, "{device:#}");
    // The certificate it showed first is pinned
    assert_eq!((&device["tlsVersion"], &device["tlsPinnedBy"]), (&json!("TLS 1.2"), &json!("auto")));
    assert_eq!(device["tlsFingerprint"], device["tlsCertificate"]["fingerprintSha256"]);
    assert_eq!(device["tlsCertificate"]["sans"], json!(["IP:192.0.2.1"]));
    // No command was refused. Only PoE has no menu on a virtual router
    let areas: Vec<(String, String, Option<String>)> =
        sqlx::query_as(r#"SELECT "Area","Status","Reason" FROM "DeviceInsightAreas" ORDER BY 1"#).fetch_all(&app.db).await.unwrap();
    let (poe, others): (Vec<_>, Vec<_>) = areas.into_iter().partition(|a| a.0 == "poe");
    assert_eq!(poe[0].2.as_deref(), Some("Command error: no such command prefix"));
    assert!(others.len() > 5 && others.iter().all(|(_, status, _)| status == "ok"), "{others:?}");
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn port_forwards_and_their_visitors_are_listed_as_services() {
    let (app, _) = app().await;
    let ready = |list: &Value| {
        let services = list["services"].as_array().unwrap();
        (services.iter().filter(|s| s["port"] != 8444 && s["port"] != 8445 && s["visitors"] == 1).count() == 2).then(|| list.clone())
    };
    let list = poll_until(&app, "/api/v1/ids/services", ready).await;
    assert_eq!(list["unreadRouters"], json!([]));
    let mut services: Vec<_> = list["services"].as_array().unwrap().iter().filter(|s| s["port"] != 8444 && s["port"] != 8445).map(|s| {
        let mut to: Vec<String> = s["portForwards"].as_array().unwrap().iter().map(|f| format!("{} {}", f["clientIp"].as_str().unwrap(), f["clientPorts"])).collect();
        to.sort();
        (s["port"].as_i64().unwrap(), s["clientIp"].as_str().unwrap(), s["visitors"].as_i64().unwrap(), to)
    }).collect();
    services.sort();
    // Neither the disabled rule (3389) nor those for the LAN's own traffic (5301 to 5304)
    assert_eq!(
        services,
        [
            (443, "10.9.0.20", 1, vec![r#"10.9.0.20 "8443""#.into()]),
            (443, "2001:db8:9::20", 0, vec![r#"2001:db8:9::20 "8443""#.into()]),
            (2222, "10.9.0.99", 0, vec![r#"10.9.0.99 "22""#.into()]),
            (3390, "10.9.0.20", 0, vec!["10.9.0.20 null".into()]),
            (4001, "10.9.0.20", 0, vec!["10.9.0.20 null".into()]),
            (8443, "2001:db8:9::20", 1, vec![]),
        ]
    );

    // With the standby line down the router doesn't say where its route leads, so only DHCP tells what the LAN is
    let mut admin = admin(router().await).await;
    assert_eq!(run(&mut admin, "/interface disable standby").await, "");
    let (app, _) = self::app().await;
    let forwards = |list: &Value| -> Option<Vec<i64>> {
        let services = list["services"].as_array().unwrap().iter().filter(|s| s["portForwards"] != json!([]));
        let mut ports: Vec<_> = services.map(|s| s["port"].as_i64().unwrap()).collect();
        ports.sort();
        (!ports.is_empty()).then_some(ports)
    };
    let ports = poll_until(&app, "/api/v1/ids/services", forwards).await;
    assert_eq!(run(&mut admin, "/interface enable standby").await, "");
    assert_eq!(ports, [443, 443, 2222, 3390, 4001, 5301, 5302, 5303]);
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn connections_are_told_apart_as_the_router_reports_them() {
    let (app, _) = app().await;
    let started = Instant::now();
    let connections = loop {
        poll(&app).await;
        // Without this container's own connections to the API, and those of the test below
        let all = app.ctx.ext.polling.active_connections().into_iter().filter(|c| c.is_open && !c.is_router_originated && !ELSEWHERE.contains(&c.port) && !ELSEWHERE.contains(&c.source_port));
        let mut found: Vec<_> = all.map(|c| (c.client_ip, c.peer_ip, c.protocol, c.port, c.connection_count, c.is_inbound, c.tcp_state)).collect();
        found.sort();
        let pings = found.iter().filter(|c| c.2.starts_with("ICMP")).map(|c| c.4).sum::<i32>();
        // Two tries to reach the host that is gone can overlap
        found.iter_mut().filter(|c| c.0 == "10.9.0.99").for_each(|c| c.4 = 1);
        if (found.len() == 7 && pings == 3) || started.elapsed() > Duration::from_secs(60) {
            break found;
        }
    };
    let row = |client: &str, peer: &str, protocol: &str, port, count, inbound, state: Option<&str>| {
        (client.to_string(), peer.to_string(), protocol.to_string(), port, count, inbound, state.map(str::to_string))
    };
    let established = Some("established");
    assert_eq!(
        connections,
        [
            // Two pings at a time to the same host
            row("10.9.0.20", "203.0.113.5", "ICMP", None, 2, false, None),
            row("10.9.0.20", "203.0.113.5", "TCP", Some(443), 1, true, established),
            row("10.9.0.20", "203.0.113.5", "TCP", Some(9000), 1, false, established),
            // The server answered, and the visitor never came back
            row("10.9.0.20", "203.0.113.66", "TCP", Some(443), 1, true, Some("syn-received")),
            // The router sent the handshake on, and nobody answered
            row("10.9.0.99", "203.0.113.5", "TCP", Some(2222), 1, true, Some("syn-sent")),
            row("2001:db8:9::20", "2001:db8:5::7", "ICMPV6", None, 1, false, None),
            row("2001:db8:9::20", "2001:db8:5::7", "TCP", Some(8443), 1, true, established),
        ]
    );
    // What came since then is stored, but only of connections somebody answered. Without those of the test below, whose
    // other end has a random port
    poll(&app).await;
    let stored: Vec<(String, String, i32, bool)> = sqlx::query_as(
        r#"SELECT DISTINCT "SourceIp","DestinationIp","Port","IsInbound" FROM "TrafficEntries" WHERE NOT "IsRouterOriginated" AND "Port" <= 9000 AND "Port" NOT IN (4001, 8444, 8445, 8446) ORDER BY 1,3"#,
    )
    .fetch_all(&app.db)
    .await
    .unwrap();
    let of = |client: &str, peer: &str, port, inbound| (client.to_string(), peer.to_string(), port, inbound);
    assert_eq!(
        stored,
        [
            of("10.9.0.20", "203.0.113.5", 0, false),
            of("10.9.0.20", "203.0.113.5", 443, true),
            of("10.9.0.20", "203.0.113.5", 9000, false),
            of("2001:db8:9::20", "2001:db8:5::7", 0, false),
            of("2001:db8:9::20", "2001:db8:5::7", 8443, true),
        ]
    );
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn a_server_that_goes_on_talking_after_the_router_forgot_its_visitor_did_not_open_the_connection() {
    let (app, _) = app().await;
    let flow = || app.ctx.ext.polling.active_connections().into_iter().find(|c| c.is_open && c.port == Some(8444));
    let started = Instant::now();
    while flow().is_none() {
        assert!(started.elapsed() < Duration::from_secs(60), "the visitor never came");
        poll(&app).await;
    }
    // As after a restart. The server's next line is the first packet the router sees
    let mut admin = admin(router().await).await;
    assert_eq!(run(&mut admin, r#"/ipv6 firewall connection remove [find dst-port=8444]"#).await, "");
    let from_the_server = async |admin: &mut RouterOsClient| {
        let rows = admin.execute("/ipv6/firewall/connection/print", &[]).await.unwrap();
        rows.iter().any(|r| r.get("src-address").is_some_and(|a| a.contains("2001:db8:9::20")) && format!("{r:?}").contains("8444"))
    };
    while !from_the_server(&mut admin).await {
        assert!(started.elapsed() < Duration::from_secs(90), "the router doesn't have the connection the other way round");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    poll(&app).await;
    let flow = flow().expect("listed under the port the visitor used");
    assert_eq!((flow.client_ip.as_str(), flow.peer_ip.as_str(), flow.is_inbound), ("2001:db8:9::20", "2001:db8:5::7", true));
}

/// Why nothing looks for connections that a closed port refused: with bytes sent back, they would pass for visits.
#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn the_router_forgets_a_connection_that_is_refused() {
    let mut admin = admin(router().await).await;
    for family in ["ip", "ipv6"] {
        let count = format!("/{family} firewall mangle add chain=forward action=passthrough protocol=tcp src-port=8446 tcp-flags=rst");
        assert_eq!(run(&mut admin, &count).await, "");
    }
    for family in ["ip", "ipv6"] {
        let started = Instant::now();
        loop {
            // The table first: what is refused in between is counted, too
            let table = admin.execute(&format!("/{family}/firewall/connection/print"), &[]).await.unwrap();
            let answered: Vec<_> = table.iter().filter(|r| r.get("dst-port").is_some_and(|p| p == "8446") && r.get("repl-bytes").is_some_and(|b| b != "0")).collect();
            assert!(answered.is_empty(), "{answered:?}");
            let counters = admin.execute(&format!("/{family}/firewall/mangle/print"), &[("stats", "")]).await.unwrap();
            let refused = counters.iter().filter_map(|r| r.get("packets")?.parse::<i64>().ok()).max().unwrap_or(0);
            if refused >= 10 {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(90), "only {refused} visitors were refused: {counters:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn hosts_with_an_address_of_their_own_or_behind_another_router_are_clients() {
    let (app, _) = app().await;
    let ready = |list: &Value| {
        let mut ips: Vec<String> = list["services"].as_array().unwrap().iter().filter(|s| s["port"] == 8445).map(|s| s["clientIp"].as_str().unwrap().to_string()).collect();
        ips.sort();
        (ips.len() == 3).then_some(ips)
    };
    assert_eq!(poll_until(&app, "/api/v1/ids/services", ready).await, ["10.9.70.5", "198.51.100.129", "2001:db8:70::5"]);
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn the_router_says_which_hosts_are_reachable() {
    let mut admin = admin(router().await).await;
    for (table, ip) in [("/ip/arp/print", "10.9.0.20"), ("/ipv6/neighbor/print", "2001:db8:9::20")] {
        let started = Instant::now();
        loop {
            let rows = admin.execute(table, &[]).await.unwrap();
            if rows.iter().any(|r| r.get("address").is_some_and(|a| a == ip) && r.get("status").is_some_and(|s| s == "reachable") && r.contains_key("mac-address")) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{table}: {rows:#?}");
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

#[tokio::test]
#[ignore = "needs a router: build.sh chr"]
async fn a_host_that_uses_the_public_address_of_the_site_reaches_the_server_behind_it() {
    let (app, _) = app().await;
    let started = Instant::now();
    let flow = loop {
        poll(&app).await;
        if let Some(flow) = app.ctx.ext.polling.active_connections().into_iter().find(|c| c.port == Some(4001)) {
            break flow;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "the connection never came");
    };
    assert_eq!((flow.client_ip.as_str(), flow.peer_ip.as_str(), flow.is_inbound), ("10.9.70.5", "10.9.0.20", false));
}
