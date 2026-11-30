use serde_json::{Value, json};
use uuid::Uuid;

use crate::common::TestApp;

struct Topo(Value);

impl Topo {
    fn nodes(&self) -> &Vec<Value> {
        self.0["nodes"].as_array().unwrap()
    }
    fn links(&self) -> &Vec<Value> {
        self.0["links"].as_array().unwrap()
    }
    fn node(&self, pred: impl Fn(&Value) -> bool) -> &Value {
        let hits: Vec<&Value> = self.nodes().iter().filter(|n| pred(n)).collect();
        assert_eq!(hits.len(), 1, "expected one matching node in {:#}", self.0["nodes"]);
        hits[0]
    }
    fn named(&self, name: &str) -> &Value {
        self.node(|n| n["name"] == name)
    }
    fn link_to(&self, id: &Value) -> &Value {
        let hits: Vec<&Value> = self.links().iter().filter(|l| &l["effectiveTargetId"] == id).collect();
        assert_eq!(hits.len(), 1, "expected one link to {id} in {:#}", self.0["links"]);
        hits[0]
    }
    fn has_internet(&self) -> bool {
        self.nodes().iter().any(|n| n["deviceType"] == "Internet")
    }
}

async fn topology(app: &TestApp) -> Topo {
    Topo(app.get("/api/v1/topology").await.ok())
}

struct Dev<'a> {
    name: &'a str,
    host: &'a str,
    device_type: &'a str,
    status: &'a str,
    model: Option<&'a str>,
    mac: Option<&'a str>,
}

fn dev<'a>(name: &'a str, host: &'a str, device_type: &'a str) -> Dev<'a> {
    Dev { name, host, device_type, status: "Online", model: None, mac: None }
}

async fn add(app: &TestApp, d: Dev<'_>) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","Model","MacAddress","CreatedAt")
           VALUES ($1,$2,$3,1,'admin','x',$4,$5,$6,$7,now())"#,
    )
    .bind(id)
    .bind(d.name)
    .bind(d.host)
    .bind(d.device_type)
    .bind(d.status)
    .bind(d.model)
    .bind(d.mac)
    .execute(&app.db)
    .await
    .unwrap();
    id
}

#[derive(Default)]
struct Neighbor<'a> {
    remote_device: Option<Uuid>,
    identity: Option<&'a str>,
    ip: Option<&'a str>,
    interface: Option<&'a str>,
    platform: Option<&'a str>,
}

async fn link(app: &TestApp, device: Uuid, local: &str, n: Neighbor<'_>) {
    sqlx::query(
        r#"INSERT INTO "TopologyLinks" ("DeviceId","LocalInterface","RemoteDeviceId","RemoteIdentity","RemoteIp","RemoteInterface","RemotePlatform","LastSeenAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,now())"#,
    )
    .bind(device)
    .bind(local)
    .bind(n.remote_device)
    .bind(n.identity)
    .bind(n.ip)
    .bind(n.interface)
    .bind(n.platform)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn unifi_ap(app: &TestApp, id: i64, mac: &str, name: &str, ip: &str, device_type: &str, model: Option<&str>) {
    let config = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","PollingIntervalSeconds","ConnectionStatus","CreatedAt")
           VALUES ($1,'https://10.0.1.1','x','default',true,60,'Connected',now())"#,
    )
    .bind(config)
    .execute(&app.db)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "UnifiDevices" ("Id","UnifiConfigId","Mac","Name","Ip","DeviceType","Status","Model","LastSeenAt")
           VALUES ($1,$2,$3,$4,$5,$6,'Online',$7,now())"#,
    )
    .bind(id)
    .bind(config)
    .bind(mac)
    .bind(name)
    .bind(ip)
    .bind(device_type)
    .bind(model)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn connected_client(app: &TestApp, mac: &str, ip: &str, display_name: Option<&str>, icon: &str, connected: bool) {
    sqlx::query(
        r#"INSERT INTO "Clients" ("MacAddress","IpAddress","DisplayName","Icon","Source","IsConnected","TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ($1,$2,$3,$4,'Mikrotik',$5,0,0,0,0,0,0,now(),now())"#,
    )
    .bind(mac)
    .bind(ip)
    .bind(display_name)
    .bind(icon)
    .bind(connected)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn arp(app: &TestApp, device: Uuid, ip: &str, mac: &str, interface: &str) {
    sqlx::query(
        r#"INSERT INTO "ArpEntries" ("DeviceId","IpAddress","MacAddress","Interface","IsComplete","LastSeenAt") VALUES ($1,$2,$3,$4,true,now())"#,
    )
    .bind(device)
    .bind(ip)
    .bind(mac)
    .bind(interface)
    .execute(&app.db)
    .await
    .unwrap();
}

async fn bridge_host(app: &TestApp, device: Uuid, mac: &str, interface: &str, vlan: i32) {
    sqlx::query(r#"INSERT INTO "BridgeHostEntries" ("DeviceId","MacAddress","Interface","VlanId","LastSeenAt") VALUES ($1,$2,$3,$4,now())"#)
        .bind(device)
        .bind(mac)
        .bind(interface)
        .bind(vlan)
        .execute(&app.db)
        .await
        .unwrap();
}

async fn vlan(app: &TestApp, device: Uuid, id: i32, name: Option<&str>, tagged: &str, untagged: &str) {
    sqlx::query(r#"INSERT INTO "DeviceVlans" ("DeviceId","VlanId","Name","TaggedPorts","UntaggedPorts") VALUES ($1,$2,$3,$4,$5)"#)
        .bind(device)
        .bind(id)
        .bind(name)
        .bind(tagged)
        .bind(untagged)
        .execute(&app.db)
        .await
        .unwrap();
}

fn id(u: Uuid) -> Value {
    json!(u.to_string())
}

const AP_NODE: &str = "00000000-0000-0000-0000-000000000007";

#[tokio::test]
async fn empty_topology_has_no_links_and_no_internet_node() {
    let app = TestApp::new().await;
    let t = topology(&app).await;
    assert!(t.links().is_empty());
    assert!(!t.has_internet(), "no Internet node without a router");
}

#[tokio::test]
async fn devices_become_nodes_and_a_router_adds_the_internet() {
    let app = TestApp::new().await;
    add(&app, Dev { model: Some("RB4011"), ..dev("Router", "10.0.0.1", "RouterOsRouter") }).await;
    add(&app, Dev { status: "Offline", model: Some("CRS328"), ..dev("Switch", "10.0.0.2", "RouterOsSwitch") }).await;
    let t = topology(&app).await;
    assert_eq!(t.named("Router")["model"], "RB4011");
    t.named("Switch");
    assert!(t.has_internet());
}

#[tokio::test]
async fn neighbor_links_between_known_devices() {
    let app = TestApp::new().await;
    let router = add(&app, dev("Router", "10.0.0.1", "RouterOsRouter")).await;
    let switch = add(&app, dev("Switch", "10.0.0.2", "RouterOsSwitch")).await;
    let n = Neighbor { remote_device: Some(switch), identity: Some("Switch"), ip: Some("10.0.0.2"), interface: Some("ether1"), platform: Some("MikroTik") };
    link(&app, router, "ether1", n).await;
    let t = topology(&app).await;
    assert!(t.links().iter().any(|l| l["sourceDeviceId"] == id(router) && l["targetDeviceId"] == id(switch)));
}

#[tokio::test]
async fn unifi_devices_are_nodes() {
    let app = TestApp::new().await;
    unifi_ap(&app, 42, "AA:BB:CC:DD:EE:FF", "UniFi AP", "10.0.1.100", "UAP", Some("U6-Pro")).await;
    topology(&app).await.named("UniFi AP");
}

#[tokio::test]
async fn node_carries_status_and_type() {
    let app = TestApp::new().await;
    let gw = add(&app, dev("GW", "10.0.0.1", "RouterOsRouter")).await;
    let t = topology(&app).await;
    let node = t.node(|n| n["id"] == id(gw));
    assert_eq!(node["status"], "Online");
    assert_eq!(node["deviceType"], "RouterOsRouter");
    assert_eq!(node["isDiscovered"], false);
    assert!(t.has_internet());
}

#[tokio::test]
async fn unmatched_neighbor_becomes_a_discovered_node() {
    let app = TestApp::new().await;
    let router = add(&app, dev("Router", "10.0.0.1", "RouterOsRouter")).await;
    let n = Neighbor { identity: Some("MySwitch"), ip: Some("10.0.0.3"), interface: Some("ether1"), platform: Some("MikroTik CSS326"), ..Default::default() };
    link(&app, router, "ether2", n).await;
    let t = topology(&app).await;
    let discovered = t.node(|n| n["isDiscovered"] == true);
    assert_eq!(discovered["name"], "MySwitch");
    assert_eq!(discovered["deviceType"], "Switch");
}

#[tokio::test]
async fn connected_clients_hang_off_their_arp_interface() {
    let app = TestApp::new().await;
    let router = add(&app, dev("Router", "10.0.0.1", "RouterOsRouter")).await;
    connected_client(&app, "AA:BB:CC:DD:EE:01", "10.0.0.100", Some("My Laptop"), "laptop", true).await;
    arp(&app, router, "10.0.0.100", "AA:BB:CC:DD:EE:01", "ether2").await;
    let t = topology(&app).await;
    let client = t.node(|n| n["deviceType"] == "Client");
    assert_eq!(client["name"], "My Laptop");
    assert_eq!(client["icon"], "laptop");
    assert_eq!(client["isDiscovered"], false);
    assert!(t.links().iter().any(|l| l["sourceDeviceId"] == id(router) && l["localInterface"] == "ether2"));
}

#[tokio::test]
async fn disconnected_clients_are_left_out() {
    let app = TestApp::new().await;
    connected_client(&app, "AA:BB:CC:DD:EE:02", "10.0.0.101", None, "desktop", false).await;
    assert!(!topology(&app).await.nodes().iter().any(|n| n["deviceType"] == "Client"));
}

#[tokio::test]
async fn clients_prefer_the_switch_port() {
    let app = TestApp::new().await;
    let router = add(&app, dev("Router", "10.0.0.1", "RouterOsRouter")).await;
    let switch = add(&app, dev("Switch", "10.0.0.2", "RouterOsSwitch")).await;
    connected_client(&app, "AA:BB:CC:DD:EE:03", "10.0.0.100", None, "desktop", true).await;
    arp(&app, router, "10.0.0.100", "AA:BB:CC:DD:EE:03", "bridge").await;
    arp(&app, switch, "10.0.0.100", "AA:BB:CC:DD:EE:03", "ether5").await;
    let t = topology(&app).await;
    let links: Vec<&Value> = t.links().iter().filter(|l| l["localInterface"] == "ether5").collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["sourceDeviceId"], id(switch));
}

#[tokio::test]
async fn neighbors_match_known_nodes_by_identity_and_ip_without_duplicates() {
    let app = TestApp::new().await;
    let gw = add(&app, dev("gw01.example.com", "10.8.100.1", "RouterOsRouter")).await;
    let sw = add(&app, dev("sw01.example.com", "sw01.example.com", "RouterOsSwitch")).await;
    unifi_ap(&app, 7, "AA:BB:CC:DD:EE:07", "First Floor", "10.8.100.11", "uap", None).await;
    // Switch seen from the gateway via link-local IPv6 only
    let via_ll = Neighbor { identity: Some("sw01.example.com"), ip: Some("fe80::7a9a:18ff:fed5:719e"), platform: Some("MikroTik"), ..Default::default() };
    link(&app, gw, "sfp-sfpplus1", via_ll).await;
    // Gateway seen from the switch without an IP
    link(&app, sw, "sfp-sfpplus1", Neighbor { identity: Some("gw01.example.com"), platform: Some("MikroTik"), ..Default::default() }).await;
    // The UniFi AP advertises its identity without the space
    link(&app, sw, "ether3", Neighbor { identity: Some("FirstFloor"), ip: Some("10.8.100.11"), ..Default::default() }).await;

    let t = topology(&app).await;
    assert!(!t.nodes().iter().any(|n| n["isDiscovered"] == true), "{:#}", t.0["nodes"]);
    assert!(t.links().iter().any(|l| l["sourceDeviceId"] == id(sw) && l["effectiveTargetId"] == AP_NODE));
    assert!(t.links().iter().any(|l| l["effectiveTargetId"] == id(sw) || l["effectiveTargetId"] == id(gw)));
}

#[tokio::test]
async fn neighbor_in_another_domain_does_not_match_the_same_host_label() {
    let app = TestApp::new().await;
    let gw = add(&app, dev("gw01.example.com", "10.8.100.1", "RouterOsRouter")).await;
    let n = Neighbor { identity: Some("gw01.other.example"), ip: Some("10.5.250.25"), platform: Some("MikroTik"), ..Default::default() };
    link(&app, gw, "wg-aap", n).await;
    let t = topology(&app).await;
    let peer = t.node(|n| n["isDiscovered"] == true);
    assert_eq!(peer["name"], "gw01.other.example");
    assert_eq!(peer["deviceType"], "Router");
    assert_eq!(t.links().len(), 1);
    assert_eq!(t.links()[0]["isVpn"], true);
}

/// gw01 ⇄(bond)⇄ sw01 → AP; a hypervisor on a gateway port; a PC on a switch port; a wireless client
/// behind the AP. Every bridge on the path learns each MAC, so only the edge port may win.
#[tokio::test]
async fn clients_sit_on_their_bridge_edge_port_with_vlan() {
    let app = TestApp::new().await;
    let gw = add(&app, Dev { mac: Some("D0:EA:11:C5:BD:7B"), ..dev("gw01", "10.8.100.1", "RouterOsRouter") }).await;
    let sw = add(&app, Dev { mac: Some("78:9A:18:D5:71:9E"), ..dev("sw01", "10.8.100.10", "RouterOsSwitch") }).await;
    unifi_ap(&app, 7, "A8:9C:6C:D0:57:3C", "First Floor", "10.8.100.11", "uap", None).await;
    let bond = |remote: Uuid, identity: &'static str, iface: &'static str| Neighbor {
        remote_device: Some(remote),
        identity: Some(identity),
        interface: Some(iface),
        ..Default::default()
    };
    link(&app, gw, "bonding-sw01", bond(sw, "sw01", "bonding-gw01")).await;
    link(&app, sw, "bonding-gw01", bond(gw, "gw01", "bonding-sw01")).await;
    link(&app, sw, "ether3-ap01", Neighbor { identity: Some("FirstFloor"), ip: Some("10.8.100.11"), interface: Some("eth0"), ..Default::default() }).await;

    let (vm, pc, phone) = ("BC:24:11:11:ED:F8", "C8:4B:D6:CF:D1:49", "1E:C1:0C:33:2A:37");
    bridge_host(&app, gw, vm, "sfp-sfpplus10-pve01", 10).await;
    bridge_host(&app, sw, vm, "bonding-gw01", 10).await;
    bridge_host(&app, sw, pc, "ether1-dock", 100).await;
    bridge_host(&app, gw, pc, "bonding-sw01", 100).await;
    bridge_host(&app, sw, phone, "ether3-ap01", 110).await;
    bridge_host(&app, gw, phone, "bonding-sw01", 110).await;
    // Switch ARP rows borrowed from the router used to pull hypervisor VMs under the switch
    arp(&app, sw, "10.8.10.46", vm, "bonding-gw01").await;
    vlan(&app, gw, 10, Some("vlan10-kubernetes"), "bonding-sw01,sfp-sfpplus10-pve01", "").await;
    vlan(&app, gw, 100, Some("vlan100-management"), "bonding-sw01", "").await;
    vlan(&app, sw, 100, None, "bonding-gw01", "ether1-dock").await;
    for (mac, ip) in [(vm, "10.8.10.46"), (pc, "10.8.100.42"), (phone, "10.8.110.243")] {
        connected_client(&app, mac, ip, None, "desktop", true).await;
    }

    let t = topology(&app).await;
    let client_link = |mac: &str| t.link_to(&t.named(mac)["id"]).clone();

    // Proxmox MAC prefix: a hypervisor node (named after the port) sits between gw01 and the VM
    let pve = t.node(|n| n["deviceType"] == "Hypervisor").clone();
    assert_eq!(client_link(vm)["sourceDeviceId"], pve["id"]);
    let pve_link = t.link_to(&pve["id"]);
    assert_eq!(pve_link["sourceDeviceId"], id(gw));
    assert_eq!(pve_link["localInterface"], "sfp-sfpplus10-pve01");
    assert_eq!(pve_link["taggedVlans"], json!([10]));
    assert_eq!(t.named(vm)["vlanId"], 10);

    let pc_link = client_link(pc);
    assert_eq!(pc_link["sourceDeviceId"], id(sw));
    assert_eq!(pc_link["localInterface"], "ether1-dock");
    assert_eq!(pc_link["untaggedVlans"], json!([100]));

    assert_eq!(client_link(phone)["sourceDeviceId"], AP_NODE);
    assert_eq!(t.named(phone)["vlanId"], 110);

    let trunks: Vec<&Value> = t.links().iter().filter(|l| l["sourceDeviceId"] == id(gw) && l["effectiveTargetId"] == id(sw)).collect();
    assert_eq!(trunks.len(), 1);
    assert_eq!(trunks[0]["taggedVlans"], json!([10, 100]));
    assert!(t.0["vlans"].as_array().unwrap().iter().any(|v| v["id"] == 10 && v["name"] == "vlan10-kubernetes"));
}

#[tokio::test]
async fn vm_macs_on_a_port_hang_under_a_hypervisor_host() {
    let app = TestApp::new().await;
    let gw = add(&app, dev("gw01", "10.8.100.1", "RouterOsRouter")).await;
    // pve01: Mellanox host NIC, a Proxmox-OUI VM and a VM with a hand-assigned MAC
    let (host, vm, custom_vm) = ("00:02:C9:A6:09:B0", "BC:24:11:40:73:DF", "02:A0:64:F2:D3:00");
    // A port with only VMware VMs (the host itself has no IP) and a plain workstation port
    let (esx_vm, pc) = ("00:50:56:01:02:03", "C8:4B:D6:CF:D1:49");
    for (mac, port, vlan_id) in [
        (host, "sfp-sfpplus10-pve01", 100),
        (vm, "sfp-sfpplus10-pve01", 119),
        (custom_vm, "sfp-sfpplus10-pve01", 151),
        (esx_vm, "ether5-esx01", 10),
        (pc, "ether1-dock", 100),
    ] {
        bridge_host(&app, gw, mac, port, vlan_id).await;
        connected_client(&app, mac, "10.0.0.1", None, "desktop", true).await;
    }

    let t = topology(&app).await;
    let source_of = |mac: &str| t.link_to(&t.named(mac)["id"])["sourceDeviceId"].clone();
    let pve = t.named("pve01");
    assert_eq!(pve["deviceType"], "Hypervisor");
    assert_eq!(t.link_to(&pve["id"])["localInterface"], "sfp-sfpplus10-pve01");
    assert_eq!(source_of(vm), pve["id"]);
    assert_eq!(source_of(custom_vm), pve["id"]);
    let esx = t.named("esx01");
    assert_eq!(esx["deviceType"], "Hypervisor");
    assert_eq!(t.link_to(&esx["id"])["sourceDeviceId"], id(gw));
    assert_eq!(source_of(esx_vm), esx["id"]);
    assert_eq!(source_of(pc), id(gw));
    assert_eq!(t.named(pc)["deviceType"], "Client");
}
