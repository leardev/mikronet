//! /api/v1/topology — LLDP/CDP graph plus ARP/bridge-table inferred links and client leaves.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::LazyLock;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use chrono::Utc;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::Viewer;
use crate::error::{ApiResult, ok};
use crate::models::{ArpEntry, BridgeHostEntry, Client, DeviceVlan, Ts};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/api/v1/topology", get(topology))
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Node {
    id: Uuid,
    name: String,
    host: String,
    device_type: String,
    status: String,
    model: Option<String>,
    is_discovered: bool,
    icon: Option<String>,
    mac_vendor: Option<String>,
    vlan_id: Option<i32>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct Link {
    source_device_id: Uuid,
    local_interface: String,
    target_device_id: Option<Uuid>,
    remote_identity: Option<String>,
    remote_ip: Option<String>,
    remote_interface: Option<String>,
    remote_platform: Option<String>,
    last_seen_at: Ts,
    tagged_vlans: Option<Vec<i32>>,
    untagged_vlans: Option<Vec<i32>>,
    is_vpn: bool,
    effective_target_id: Option<Uuid>,
    #[serde(skip)]
    resolved: Option<Uuid>,
}

impl Link {
    #[allow(clippy::too_many_arguments)]
    fn new(src: Uuid, iface: String, target: Option<Uuid>, ri: Option<String>, rip: Option<String>, rif: Option<String>, rp: Option<String>, seen: Ts) -> Self {
        let mut l = Link {
            source_device_id: src,
            local_interface: iface,
            target_device_id: target,
            remote_identity: ri,
            remote_ip: rip,
            remote_interface: rif,
            remote_platform: rp,
            last_seen_at: seen,
            tagged_vlans: None,
            untagged_vlans: None,
            is_vpn: false,
            effective_target_id: None,
            resolved: None,
        };
        l.refresh();
        l
    }
    fn eff(&self) -> Option<Uuid> {
        self.resolved.or(self.target_device_id)
    }
    fn refresh(&mut self) {
        let li = self.local_interface.to_lowercase();
        self.is_vpn = li.starts_with("wg-") || li.starts_with("wireguard-");
        self.effective_target_id = self.eff();
    }
}

fn node(id: Uuid, name: String, host: String, dt: String, status: String, model: Option<String>, disc: bool) -> Node {
    Node { id, name, host, device_type: dt, status, model, is_discovered: disc, icon: None, mac_vendor: None, vlan_id: None }
}

fn unifi_node_id(id: i64) -> Uuid {
    Uuid::parse_str(&format!("00000000-0000-0000-0000-{id:012x}")).unwrap_or_default()
}

/// SHA-256 based name GUID in .NET byte order (new Guid(bytes)).
pub fn deterministic_guid(input: &str) -> Uuid {
    let mut h: [u8; 32] = Sha256::digest(input.as_bytes()).into();
    h[6] = (h[6] & 0x0F) | 0x50;
    h[8] = (h[8] & 0x3F) | 0x80;
    Uuid::from_bytes_le(h[..16].try_into().unwrap())
}

fn normalize_name(n: &str) -> String {
    n.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

fn first_label(n: &str) -> Option<String> {
    let dot = n.find('.')?;
    if dot > 0 && n.parse::<IpAddr>().is_err() { Some(normalize_name(&n[..dot])) } else { None }
}

fn name_keys(n: Option<&str>) -> Vec<String> {
    let Some(n) = n.filter(|n| !n.trim().is_empty()) else { return vec![] };
    let mut v = vec![format!("full:{}", normalize_name(n))];
    if let Some(l) = first_label(n) {
        v.push(format!("label:{l}"));
    }
    v
}

fn lookup_keys(id: Option<&str>) -> Vec<String> {
    let Some(id) = id.filter(|n| !n.trim().is_empty()) else { return vec![] };
    let full = normalize_name(id);
    let mut v = vec![format!("full:{full}")];
    match first_label(id) {
        Some(l) => v.push(format!("full:{l}")),
        None => v.push(format!("label:{full}")),
    }
    v
}

const VM_PREFIXES: &[&str] = &["BC:24:11", "00:50:56", "00:0C:29", "00:05:69", "00:1C:14", "00:15:5D", "00:16:3E", "52:54:00", "08:00:27", "00:1C:42"];

fn is_vm_mac(m: &str) -> bool {
    let u = m.to_uppercase();
    VM_PREFIXES.iter().any(|p| u.starts_with(p))
}

static PORT_DESC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^.*?\d+-(?P<name>[A-Za-z].*)$").unwrap());

fn port_description(p: &str) -> Option<String> {
    PORT_DESC_RE.captures(p).map(|c| c["name"].to_string())
}

fn guess_device_type(platform: Option<&str>, identity: Option<&str>) -> String {
    let s = format!("{} {}", platform.unwrap_or(""), identity.unwrap_or("")).to_lowercase();
    let tokens: Vec<&str> = s.split([' ', '.', ',', '-', '_', '/']).filter(|t| !t.is_empty()).collect();
    let any = |ps: &[&str]| tokens.iter().any(|t| ps.iter().any(|p| *t == *p || (p.ends_with('*') && t.starts_with(&p[..p.len() - 1]))));
    if any(&["switch", "css*", "crs*", "usw*"]) {
        "Switch".into()
    } else if any(&["ap", "cap", "wap", "wifi", "uap*", "u6*", "u7*"]) {
        "AccessPoint".into()
    } else if any(&["router", "ccr*", "rb*", "hex", "gw*"]) {
        "Router".into()
    } else {
        "Unknown".into()
    }
}

fn ci_contains(h: &str, n: &str) -> bool {
    h.to_lowercase().contains(&n.to_lowercase())
}

const PHYSICAL: &[&str] = &["ether", "sfp", "qsfp", "combo", "bond"];

fn is_physical(i: &str) -> bool {
    let l = i.to_lowercase();
    PHYSICAL.iter().any(|p| l.starts_with(p))
}

async fn topology(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let t = build(&ctx).await?;
    ok(serde_json::json!({ "nodes": t.nodes, "links": t.links, "vlans": t.vlans }))
}

/// Every link of the graph that is not a VPN tunnel, as (device or node, device or node).
pub async fn physical_links(ctx: &AppCtx) -> anyhow::Result<Vec<(Uuid, Uuid)>> {
    Ok(build(ctx).await?.links.iter().filter(|l| !l.is_vpn).filter_map(|l| Some((l.source_device_id, l.eff()?))).collect())
}

struct Topology {
    nodes: Vec<Node>,
    links: Vec<Link>,
    vlans: Vec<serde_json::Value>,
}

async fn build(ctx: &AppCtx) -> anyhow::Result<Topology> {
    let db = &ctx.db;
    let devices: Vec<(Uuid, String, String, String, String, Option<String>)> =
        sqlx::query_as(r#"SELECT "Id","Name","Host","DeviceType","Status","Model" FROM "Devices""#).fetch_all(db).await?;
    let mut nodes: Vec<Node> = devices.iter().map(|d| node(d.0, d.1.clone(), d.2.clone(), d.3.clone(), d.4.clone(), d.5.clone(), false)).collect();
    let unifi: Vec<(i64, Option<String>, String, Option<String>, Option<String>, String, Option<String>)> =
        sqlx::query_as(r#"SELECT "Id","Name","Mac","Ip","DeviceType","Status","Model" FROM "UnifiDevices""#).fetch_all(db).await?;
    for u in &unifi {
        nodes.push(node(
            unifi_node_id(u.0),
            u.1.clone().unwrap_or_else(|| u.2.clone()),
            u.3.clone().unwrap_or_default(),
            u.4.clone().unwrap_or_else(|| "UniFi".into()),
            u.5.clone(),
            u.6.clone(),
            false,
        ));
    }
    let raw: Vec<(Uuid, String, Option<Uuid>, Option<String>, Option<String>, Option<String>, Option<String>, Ts)> = sqlx::query_as(
        r#"SELECT "DeviceId","LocalInterface","RemoteDeviceId","RemoteIdentity","RemoteIp","RemoteInterface","RemotePlatform","LastSeenAt" FROM "TopologyLinks""#,
    )
    .fetch_all(db)
    .await?;
    let mut links: Vec<Link> = raw.into_iter().map(|r| Link::new(r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7)).collect();

    let mut known: HashSet<Uuid> = nodes.iter().map(|n| n.id).collect();
    // Neighbor resolver
    let mut by_ip: HashMap<String, Uuid> = HashMap::new();
    let mut by_name: HashMap<String, Option<Uuid>> = HashMap::new();
    let add_name = |by_name: &mut HashMap<String, Option<Uuid>>, n: Option<&str>, id: Uuid| {
        for k in name_keys(n) {
            match by_name.get(&k) {
                Some(Some(e)) if *e != id => {
                    by_name.insert(k, None);
                }
                Some(None) => {}
                _ => {
                    by_name.insert(k, Some(id));
                }
            }
        }
    };
    for n in &nodes {
        if n.host.parse::<IpAddr>().is_ok() {
            by_ip.entry(n.host.to_lowercase()).or_insert(n.id);
        } else {
            add_name(&mut by_name, Some(&n.host), n.id);
        }
        add_name(&mut by_name, Some(&n.name), n.id);
    }
    let resolve = |ip: Option<&str>, identity: Option<&str>| -> Option<Uuid> {
        if let Some(ip) = ip.filter(|i| !i.is_empty())
            && let Some(id) = by_ip.get(&ip.to_lowercase())
        {
            return Some(*id);
        }
        for k in lookup_keys(identity) {
            if let Some(m) = by_name.get(&k) {
                return *m;
            }
        }
        None
    };
    for l in links.iter_mut() {
        if l.target_device_id.is_some_and(|t| known.contains(&t)) {
            continue;
        }
        if let Some(id) = resolve(l.remote_ip.as_deref(), l.remote_identity.as_deref()) {
            l.resolved = Some(id);
            l.refresh();
            continue;
        }
        let key = format!(
            "neighbor:{}:{}",
            l.remote_identity.clone().or(l.remote_ip.clone()).unwrap_or_default(),
            l.remote_platform.clone().unwrap_or_default()
        );
        let nid = deterministic_guid(&key);
        if known.insert(nid) {
            nodes.push(node(
                nid,
                l.remote_identity.clone().or(l.remote_ip.clone()).unwrap_or_else(|| "Unknown".into()),
                l.remote_ip.clone().unwrap_or_default(),
                guess_device_type(l.remote_platform.as_deref(), l.remote_identity.as_deref()),
                "Online".into(),
                l.remote_platform.clone(),
                true,
            ));
        }
        l.resolved = Some(nid);
        l.refresh();
    }
    if nodes.iter().any(|n| n.device_type == "RouterOsRouter" || n.device_type == "Router") {
        nodes.insert(
            0,
            node(Uuid::parse_str("ffffffff-ffff-ffff-ffff-ffffffffffff").unwrap(), "Internet".into(), "".into(), "Internet".into(), "Online".into(), None, false),
        );
    }

    // Deduplicate LLDP links per target
    let type_of = |nodes: &[Node], id: Uuid| nodes.iter().find(|n| n.id == id).map(|n| n.device_type.clone()).unwrap_or_default();
    let mut best: HashMap<Uuid, usize> = HashMap::new();
    for (i, l) in links.iter().enumerate() {
        let Some(t) = l.eff() else { continue };
        if l.source_device_id == t {
            continue;
        }
        match best.get(&t) {
            None => {
                best.insert(t, i);
            }
            Some(&e) => {
                let ex = &links[e];
                let (cp, ep) = (is_physical(&l.local_interface), is_physical(&ex.local_interface));
                if cp && !ep {
                    best.insert(t, i);
                } else if !cp && !ep {
                    let et = type_of(&nodes, ex.source_device_id);
                    let ct = type_of(&nodes, l.source_device_id);
                    if ci_contains(&et, "Router") && ci_contains(&ct, "Switch") {
                        best.insert(t, i);
                    }
                }
            }
        }
    }
    let mut deduped = vec![];
    for (i, l) in links.into_iter().enumerate() {
        match l.eff() {
            None => deduped.push(l),
            Some(t) if l.source_device_id == t => {}
            Some(t) => {
                if best.get(&t) == Some(&i) {
                    deduped.push(l);
                }
            }
        }
    }
    let mut links = deduped;

    let arps = sqlx::query_as::<_, ArpEntry>(r#"SELECT * FROM "ArpEntries" WHERE "IsComplete""#).fetch_all(db).await?;
    let dev_macs: Vec<(Uuid, String)> =
        sqlx::query_as(r#"SELECT "Id", upper("MacAddress") FROM "Devices" WHERE "MacAddress" IS NOT NULL"#).fetch_all(db).await?;
    let mac_to_dev: HashMap<String, Uuid> = dev_macs.iter().map(|(i, m)| (m.clone(), *i)).collect();
    let mut with_links: HashSet<Uuid> = HashSet::new();
    for l in &links {
        with_links.insert(l.source_device_id);
        if let Some(t) = l.eff() {
            with_links.insert(t);
        }
    }
    let type_map: HashMap<Uuid, String> = nodes.iter().map(|n| (n.id, n.device_type.clone())).collect();
    let ty = |id: Uuid| type_map.get(&id).cloned().unwrap_or_default();
    let pick_downstream = |cands: &[&ArpEntry]| -> ArpEntry {
        let mut b = cands[0];
        for c in &cands[1..] {
            if ci_contains(&ty(b.device_id), "Router") && ci_contains(&ty(c.device_id), "Switch") {
                b = c;
            }
        }
        b.clone()
    };
    for (id, mac) in &dev_macs {
        if with_links.contains(id) {
            continue;
        }
        let cands: Vec<&ArpEntry> = arps.iter().filter(|a| a.mac_address == *mac && a.device_id != *id).collect();
        if cands.is_empty() {
            continue;
        }
        let b = pick_downstream(&cands);
        links.push(Link::new(b.device_id, b.interface.clone().unwrap_or_default(), Some(*id), None, None, None, None, Utc::now()));
        with_links.insert(*id);
    }

    let connected = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" WHERE "IsConnected""#).fetch_all(db).await?;
    let mut arp_by_mac: HashMap<String, ArpEntry> = HashMap::new();
    for a in arps.iter().filter(|a| known.contains(&a.device_id)) {
        match arp_by_mac.get(&a.mac_address) {
            None => {
                arp_by_mac.insert(a.mac_address.clone(), a.clone());
            }
            Some(e) => {
                if ci_contains(&ty(e.device_id), "Router") && ci_contains(&ty(a.device_id), "Switch") {
                    arp_by_mac.insert(a.mac_address.clone(), a.clone());
                }
            }
        }
    }
    let switches: HashSet<Uuid> = nodes.iter().filter(|n| ci_contains(&n.device_type, "Switch")).map(|n| n.id).collect();
    let mut router_iface_switch: HashMap<(Uuid, String), Uuid> = HashMap::new();
    for l in &links {
        if let Some(t) = l.eff().filter(|t| switches.contains(t)) {
            router_iface_switch.entry((l.source_device_id, l.local_interface.clone())).or_insert(t);
        }
    }
    for a in &arps {
        let Some(i) = a.interface.as_ref().filter(|i| !i.is_empty()) else { continue };
        let Some(t) = mac_to_dev.get(&a.mac_address).filter(|t| switches.contains(t)) else { continue };
        router_iface_switch.entry((a.device_id, i.clone())).or_insert(*t);
    }
    let mut infra_mac: HashMap<String, Uuid> = HashMap::new();
    for u in &unifi {
        let nid = unifi_node_id(u.0);
        if known.contains(&nid) {
            infra_mac.entry(u.2.to_uppercase()).or_insert(nid);
        }
    }
    for (id, mac) in &dev_macs {
        infra_mac.entry(mac.to_uppercase()).or_insert(*id);
    }
    let unifi_macs: HashSet<String> = unifi.iter().map(|u| u.2.to_uppercase()).collect();
    for u in &unifi {
        let nid = unifi_node_id(u.0);
        if !known.contains(&nid) || with_links.contains(&nid) {
            continue;
        }
        let m = u.2.to_uppercase();
        let cands: Vec<&ArpEntry> = arps.iter().filter(|a| a.mac_address == m && known.contains(&a.device_id) && a.device_id != nid).collect();
        if cands.is_empty() {
            continue;
        }
        let b = pick_downstream(&cands);
        links.push(Link::new(b.device_id, b.interface.clone().unwrap_or_default(), Some(nid), None, None, None, None, Utc::now()));
        with_links.insert(nid);
    }

    let bridge: Vec<BridgeHostEntry> = sqlx::query_as::<_, BridgeHostEntry>(r#"SELECT * FROM "BridgeHostEntries""#)
        .fetch_all(db)
        .await?
        .into_iter()
        .filter(|b| known.contains(&b.device_id))
        .collect();
    let managed: HashSet<Uuid> = devices.iter().map(|d| d.0).collect();
    let mut port_peer: HashMap<(Uuid, String), Uuid> = HashMap::new();
    for l in &links {
        if let Some(t) = l.eff()
            && !l.local_interface.is_empty()
        {
            port_peer.entry((l.source_device_id, l.local_interface.clone())).or_insert(t);
        }
    }
    for h in &bridge {
        if let Some(infra) = infra_mac.get(&h.mac_address.to_uppercase())
            && *infra != h.device_id
        {
            port_peer.entry((h.device_id, h.interface.clone())).or_insert(*infra);
        }
    }
    let locate = |mac: &str| -> Option<(Uuid, String, Option<i32>)> {
        let entries: Vec<&BridgeHostEntry> = bridge.iter().filter(|b| b.mac_address.eq_ignore_ascii_case(mac)).collect();
        if entries.is_empty() {
            return None;
        }
        let vlan = entries.iter().find_map(|e| e.vlan_id);
        if let Some(e) = entries.iter().find(|e| !port_peer.contains_key(&(e.device_id, e.interface.clone()))) {
            return Some((e.device_id, e.interface.clone(), e.vlan_id.or(vlan)));
        }
        let peers: Vec<Uuid> = entries.iter().map(|e| port_peer[&(e.device_id, e.interface.clone())]).collect();
        let unmanaged = peers.iter().find(|p| !managed.contains(p)).copied();
        Some((unmanaged.unwrap_or(peers[0]), String::new(), vlan))
    };

    let mut edge_clients: Vec<(Uuid, String, usize)> = vec![];
    for c in &connected {
        let mu = c.mac_address.to_uppercase();
        if mac_to_dev.contains_key(&mu) || unifi_macs.contains(&mu) {
            continue;
        }
        let cid = deterministic_guid(&format!("client:{}", c.mac_address));
        if !known.insert(cid) {
            continue;
        }
        let loc = locate(&mu);
        let mut n = node(
            cid,
            c.display_name.clone().or(c.hostname.clone()).unwrap_or_else(|| c.mac_address.clone()),
            c.ip_address.clone().unwrap_or_default(),
            "Client".into(),
            "Online".into(),
            None,
            false,
        );
        n.icon = Some(crate::services::device_types::effective_for_client(c).0);
        n.mac_vendor = c.mac_vendor.clone();
        n.vlan_id = loc.as_ref().and_then(|l| l.2);
        nodes.push(n);
        if let Some(up) = c.uplink_device_mac.as_ref().filter(|u| !u.is_empty()).and_then(|u| infra_mac.get(&u.to_uppercase())) {
            links.push(Link::new(*up, String::new(), Some(cid), None, None, None, None, c.last_seen_at));
        } else if let Some((parent, port, _)) = loc {
            links.push(Link::new(parent, port.clone(), Some(cid), None, None, None, None, c.last_seen_at));
            if !port.is_empty() {
                edge_clients.push((cid, mu.clone(), links.len() - 1));
            }
        } else if let Some(a) = arp_by_mac.get(&c.mac_address) {
            let mut parent = a.device_id;
            let mut iface = a.interface.clone().unwrap_or_default();
            if let Some(i) = a.interface.as_ref().filter(|i| !i.is_empty())
                && ci_contains(&ty(a.device_id), "Router")
                && let Some(sw) = router_iface_switch.get(&(a.device_id, i.clone()))
            {
                parent = *sw;
                iface = String::new();
            }
            links.push(Link::new(parent, iface, Some(cid), None, None, None, None, c.last_seen_at));
        }
    }

    // Hypervisors: VM MACs on a port mean a host sits behind it
    let mut ports: Vec<((Uuid, String), Vec<(Uuid, String, usize)>)> = vec![];
    for ec in &edge_clients {
        let l = &links[ec.2];
        let k = (l.source_device_id, l.local_interface.clone());
        match ports.iter_mut().find(|(pk, _)| *pk == k) {
            Some((_, v)) => v.push(ec.clone()),
            None => ports.push((k, vec![ec.clone()])),
        }
    }
    for ((parent, port), members) in ports {
        if !members.iter().any(|m| is_vm_mac(&m.1)) {
            continue;
        }
        let hosts: Vec<&(Uuid, String, usize)> = members.iter().filter(|m| !is_vm_mac(&m.1) && !crate::services::net::is_locally_administered_mac(&m.1)).collect();
        if hosts.len() > 1 {
            continue;
        }
        let fallback = port_description(&port).unwrap_or_else(|| "Hypervisor".into());
        let host_id;
        if hosts.len() == 1 {
            host_id = hosts[0].0;
            if let Some(n) = nodes.iter_mut().find(|n| n.id == host_id) {
                let has_name = !n.name.eq_ignore_ascii_case(&hosts[0].1);
                n.device_type = "Hypervisor".into();
                if !has_name {
                    n.name = fallback.clone();
                }
            }
        } else {
            host_id = deterministic_guid(&format!("hypervisor:{parent}:{port}"));
            nodes.push(node(host_id, fallback.clone(), "".into(), "Hypervisor".into(), "Online".into(), None, false));
            links.push(Link::new(parent, port.clone(), Some(host_id), None, None, None, None, Utc::now()));
        }
        for m in members.iter().filter(|m| m.0 != host_id) {
            links[m.2].source_device_id = host_id;
            links[m.2].local_interface = String::new();
            links[m.2].refresh();
        }
    }

    let vlans = sqlx::query_as::<_, DeviceVlan>(r#"SELECT * FROM "DeviceVlans" ORDER BY "VlanId""#).fetch_all(db).await?;
    let mut port_vlans: HashMap<(Uuid, String), (Vec<i32>, Vec<i32>)> = HashMap::new();
    for v in &vlans {
        for p in v.tagged_ports.split(',').filter(|x| !x.is_empty()) {
            port_vlans.entry((v.device_id, p.to_string())).or_default().0.push(v.vlan_id);
        }
        for p in v.untagged_ports.split(',').filter(|x| !x.is_empty()) {
            port_vlans.entry((v.device_id, p.to_string())).or_default().1.push(v.vlan_id);
        }
    }
    for l in links.iter_mut() {
        if let Some((t, u)) = port_vlans.get(&(l.source_device_id, l.local_interface.clone())) {
            l.tagged_vlans = Some(t.clone());
            l.untagged_vlans = Some(u.clone());
        }
    }
    let mut vlan_names: Vec<serde_json::Value> = vec![];
    let mut seen: HashSet<i32> = HashSet::new();
    for v in vlans.iter().filter(|v| v.name.is_some()) {
        if seen.insert(v.vlan_id) {
            vlan_names.push(serde_json::json!({ "id": v.vlan_id, "name": v.name }));
        }
    }
    Ok(Topology { nodes, links, vlans: vlan_names })
}

#[cfg(test)]
mod tests {
    #[test]
    fn guess() {
        assert_eq!(super::guess_device_type(Some("MikroTik"), Some("CRS326")), "Switch");
        assert_eq!(super::guess_device_type(None, Some("appeldorn")), "Unknown");
        assert_eq!(super::port_description("sfp-sfpplus10-pve01").as_deref(), Some("pve01"));
    }
}
