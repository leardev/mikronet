//! Polls RouterOS routers and CRS switches over persistent API connections.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use tokio::sync::Mutex;
use uuid::Uuid;

use super::routeros_client::{RouterOsClient, Row, read_age};
use super::types::*;
use crate::models::Device;
use crate::services::net::is_link_local_ip;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const LIVENESS_PROBE_AFTER: Duration = Duration::from_secs(30);
const DEFAULT_ROUTE4_QUERY: &str = "?dst-address=0.0.0.0/0";
const DEFAULT_ROUTE6_QUERY: &str = "?dst-address=::/0";

pub type SharedClient = Arc<Mutex<RouterOsClient>>;

#[derive(Default)]
pub struct RouterOsPoller {
    clients: DashMap<Uuid, SharedClient>,
}

fn get<'a>(row: &'a Row, key: &str) -> Option<&'a str> {
    row.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
}

fn is_true(row: &Row, key: &str) -> bool {
    row.get(key).map(String::as_str) == Some("true")
}

fn split_csv(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

fn strip_prefix_len(cidr: &str) -> String {
    match cidr.find('/') {
        Some(i) if i > 0 => cidr[..i].to_string(),
        _ => cidr.to_string(),
    }
}

pub fn can_poll(device_type: &str) -> bool {
    matches!(device_type, "RouterOsRouter" | "RouterOsSwitch")
}

impl RouterOsPoller {
    pub fn invalidate_cache(&self, device_id: Option<Uuid>) {
        for e in self.clients.iter() {
            if device_id.is_none_or(|d| d == *e.key()) {
                if let Ok(mut c) = e.value().try_lock() {
                    c.invalidate_cache();
                } else {
                    // Busy polling: drop it so the next poll reconnects with an empty cache
                    let c = e.value().clone();
                    tokio::spawn(async move { c.lock().await.invalidate_cache() });
                }
            }
        }
    }

    pub fn dispose_connection(&self, device_id: Uuid) {
        self.clients.remove(&device_id);
    }

    /// The persistent connection for a device (used for traffic and DNS cache reads too).
    pub async fn connection(&self, device: &Device, password: &str) -> anyhow::Result<SharedClient> {
        if let Some(existing) = self.clients.get(&device.id).map(|e| e.value().clone()) {
            let alive = {
                let mut c = existing.lock().await;
                if c.last_activity.elapsed() < LIVENESS_PROBE_AFTER {
                    true
                } else {
                    c.execute("/system/identity/print", &[]).await.is_ok()
                }
            };
            if alive {
                return Ok(existing);
            }
            self.clients.remove(&device.id);
        }
        let mut c = RouterOsClient::connect(&device.host, device.port as u16, CONNECT_TIMEOUT).await?;
        c.login(&device.username, password).await?;
        let shared = Arc::new(Mutex::new(c));
        self.clients.insert(device.id, shared.clone());
        Ok(shared)
    }

    pub async fn poll(&self, ctx: &DevicePollContext<'_>) -> anyhow::Result<DevicePollResult> {
        let device = ctx.device;
        let shared = self.connection(device, &ctx.password).await?;
        let mut client = shared.lock().await;
        let c = &mut *client;

        let mut r = DevicePollResult::default();
        poll_system_info(c, device, &mut r).await?;
        let lan = fetch_lan_interfaces(c, device).await;
        let own = fetch_own_ips(c).await;
        let (arp, unresolved) = poll_arp_entries(c, device, &lan, &own, ctx.known_mac_ips).await;
        let dhcp = match c.execute("/ip/dhcp-server/lease/print", &[]).await {
            Ok(rows) => parse_dhcp_leases(&rows),
            Err(_) => DhcpLeaseIdentities::default(),
        };
        if ctx.collect_topology {
            let types = fetch_interface_types(c).await;
            r.neighbors = match c.execute_cached("/ip/neighbor/print", read_age::DYNAMIC, &[]).await {
                Ok(rows) => parse_neighbors(&rows, &types),
                Err(_) => vec![],
            };
            r.bridge_hosts = match c.execute_cached("/interface/bridge/host/print", read_age::DYNAMIC, &[]).await {
                Ok(rows) => parse_bridge_hosts(&rows),
                Err(_) => vec![],
            };
            let bv = c.execute_cached("/interface/bridge/vlan/print", read_age::CONFIG, &[]).await.unwrap_or_default();
            let vi = c.execute_cached("/interface/vlan/print", read_age::CONFIG, &[]).await.unwrap_or_default();
            r.vlans = parse_vlans(&bv, &vi, &types);
        }
        if device.device_type == "RouterOsRouter" {
            r.wan_info = poll_wan_info(c, device).await;
        }
        r.arp_entries = arp;
        r.unresolved_arp_ips = unresolved;
        r.dhcp_hostnames = dhcp.hostnames;
        r.dhcp_vendor_classes = dhcp.vendor_classes;
        r.dhcp_bound_macs = dhcp.bound_macs;
        r.lan_interfaces = lan;
        r.own_ip_addresses = own;
        Ok(r)
    }
}

async fn poll_system_info(c: &mut RouterOsClient, device: &Device, r: &mut DevicePollResult) -> anyhow::Result<()> {
    if let Some(res) = c.execute_single("/system/resource/print").await? {
        r.cpu_usage = res.get("cpu-load").and_then(|v| v.parse().ok());
        if let (Some(free), Some(total)) =
            (res.get("free-memory").and_then(|v| v.parse::<i64>().ok()), res.get("total-memory").and_then(|v| v.parse::<i64>().ok()))
        {
            r.memory_total = Some(total);
            r.memory_used = Some(total - free);
        }
        r.uptime_seconds = res.get("uptime").map(|u| parse_routeros_uptime(u));
        r.model = res.get("board-name").cloned();
        r.firmware_version = res.get("version").cloned();
    }
    if let Ok(rb) = c.execute_cached("/system/routerboard/print", read_age::CONNECTION, &[]).await {
        if let Some(rb) = rb.first() {
            if let Some(s) = rb.get("serial-number") {
                r.serial_number = Some(s.clone());
            }
            if let Some(m) = rb.get("model") {
                r.model = Some(m.clone());
            }
        }
    }
    if device.mac_address.is_none() {
        if let Ok(ifaces) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await {
            r.mac_address = ifaces
                .iter()
                .find(|i| i.contains_key("mac-address") && i.get("type").map(String::as_str) == Some("ether"))
                .and_then(|i| i.get("mac-address").cloned());
        }
    }
    Ok(())
}

async fn list_members(c: &mut RouterOsClient, lists: &[String]) -> Option<Vec<String>> {
    let members = c.execute_cached("/interface/list/member/print", read_age::CONFIG, &[]).await.ok()?;
    Some(
        members
            .iter()
            .filter(|m| m.get("list").is_some_and(|l| lists.iter().any(|x| x.eq_ignore_ascii_case(l))))
            .filter_map(|m| m.get("interface").filter(|i| !i.trim().is_empty()).cloned())
            .collect(),
    )
}

const LAN_INTERFACE_TYPES: &[&str] = &["ether", "bridge", "vlan", "bonding", "slave"];

async fn fetch_lan_interfaces(c: &mut RouterOsClient, device: &Device) -> CiSet {
    let mut lan = CiSet::new();
    let mut wan = CiSet::new();
    if let Some(wl) = device.wan_interface_list.as_ref().filter(|s| !s.trim().is_empty()) {
        if let Some(m) = list_members(c, &split_csv(wl)).await {
            for i in &m {
                wan.insert(i);
            }
        }
    }
    let auto_wan = wan.is_empty();
    if auto_wan {
        let detected = detect_wan_interfaces_remote(c).await;
        wan.extend(detected.iter());
    }
    if let Some(ll) = device.lan_interface_list.as_ref().filter(|s| !s.trim().is_empty()) {
        if let Some(m) = list_members(c, &split_csv(ll)).await {
            for i in &m {
                lan.insert(i);
            }
        }
        if !auto_wan {
            lan.except_with(&wan);
        }
        if !lan.is_empty() {
            return lan;
        }
        tracing::warn!(
            "Device {}: configured LAN list '{}' resolved no interfaces — falling back to auto-detect",
            device.name,
            ll
        );
    }
    if let Ok(ifaces) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await {
        for i in ifaces.iter() {
            let (Some(name), Some(t)) = (i.get("name"), i.get("type")) else { continue };
            if is_true(i, "disabled") {
                continue;
            }
            if LAN_INTERFACE_TYPES.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                lan.insert(name);
            }
        }
    }
    let mut without = lan.clone();
    without.except_with(&wan);
    if !without.is_empty() || !auto_wan {
        lan = without;
    }
    lan
}

async fn detect_wan_interfaces_remote(c: &mut RouterOsClient) -> CiSet {
    async fn try_fetch(c: &mut RouterOsClient, cmd: &str, words: &[&str]) -> Vec<Row> {
        c.execute_cached(cmd, read_age::DYNAMIC, words).await.map(|r| (*r).clone()).unwrap_or_default()
    }
    let routes = try_fetch(c, "/ip/route/print", &[DEFAULT_ROUTE4_QUERY]).await;
    let routes6 = try_fetch(c, "/ipv6/route/print", &[DEFAULT_ROUTE6_QUERY]).await;
    let dhcp_clients = try_fetch(c, "/ip/dhcp-client/print", &[]).await;
    let pppoe = try_fetch(c, "/interface/pppoe-client/print", &[]).await;
    let dhcp_servers = try_fetch(c, "/ip/dhcp-server/print", &[]).await;
    detect_wan_interfaces(&routes, &routes6, &dhcp_clients, &pppoe, &dhcp_servers)
}

/// The interface of every active default route, DHCP clients and PPPoE clients; never a DHCP server's interface.
pub fn detect_wan_interfaces(routes: &[Row], routes6: &[Row], dhcp_clients: &[Row], pppoe: &[Row], dhcp_servers: &[Row]) -> CiSet {
    let mut wan = CiSet::new();
    for (rows, dst_default) in [(routes, "0.0.0.0/0"), (routes6, "::/0")] {
        for r in rows {
            if r.get("dst-address").map(String::as_str) != Some(dst_default) || !is_true(r, "active") {
                continue;
            }
            if r.get("routing-table").is_some_and(|t| t != "main") {
                continue;
            }
            let mut iface = match r.get("interface").filter(|i| !i.is_empty()) {
                Some(i) => Some(i.clone()),
                None => match r.get("immediate-gw") {
                    Some(igw) => interface_from_gateway(Some(igw)),
                    None => None,
                },
            };
            if iface.is_none() {
                if let Some(gw) = r.get("gateway") {
                    iface = interface_from_gateway(Some(gw));
                }
            }
            if let Some(i) = iface.filter(|i| !i.trim().is_empty()) {
                wan.insert(&i);
            }
        }
    }
    for c in dhcp_clients {
        if !is_true(c, "disabled") {
            if let Some(i) = c.get("interface").filter(|i| !i.trim().is_empty()) {
                wan.insert(i);
            }
        }
    }
    for p in pppoe {
        if is_true(p, "disabled") {
            continue;
        }
        if let Some(n) = p.get("name").filter(|i| !i.trim().is_empty()) {
            wan.insert(n);
        }
        if let Some(i) = p.get("interface").filter(|i| !i.trim().is_empty()) {
            wan.insert(i);
        }
    }
    for s in dhcp_servers {
        if !is_true(s, "disabled") {
            if let Some(i) = s.get("interface") {
                wan.remove(i);
            }
        }
    }
    wan
}

async fn fetch_own_ips(c: &mut RouterOsClient) -> CiSet {
    let mut own = CiSet::new();
    for cmd in ["/ip/address/print", "/ipv6/address/print"] {
        if let Ok(rows) = c.execute_cached(cmd, read_age::DYNAMIC, &[]).await {
            for a in rows.iter() {
                if let Some(cidr) = a.get("address") {
                    own.insert(&strip_prefix_len(cidr));
                }
            }
        }
    }
    own
}

struct Candidate {
    ip4: Option<String>,
    ip4_complete: bool,
    ip6s: Vec<String>,
    iface: Option<String>,
    all_ip4s: CiSet,
}

async fn poll_arp_entries(
    c: &mut RouterOsClient,
    device: &Device,
    lan: &CiSet,
    own: &CiSet,
    known: Option<&CiMap<KnownMacInfo>>,
) -> (Vec<PolledArpEntry>, CiSet) {
    let mut unresolved = CiSet::new();
    let arp_list = match c.execute("/ip/arp/print", &[]).await {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("Failed to fetch ARP table from {}: {e}", device.name);
            return (vec![], unresolved);
        }
    };
    let nd_list = c.execute("/ipv6/neighbor/print", &[]).await.unwrap_or_default();

    // Insertion-ordered candidates (Dictionary enumeration order in .NET is insertion order)
    let mut order: Vec<String> = vec![];
    let mut cands: CiMap<Candidate> = CiMap::new();
    let mut link_local: CiMap<String> = CiMap::new();

    for arp in &arp_list {
        let Some(ip) = arp.get("address") else { continue };
        if is_link_local_ip(ip) || own.contains(ip) {
            continue;
        }
        let iface = arp.get("interface").cloned();
        if !lan.is_empty() && iface.as_ref().is_none_or(|i| !lan.contains(i)) {
            continue;
        }
        let Some(mac) = arp.get("mac-address").filter(|m| !m.trim().is_empty()) else {
            unresolved.insert(ip);
            continue;
        };
        let complete = arp.get("complete").map(String::as_str) != Some("false");
        match cands.get_mut(mac) {
            None => {
                let mut all = CiSet::new();
                all.insert(ip);
                order.push(mac.clone());
                cands.insert(mac, Candidate { ip4: Some(ip.clone()), ip4_complete: complete, ip6s: vec![], iface, all_ip4s: all });
            }
            Some(cd) => {
                cd.all_ip4s.insert(ip);
                if complete && !cd.ip4_complete {
                    cd.ip4 = Some(ip.clone());
                    cd.ip4_complete = true;
                    if iface.is_some() {
                        cd.iface = iface;
                    }
                }
            }
        }
    }

    for nd in &nd_list {
        let Some(ip) = nd.get("address") else { continue };
        let mac = nd.get("mac-address").filter(|m| !m.trim().is_empty());
        if is_link_local_ip(ip) {
            if let Some(m) = mac {
                if !link_local.contains_key(m) {
                    link_local.insert(m, ip.clone());
                }
            }
            continue;
        }
        if own.contains(ip) {
            continue;
        }
        let iface = nd.get("interface").cloned();
        if !lan.is_empty() && iface.as_ref().is_none_or(|i| !lan.contains(i)) {
            continue;
        }
        let status = nd.get("status").map(String::as_str);
        let Some(mac) = mac.filter(|_| !matches!(status, Some("failed") | Some("noarp"))) else {
            unresolved.insert(ip);
            continue;
        };
        match cands.get_mut(mac) {
            None => {
                order.push(mac.clone());
                cands.insert(mac, Candidate { ip4: None, ip4_complete: false, ip6s: vec![ip.clone()], iface, all_ip4s: CiSet::new() });
            }
            Some(cd) => {
                if cd.ip6s.len() < 10 && !cd.ip6s.iter().any(|x| x.eq_ignore_ascii_case(ip)) {
                    cd.ip6s.push(ip.clone());
                }
                if cd.iface.is_none() && iface.is_some() {
                    cd.iface = iface;
                }
            }
        }
    }

    let mut bridge_hostnames: CiMap<String> = CiMap::new();
    if device.device_type == "RouterOsSwitch" {
        if let Ok(hosts) = c.execute_cached("/interface/bridge/host/print", read_age::DYNAMIC, &[]).await {
            for h in hosts.iter() {
                let Some(mac) = h.get("mac-address") else { continue };
                if is_true(h, "local") || h.get("dynamic").map(String::as_str) == Some("false") {
                    continue;
                }
                if mac.len() >= 2 && u8::from_str_radix(&mac[..2], 16).map(|b| b & 1 != 0).unwrap_or(false) {
                    continue;
                }
                let port = h.get("on-interface").cloned();
                if let Some(ex) = cands.get_mut(mac).filter(|e| e.ip4.is_some()) {
                    if ex.iface.is_none() && port.is_some() {
                        ex.iface = port;
                    }
                } else if let Some(k) = known.and_then(|k| k.get(&mac.to_uppercase())) {
                    let mut ip6s = vec![];
                    if let Some(v6) = &k.ip6 {
                        for a in v6.split(',').filter(|x| !x.is_empty()) {
                            if !ip6s.iter().any(|x: &String| x.eq_ignore_ascii_case(a)) {
                                ip6s.push(a.to_string());
                            }
                        }
                    }
                    let mut all = CiSet::new();
                    all.insert(&k.ip4);
                    if !cands.contains_key(mac) {
                        order.push(mac.clone());
                    }
                    cands.insert(mac, Candidate { ip4: Some(k.ip4.clone()), ip4_complete: true, ip6s, iface: port, all_ip4s: all });
                    if let Some(hn) = &k.hostname {
                        bridge_hostnames.insert(&mac.to_uppercase(), hn.clone());
                    }
                }
            }
        }
    }

    let mut result = vec![];
    let mut seen = HashSet::new();
    for mac in order {
        if !seen.insert(mac.to_lowercase()) {
            continue;
        }
        let Some(cd) = cands.get(&mac) else { continue };
        let Some(primary) = cd.ip4.clone().or_else(|| cd.ip6s.first().cloned()) else { continue };
        result.push(PolledArpEntry {
            mac_address: mac.clone(),
            ip_address: Some(primary),
            ipv6_addresses: if cd.ip6s.is_empty() { None } else { Some(cd.ip6s.join(",")) },
            interface: cd.iface.clone(),
            hostname: bridge_hostnames.get(&mac.to_uppercase()).cloned(),
            is_complete: cd.ip4.is_some() && cd.ip4_complete,
            all_ipv4_addresses: cd.all_ip4s.clone(),
            link_local_ipv6: link_local.get(&mac).cloned(),
        });
    }
    for e in &result {
        for ip4 in e.all_ipv4_addresses.iter() {
            unresolved.remove(ip4);
        }
        if let Some(ip) = &e.ip_address {
            unresolved.remove(ip);
        }
        if let Some(v6) = &e.ipv6_addresses {
            for ip in v6.split(',').filter(|x| !x.is_empty()) {
                unresolved.remove(ip);
            }
        }
    }
    (result, unresolved)
}

#[derive(Default, Debug)]
pub struct DhcpLeaseIdentities {
    pub hostnames: CiMap<String>,
    pub vendor_classes: CiMap<String>,
    pub bound_macs: CiSet,
}

pub fn parse_dhcp_leases(leases: &[Row]) -> DhcpLeaseIdentities {
    let mut out = DhcpLeaseIdentities::default();
    for lease in leases {
        let Some(mac) = lease.get("mac-address").filter(|m| !m.trim().is_empty()) else { continue };
        let hostname = get(lease, "host-name").or_else(|| get(lease, "comment")).map(str::to_string);
        let vendor = get(lease, "class-id").map(str::to_string);
        let mac_upper = mac.to_uppercase();
        let bound = lease.get("status").is_some_and(|s| s.eq_ignore_ascii_case("bound"));
        if out.bound_macs.contains(&mac_upper) && !bound {
            continue;
        }
        if bound {
            out.bound_macs.insert(&mac_upper);
        }
        if hostname.is_none() && vendor.is_none() && !bound {
            continue;
        }
        match hostname {
            Some(h) => out.hostnames.insert(&mac_upper, h),
            None if bound => {
                out.hostnames.remove(&mac_upper);
            }
            None => {}
        }
        match vendor {
            Some(v) => out.vendor_classes.insert(&mac_upper, v),
            None if bound => {
                out.vendor_classes.remove(&mac_upper);
            }
            None => {}
        }
    }
    out
}

const PHYSICAL_INTERFACE_TYPES: &[&str] = &["ether", "wlan", "wifi"];

async fn fetch_interface_types(c: &mut RouterOsClient) -> CiMap<String> {
    let mut t = CiMap::new();
    if let Ok(rows) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await {
        for r in rows.iter() {
            if let (Some(n), Some(ty)) = (r.get("name"), r.get("type")) {
                t.insert(n, ty.clone());
            }
        }
    }
    t
}

pub fn parse_neighbors(rows: &[Row], types: &CiMap<String>) -> Vec<PolledNeighbor> {
    struct P<'a> {
        row: &'a Row,
        key: String,
        local: String,
        is_link: bool,
        ipv4: Option<String>,
        mac: Option<String>,
    }
    let is_type = |name: &str, t: &str| -> bool {
        if !types.is_empty() {
            types.get(name).is_some_and(|x| x.eq_ignore_ascii_case(t))
        } else {
            name.to_lowercase().starts_with(t)
        }
    };
    let parsed: Vec<P> = rows
        .iter()
        .map(|row| {
            let chain: Vec<String> = get(row, "interface").map(split_csv).unwrap_or_default();
            let bond = chain.iter().find(|c| is_type(c, "bond")).cloned();
            let physical = chain
                .iter()
                .find(|c| {
                    if !types.is_empty() {
                        let t = types.get(c).cloned().unwrap_or_default();
                        PHYSICAL_INTERFACE_TYPES.iter().any(|p| p.eq_ignore_ascii_case(&t))
                    } else {
                        chain.len() > 1 && **c == chain[0]
                    }
                })
                .cloned();
            let mac = get(row, "mac-address").map(|m| m.to_uppercase());
            let address = get(row, "address");
            P {
                row,
                key: get(row, "identity").map(str::to_string).or(mac.clone()).or(address.map(str::to_string)).unwrap_or_default(),
                local: bond.clone().or(physical.clone()).or(chain.first().cloned()).unwrap_or_else(|| "unknown".into()),
                is_link: bond.is_some() || physical.is_some(),
                ipv4: get(row, "address4").map(str::to_string).or_else(|| address.filter(|a| !a.contains(':')).map(str::to_string)),
                mac,
            }
        })
        .collect();

    // GroupBy keeps first-appearance order of keys
    let mut groups: Vec<(String, Vec<&P>)> = vec![];
    for p in &parsed {
        match groups.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&p.key)) {
            Some((_, v)) => v.push(p),
            None => groups.push((p.key.clone(), vec![p])),
        }
    }
    let remote_port = |chain: Option<&str>| -> Option<String> {
        let chain = chain?;
        let parts: Vec<&str> = chain.split('/').map(str::trim).filter(|x| !x.is_empty()).collect();
        parts.iter().find(|p| p.to_lowercase().starts_with("bond")).or(parts.last()).map(|s| s.to_string())
    };
    let mut result = vec![];
    for (_, group) in groups {
        let ipv4 = group.iter().find_map(|p| p.ipv4.clone());
        let links: Vec<&&P> = group.iter().filter(|p| p.is_link).collect();
        let chosen: Vec<&P> = if !links.is_empty() {
            let mut seen: Vec<String> = vec![];
            let mut out = vec![];
            for p in links {
                if !seen.iter().any(|s| s.eq_ignore_ascii_case(&p.local)) {
                    seen.push(p.local.clone());
                    out.push(*p);
                }
            }
            out
        } else {
            let mut g = group.clone();
            g.sort_by_key(|p| p.ipv4.is_none());
            vec![g[0]]
        };
        for p in chosen {
            result.push(PolledNeighbor {
                local_interface: p.local.clone(),
                remote_identity: get(p.row, "identity").map(str::to_string),
                remote_ip: ipv4.clone().or_else(|| get(p.row, "address6").map(str::to_string)).or_else(|| get(p.row, "address").map(str::to_string)),
                remote_interface: remote_port(get(p.row, "interface-name")),
                remote_platform: get(p.row, "platform").map(|s| s.trim_end_matches([',', ' ']).to_string()),
                remote_mac: p.mac.clone(),
            });
        }
    }
    result
}

pub fn parse_bridge_hosts(rows: &[Row]) -> Vec<PolledBridgeHost> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for row in rows {
        let Some(mac) = get(row, "mac-address").filter(|m| m.len() == 17) else { continue };
        if get(row, "local") == Some("true") {
            continue;
        }
        if u8::from_str_radix(&mac[..2], 16).map(|b| b & 1 != 0).unwrap_or(true) {
            continue;
        }
        let Some(port) = get(row, "on-interface").or_else(|| get(row, "interface")) else { continue };
        let vid = get(row, "vid").and_then(|v| v.parse::<i32>().ok());
        let mac = mac.to_uppercase();
        if seen.insert((mac.clone(), port.to_string(), vid)) {
            out.push(PolledBridgeHost { mac_address: mac, interface: port.to_string(), vlan_id: vid });
        }
    }
    out
}

/// Sorted, case-insensitively deduplicated port list (SortedSet with OrdinalIgnoreCase).
fn ci_sorted_insert(set: &mut BTreeMap<String, String>, v: &str) {
    set.entry(v.to_lowercase()).or_insert_with(|| v.to_string());
}

pub fn parse_vlans(bridge_vlans: &[Row], vlan_ifaces: &[Row], types: &CiMap<String>) -> Vec<PolledVlan> {
    let mut ports: BTreeMap<i32, (BTreeMap<String, String>, BTreeMap<String, String>)> = BTreeMap::new();
    for row in bridge_vlans.iter().filter(|r| get(r, "dynamic") != Some("true")) {
        let bridge = get(row, "bridge");
        let tagged: Vec<String> = get(row, "current-tagged")
            .or_else(|| get(row, "tagged"))
            .map(split_csv)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| Some(p.as_str()) != bridge)
            .collect();
        let untagged: Vec<String> = get(row, "current-untagged")
            .or_else(|| get(row, "untagged"))
            .map(split_csv)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| Some(p.as_str()) != bridge)
            .collect();
        for id in expand_vlan_ids(get(row, "vlan-ids")) {
            let e = ports.entry(id).or_default();
            for t in &tagged {
                ci_sorted_insert(&mut e.0, t);
            }
            for u in &untagged {
                ci_sorted_insert(&mut e.1, u);
            }
        }
    }
    let mut names: HashMap<i32, String> = HashMap::new();
    for row in vlan_ifaces {
        let (Some(id), Some(name)) = (get(row, "vlan-id").and_then(|v| v.parse::<i32>().ok()), get(row, "name")) else { continue };
        names.entry(id).or_insert_with(|| name.to_string());
        let parent = get(row, "interface");
        let parent_is_bridge = parent.is_some_and(|p| {
            if !types.is_empty() {
                types.get(p).is_some_and(|t| t.eq_ignore_ascii_case("bridge"))
            } else {
                p.to_lowercase().starts_with("bridge")
            }
        });
        match parent {
            Some(p) if !parent_is_bridge => ci_sorted_insert(&mut ports.entry(id).or_default().0, p),
            _ => {
                ports.entry(id).or_default();
            }
        }
    }
    ports
        .into_iter()
        .map(|(id, (t, u))| PolledVlan {
            vlan_id: id,
            name: names.get(&id).cloned(),
            tagged_ports: t.into_values().collect(),
            untagged_ports: u.into_values().collect(),
        })
        .collect()
}

pub fn expand_vlan_ids(spec: Option<&str>) -> Vec<i32> {
    let mut out = vec![];
    let Some(spec) = spec.filter(|s| !s.trim().is_empty()) else { return out };
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let mut it = part.splitn(2, '-');
        let Some(start) = it.next().and_then(|s| s.trim().parse::<i32>().ok()) else { continue };
        let end = it.next().and_then(|e| e.trim().parse::<i32>().ok()).unwrap_or(start);
        for id in start..=end.min(4094) {
            out.push(id);
        }
    }
    out
}

fn route_distance(r: &Row) -> i64 {
    r.get("distance").and_then(|d| d.parse::<i64>().ok()).unwrap_or(i32::MAX as i64)
}

async fn poll_wan_info(c: &mut RouterOsClient, device: &Device) -> Option<PolledWanInfo> {
    let mut wan_ip: Option<String> = None;
    let mut gateway: Option<String> = None;
    let mut wan_iface: Option<String> = None;
    let mut uptime: Option<i64> = None;

    if let Ok(routes) = c.execute_cached("/ip/route/print", read_age::DYNAMIC, &[DEFAULT_ROUTE4_QUERY]).await {
        let mut active: Vec<&Row> = routes
            .iter()
            .filter(|r| r.get("dst-address").map(String::as_str) == Some("0.0.0.0/0") && is_true(r, "active"))
            .collect();
        active.sort_by_key(|r| (route_distance(r), if r.get("routing-table").map(String::as_str) == Some("main") { 0 } else { 1 }));
        if let Some(route) = active.first() {
            gateway = route.get("gateway").cloned();
            wan_iface = route.get("interface").cloned();
            if wan_iface.as_ref().is_none_or(|w| w.is_empty()) {
                if let Some(igw) = route.get("immediate-gw") {
                    wan_iface = interface_from_gateway(Some(igw));
                }
            }
            if wan_iface.as_ref().is_none_or(|w| w.is_empty()) {
                if let Some(g) = gateway.as_ref().filter(|g| !g.is_empty() && g.parse::<IpAddr>().is_err()) {
                    wan_iface = interface_from_gateway(Some(g));
                }
            }
            gateway = strip_interface_suffix(gateway);
            if let Some(wi) = wan_iface.clone() {
                if let Ok(dhcp) = c.execute_cached("/ip/dhcp-client/print", read_age::DYNAMIC, &[]).await {
                    if let Some(active) = dhcp.iter().find(|d| {
                        d.get("status").map(String::as_str) == Some("bound")
                            && d.get("interface").is_some_and(|i| i.eq_ignore_ascii_case(&wi))
                    }) {
                        if let Some(a) = active.get("address") {
                            wan_ip = Some(strip_prefix_len(a));
                        }
                        if gateway.is_none() {
                            gateway = active.get("gateway").cloned();
                        }
                    }
                }
                if wan_ip.is_none() {
                    if let Ok(addrs) = c.execute_cached("/ip/address/print", read_age::DYNAMIC, &[]).await {
                        if let Some(a) = addrs.iter().find(|a| {
                            a.get("interface").is_some_and(|i| i.eq_ignore_ascii_case(&wi)) && !is_true(a, "disabled")
                        }) {
                            wan_ip = a.get("address").map(|x| strip_prefix_len(x));
                        }
                    }
                }
            }
        }
    }

    if wan_ip.is_none() {
        if let Some(wl) = device.wan_interface_list.as_ref().filter(|s| !s.trim().is_empty()) {
            if let Some(first) = list_members(c, &split_csv(wl)).await.and_then(|m| m.into_iter().next()) {
                wan_iface = Some(first.clone());
                if let Ok(addrs) = c.execute_cached("/ip/address/print", read_age::DYNAMIC, &[]).await {
                    if let Some(a) = addrs.iter().find(|a| a.get("interface").is_some_and(|i| i.eq_ignore_ascii_case(&first))) {
                        wan_ip = a.get("address").map(|x| strip_prefix_len(x));
                    }
                }
            }
        }
    }

    let (ipv6_address, ipv6_gateway) = poll_wan_ipv6(c, wan_iface.as_deref()).await;
    if wan_ip.is_none() && gateway.is_none() && ipv6_address.is_none() && ipv6_gateway.is_none() {
        return None;
    }

    let mut dns: Vec<String> = vec![];
    if let Ok(Some(s)) = c.execute_single("/ip/dns/print").await {
        if let Some(v) = s.get("servers").filter(|v| !v.trim().is_empty()) {
            dns.extend(split_csv(v));
        }
        if let Some(v) = s.get("dynamic-servers").filter(|v| !v.trim().is_empty()) {
            dns.extend(split_csv(v));
        }
    }

    if let Some(wi) = &wan_iface {
        if let Ok(ifaces) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await {
            if let Some(d) = ifaces.iter().find(|i| i.get("name").is_some_and(|n| n.eq_ignore_ascii_case(wi))) {
                if let Some(up) = d.get("last-link-up-time").and_then(|t| parse_router_time(t)) {
                    uptime = Some((chrono::Utc::now() - up).num_seconds());
                }
            }
        }
    }

    Some(PolledWanInfo {
        ip_address: wan_ip,
        gateway,
        dns1: dns.first().cloned(),
        dns2: dns.get(1).cloned(),
        dns3: dns.get(2).cloned(),
        dns4: dns.get(3).cloned(),
        interface: wan_iface,
        uptime_seconds: uptime,
        ipv6_address,
        ipv6_gateway,
    })
}

fn parse_router_time(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    use chrono::NaiveDateTime;
    for f in ["%Y-%m-%d %H:%M:%S", "%b/%d/%Y %H:%M:%S"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, f) {
            return Some(n.and_utc());
        }
    }
    // "jan/02/2024 10:00:00" with lowercase month
    let mut cap = s.to_string();
    if let Some(first) = cap.get(0..1) {
        cap.replace_range(0..1, &first.to_uppercase());
    }
    NaiveDateTime::parse_from_str(&cap, "%b/%d/%Y %H:%M:%S").ok().map(|n| n.and_utc())
}

async fn poll_wan_ipv6(c: &mut RouterOsClient, wan_iface: Option<&str>) -> (Option<String>, Option<String>) {
    let mut gw6 = None;
    let mut iface6: Option<String> = None;
    if let Ok(routes) = c.execute_cached("/ipv6/route/print", read_age::DYNAMIC, &[DEFAULT_ROUTE6_QUERY]).await {
        let mut active: Vec<&Row> =
            routes.iter().filter(|r| r.get("dst-address").map(String::as_str) == Some("::/0") && is_true(r, "active")).collect();
        active.sort_by_key(|r| route_distance(r));
        if let Some(r) = active.first() {
            if let Some(gw) = r.get("gateway") {
                iface6 = interface_from_gateway(Some(gw));
                gw6 = strip_interface_suffix(Some(gw.clone()));
            }
            if iface6.is_none() {
                if let Some(igw) = r.get("immediate-gw") {
                    iface6 = interface_from_gateway(Some(igw));
                }
            }
            if let Some(i) = r.get("interface").filter(|i| !i.is_empty()) {
                if iface6.is_none() {
                    iface6 = Some(i.clone());
                }
            }
        }
    }
    let iface6 = iface6.or(wan_iface.map(str::to_string));
    let mut addr6 = None;
    if let Ok(addrs) = c.execute_cached("/ipv6/address/print", read_age::DYNAMIC, &[]).await {
        let cands: Vec<&Row> =
            addrs.iter().filter(|a| !is_true(a, "link-local") && !is_true(a, "disabled") && !is_true(a, "invalid")).collect();
        let m = iface6
            .as_ref()
            .and_then(|i| cands.iter().find(|a| a.get("interface").is_some_and(|ai| ai.eq_ignore_ascii_case(i))))
            .or(cands.first());
        if let Some(a) = m.and_then(|m| m.get("address")) {
            addr6 = Some(strip_prefix_len(a));
        }
    }
    (addr6, gw6)
}

pub fn interface_from_gateway(gw: Option<&String>) -> Option<String> {
    let gw = gw.filter(|g| !g.is_empty())?;
    if let Some(p) = gw.find('%') {
        let n = gw[p + 1..].trim();
        return if n.is_empty() { None } else { Some(n.to_string()) };
    }
    if gw.parse::<IpAddr>().is_ok() { None } else { Some(gw.trim().to_string()) }
}

pub fn strip_interface_suffix(gw: Option<String>) -> Option<String> {
    let g = gw?;
    if g.is_empty() {
        return Some(g);
    }
    match g.find('%') {
        None => Some(g),
        Some(p) => {
            let a = &g[..p];
            if a.is_empty() { None } else { Some(a.to_string()) }
        }
    }
}

pub fn parse_routeros_uptime(s: &str) -> i64 {
    let mut total = 0i64;
    let mut num = 0i64;
    for c in s.chars() {
        if let Some(d) = c.to_digit(10) {
            num = num * 10 + d as i64;
        } else {
            total += match c {
                'w' => num * 7 * 86400,
                'd' => num * 86400,
                'h' => num * 3600,
                'm' => num * 60,
                's' => num,
                _ => 0,
            };
            num = 0;
        }
    }
    total
}

#[allow(dead_code)]
fn _unused(_: BTreeSet<i32>) {}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(kv: &[(&str, &str)]) -> Row {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    #[test]
    fn uptime() {
        assert_eq!(parse_routeros_uptime("1w2d3h4m5s"), 7 * 86400 + 2 * 86400 + 3 * 3600 + 4 * 60 + 5);
    }
    #[test]
    fn vlan_ids() {
        assert_eq!(expand_vlan_ids(Some("10,100,110-111")), vec![10, 100, 110, 111]);
    }
    #[test]
    fn wan_detect() {
        let routes = vec![row(&[("dst-address", "0.0.0.0/0"), ("active", "true"), ("immediate-gw", "100.87.0.1%ether1")])];
        let w = detect_wan_interfaces(&routes, &[], &[], &[], &[]);
        assert!(w.contains("ether1"));
    }
    #[test]
    fn dhcp() {
        let leases = vec![
            row(&[("mac-address", "aa:bb:cc:dd:ee:ff"), ("host-name", "laptop"), ("status", "bound")]),
            row(&[("mac-address", "aa:bb:cc:dd:ee:ff"), ("comment", "old"), ("status", "waiting")]),
        ];
        let d = parse_dhcp_leases(&leases);
        assert_eq!(d.hostnames.get("AA:BB:CC:DD:EE:FF").map(String::as_str), Some("laptop"));
    }
}
