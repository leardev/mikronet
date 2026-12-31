//! Polls RouterOS routers and CRS switches over persistent API connections.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use ipnet::IpNet;
use tokio::sync::Mutex;
use uuid::Uuid;

use super::routeros_client::{RouterOsClient, Row, Session, SlowReads, read_age};
use crate::models::DeviceType;
use super::types::*;
use crate::models::Device;
use crate::services::net::is_link_local_ip;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
const LIVENESS_PROBE_AFTER: Duration = Duration::from_secs(30);
const DEFAULT_ROUTE4_QUERY: &str = "?dst-address=0.0.0.0/0";
const DEFAULT_ROUTE6_QUERY: &str = "?dst-address=::/0";

pub type SharedClient = Arc<Mutex<RouterOsClient>>;

/// How often health, ports, PoE and firewall are read (and their history written).
pub const SLOW_INTERVAL: Duration = Duration::from_secs(super::insights::SLOW_INTERVAL_SECS);
/// How often VPN, routing and queues are read.
pub const FAST_INTERVAL: Duration = Duration::from_secs(super::insights::FAST_INTERVAL_SECS);

#[derive(Default)]
pub struct RouterOsPoller {
    clients: DashMap<Uuid, SharedClient>,
    slow_reads: DashMap<Uuid, SlowReads>,
    last_slow_read: DashMap<Uuid, std::time::Instant>,
    last_fast_read: DashMap<Uuid, std::time::Instant>,
}

fn due(map: &DashMap<Uuid, std::time::Instant>, id: Uuid, every: Duration) -> bool {
    map.get(&id).is_none_or(|t| t.elapsed() >= every)
}

fn get<'a>(row: &'a Row, key: &str) -> Option<&'a str> {
    row.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
}

fn is_true(row: &Row, key: &str) -> bool {
    row.get(key).map(String::as_str) == Some("true")
}

pub(super) fn split_csv(s: &str) -> Vec<String> {
    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

fn strip_prefix_len(cidr: &str) -> String {
    match cidr.find('/') {
        Some(i) if i > 0 => cidr[..i].to_string(),
        _ => cidr.to_string(),
    }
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

    /// Reads every insight area on the next poll instead of waiting out the intervals.
    pub fn read_insights_next_poll(&self, device_id: Uuid) {
        self.last_slow_read.remove(&device_id);
        self.last_fast_read.remove(&device_id);
    }

    /// The persistent connection for a device (used for traffic and DNS cache reads too).
    pub async fn connection(&self, device: &Device, password: &str) -> anyhow::Result<SharedClient> {
        let session = Session::for_device(device, password);
        if let Some(existing) = self.clients.get(&device.id).map(|e| e.value().clone()) {
            let alive = {
                let mut c = existing.lock().await;
                // A poll that was running while the device was edited reconnects with the settings it started with
                if c.ensure_usable().is_err() || !c.is_for(&session) {
                    false
                } else if c.last_activity.elapsed() < LIVENESS_PROBE_AFTER {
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
        let mut c = RouterOsClient::open(session, CONNECT_TIMEOUT).await?;
        c.slow = self.slow_reads.entry(device.id).or_default().clone();
        let shared = Arc::new(Mutex::new(c));
        self.clients.insert(device.id, shared.clone());
        Ok(shared)
    }

    pub async fn poll(&self, ctx: &DevicePollContext<'_>) -> anyhow::Result<DevicePollResult> {
        let device = ctx.device;
        let shared = self.connection(device, &ctx.password).await?;
        let mut client = shared.lock().await;
        let c = &mut *client;

        let mut r = DevicePollResult { tls_certificate: c.tls_certificate.clone(), tls_version: c.tls_version.clone(), ..Default::default() };
        poll_system_info(c, device, &mut r).await?;
        let lan = fetch_lan_interfaces(c, device).await;
        let own = fetch_own_addresses(c).await;
        let (arp, unresolved, ipv6_neighbors) = poll_arp_entries(c, device, &lan, &own, ctx.known_mac_ips).await;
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
        if device.device_type == DeviceType::RouterOsRouter {
            r.wan_info = poll_wan_info(c, device).await;
        }
        let is_router = device.device_type == DeviceType::RouterOsRouter;
        let read_slow = due(&self.last_slow_read, device.id, SLOW_INTERVAL);
        let read_fast = is_router && due(&self.last_fast_read, device.id, FAST_INTERVAL);
        if read_slow {
            r.health = Some(match c.execute_optional("/system/health/print", &[]).await {
                Ok(rows) => super::insights::Area::Ok(super::health::parse_health(&rows)),
                Err(e) => {
                    tracing::debug!("Reading /system/health of {} failed: {e}", device.name);
                    super::insights::Area::Unavailable(e.to_string())
                }
            });
            super::insights::read_slow(c, is_router, &mut r.insights).await;
        }
        if read_fast {
            super::insights::read_fast(c, &mut r.insights).await;
        }
        // Reads after a lost reply came back empty: an empty network must not be stored as the truth
        c.ensure_usable()?;
        // Only now: the readings of a failed poll are dropped and read again
        let now = std::time::Instant::now();
        if read_slow {
            self.last_slow_read.insert(device.id, now);
        }
        if read_fast {
            self.last_fast_read.insert(device.id, now);
        }
        r.arp_entries = arp;
        r.unresolved_arp_ips = unresolved;
        r.ipv6_neighbors = ipv6_neighbors;
        r.dhcp_hostnames = dhcp.hostnames;
        r.dhcp_vendor_classes = dhcp.vendor_classes;
        r.dhcp_bound_macs = dhcp.bound_macs;
        r.lan_interfaces = lan;
        r.own_ip_addresses = own.ips;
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
    if let Ok(rb) = c.execute_cached("/system/routerboard/print", read_age::CONNECTION, &[]).await
        && let Some(rb) = rb.first()
    {
        if let Some(s) = rb.get("serial-number") {
            r.serial_number = Some(s.clone());
        }
        if let Some(m) = rb.get("model") {
            r.model = Some(m.clone());
        }
    }
    if device.mac_address.is_none()
        && let Ok(ifaces) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await
    {
        r.mac_address = ifaces
            .iter()
            .find(|i| i.contains_key("mac-address") && i.get("type").map(String::as_str) == Some("ether"))
            .and_then(|i| i.get("mac-address").cloned());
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
    if let Some(wl) = device.wan_interface_list.as_ref().filter(|s| !s.trim().is_empty())
        && let Some(m) = list_members(c, &split_csv(wl)).await
    {
        for i in &m {
            wan.insert(i);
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
            if iface.is_none()
                && let Some(gw) = r.get("gateway")
            {
                iface = interface_from_gateway(Some(gw));
            }
            if let Some(i) = iface.filter(|i| !i.trim().is_empty()) {
                wan.insert(&i);
            }
        }
    }
    for c in dhcp_clients {
        if !is_true(c, "disabled")
            && let Some(i) = c.get("interface").filter(|i| !i.trim().is_empty())
        {
            wan.insert(i);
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
        if !is_true(s, "disabled")
            && let Some(i) = s.get("interface")
        {
            wan.remove(i);
        }
    }
    wan
}

/// Tells rules for the LAN's own traffic apart from port forwards.
pub struct LanSide {
    pub interfaces: CiSet,
    pub lists: Vec<String>,
    pub wan_lists: Vec<String>,
}

/// Unlike [`fetch_lan_interfaces`], which takes everything for the LAN that no WAN was found on, this only has what is the
/// LAN's beyond doubt: a line that is down or on standby must not hide what it publishes.
pub(super) async fn fetch_lan_side(c: &mut RouterOsClient, device: &Device) -> LanSide {
    let detected = detect_wan_interfaces_remote(c).await;
    let interfaces = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await.unwrap_or_default();
    let mut outside = None;
    if let Ok(routes) = c.execute_cached("/ip/route/print", read_age::DYNAMIC, &[DEFAULT_ROUTE4_QUERY]).await {
        let routes6 = c.execute_cached("/ipv6/route/print", read_age::DYNAMIC, &[DEFAULT_ROUTE6_QUERY]).await.unwrap_or_default();
        outside = possible_wan_interfaces(detected, routes.iter().chain(routes6.iter()), &interfaces);
    }
    let lists = c.execute_cached("/interface/list/print", read_age::CONFIG, &[]).await.unwrap_or_default();
    let members = c.execute_cached("/interface/list/member/print", read_age::CONFIG, &[]).await.unwrap_or_default();
    let dhcp_servers = c.execute_cached("/ip/dhcp-server/print", read_age::DYNAMIC, &[]).await.unwrap_or_default();
    let configured = |lists: &Option<String>| lists.as_deref().map(split_csv).unwrap_or_default();
    let configured = (configured(&device.lan_interface_list), configured(&device.wan_interface_list));
    lan_side(configured, &lists, &members, outside, &interfaces, &dhcp_servers)
}

/// The detected WANs and the interface of every other default route, whatever its state and table. None while there is no
/// WAN, or one the router doesn't name the interface of: that is how a static route looks while its line is down. Its
/// gateway can then be an address with a routing table (`192.0.2.1@vrf1`).
fn possible_wan_interfaces<'a>(detected: CiSet, default_routes: impl Iterator<Item = &'a Row>, interfaces: &[Row]) -> Option<CiSet> {
    let mut wan = detected;
    for r in default_routes {
        // A route without a gateway leads nowhere
        let Some(gateway) = get(r, "gateway") else { continue };
        for hop in get(r, "immediate-gw").unwrap_or(gateway).split(',') {
            let interface = interface_from_gateway(Some(&hop.to_string()))?;
            interfaces.iter().find(|i| get(i, "name") == Some(&interface))?;
            wan.insert(&interface);
        }
    }
    (!wan.is_empty()).then_some(wan)
}

/// The LAN's are the interfaces a DHCP server is on and, if all WANs are known (`outside`), the other bridges. The lists set
/// for the device decide (`lan_lists`, `wan_lists`); without them a list is the LAN's if all its members are, and the WAN's
/// if it is the only one without any of them and holds all WANs. Lists made of other lists are neither: `members` doesn't
/// have what they include.
fn lan_side((lan_lists, wan_lists): (Vec<String>, Vec<String>), lists: &[Row], members: &[Row], outside: Option<CiSet>, interfaces: &[Row], dhcp_servers: &[Row]) -> LanSide {
    let mut by_list: BTreeMap<String, CiSet> = BTreeMap::new();
    for m in members.iter().filter(|m| !is_true(m, "disabled")) {
        if let (Some(list), Some(interface)) = (get(m, "list"), get(m, "interface")) {
            by_list.entry(list.to_lowercase()).or_default().insert(interface);
        }
    }
    let of = |lists: &[String]| {
        let mut all = CiSet::new();
        lists.iter().filter_map(|l| by_list.get(&l.to_lowercase())).for_each(|set| all.extend(set.iter()));
        all
    };
    let mut lan = of(&lan_lists);
    let serving = dhcp_servers.iter().filter(|s| !is_true(s, "disabled")).filter_map(|s| s.get("interface"));
    lan.extend(serving);
    if let Some(outside) = &outside {
        let bridges = interfaces.iter().filter(|i| get(i, "type") == Some("bridge")).filter_map(|i| i.get("name"));
        lan.extend(bridges.filter(|b| !outside.contains(b)));
    }
    lan.except_with(&of(&wan_lists));

    let plain: CiSet = lists.iter().filter(|l| get(l, "include").or(get(l, "exclude")).is_none()).filter_map(|l| l.get("name")).collect();
    by_list.retain(|list, _| plain.contains(list));
    let found = |lists: Vec<String>, detect: &dyn Fn() -> Vec<String>| if lists.is_empty() { detect() } else { lists };
    LanSide {
        lists: found(lan_lists, &|| by_list.iter().filter(|(_, set)| set.iter().all(|i| lan.contains(i))).map(|(l, _)| l.clone()).collect()),
        wan_lists: found(wan_lists, &|| {
            let mut others = by_list.iter().filter(|(_, set)| !set.iter().any(|i| lan.contains(i)));
            match (others.next(), others.next(), &outside) {
                (Some((list, set)), None, Some(outside)) if outside.iter().all(|i| lan.contains(i) || set.contains(i)) => vec![list.clone()],
                _ => vec![],
            }
        }),
        interfaces: lan,
    }
}

/// The router's own addresses and the networks they sit on.
#[derive(Default)]
struct OwnAddresses {
    ips: CiSet,
    nets: Vec<IpNet>,
}

impl OwnAddresses {
    fn add_rows(&mut self, rows: &[Row]) {
        for a in rows {
            let Some(cidr) = get(a, "address") else { continue };
            self.ips.insert(&strip_prefix_len(cidr));
            if is_true(a, "disabled") || is_true(a, "invalid") {
                continue;
            }
            let Ok(net) = cidr.parse::<IpNet>() else { continue };
            if is_link_local_ip(&net.addr().to_string()) {
                continue;
            }
            if net.prefix_len() < net.max_prefix_len() {
                self.nets.push(net.trunc());
            } else if let Some(peer) = get(a, "network").and_then(|p| p.parse::<IpAddr>().ok())
                && peer != net.addr()
            {
                // Point-to-point address (10.0.0.1/32 network=10.0.0.2): only the peer is on-link.
                self.nets.push(peer.into());
            }
        }
    }

    /// Whether a neighbour address lies in one of the router's connected networks. Hosts with
    /// container bridges (Docker's 172.17.0.1 on every machine) answer ARP for those addresses
    /// too; they are not where the client is reachable. A family the router has no network in
    /// is not filtered (a pure L2 switch, or IPv6 not configured).
    fn is_on_link(&self, ip: &str) -> bool {
        let Ok(addr) = ip.parse::<IpAddr>() else { return false };
        let same_family = |n: &&IpNet| n.addr().is_ipv4() == addr.is_ipv4();
        let has_family = self.nets.iter().any(|n| same_family(&n));
        !has_family || self.nets.iter().filter(same_family).any(|n| n.contains(&addr))
    }

}

async fn fetch_own_addresses(c: &mut RouterOsClient) -> OwnAddresses {
    let mut own = OwnAddresses::default();
    for cmd in ["/ip/address/print", "/ipv6/address/print"] {
        if let Ok(rows) = c.execute_cached(cmd, read_age::DYNAMIC, &[]).await {
            own.add_rows(&rows);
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

/// The MACs that answered the router just now.
fn reachable_macs(arp: &[Row], neighbors: &[Row]) -> CiSet {
    let mut out = CiSet::new();
    // RouterOS 6 has no status for ARP entries, only whether they are complete
    let arp = arp.iter().filter(|r| r.get("status").map_or(r.get("complete").is_none_or(|c| c != "false"), |s| s == "reachable"));
    let neighbors = neighbors.iter().filter(|r| r.get("status").is_some_and(|s| s == "reachable"));
    out.extend(arp.chain(neighbors).filter_map(|r| r.get("mac-address")));
    out
}

async fn poll_arp_entries(
    c: &mut RouterOsClient,
    device: &Device,
    lan: &CiSet,
    own: &OwnAddresses,
    known: Option<&CiMap<KnownMacInfo>>,
) -> (Vec<PolledArpEntry>, CiSet, Ipv6Neighbors) {
    let mut unresolved = CiSet::new();
    let arp_list = match c.execute("/ip/arp/print", &[]).await {
        Ok(a) => a,
        Err(e) => {
            tracing::warn!("Failed to fetch ARP table from {}: {e}", device.name);
            return (vec![], unresolved, Ipv6Neighbors::default());
        }
    };
    let nd_list = c.execute("/ipv6/neighbor/print", &[]).await.unwrap_or_default();
    let mut ipv6 = Ipv6Neighbors { addresses: vec![], reachable: reachable_macs(&arp_list, &nd_list) };

    // Insertion-ordered candidates (Dictionary enumeration order in .NET is insertion order)
    let mut order: Vec<String> = vec![];
    let mut cands: CiMap<Candidate> = CiMap::new();
    let mut link_local: CiMap<String> = CiMap::new();
    let mut off_link = 0usize;

    for arp in &arp_list {
        let Some(ip) = arp.get("address") else { continue };
        if is_link_local_ip(ip) || own.ips.contains(ip) {
            continue;
        }
        if !own.is_on_link(ip) {
            off_link += 1;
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
            if let Some(m) = mac
                && !link_local.contains_key(m)
            {
                link_local.insert(m, ip.clone());
            }
            continue;
        }
        if own.ips.contains(ip) {
            continue;
        }
        if !own.is_on_link(ip) {
            off_link += 1;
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
        if let Ok(ip) = ip.parse() {
            ipv6.addresses.push((ip, mac.clone()));
        }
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

    if off_link > 0 {
        tracing::debug!("{}: ignored {off_link} neighbour addresses outside the connected networks", device.name);
    }

    let mut bridge_hostnames: CiMap<String> = CiMap::new();
    if device.device_type == DeviceType::RouterOsSwitch
        && let Ok(hosts) = c.execute_cached("/interface/bridge/host/print", read_age::DYNAMIC, &[]).await
    {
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
    (result, unresolved, ipv6)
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
            if wan_iface.as_ref().is_none_or(|w| w.is_empty())
                && let Some(igw) = route.get("immediate-gw")
            {
                wan_iface = interface_from_gateway(Some(igw));
            }
            if wan_iface.as_ref().is_none_or(|w| w.is_empty())
                && let Some(g) = gateway.as_ref().filter(|g| !g.is_empty() && g.parse::<IpAddr>().is_err())
            {
                wan_iface = interface_from_gateway(Some(g));
            }
            gateway = strip_interface_suffix(gateway);
            if let Some(wi) = wan_iface.clone() {
                if let Ok(dhcp) = c.execute_cached("/ip/dhcp-client/print", read_age::DYNAMIC, &[]).await
                    && let Some(active) = dhcp.iter().find(|d|
                {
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
                if wan_ip.is_none()
                    && let Ok(addrs) = c.execute_cached("/ip/address/print", read_age::DYNAMIC, &[]).await
                    && let Some(a) = addrs.iter().find(|a|
                {
                    a.get("interface").is_some_and(|i| i.eq_ignore_ascii_case(&wi)) && !is_true(a, "disabled")
                }) {
                    wan_ip = a.get("address").map(|x| strip_prefix_len(x));
                }
            }
        }
    }

    if wan_ip.is_none()
        && let Some(wl) = device.wan_interface_list.as_ref().filter(|s| !s.trim().is_empty())
        && let Some(first) = list_members(c, &split_csv(wl)).await.and_then(|m| m.into_iter().next())
    {
        wan_iface = Some(first.clone());
        if let Ok(addrs) = c.execute_cached("/ip/address/print", read_age::DYNAMIC, &[]).await
            && let Some(a) = addrs.iter().find(|a| a.get("interface").is_some_and(|i| i.eq_ignore_ascii_case(&first)))
        {
            wan_ip = a.get("address").map(|x| strip_prefix_len(x));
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

    if let Some(wi) = &wan_iface
        && let Ok(ifaces) = c.execute_cached("/interface/print", read_age::CONFIG, &[]).await
        && let Some(d) = ifaces.iter().find(|i| i.get("name").is_some_and(|n| n.eq_ignore_ascii_case(wi)))
        && let Some(up) = d.get("last-link-up-time").and_then(|t| parse_router_time(t))
    {
        uptime = Some((chrono::Utc::now() - up).num_seconds());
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
            if iface6.is_none()
                && let Some(igw) = r.get("immediate-gw")
            {
                iface6 = interface_from_gateway(Some(igw));
            }
            if let Some(i) = r.get("interface").filter(|i| !i.is_empty())
                && iface6.is_none()
            {
                iface6 = Some(i.clone());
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

#[cfg(test)]
mod tests {
    use super::*;
    fn row(kv: &[(&str, &str)]) -> Row {
        kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn own(rows: &[&[(&str, &str)]]) -> OwnAddresses {
        let mut o = OwnAddresses::default();
        o.add_rows(&rows.iter().map(|r| row(r)).collect::<Vec<_>>());
        o
    }
    #[test]
    fn on_link_drops_container_bridge_addresses() {
        let o = own(&[
            &[("address", "10.8.1.1/24"), ("interface", "vlan1")],
            &[("address", "10.8.3.1/24"), ("interface", "vlan3")],
            &[("address", "2001:db8:8:1::1/64"), ("interface", "vlan1")],
            &[("address", "fe80::1/64"), ("interface", "vlan1")],
            &[("address", "192.168.50.1/24"), ("disabled", "true")],
        ]);
        assert!(o.ips.contains("10.8.1.1") && o.ips.contains("192.168.50.1"));
        assert!(o.is_on_link("10.8.1.20") && o.is_on_link("10.8.3.254"));
        assert!(!o.is_on_link("172.17.0.1"), "Docker bridge");
        assert!(!o.is_on_link("10.8.2.5"), "not a connected network");
        assert!(!o.is_on_link("192.168.50.7"), "disabled address");
        assert!(o.is_on_link("2001:db8:8:1::abcd"));
        assert!(!o.is_on_link("fd00:dead::1"), "container ULA");
        assert!(!o.is_on_link("not-an-ip"));
    }
    #[test]
    fn on_link_host_and_point_to_point_addresses() {
        let o = own(&[
            &[("address", "10.8.1.1/24")],
            &[("address", "10.0.0.1/32"), ("network", "10.0.0.2")],
            &[("address", "10.8.0.1/32"), ("network", "10.8.0.1")],
            &[("address", "10.9.9.1/24"), ("invalid", "true")],
            &[("address", "2001:db8::1/128")],
        ]);
        assert!(o.is_on_link("10.0.0.2"), "point-to-point peer");
        assert!(!o.is_on_link("10.0.0.3"));
        assert!(!o.is_on_link("10.9.9.5"), "invalid address");
        assert!(o.is_on_link("2001:db8:1::5"), "a /128 loopback alone does not filter IPv6");
    }
    #[test]
    fn on_link_skips_families_without_addresses() {
        let none = own(&[]);
        assert!(none.is_on_link("172.17.0.1") && none.is_on_link("2001:db8::1"));
        let v4_only = own(&[&[("address", "10.8.1.1/24")], &[("address", "fe80::1/64")]]);
        assert!(!v4_only.is_on_link("172.17.0.1"));
        assert!(v4_only.is_on_link("2001:db8::1"), "only link-local IPv6 on the router");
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

    fn set(s: &CiSet) -> Vec<String> {
        let mut v: Vec<String> = s.iter().cloned().collect();
        v.sort();
        v
    }

    fn types(kv: &[(&str, &str)]) -> CiMap<String> {
        let mut m = CiMap::new();
        for (k, v) in kv {
            m.insert(k, v.to_string());
        }
        m
    }

    // ── DHCP leases ──

    #[test]
    fn dhcp_host_name_and_vendor_class_keyed_by_uppercase_mac() {
        let d = parse_dhcp_leases(&[row(&[
            ("mac-address", "aa:bb:cc:dd:ee:ff"),
            ("host-name", "pixel-8"),
            ("class-id", "android-dhcp-14"),
            ("status", "bound"),
        ])]);
        assert_eq!(d.hostnames.get("AA:BB:CC:DD:EE:FF").map(String::as_str), Some("pixel-8"));
        assert_eq!(d.vendor_classes.get("AA:BB:CC:DD:EE:FF").map(String::as_str), Some("android-dhcp-14"));
        assert_eq!(d.hostnames.iter().next().map(|(k, _)| k.as_str()), Some("AA:BB:CC:DD:EE:FF"));
    }

    #[test]
    fn dhcp_missing_host_name_falls_back_to_lease_comment() {
        // Phones on a private Wi-Fi address often send no host-name; the admin's comment names them
        let d = parse_dhcp_leases(&[row(&[("mac-address", "02:2A:00:60:20:4E"), ("comment", "Kitchen tablet"), ("status", "bound")])]);
        assert_eq!(d.hostnames.get("02:2A:00:60:20:4E").map(String::as_str), Some("Kitchen tablet"));
    }

    #[test]
    fn dhcp_vendor_class_alone_is_captured() {
        let d = parse_dhcp_leases(&[row(&[("mac-address", "02:2A:00:60:20:4E"), ("class-id", "android-dhcp-15"), ("status", "bound")])]);
        assert!(d.hostnames.is_empty());
        assert_eq!(d.vendor_classes.get("02:2A:00:60:20:4E").map(String::as_str), Some("android-dhcp-15"));
    }

    #[test]
    fn dhcp_bound_lease_wins_over_static_reservation() {
        let d = parse_dhcp_leases(&[
            row(&[("mac-address", "AA:BB:CC:00:00:01"), ("host-name", "bound-host"), ("class-id", "MSFT 5.0"), ("status", "bound")]),
            row(&[("mac-address", "AA:BB:CC:00:00:01"), ("host-name", "old-host"), ("class-id", "udhcp 1.36"), ("status", "waiting")]),
        ]);
        assert_eq!(d.hostnames.get("AA:BB:CC:00:00:01").map(String::as_str), Some("bound-host"));
        assert_eq!(d.vendor_classes.get("AA:BB:CC:00:00:01").map(String::as_str), Some("MSFT 5.0"));
    }

    #[test]
    fn dhcp_nameless_bound_lease_is_recorded_as_bound() {
        // Another laptop on a shared docking station that sends no host-name: the old name must not stick
        let d = parse_dhcp_leases(&[row(&[("mac-address", "dd:dd:dd:00:00:02"), ("status", "bound")])]);
        assert!(d.hostnames.is_empty());
        assert!(d.bound_macs.contains("DD:DD:DD:00:00:02"));
    }

    #[test]
    fn dhcp_blank_values_are_ignored() {
        let d = parse_dhcp_leases(&[row(&[("mac-address", "AA:BB:CC:00:00:02"), ("host-name", "  "), ("class-id", ""), ("comment", "")])]);
        assert!(d.hostnames.is_empty());
        assert!(d.vendor_classes.is_empty());
        assert!(d.bound_macs.is_empty());
    }

    // ── Layer 2 (rows mirror RouterOS 7.24 output from a CCR gateway and a CRS switch) ──

    fn gateway_types() -> CiMap<String> {
        types(&[
            ("sfp-sfpplus1", "ether"),
            ("sfp-sfpplus11", "ether"),
            ("sfp-sfpplus12", "ether"),
            ("bonding-sw01", "bond"),
            ("bridge-vlan", "bridge"),
            ("vlan100-management", "vlan"),
            ("wg-aap", "wg"),
        ])
    }

    fn switch_types() -> CiMap<String> {
        types(&[
            ("ether3-ap01", "ether"),
            ("sfp-sfpplus1", "ether"),
            ("bonding-gw01", "bond"),
            ("bridge", "bridge"),
            ("vlan100-management", "vlan"),
        ])
    }

    #[test]
    fn neighbors_merge_lacp_members_and_vlan_rows_into_one_link() {
        let rows = vec![
            row(&[
                ("interface", "sfp-sfpplus11,bonding-sw01,bridge-vlan"),
                ("address", "fe80::7a9a:18ff:fed5:719e"),
                ("mac-address", "78:9A:18:D5:71:A6"),
                ("identity", "sw01.example.com"),
                ("platform", "MikroTik"),
                ("interface-name", "bridge/bonding-gw01/sfp-sfpplus1"),
            ]),
            row(&[
                ("interface", "sfp-sfpplus12,bonding-sw01,bridge-vlan"),
                ("address", "fe80::7a9a:18ff:fed5:719e"),
                ("mac-address", "78:9A:18:D5:71:A7"),
                ("identity", "sw01.example.com"),
                ("platform", "MikroTik"),
                ("interface-name", "bridge/bonding-gw01/sfp-sfpplus2"),
            ]),
            row(&[
                ("interface", "vlan100-management"),
                ("address", "10.8.100.10"),
                ("address4", "10.8.100.10"),
                ("mac-address", "78:9A:18:D5:71:9E"),
                ("identity", "sw01.example.com"),
                ("platform", "MikroTik"),
                ("interface-name", "vlan100-management"),
            ]),
            row(&[
                ("interface", "wg-aap"),
                ("address", "10.5.250.25"),
                ("address4", "10.5.250.25"),
                ("identity", "gw01.other.example"),
                ("platform", "MikroTik"),
                ("interface-name", "wg-peer"),
            ]),
        ];
        let neighbors = parse_neighbors(&rows, &gateway_types());
        assert_eq!(neighbors.len(), 2);
        let sw: Vec<_> = neighbors.iter().filter(|n| n.remote_identity.as_deref() == Some("sw01.example.com")).collect();
        assert_eq!(sw.len(), 1);
        assert_eq!(sw[0].local_interface, "bonding-sw01");
        assert_eq!(sw[0].remote_interface.as_deref(), Some("bonding-gw01"));
        assert_eq!(sw[0].remote_ip.as_deref(), Some("10.8.100.10"));
        let vpn: Vec<_> = neighbors.iter().filter(|n| n.remote_identity.as_deref() == Some("gw01.other.example")).collect();
        assert_eq!(vpn.len(), 1);
        assert_eq!(vpn[0].local_interface, "wg-aap");
    }

    #[test]
    fn neighbors_bridged_port_uses_physical_port_and_cleans_platform() {
        let rows = vec![row(&[
            ("interface", "ether3-ap01,bridge"),
            ("address", "10.8.100.11"),
            ("address4", "10.8.100.11"),
            ("mac-address", "a8:9c:6c:d0:57:3c"),
            ("identity", "FirstFloor"),
            ("platform", "U7-Lite,"),
            ("interface-name", "eth0"),
        ])];
        let neighbors = parse_neighbors(&rows, &switch_types());
        assert_eq!(neighbors.len(), 1);
        let ap = &neighbors[0];
        assert_eq!(ap.local_interface, "ether3-ap01");
        assert_eq!(ap.remote_interface.as_deref(), Some("eth0"));
        assert_eq!(ap.remote_platform.as_deref(), Some("U7-Lite"));
        assert_eq!(ap.remote_mac.as_deref(), Some("A8:9C:6C:D0:57:3C"));
    }

    #[test]
    fn neighbors_without_interface_types_fall_back_to_chain_shape() {
        let rows = vec![
            row(&[("interface", "sfp-sfpplus1,bonding-gw01,bridge"), ("identity", "gw01"), ("mac-address", "D0:EA:11:C5:BD:86")]),
            row(&[("interface", "vlan100-management"), ("identity", "gw01"), ("address4", "10.8.100.1")]),
        ];
        let neighbors = parse_neighbors(&rows, &CiMap::new());
        assert_eq!(neighbors.len(), 1);
        assert_eq!(neighbors[0].local_interface, "bonding-gw01");
        assert_eq!(neighbors[0].remote_ip.as_deref(), Some("10.8.100.1"));
    }

    #[test]
    fn bridge_hosts_keep_learned_unicast_macs_per_port_and_vlan() {
        let rows = vec![
            row(&[("mac-address", "78:9A:18:D5:71:9E"), ("on-interface", "bridge"), ("local", "true")]),
            row(&[("mac-address", "bc:24:11:11:ed:f8"), ("vid", "10"), ("on-interface", "sfp-sfpplus10-pve01"), ("interface", "sfp-sfpplus10-pve01")]),
            row(&[("mac-address", "01:00:5E:00:00:FB"), ("vid", "150"), ("on-interface", "ether3-ap01")]),
            row(&[("mac-address", "98:03:9B:7E:C3:F0"), ("vid", "100"), ("on-interface", "bonding-nas01")]),
            row(&[("mac-address", "98:03:9B:7E:C3:F0"), ("vid", "100"), ("on-interface", "bonding-nas01")]),
        ];
        let hosts: Vec<(String, String, Option<i32>)> =
            parse_bridge_hosts(&rows).into_iter().map(|h| (h.mac_address, h.interface, h.vlan_id)).collect();
        assert_eq!(
            hosts,
            vec![
                ("BC:24:11:11:ED:F8".into(), "sfp-sfpplus10-pve01".into(), Some(10)),
                ("98:03:9B:7E:C3:F0".into(), "bonding-nas01".into(), Some(100)),
            ]
        );
    }

    #[test]
    fn vlans_merge_bridge_table_with_vlan_interfaces() {
        let bridge_vlans = vec![
            row(&[("bridge", "bridge-vlan"), ("vlan-ids", "10"), ("current-tagged", "sfp-sfpplus10-pve01,bonding-sw01,bonding-nas01"), ("current-untagged", "")]),
            row(&[("bridge", "bridge-vlan"), ("vlan-ids", "150-151"), ("tagged", "bridge-vlan,bonding-sw01"), ("untagged", "ether4")]),
            row(&[("bridge", "bridge-vlan"), ("vlan-ids", "1"), ("dynamic", "true"), ("current-untagged", "bridge-vlan,bonding-sw01")]),
        ];
        let vlan_ifaces = vec![
            row(&[("name", "vlan7-fiber"), ("vlan-id", "7"), ("interface", "sfp-sfpplus1")]),
            row(&[("name", "vlan10-kubernetes"), ("vlan-id", "10"), ("interface", "bridge-vlan")]),
            row(&[("name", "vlan150-iot"), ("vlan-id", "150"), ("interface", "bridge-vlan")]),
        ];
        let vlans = parse_vlans(&bridge_vlans, &vlan_ifaces, &types(&[("bridge-vlan", "bridge"), ("sfp-sfpplus1", "ether")]));
        assert_eq!(vlans.iter().map(|v| v.vlan_id).collect::<Vec<_>>(), [7, 10, 150, 151]);
        assert_eq!(vlans[0].name.as_deref(), Some("vlan7-fiber"));
        assert_eq!(vlans[0].tagged_ports, ["sfp-sfpplus1"]);
        assert_eq!(vlans[1].tagged_ports, ["bonding-nas01", "bonding-sw01", "sfp-sfpplus10-pve01"]);
        assert_eq!(vlans[2].name.as_deref(), Some("vlan150-iot"));
        assert_eq!(vlans[2].tagged_ports, ["bonding-sw01"]);
        assert_eq!(vlans[2].untagged_ports, ["ether4"]);
        assert_eq!(vlans[3].name, None);
    }

    // ── WAN detection ──

    #[test]
    fn wan_routeros7_default_route_uses_interface_from_immediate_gw() {
        // The production case: fibre uplink with no WAN interface list configured
        let routes = vec![
            row(&[("dst-address", "0.0.0.0/0"), ("active", "true"), ("gateway", "100.87.0.1"), ("immediate-gw", "100.87.0.1%ether1-fibre"), ("routing-table", "main")]),
            row(&[("dst-address", "10.32.0.0/16"), ("active", "true"), ("immediate-gw", "bridge"), ("routing-table", "main")]),
        ];
        assert_eq!(set(&detect_wan_interfaces(&routes, &[], &[], &[], &[])), ["ether1-fibre"]);
    }

    #[test]
    fn wan_ipv6_default_route_and_dhcp_clients() {
        let routes6 = vec![row(&[("dst-address", "::/0"), ("active", "true"), ("gateway", "fe80::ff:fe02:702%ether1-fibre")])];
        let dhcp = vec![row(&[("interface", "ether2-lte"), ("status", "bound")]), row(&[("interface", "ether3"), ("disabled", "true")])];
        assert_eq!(set(&detect_wan_interfaces(&[], &routes6, &dhcp, &[], &[])), ["ether1-fibre", "ether2-lte"]);
    }

    #[test]
    fn wan_pppoe_counts_the_tunnel_and_its_port() {
        let routes = vec![row(&[("dst-address", "0.0.0.0/0"), ("active", "true"), ("gateway", "pppoe-out1")])];
        let pppoe = vec![row(&[("name", "pppoe-out1"), ("interface", "ether1")])];
        assert_eq!(set(&detect_wan_interfaces(&routes, &[], &[], &pppoe, &[])), ["ether1", "pppoe-out1"]);
    }

    #[test]
    fn wan_inactive_and_policy_routes_are_ignored() {
        let routes = vec![
            row(&[("dst-address", "0.0.0.0/0"), ("active", "false"), ("immediate-gw", "1.2.3.4%ether9")]),
            row(&[("dst-address", "0.0.0.0/0"), ("active", "true"), ("immediate-gw", "10.9.0.1%wg-vpn"), ("routing-table", "via-vpn")]),
        ];
        assert!(detect_wan_interfaces(&routes, &[], &[], &[], &[]).is_empty());
    }

    #[test]
    fn wan_interface_serving_dhcp_is_never_wan() {
        // An access point reaches its gateway over the same bridge it serves clients on
        let routes = vec![row(&[("dst-address", "0.0.0.0/0"), ("active", "true"), ("immediate-gw", "10.32.0.1%bridge")])];
        let servers = vec![row(&[("interface", "bridge"), ("name", "lan")])];
        assert!(detect_wan_interfaces(&routes, &[], &[], &[], &servers).is_empty());
    }

    // ── What is the LAN's beyond doubt ──

    const DOWN: &[(&str, &str)] = &[("gateway", "192.0.2.1"), ("immediate-gw", "")];

    /// A router with two bridges, DHCP on vlan10, and these lists and default routes (interface, None while it is down; active).
    fn side(lists: &[(&str, &str)], routes: &[(Option<&str>, bool)]) -> LanSide {
        let routes: Vec<Row> = routes
            .iter()
            .map(|(i, active)| {
                let hop = i.map(|i| format!("192.0.2.1%{i}")).unwrap_or_default();
                row(&[("dst-address", "0.0.0.0/0"), ("gateway", "192.0.2.1"), ("immediate-gw", &hop), ("active", if *active { "true" } else { "" })])
            })
            .chain([row(&[("dst-address", "0.0.0.0/0"), ("blackhole", ""), ("immediate-gw", "")])])
            .collect();
        side_of(lists, routes)
    }

    fn side_of(lists: &[(&str, &str)], routes: Vec<Row>) -> LanSide {
        let mut members: Vec<Row> = lists.iter().map(|(l, i)| row(&[("list", l), ("interface", i)])).collect();
        members.push(row(&[("list", "LAN"), ("interface", "ether1"), ("disabled", "true")]));
        let names: Vec<Row> = lists.iter().map(|(l, _)| row(&[("name", l), ("include", ""), ("exclude", "")])).collect();
        let types = [("bridge", "bridge"), ("br-wan", "bridge"), ("ether1", "ether"), ("ether2", "ether"), ("vlan10", "vlan"), ("vlan20", "vlan"), ("pppoe-out1", "pppoe-out")];
        let interfaces = types.map(|(name, t)| row(&[("name", name), ("type", t)]));
        let servers = [row(&[("interface", "vlan10")]), row(&[("interface", "ether9"), ("disabled", "true")])];
        let outside = possible_wan_interfaces(detect_wan_interfaces(&routes, &[], &[], &[], &servers), routes.iter(), &interfaces);
        lan_side(Default::default(), &names, &members, outside, &interfaces, &servers)
    }

    #[test]
    fn interface_lists_are_told_apart_by_their_members() {
        let lists = [("LAN", "bridge"), ("LAN", "vlan10"), ("WAN", "ether1"), ("trusted", "bridge"), ("trusted", "wireguard1")];
        let s = side(&lists, &[(Some("ether1"), true)]);
        assert_eq!((s.lists, s.wan_lists), (vec!["lan".into()], vec!["wan".into()]));
        // An access point can have its default route where it serves DHCP
        assert!(side(&[], &[(Some("vlan10"), true)]).interfaces.contains("vlan10"));
        // Nothing says that vlan20 is the LAN's
        assert_eq!(set(&side(&[], &[(Some("br-wan"), true)]).interfaces), ["bridge", "vlan10"]);
    }

    #[test]
    fn a_list_that_includes_others_is_nobodys() {
        let members = [("Both", "bridge"), ("LAN", "bridge"), ("WAN", "ether1")].map(|(l, i)| row(&[("list", l), ("interface", i)]));
        let interfaces = [row(&[("name", "bridge"), ("type", "bridge")])];
        let of = |lists: &[Row]| {
            let s = lan_side(Default::default(), lists, &members, Some(["ether1"].iter().collect()), &interfaces, &[]);
            (s.lists, s.wan_lists)
        };
        let both = |key: &str| row(&[("name", "Both"), (key, "WAN")]);
        let plain = ["LAN", "WAN"].map(|l| row(&[("name", l), ("include", "")]));
        for key in ["include", "exclude"] {
            assert_eq!(of(&[&plain[..], &[both(key)]].concat()), (vec!["lan".into()], vec!["wan".into()]));
        }
        assert_eq!(of(&[]), (vec![], vec![]), "the lists couldn't be read");
    }

    #[test]
    fn a_line_that_is_down_or_on_standby_is_not_the_lans() {
        let lists = [("LAN", "bridge"), ("WAN", "ether1"), ("WAN2", "br-wan")];
        let s = side(&lists, &[(Some("ether1"), true), (Some("br-wan"), false)]);
        assert_eq!((s.lists, s.wan_lists), (vec!["lan".into()], vec![]));
        // Down: the router doesn't know the way to the gateway
        for routes in [&[(None, false)][..], &[(Some("ether1"), true), (None, false)], &[]] {
            let s = side(&lists, routes);
            assert_eq!((set(&s.interfaces), s.lists, s.wan_lists), (vec!["vlan10".to_string()], vec![], vec![]), "{routes:?}");
        }
    }

    #[test]
    fn every_kind_of_default_route_counts() {
        let lan = |dst: &str, route: &[(&str, &str)]| {
            let first = row(&[("dst-address", "0.0.0.0/0"), ("immediate-gw", "192.0.2.1%ether1"), ("gateway", "192.0.2.1"), ("active", "true")]);
            set(&side_of(&[], vec![first, row(&[&[("dst-address", dst)], route].concat())]).interfaces)
        };
        assert_eq!(lan("0.0.0.0/0", &[("gateway", "pppoe-out1"), ("immediate-gw", "pppoe-out1")]), ["br-wan", "bridge", "vlan10"]);
        // Only for IPv6, one of several gateways, or switched off by a failover script
        assert_eq!(lan("::/0", &[("gateway", "2001:db8::1"), ("immediate-gw", "2001:db8::1%br-wan")]), ["bridge", "vlan10"]);
        assert_eq!(lan("::/0", &[("gateway", "fe80::1%br-wan"), ("immediate-gw", "")]), ["bridge", "vlan10"]);
        assert_eq!(lan("0.0.0.0/0", &[("gateway", "192.0.2.5"), ("immediate-gw", "192.0.2.5%ether2,192.0.2.9%br-wan")]), ["bridge", "vlan10"]);
        assert_eq!(lan("0.0.0.0/0", &[DOWN, &[("disabled", "true")]].concat()), ["vlan10"]);
        // Down, so its interface isn't known
        assert_eq!(lan("0.0.0.0/0", DOWN), ["vlan10"]);
        assert_eq!(lan("::/0", &[("gateway", "2001:db8::1"), ("immediate-gw", "")]), ["vlan10"]);
        for gateway in ["192.0.2.1@vrf1", "fe80::1%br-wan@vrf1", "pppoe-gone"] {
            assert_eq!(lan("0.0.0.0/0", &[("gateway", gateway), ("immediate-gw", "")]), ["vlan10"], "{gateway}");
        }
    }

    #[test]
    fn a_list_without_every_wan_is_not_the_wans() {
        let vpn = [("LAN", "bridge"), ("VPN", "wireguard1")];
        assert_eq!(side(&vpn, &[(Some("ether1"), true)]).wan_lists, [""; 0]);
        let one_of_two = [("LAN", "bridge"), ("WAN", "ether1")];
        assert_eq!(side(&one_of_two, &[(Some("ether1"), true), (Some("ether2"), false)]).wan_lists, [""; 0]);
    }

    #[test]
    fn the_lists_set_for_the_device_decide() {
        let members = [("Inside", "ether5"), ("Up", "br-wan"), ("LAN", "bridge")].map(|(l, i)| row(&[("list", l), ("interface", i)]));
        let interfaces = [row(&[("name", "br-wan"), ("type", "bridge")])];
        let of = |lan: &[&str], wan: &[&str]| {
            let set_for_it = (lan.iter().map(|l| l.to_string()).collect(), wan.iter().map(|l| l.to_string()).collect());
            let lists = ["Inside", "Up", "LAN"].map(|l| row(&[("name", l)]));
            let s = lan_side(set_for_it, &lists, &members, Some(["ether1"].iter().collect()), &interfaces, &[]);
            (set(&s.interfaces).join(" "), s.lists.join(" "), s.wan_lists.join(" "))
        };
        let expected = |interfaces: &str, lists: &str, wan_lists: &str| (interfaces.to_string(), lists.to_string(), wan_lists.to_string());
        assert_eq!(of(&["inside"], &["up"]), expected("ether5", "inside", "up"));
        assert_eq!(of(&["inside"], &[]), expected("br-wan ether5", "inside", ""));
        assert_eq!(of(&[], &["up"]), expected("", "", "up"));
    }
}
