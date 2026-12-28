//! Connection tracking: reads the router's connection tables, classifies and aggregates traffic,
//! and keeps the live and recently closed connections.

use std::collections::hash_map::Entry;

use super::*;
use crate::services::classifier::is_diagnostic;
use crate::services::geoip::{GeoIpResult, UNKNOWN_COUNTRY};

/// How long a service is remembered after it last answered a visitor.
const VISITED_SERVICE_RETENTION: chrono::Duration = chrono::Duration::days(1);
/// Hosts pick the source ports of their own connections from here on: Linux from 32768, others from 49152.
/// Services can be there, too.
const FIRST_EPHEMERAL_PORT: i32 = 32_768;

const HANDSHAKE: &[&str] = &["syn-sent", "syn-received"];

/// Traffic of one poll is stored per application, client, peer name (or address, when it has no name) and direction.
/// Visits also by protocol and port: that is what a service goes by, and several can share an application (mail).
#[derive(PartialEq, Eq, Hash)]
struct TrafficKey {
    app: String,
    client_ip: String,
    domain: Option<String>,
    unnamed_peer: Option<String>,
    inbound: bool,
    service: Option<(String, i32)>,
}

impl TrafficKey {
    fn new(app: String, client_ip: String, domain: Option<String>, peer_ip: &str, (protocol, port): (&str, i32), inbound: bool) -> Self {
        let unnamed_peer = domain.is_none().then(|| peer_ip.to_string());
        let service = inbound.then(|| (protocol.to_uppercase(), port));
        TrafficKey { app, client_ip, domain, unnamed_peer, inbound, service }
    }
}

/// Connections with the same key are shown as one flow. Two servers that connect to each other on the same port have one
/// for each direction.
#[derive(PartialEq, Eq, Hash, Clone)]
struct FlowKey {
    client_ip: String,
    peer_ip: String,
    port: i32,
    protocol: String,
    inbound: bool,
}

impl FlowKey {
    fn id(&self) -> String {
        let FlowKey { client_ip, peer_ip, port, protocol, inbound } = self;
        format!("{client_ip}|{peer_ip}|{port}|{protocol}{}", if *inbound { "|in" } else { "" })
    }
}

/// What a poll adds to one [`TrafficKey`].
struct Agg {
    protocol: String,
    port: i32,
    src_port: i32,
    /// None for [`OTHER_CONNECTIONS`]
    peer_ip: Option<String>,
    country: Option<String>,
    dst_asn: Option<String>,
    tx: i64,
    rx: i64,
    router_own: bool,
}

/// Adds up traffic that is not stored in detail, as rows without a peer. Only services marked as public keep their port:
/// what those send is expected, while the rest may be somebody taking data out.
fn sum_up(rows: Vec<(TrafficKey, Agg)>, is_public: impl Fn(&str, &str, i32) -> bool) -> impl Iterator<Item = (TrafficKey, Agg)> {
    type Sums = HashMap<(String, String, Option<String>, bool, bool, i32), (i64, i64)>;
    let add = |sums: &mut Sums, key, tx, rx| {
        let e = sums.entry(key).or_default();
        e.0 += tx;
        e.1 += rx;
    };
    let mut by_country = Sums::new();
    for (k, d) in rows {
        let port = if k.inbound && is_public(&k.client_ip, &d.protocol, d.port) { d.port } else { 0 };
        add(&mut by_country, (k.client_ip, d.protocol, d.country, k.inbound, d.router_own, port), d.tx, d.rx);
    }
    let mut by_country: Vec<_> = by_country.into_iter().collect();
    by_country.sort_by_key(|(_, (tx, rx))| std::cmp::Reverse(tx + rx));
    let mut sums = Sums::new();
    for (i, (mut key, (tx, rx))) in by_country.into_iter().enumerate() {
        // Unknown, not none: that would make it local traffic
        if i >= MAX_COUNTRY_ROWS_PER_POLL && key.2.is_some() {
            key.2 = Some(UNKNOWN_COUNTRY.into());
        }
        add(&mut sums, key, tx, rx);
    }
    sums.into_iter().map(|((client_ip, protocol, country, inbound, router_own, port), (tx, rx))| {
        let key = TrafficKey { app: OTHER_CONNECTIONS.into(), client_ip, domain: None, unnamed_peer: None, inbound, service: None };
        (key, Agg { protocol, port, src_port: 0, peer_ip: None, country, dst_asn: None, tx, rx, router_own })
    })
}

/// The open flows to show when there are more than [`MAX_LIVE_CONNECTIONS`], and the others. Those that transfer something
/// come first, then the largest. The many visitors of one service (a time server's stay for minutes after a single
/// request) don't displace everything else.
fn choose_live(mut open: Vec<ActiveConnectionDto>, flagged: &HashSet<String>) -> (Vec<ActiveConnectionDto>, Vec<ActiveConnectionDto>) {
    if open.len() <= MAX_LIVE_CONNECTIONS {
        return (open, vec![]);
    }
    open.sort_by_key(|c| (!c.is_active, std::cmp::Reverse(c.total_bytes)));
    let mut visitors: HashMap<(String, String, Option<i32>), usize> = HashMap::new();
    let (mut shown, surplus): (Vec<_>, Vec<_>) = open.into_iter().partition(|c| {
        !c.is_inbound || {
            let n = visitors.entry((c.client_ip.clone(), c.protocol.clone(), c.port)).or_default();
            *n += 1;
            *n <= MAX_LIVE_PER_SERVICE
        }
    });
    // Before the surplus: every visitor of a service that isn't marked as public is flagged
    if shown.len() > MAX_LIVE_CONNECTIONS {
        shown[MAX_LIVE_CONNECTIONS - LIVE_PLACES_FOR_FLAGGED..].sort_by_key(|c| !flagged.contains(&c.id));
    }
    shown.extend(surplus);
    let unlisted = shown.split_off(MAX_LIVE_CONNECTIONS);
    (shown, unlisted)
}

/// An inbound flow uses a service of our own, so only its protocol and port name it: the peer's network and
/// host name say who the visitor is.
fn classify_flow(proto: &str, port: Option<i32>, src_port: Option<i32>, inbound: bool, geo: Option<&GeoIpResult>, dns: Option<&DnsName>) -> String {
    if inbound {
        return classifier::classify_port(proto, port);
    }
    classifier::classify_named(
        proto,
        port,
        geo.and_then(|g| g.as_name.as_deref()),
        geo.and_then(|g| g.as_domain.as_deref()),
        dns.map(|d| d.name.as_str()),
        dns.and_then(|d| d.cname_target.as_deref()),
        dns.is_some_and(|d| d.from_ptr),
        src_port,
    )
}

/// A service of a router's client: the port visitors use, and when it was last seen to answer one.
struct VisitedService {
    port: i32,
    seen: Ts,
    /// When a connection was last opened from the service's port. Peer-to-peer clients do that, servers don't.
    dialed: Option<Ts>,
}

/// By the address, protocol and port on which the client answers.
#[derive(Default)]
pub(super) struct VisitedServices(HashMap<(String, &'static str, i32), VisitedService>);

impl VisitedServices {
    fn note(&mut self, ip: String, protocol: &'static str, client_port: i32, port: i32, now: Ts) {
        let s = self.0.entry((ip, protocol, client_port)).or_insert(VisitedService { port, seen: now, dialed: None });
        (s.port, s.seen) = (port, now);
    }

    /// A service that is only known by the port visitors use, most likely the same as the client's.
    fn assume(&mut self, ip: String, protocol: &'static str, port: i32, seen: Ts) {
        self.0.entry((ip, protocol, port)).or_insert(VisitedService { port, seen, dialed: None });
    }

    fn note_dialed(&mut self, ip: String, client_port: i32, now: Ts) {
        if let Some(s) = self.0.get_mut(&(ip, "TCP", client_port)) {
            s.dialed = Some(now);
        }
    }

    fn forget_unused(&mut self, now: Ts) {
        self.0.retain(|_, s| now - s.seen.max(s.dialed.unwrap_or(s.seen)) <= VISITED_SERVICE_RETENTION);
    }

    /// The port visitors use, for a service that is answering one now.
    fn answers(&mut self, ip: &str, protocol: &'static str, client_port: i32, now: Ts) -> Option<i32> {
        let s = self.0.get_mut(&(ip.to_string(), protocol, client_port))?;
        if s.dialed.is_some_and(|at| now - at <= VISITED_SERVICE_RETENTION) {
            return None;
        }
        s.seen = now;
        Some(s.port)
    }
}

/// The protocol, if it is one with ports that services use.
fn transport(protocol: &str) -> Option<&'static str> {
    ["TCP", "UDP"].into_iter().find(|p| protocol.eq_ignore_ascii_case(p))
}

fn is_tcp_state(conn: &Row, states: &[&str]) -> bool {
    conn.get("tcp-state").is_some_and(|s| states.contains(&s.as_str()))
}

/// The host behind the router (or the router itself) that answers a connection opened from outside.
fn answering_host(conn: &Row, subnets: &Subnets, own: &CiSet) -> Option<String> {
    parse_address(conn.get("reply-src-address")?).0.filter(|ip| is_in_local_subnet(ip, subnets) || own.contains(ip))
}

/// RouterOS 7 has the port in a field of its own, earlier versions after the address.
fn port_of(conn: &Row, port: &str, address: &str) -> Option<i32> {
    conn.get(port).and_then(|v| v.parse().ok()).or_else(|| parse_address(conn.get(address)?).1)
}

/// The TCP services that answered visitors lately, by address and the port visitors use, and when that was. The source
/// ports of visitors aren't stored, so a high port needs two of them: a single one may be a server that answered the
/// client late.
async fn stored_services(db: &sqlx::PgPool, device: Uuid, now: Ts) -> sqlx::Result<Vec<(String, i32, Ts)>> {
    sqlx::query_as(
        r#"SELECT "SourceIp", "Port", max("Timestamp") FROM "TrafficEntries"
           WHERE "DeviceId" = $1 AND "Timestamp" > $2 AND "IsInbound" AND "Protocol" = 'TCP' AND "Port" > 0 AND "SourceIp" IS NOT NULL
           GROUP BY 1, 2 HAVING sum("TxBytes") > 0 AND ("Port" < $3 OR count(DISTINCT "DestinationIp") > 1)"#,
    )
    .bind(device)
    .bind(now - VISITED_SERVICE_RETENTION)
    .bind(FIRST_EPHEMERAL_PORT)
    .fetch_all(db)
    .await
}

impl PollingService {
    /// Remembers which services there are: single forwarded ports, those marked as public, and TCP ports that answered a
    /// visitor.
    async fn note_visited_services(&self, ctx: &AppCtx, device: Uuid, conns: &[Row], subnets: &Subnets, own: &CiSet, now: Ts) -> sqlx::Result<()> {
        // The first poll after a start knows them from the stored traffic
        let stored = if self.visited_services.contains_key(&device) { vec![] } else { stored_services(&ctx.db, device, now).await? };
        let ids = &ctx.ext.ids;
        let mut services = self.visited_services.entry(device).or_default();
        services.forget_unused(now);
        // Ports the client doesn't answer on itself: the router forwards them to another one
        let mut translated: HashSet<(String, &str, i32)> = HashSet::new();
        for (_, forwards) in ids.port_forwards().into_iter().filter(|(d, _)| *d == device) {
            // Any device in the LAN can add one with UPnP, so those count once somebody used them
            for f in forwards.iter().filter(|f| !f.dynamic) {
                let Some((client_port, port)) = f.single_port() else { continue };
                for protocol in ["TCP", "UDP"].into_iter().filter(|p| f.protocol.as_deref().is_none_or(|of| of == *p)) {
                    services.note(f.client_ip.clone(), protocol, client_port, port, now);
                    if client_port != port {
                        translated.insert((f.client_ip.clone(), protocol, port));
                    }
                }
            }
        }
        let marked = ids.public_services();
        let marked = marked.iter().filter_map(|(ip, of, port)| Some((ip.clone(), transport(of)?, *port, now)));
        for (ip, protocol, port, seen) in stored.into_iter().map(|(ip, port, seen)| (ip, "TCP", port, seen)).chain(marked) {
            if !translated.contains(&(ip.clone(), protocol, port)) {
                services.assume(ip, protocol, port, seen);
            }
        }
        for conn in conns {
            if is_tcp_state(conn, &["syn-received", "close"]) || conn.get("repl-bytes").is_none_or(|b| b == "0") {
                continue;
            }
            let (Some(protocol), Some((Some(src), _))) = (conn.get("protocol").and_then(|p| transport(p)), conn.get("src-address").map(|a| parse_address(a))) else { continue };
            if is_in_local_subnet(&src, subnets) || own.contains(&src) {
                continue;
            }
            let (Some(ip), Some(client_port), Some(port)) = (answering_host(conn, subnets, own), port_of(conn, "reply-src-port", "reply-src-address"), port_of(conn, "dst-port", "dst-address")) else { continue };
            // Not a visitor, but a server that answers the client late
            if client_port >= FIRST_EPHEMERAL_PORT && port_of(conn, "src-port", "src-address").is_none_or(|p| p < 1024) {
                continue;
            }
            if protocol == "TCP" || ids.is_marked_public(&ip, protocol, port) {
                services.note(ip, protocol, client_port, port, now);
            }
        }
        for conn in conns.iter().filter(|c| is_tcp_state(c, HANDSHAKE)) {
            if let (Some(ip), Some(port)) = (conn.get("src-address").and_then(|a| parse_address(a).0), port_of(conn, "src-port", "src-address")) {
                services.note_dialed(ip, port, now);
            }
        }
        Ok(())
    }

    /// The port visitors use, if this connection is a service's answer to one of them. After a restart of the router, or
    /// once it forgot an idle connection, the next packet makes it look as if the service had opened the connection. Over
    /// UDP a host also contacts others from the port it is reached at (peer-to-peer, VPN), so there it takes a mark.
    #[allow(clippy::too_many_arguments)]
    fn answered_visit(&self, ctx: &AppCtx, device: Uuid, conn: &Row, src_ip: &str, subnets: &Subnets, own: &CiSet, now: Ts) -> Option<i32> {
        let protocol = transport(conn.get("protocol")?)?;
        // A connection of its own starts with a handshake
        if is_tcp_state(conn, HANDSHAKE) {
            return None;
        }
        let from = port_of(conn, "src-port", "src-address")?;
        port_of(conn, "dst-port", "dst-address").filter(|p| *p >= 1024)?;
        // Clients of other local networks use the service, too, and are no visitors
        let to = parse_address(conn.get("dst-address")?).0?;
        if is_in_local_subnet(&to, subnets) || own.contains(&to) {
            return None;
        }
        let port = self.visited_services.get_mut(&device)?.answers(src_ip, protocol, from, now)?;
        (protocol == "TCP" || ctx.ext.ids.is_marked_public(src_ip, protocol, port)).then_some(port)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn poll_connections(
        &self,
        ctx: &AppCtx,
        c: &mut RouterOsClient,
        device: &Device,
        lan: &CiSet,
        own: &CiSet,
        ip_to_mac: &CiMap<String>,
        elapsed: f64,
        modules: &ModuleState,
        read_dns: bool,
    ) -> (ClientBytes, Subnets, (i64, i64)) {
        let mut per_client: ClientBytes = HashMap::new();
        let mut router = (0i64, 0i64);
        if !modules.connections() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
        }
        if !modules.map() {
            self.active_geo.remove(&device.id);
        }
        if device.device_type == DeviceType::RouterOsSwitch || !modules.needs_connection_table() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
            self.prev_connection_bytes.remove(&device.id);
            if read_dns && self.dns_schedule.should_dump(device.id, Utc::now(), std::iter::empty(), |_| true) {
                self.poll_dns_cache(c).await;
            }
            let subnets = fetch_local_subnets(c, lan).await;
            return (per_client, subnets, router);
        }
        let flow_details = modules.needs_flow_details();
        let write_traffic = modules.writes_traffic_entries();

        let r: anyhow::Result<Subnets> = async {
            let mut all = read_connections(c, "/ip/firewall/connection/print").await?;
            let ipv4_rows = all.len();
            // Always fails on a router without IPv6
            let ipv6 = read_connections(c, "/ipv6/firewall/connection/print").await.ok();
            let ipv6_read = ipv6.is_some();
            all.extend(ipv6.into_iter().flatten());
            if read_dns {
                let dsts = connection_destination_ips(&all);
                if self.dns_schedule.should_dump(device.id, Utc::now(), dsts.iter().map(String::as_str), |ip| {
                    self.dns_reverse_map.contains_key(&ip.to_lowercase())
                }) {
                    self.poll_dns_cache(c).await;
                }
            }
            let subnets = fetch_local_subnets(c, lan).await;
            // A lost reply left a read empty or partial: flows would count as closed and clients as idle
            c.ensure_usable()?;
            let now = Utc::now();
            self.note_visited_services(ctx, device.id, &all, &subnets, own, now).await?;
            let bucket = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);

            #[derive(Clone)]
            struct Live {
                mac: Option<String>,
                domain: Option<String>,
                cname_target: Option<String>,
                app: String,
                as_name: Option<String>,
                as_domain: Option<String>,
                country_code: Option<String>,
                country_name: Option<String>,
                tx: i64,
                rx: i64,
                dtx: i64,
                drx: i64,
                count: i32,
                tcp_state: Option<String>,
                router_own: bool,
                src_port: Option<i32>,
                has_new: bool,
                timeout: Option<f64>,
            }
            let mut traffic: HashMap<TrafficKey, Agg> = HashMap::new();
            let mut geo_agg: Vec<(String, (Option<String>, i64, i64, i64))> = vec![];
            let mut live: Vec<(FlowKey, Live)> = vec![];
            let mut live_idx: HashMap<FlowKey, usize> = HashMap::new();
            let mut active_keys: HashSet<String> = HashSet::with_capacity(all.len());
            // Without a last read there is no telling how much of a connection's bytes are new
            let ipv4_baseline = self.prev_connection_bytes.contains_key(&device.id);
            let mut prev = self.prev_connection_bytes.entry(device.id).or_default();
            let ipv6_baseline = prev.ipv6_read;
            prev.ipv6_read |= ipv6_read;

            for (i, conn) in all.iter().enumerate() {
                let (Some(src_raw), Some(dst_raw)) = (conn.get("src-address"), conn.get("dst-address")) else { continue };
                let proto = conn.get("protocol").cloned().unwrap_or_else(|| "tcp".into());
                let p = |k: &str| conn.get(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                let (ob, rb, oft, rft) = (p("orig-bytes"), p("repl-bytes"), p("orig-fasttrack-bytes"), p("repl-fasttrack-bytes"));
                let mut total_tx = if oft <= ob { ob } else { ob + oft };
                let mut total_rx = if rft <= rb { rb } else { rb + rft };
                let current = total_tx + total_rx;
                let dst_port_str = conn.get("dst-port");
                let src_port_str = conn.get("src-port");
                let ipv4 = i < ipv4_rows;
                // Pings between the same two addresses differ only in their id
                let key = format!(
                    "{}|{src_raw}:{}:{dst_raw}:{}:{proto}:{}",
                    if ipv4 { '4' } else { '6' },
                    src_port_str.map(String::as_str).unwrap_or(""),
                    dst_port_str.map(String::as_str).unwrap_or(""),
                    conn.get("icmp-id").map(String::as_str).unwrap_or("")
                );
                active_keys.insert(key.clone());
                // Remembered for the skipped connections below too: one that isn't in here opened since the last read
                let prev_total = prev.by_key.insert(key, current);
                let is_new = prev_total.is_none();
                let delta = match prev_total {
                    Some(before) => (current - before).max(0),
                    None if (if ipv4 { ipv4_baseline } else { ipv6_baseline }) => current,
                    None => 0,
                };
                let Some(src_ip) = parse_address(src_raw).0 else { continue };
                if is_link_local_ip(&src_ip) {
                    continue;
                }
                let src_local = is_in_local_subnet(&src_ip, &subnets);
                let src_router = own.contains(&src_ip);
                // Who answers a connection from outside: a client behind a port forward or with a public
                // address, or the router itself (VPN, remote access)
                let mut answered_by: Option<String> = None;
                if !src_local && !src_router {
                    let Some(ip) = answering_host(conn, &subnets, own) else { continue };
                    std::mem::swap(&mut total_tx, &mut total_rx);
                    answered_by = Some(ip);
                }
                let visited = if answered_by.is_none() { self.answered_visit(ctx, device.id, conn, &src_ip, &subnets, own, now) } else { None };
                let inbound = answered_by.is_some() || visited.is_some();
                let mut dst_port = dst_port_str.and_then(|v| v.parse::<i32>().ok());
                let mut dst_ip = Some(dst_raw.clone());
                if dst_port.is_none() {
                    let (ip, pt) = parse_address(dst_raw);
                    dst_ip = ip;
                    dst_port = pt;
                }
                let Some(dst_ip) = dst_ip else { continue };
                let mut src_port = src_port_str.and_then(|v| v.parse::<i32>().ok());
                if visited.is_some() {
                    src_port = dst_port;
                    dst_port = visited;
                }
                let (mut dtx, mut drx) = (0i64, 0i64);
                if delta > 0 && current > 0 {
                    let ratio = total_tx as f64 / current as f64;
                    dtx = (delta as f64 * ratio) as i64;
                    drx = delta - dtx;
                }
                let (client_ip, peer_ip) = match answered_by {
                    Some(ip) => (ip, src_ip),
                    // A service of our own, used by the public address (hairpin NAT)
                    None if own.contains(&dst_ip) => (src_ip, answering_host(conn, &subnets, own).unwrap_or(dst_ip)),
                    None => (src_ip, dst_ip),
                };
                let is_router_own = own.contains(&client_ip);

                let mut geo = None;
                let mut dst_domain: Option<String> = None;
                let mut app = String::new();
                if flow_details {
                    geo = ctx.geo.lookup(&peer_ip);
                    let dns = self.dns_name(&peer_ip);
                    dst_domain = dns.as_ref().map(|d| d.name.clone());
                    let cname_target = dns.as_ref().and_then(|d| d.cname_target.clone());
                    app = classify_flow(&proto, dst_port, src_port, inbound, geo.as_deref(), dns.as_ref());
                    let lkey = FlowKey { client_ip: client_ip.clone(), peer_ip: peer_ip.clone(), port: dst_port.unwrap_or(0), protocol: proto.to_uppercase(), inbound };
                    let client_mac = ip_to_mac.get(&client_ip).cloned();
                    let timeout = conn.get("timeout").and_then(|t| parse_routeros_duration(Some(t)));
                    match live_idx.get(&lkey) {
                        Some(&i) => {
                            let lc = &mut live[i].1;
                            if lc.mac.is_none() {
                                lc.mac = client_mac;
                            }
                            if lc.domain.is_none() {
                                lc.domain = dst_domain.clone();
                                lc.cname_target = cname_target.clone();
                            }
                            if lc.as_name.is_none() {
                                lc.as_name = geo.as_ref().and_then(|g| g.as_name.clone());
                            }
                            if lc.as_domain.is_none() {
                                lc.as_domain = geo.as_ref().and_then(|g| g.as_domain.clone());
                            }
                            lc.tx += total_tx;
                            lc.rx += total_rx;
                            lc.dtx += dtx;
                            lc.drx += drx;
                            lc.count += 1;
                            // A handshake state is only kept when none of the connections got further
                            if lc.tcp_state.as_deref().is_none_or(|s| HANDSHAKE.contains(&s)) && conn.contains_key("tcp-state") {
                                lc.tcp_state = conn.get("tcp-state").cloned();
                            }
                            if lc.src_port != src_port {
                                lc.src_port = None;
                            }
                            lc.has_new |= is_new;
                            if lc.timeout.is_none() || timeout.zip(lc.timeout).is_some_and(|(a, b)| a > b) {
                                lc.timeout = timeout.or(lc.timeout);
                            }
                        }
                        None => {
                            live_idx.insert(lkey.clone(), live.len());
                            live.push((
                                lkey,
                                Live {
                                    mac: client_mac,
                                    domain: dst_domain.clone(),
                                    cname_target: cname_target.clone(),
                                    app: app.clone(),
                                    as_name: geo.as_ref().and_then(|g| g.as_name.clone()),
                                    as_domain: geo.as_ref().and_then(|g| g.as_domain.clone()),
                                    country_code: geo.as_ref().map(|g| g.country_code.clone()).filter(|c| c != UNKNOWN_COUNTRY),
                                    country_name: geo.as_ref().and_then(|g| g.country_name.clone()),
                                    tx: total_tx,
                                    rx: total_rx,
                                    dtx,
                                    drx,
                                    count: 1,
                                    tcp_state: conn.get("tcp-state").cloned(),
                                    router_own: is_router_own,
                                    src_port,
                                    has_new: is_new,
                                    timeout,
                                },
                            ));
                        }
                    }
                }
                let dst_asn = geo.as_ref().and_then(|g| g.as_name.clone());
                if dtx == 0 && drx == 0 {
                    continue;
                }
                // Nobody answered a visitor, or it never completed the handshake: a scan or a flood, not traffic of a
                // client. One-way UDP to a known client (syslog, media) is, but a ping always asks for an answer.
                let half_open = is_tcp_state(conn, &["syn-received"]);
                if inbound && (half_open || total_tx == 0 && (proto.eq_ignore_ascii_case("tcp") || is_diagnostic(&proto.to_uppercase()) || !ip_to_mac.contains_key(&client_ip))) {
                    continue;
                }
                if is_router_own {
                    router.0 += dtx;
                    router.1 += drx;
                } else {
                    let e = per_client.entry(client_ip.to_lowercase()).or_insert((0, 0));
                    e.0 += dtx;
                    e.1 += drx;
                }
                if write_traffic {
                    let k = TrafficKey::new(app, client_ip, dst_domain, &peer_ip, (&proto, dst_port.unwrap_or(0)), inbound);
                    let a = traffic.entry(k).or_insert_with(|| Agg {
                        protocol: proto.to_uppercase(),
                        port: dst_port.unwrap_or(0),
                        src_port: src_port.unwrap_or(0),
                        peer_ip: Some(peer_ip),
                        country: geo.as_ref().map(|g| g.country_code.clone()),
                        dst_asn: None,
                        tx: 0,
                        rx: 0,
                        router_own: is_router_own,
                    });
                    a.dst_asn = a.dst_asn.take().or(dst_asn);
                    a.tx += dtx;
                    a.rx += drx;
                    a.router_own |= is_router_own;
                }
                if modules.map() && !is_router_own
                    && let Some(g) = geo.as_ref().filter(|g| g.country_code != UNKNOWN_COUNTRY)
                {
                    match geo_agg.iter_mut().find(|(cc, _)| *cc == g.country_code) {
                        Some((_, e)) => {
                            e.1 += dtx;
                            e.2 += drx;
                            e.3 += 1;
                        }
                        None => geo_agg.push((g.country_code.clone(), (g.country_name.clone(), dtx, drx, 1))),
                    }
                }
            }
            // Connections that couldn't be read are still open, not new again next time
            prev.by_key.retain(|k, _| active_keys.contains(k) || (!ipv6_read && k.starts_with('6')));
            drop(prev);

            let unnamed = self.peers_to_look_up(live.iter().map(|(k, l)| (k.peer_ip.as_str(), k.inbound, l.tx + l.rx)));
            if !unnamed.is_empty()
                && let Some(batch) = self.start_ptr_lookups(ctx, unnamed)
            {
                let _ = tokio::time::timeout(PTR_HEAD_START, batch).await;
            }

            for (FlowKey { peer_ip: peer, port, protocol: proto, inbound, .. }, lc) in live.iter_mut() {
                let Some(dns) = self.dns_name(peer) else { continue };
                if Some(&dns.name) == lc.domain.as_ref() && dns.cname_target == lc.cname_target {
                    continue;
                }
                let geo = ctx.geo.lookup(peer);
                lc.domain = Some(dns.name.clone());
                lc.cname_target = dns.cname_target.clone();
                lc.app = classify_flow(proto, (*port != 0).then_some(*port), lc.src_port, *inbound, geo.as_deref(), Some(&dns));
            }

            if modules.map() {
                let mut by_cc: Vec<(String, ActiveGeoCountryDto)> = vec![];
                for (_, l) in &live {
                    if l.router_own {
                        continue;
                    }
                    let Some(cc) = &l.country_code else { continue };
                    match by_cc.iter_mut().find(|(k, _)| k == cc) {
                        Some((_, e)) => {
                            if e.country_name.is_none() {
                                e.country_name = l.country_name.clone();
                            }
                            e.connection_count += l.count as i64;
                            e.tx_bytes += l.tx;
                            e.rx_bytes += l.rx;
                        }
                        None => by_cc.push((
                            cc.clone(),
                            ActiveGeoCountryDto {
                                country_code: cc.clone(),
                                country_name: l.country_name.clone(),
                                connection_count: l.count as i64,
                                tx_bytes: l.tx,
                                rx_bytes: l.rx,
                            },
                        )),
                    }
                }
                self.publish_geo(device, by_cc.into_iter().map(|(_, d)| d).collect());
            }

            if modules.connections() || modules.security() {
                let snap = Utc::now();
                let mut last_active = self.conn_last_active.entry(device.id).or_default();
                let mut open: Vec<ActiveConnectionDto> = live
                    .iter()
                    .map(|(flow, l)| {
                        let FlowKey { client_ip: cip, peer_ip: pip, port, protocol: proto, inbound } = flow;
                        let key = flow.id();
                        let active = l.dtx + l.drx > 0 || l.has_new;
                        if active || !last_active.contains_key(&key) {
                            last_active.insert(key.clone(), snap);
                        }
                        let idle = last_active.get(&key).map(|s| (snap - *s).num_milliseconds() as f64 / 1000.0);
                        ActiveConnectionDto {
                            id: format!("{}|{key}", device.id),
                            device_id: device.id,
                            device_name: device.name.clone(),
                            protocol: proto.clone(),
                            client_ip: cip.clone(),
                            client_mac: l.mac.clone(),
                            client_name: None,
                            client_icon: None,
                            client_id: None,
                            peer_ip: pip.clone(),
                            port: if *port == 0 { None } else { Some(*port) },
                            source_port: l.src_port,
                            domain: l.domain.clone(),
                            cname_target: l.cname_target.clone(),
                            application: l.app.clone(),
                            as_name: l.as_name.clone(),
                            as_domain: l.as_domain.clone(),
                            country_code: l.country_code.clone(),
                            country_name: l.country_name.clone(),
                            tx_bytes: l.tx,
                            rx_bytes: l.rx,
                            total_bytes: l.tx + l.rx,
                            tx_rate: (l.dtx as f64 / elapsed) as i64,
                            rx_rate: (l.drx as f64 / elapsed) as i64,
                            connection_count: l.count,
                            tcp_state: l.tcp_state.clone(),
                            is_router_originated: l.router_own,
                            is_active: active,
                            idle_seconds: idle,
                            is_open: true,
                            closed_seconds: None,
                            timeout_seconds: l.timeout,
                            is_inbound: *inbound,
                        }
                    })
                    .collect();
                open.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
                let flagged: HashSet<String> =
                    if modules.security() { ctx.ext.ids.evaluate_connections(ctx, device.id, &open, snap) } else { HashSet::new() };
                if modules.connections() {
                    // One that is no longer listed is still open
                    let closed = self.track_closed(device.id, &open.iter().map(|c| c.id.as_str()).collect(), snap);
                    let (mut rows, left_out) = choose_live(open, &flagged);
                    rows.extend(closed);
                    let mut unlisted: HashMap<String, (Option<String>, usize)> = HashMap::new();
                    for c in left_out {
                        unlisted.entry(c.client_ip).or_insert((c.client_mac, 0)).1 += 1;
                    }
                    self.active_connections.insert(device.id, LiveConnections { at: snap, rows: Arc::new(rows), unlisted });
                }
                let live_keys: HashSet<String> = live.iter().map(|(flow, _)| flow.id()).collect();
                last_active.retain(|k, _| live_keys.contains(k));
            }

            // Second-pass reclassification with the freshest names
            let mut merged: HashMap<TrafficKey, Agg> = HashMap::with_capacity(traffic.len());
            for (k, data) in traffic {
                let k = match data.peer_ip.as_deref().and_then(|ip| Some((ip, self.dns_name(ip)?))) {
                    Some((peer_ip, dns)) => {
                        let geo = ctx.geo.lookup(peer_ip);
                        let app = classify_flow(&data.protocol, Some(data.port), Some(data.src_port), k.inbound, geo.as_deref(), Some(&dns));
                        TrafficKey::new(app, k.client_ip, Some(dns.name), peer_ip, (&data.protocol, data.port), k.inbound)
                    }
                    None => k,
                };
                match merged.entry(k) {
                    Entry::Occupied(mut e) => {
                        let e = e.get_mut();
                        e.dst_asn = e.dst_asn.take().or(data.dst_asn);
                        e.tx += data.tx;
                        e.rx += data.rx;
                        e.router_own |= data.router_own;
                    }
                    Entry::Vacant(e) => {
                        e.insert(data);
                    }
                }
            }

            let (mut inbound, mut unnamed, mut rows) = (vec![], vec![], vec![]);
            for (k, d) in merged {
                let group = match k {
                    TrafficKey { inbound: true, .. } => &mut inbound,
                    TrafficKey { domain: None, .. } => &mut unnamed,
                    _ => &mut rows,
                };
                group.push((k, d));
            }
            for (mut group, limit) in [(inbound, MAX_INBOUND_ROWS_PER_POLL), (unnamed, MAX_UNNAMED_ROWS_PER_POLL)] {
                if group.len() > limit {
                    group.sort_by_key(|(_, d)| std::cmp::Reverse(d.tx + d.rx));
                    rows.extend(sum_up(group.split_off(limit), |ip, protocol, port| ctx.ext.ids.is_marked_public(ip, protocol, port)));
                }
                rows.extend(group);
            }
            if !rows.is_empty() {
                let mut tx = ctx.db.begin().await?;
                for rows in rows.chunks(TRAFFIC_ROWS_PER_INSERT) {
                    let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
                        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","SourceMac","DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","IsRouterOriginated","IsInbound") "#,
                    );
                    qb.push_values(rows, |mut b, (k, d)| {
                        b.push_bind(device.id)
                            .push_bind(now)
                            .push_bind(truncate(&k.app, 100))
                            .push_bind(truncate(&d.protocol, 10))
                            .push_bind(d.port)
                            .push_bind(d.tx)
                            .push_bind(d.rx)
                            .push_bind(&k.client_ip)
                            .push_bind(ip_to_mac.get(&k.client_ip))
                            .push_bind(&d.peer_ip)
                            .push_bind(k.domain.as_deref().map(|s| truncate(s, 255)))
                            .push_bind(d.dst_asn.as_deref().map(|s| truncate(s, 200)))
                            .push_bind(&d.country)
                            .push_bind(d.router_own)
                            .push_bind(k.inbound);
                    });
                    qb.build().execute(&mut *tx).await?;
                }
                tx.commit().await?;
            }
            for (cc, (name, tx, rx, count)) in geo_agg {
                if tx == 0 && rx == 0 {
                    continue;
                }
                sqlx::query(
                    r#"INSERT INTO "GeoTrafficSummaries" ("BucketTime","CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount")
                       VALUES ($1,$2,$3,$4,$5,$6)
                       ON CONFLICT ("BucketTime","CountryCode") DO UPDATE SET "TxBytes" = "GeoTrafficSummaries"."TxBytes" + EXCLUDED."TxBytes",
                         "RxBytes" = "GeoTrafficSummaries"."RxBytes" + EXCLUDED."RxBytes",
                         "ConnectionCount" = "GeoTrafficSummaries"."ConnectionCount" + EXCLUDED."ConnectionCount""#,
                )
                .bind(bucket)
                .bind(&cc)
                .bind(name)
                .bind(tx)
                .bind(rx)
                .bind(count)
                .execute(&ctx.db)
                .await?;
            }
            Ok(subnets)
        }
        .await;
        match r {
            Ok(s) => (per_client, s, router),
            Err(e) => {
                tracing::warn!("Failed to fetch connection tracking from {}: {e:#}", device.name);
                (per_client, vec![], router)
            }
        }
    }

    /// The next batch of reverse lookups for these peers (address, whether it is a visitor, bytes): peers of our
    /// clients first, then visitors, busiest first.
    fn peers_to_look_up<'a>(&self, peers: impl Iterator<Item = (&'a str, bool, i64)>) -> Vec<String> {
        let cutoff = Utc::now() - ptr_retry_after();
        let mut unnamed: HashMap<String, (&str, bool, i64)> = HashMap::new();
        for (peer, visitor, bytes) in peers {
            let k = peer.to_lowercase();
            if self.dns_reverse_map.contains_key(&k) || self.ptr_attempted.get(&k).is_some_and(|at| *at >= cutoff) {
                continue;
            }
            let e = unnamed.entry(k).or_insert((peer, true, 0));
            e.1 &= visitor;
            e.2 += bytes;
        }
        self.expire_ptr_names(Utc::now());
        let full = self.ptr_attempted.len() >= MAX_PTR_REMEMBERED;
        let mut unnamed: Vec<(&str, bool, i64)> = unnamed.into_values().filter(|(_, visitor, _)| !(full && *visitor)).collect();
        unnamed.sort_by_key(|(_, visitor, bytes)| (*visitor, std::cmp::Reverse(*bytes)));
        unnamed.truncate(MAX_PTR_LOOKUPS_PER_BATCH);
        unnamed.into_iter().map(|(ip, ..)| ip.to_string()).collect()
    }

    /// Forgets addresses whose reverse lookup is due again. Names the router's DNS cache gave stay.
    fn expire_ptr_names(&self, now: Ts) {
        let (retry, expire) = (now - ptr_retry_after(), now - ptr_name_lifetime());
        // Polls of several devices do this at the same time: no lock on one map while waiting for the other
        let due: Vec<(String, Ts)> = self.ptr_attempted.iter().filter(|e| *e.value() < retry).map(|e| (e.key().clone(), *e.value())).collect();
        for (ip, at) in due {
            let named = self.dns_reverse_map.contains_key(&ip);
            if at < expire || !named {
                self.forget_ptr_lookup(&ip, at, named);
            }
        }
    }

    /// Unless another poll has looked it up again since `at`
    fn forget_ptr_lookup(&self, ip: &str, at: Ts, named: bool) {
        if self.ptr_attempted.remove_if(ip, |_, last| *last == at).is_some() && named {
            self.dns_reverse_map.remove_if(ip, |_, name| name.from_ptr);
        }
    }

    /// Resolves the host names of peers in the background, one batch at a time. None while another one runs;
    /// the next poll asks again for the peers that are left.
    fn start_ptr_lookups(&self, ctx: &AppCtx, peers: Vec<String>) -> Option<tokio::task::JoinHandle<()>> {
        let running = self.ptr_batch.clone().try_lock_owned().ok()?;
        let ctx = ctx.clone();
        Some(tokio::spawn(async move {
            let _running = running;
            let ctx = &ctx;
            futures::future::join_all(peers.into_iter().map(|ip| async move {
                let Ok(_permit) = PTR_LOOKUP_GATE.acquire().await else { return };
                let me = &ctx.ext.polling;
                let key = ip.to_lowercase();
                // Also when it times out: an address with slow DNS must not take a slot in every batch
                me.ptr_attempted.insert(key.clone(), Utc::now());
                let Ok(addr) = ip.parse::<IpAddr>() else { return };
                let Ok(Ok(names)) = tokio::time::timeout(PTR_LOOKUP_TIMEOUT, ctx.ext.resolver.reverse_lookup(addr)).await else { return };
                let Some(name) = crate::services::net::first_ptr(&names) else { return };
                let name = name.to_utf8().trim_end_matches('.').to_lowercase();
                if !name.is_empty() && name != key {
                    me.dns_reverse_map.entry(key).or_insert(DnsName { name, cname_target: None, from_ptr: true });
                }
            }))
            .await;
        }))
    }

    fn track_closed(&self, device: Uuid, open_ids: &HashSet<&str>, now: Ts) -> Vec<ActiveConnectionDto> {
        let mut store = self.closed_connections.entry(device).or_default();
        if let Some(prev) = self.active_connections.get(&device) {
            for c in prev.rows.iter() {
                if c.is_open && !open_ids.contains(c.id.as_str()) {
                    store.entry(c.id.clone()).or_insert((now, c.clone()));
                }
            }
        }
        store.retain(|id, (closed_at, _)| !open_ids.contains(id.as_str()) && now - *closed_at <= closed_connection_retention());
        let mut out: Vec<ActiveConnectionDto> = store
            .values()
            .map(|(at, d)| {
                let mut d = d.clone();
                d.is_open = false;
                d.is_active = false;
                d.tx_rate = 0;
                d.rx_rate = 0;
                d.closed_seconds = Some((now - *at).num_milliseconds() as f64 / 1000.0);
                d.timeout_seconds = None;
                d
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_forgotten_a_day_after_it_last_answered() {
        let (mut services, start) = (VisitedServices::default(), Utc::now());
        let after = |hours| start + chrono::Duration::hours(hours);
        services.note("10.9.0.20".into(), "TCP", 8443, 443, start);
        services.note("10.9.0.20".into(), "TCP", 22, 2222, start);
        services.forget_unused(after(24));
        assert_eq!(services.answers("10.9.0.20", "TCP", 8443, after(24)), Some(443));
        assert_eq!(services.answers("10.9.0.20", "TCP", 443, after(24)), None, "it goes by its port on the client");
        services.forget_unused(after(25));
        assert_eq!(services.answers("10.9.0.20", "TCP", 22, after(25)), None);
        // An answer that goes on for days keeps it
        assert_eq!(services.answers("10.9.0.20", "TCP", 8443, after(47)), Some(443));
        services.forget_unused(after(70));
        assert_eq!(services.answers("10.9.0.20", "TCP", 8443, after(70)), Some(443));
    }

    #[test]
    fn a_port_that_connections_are_opened_from_does_not_answer_visitors_for_a_day() {
        let (mut services, start) = (VisitedServices::default(), Utc::now());
        let after = |hours| start + chrono::Duration::hours(hours);
        services.note_dialed("10.9.0.20".into(), 6881, start);
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, start), None, "no service");
        services.note("10.9.0.20".into(), "TCP", 6881, 6881, start);
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, start), Some(6881));
        services.note_dialed("10.9.0.20".into(), 6881, start);
        services.note("10.9.0.20".into(), "TCP", 6881, 6881, after(20));
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, after(24)), None, "another visitor changes nothing");
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, after(25)), Some(6881));
        // Nor does it if nobody visits it any more
        services.note_dialed("10.9.0.20".into(), 6881, after(40));
        services.forget_unused(after(60));
        services.assume("10.9.0.20".into(), "TCP", 6881, after(60));
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, after(60)), None);
        services.forget_unused(after(65));
        assert_eq!(services.answers("10.9.0.20", "TCP", 6881, after(65)), None, "forgotten");
        // What was only assumed gives way to what was seen
        services.assume("10.9.0.20".into(), "UDP", 53, start);
        services.assume("10.9.0.20".into(), "TCP", 6881, start);
        services.note("10.9.0.20".into(), "UDP", 53, 5353, after(1));
        services.assume("10.9.0.20".into(), "UDP", 53, after(2));
        assert_eq!(services.answers("10.9.0.20", "UDP", 53, after(2)), Some(5353));
    }

    #[test]
    fn a_visitors_provider_does_not_name_the_service_it_uses() {
        let provider = |name: &str, domain: &str| GeoIpResult {
            country_code: "DE".into(),
            country_name: None,
            continent_code: None,
            continent: None,
            asn: None,
            as_name: Some(name.into()),
            as_domain: Some(domain.into()),
        };
        let ptr = DnsName { name: "crawler.facebook.com".into(), cname_target: None, from_ptr: true };
        for geo in [provider("Deutsche Telekom AG", "telekom.de"), provider("Hetzner Online GmbH", "hetzner.com"), provider("Meta Platforms, Inc.", "facebook.com")] {
            for (proto, port, app) in [("tcp", 443, "HTTPS"), ("udp", 443, "QUIC / HTTP3"), ("tcp", 993, "Email (IMAP)"), ("tcp", 30001, "TCP/30001")] {
                for dns in [None, Some(&ptr)] {
                    assert_eq!(classify_flow(proto, Some(port), Some(50_000), true, Some(&geo), dns), app, "{:?}", geo.as_name);
                }
            }
            // The other way round it does
            assert_ne!(classify_flow("tcp", Some(443), Some(50_000), false, Some(&geo), None), "HTTPS", "{:?}", geo.as_name);
        }
    }

    #[test]
    fn reverse_lookups_are_repeated_after_a_while() {
        let polling = PollingService::default();
        let now = Utc::now();
        let looked_up = |ip: &str, minutes: i64, from_ptr: Option<bool>| {
            polling.ptr_attempted.insert(ip.into(), now - Duration::minutes(minutes));
            if let Some(from_ptr) = from_ptr {
                polling.dns_reverse_map.insert(ip.into(), DnsName { name: "host.example".into(), cname_target: None, from_ptr });
            }
        };
        looked_up("nameless", 29, None);
        looked_up("nameless, due", 31, None);
        looked_up("named", 31, Some(true));
        looked_up("named, due", 361, Some(true));
        looked_up("from the DNS cache", 361, Some(false));
        polling.expire_ptr_names(now);
        let sorted = |mut keys: Vec<String>| {
            keys.sort();
            keys
        };
        assert_eq!(sorted(polling.ptr_attempted.iter().map(|e| e.key().clone()).collect()), ["named", "nameless"]);
        assert_eq!(sorted(polling.dns_reverse_map.iter().map(|e| e.key().clone()).collect()), ["from the DNS cache", "named"]);
    }

    #[test]
    fn a_lookup_repeated_meanwhile_is_not_forgotten() {
        let polling = PollingService::default();
        let (before, now) = (Utc::now() - Duration::hours(7), Utc::now());
        polling.ptr_attempted.insert("host".into(), now);
        polling.dns_reverse_map.insert("host".into(), DnsName { name: "host.example".into(), cname_target: None, from_ptr: true });
        polling.forget_ptr_lookup("host", before, true);
        assert!(polling.ptr_attempted.contains_key("host") && polling.dns_reverse_map.contains_key("host"));
        polling.forget_ptr_lookup("host", now, true);
        assert!(!polling.ptr_attempted.contains_key("host") && !polling.dns_reverse_map.contains_key("host"));
    }

    #[test]
    fn visitors_are_not_looked_up_while_too_many_addresses_are_remembered() {
        let polling = PollingService::default();
        let peers = || polling.peers_to_look_up([("2001:db8::5", true, 900), ("192.0.2.1", false, 1), ("192.0.2.2", false, 2)].into_iter());
        for i in 1..MAX_PTR_REMEMBERED {
            polling.ptr_attempted.insert(i.to_string(), Utc::now());
        }
        assert_eq!(peers(), ["192.0.2.2", "192.0.2.1", "2001:db8::5"]);
        polling.ptr_attempted.insert("one more".into(), Utc::now());
        assert_eq!(peers(), ["192.0.2.2", "192.0.2.1"]);
    }

    fn own_flow(id: usize, total_bytes: i64, is_active: bool) -> ActiveConnectionDto {
        ActiveConnectionDto { id: format!("own{id}"), client_ip: "10.9.0.21".into(), protocol: "TCP".into(), port: Some(443), total_bytes, is_active, ..Default::default() }
    }

    fn visit(id: usize) -> ActiveConnectionDto {
        ActiveConnectionDto { id: format!("visit{id}"), client_ip: "10.9.0.20".into(), protocol: "UDP".into(), port: Some(123), total_bytes: 1_000_000, is_inbound: true, ..Default::default() }
    }

    #[test]
    fn a_full_live_list_prefers_active_flows_and_keeps_places_for_flagged_ones() {
        let idle = (0..2_600).map(|i| own_flow(i, 1_000 + i as i64, false));
        let open: Vec<_> = idle.chain([own_flow(9_000, 1, true)]).collect();
        // The smallest are flagged, more than there are places for
        let flagged: HashSet<String> = (0..600).map(|i| format!("own{i}")).collect();
        let (shown, unlisted) = choose_live(open, &flagged);
        assert_eq!((shown.len(), unlisted.len()), (2_000, 601));
        assert!(shown.iter().any(|c| c.id == "own9000"), "it transfers something");
        assert_eq!(shown.iter().filter(|c| flagged.contains(&c.id)).count(), LIVE_PLACES_FOR_FLAGGED);
        assert!(unlisted.iter().any(|c| c.id == "own0") && shown.iter().any(|c| c.id == "own599"), "the largest of them");
    }

    #[test]
    fn a_services_visitors_get_more_places_only_while_nobody_else_needs_them() {
        // Every visitor of a service that isn't marked as public is flagged
        let flagged: HashSet<String> = (0..3_000).map(|i| format!("visit{i}")).collect();
        for (own, visits) in [(1_800, 500), (1_400, 600), (10, 1_990)] {
            let (shown, unlisted) = choose_live((0..3_000).map(visit).chain((0..own).map(|i| own_flow(i, 1, false))).collect(), &flagged);
            assert_eq!(shown.len(), 2_000);
            assert_eq!(shown.iter().filter(|c| c.is_inbound).count(), visits, "beside {own} others");
            assert_eq!(unlisted.len(), 1_000 + own);
        }
    }

    #[test]
    fn only_the_largest_sums_keep_their_country() {
        let row = |peer: String, country: Option<String>, tx| {
            let key = TrafficKey::new("NTP".into(), "10.9.0.20".into(), None, &peer, ("udp", 123), true);
            (key, Agg { protocol: "UDP".into(), port: 123, src_port: 0, peer_ip: Some(peer), country, dst_asn: None, tx, rx: 1, router_own: false })
        };
        // 100 countries with two visitors each, and one without a country (no GeoIP data)
        let rows = (0..200).map(|i| row(format!("198.18.0.{i}"), Some(format!("{:02}", i % 100)), 10 + i % 100)).chain([row("192.0.2.1".into(), None, 1)]).collect();
        let mut sums: Vec<_> = sum_up(rows, |_, _, _| false).map(|(k, d)| (k.app, d.country, d.tx, d.rx)).collect();
        sums.sort_by_key(|(_, _, tx, _)| std::cmp::Reverse(*tx));
        let sum = |country: Option<&str>, tx, rx| (OTHER_CONNECTIONS.to_string(), country.map(String::from), tx, rx);
        assert_eq!(sums.len(), 22);
        assert_eq!(sums[0], sum(Some(UNKNOWN_COUNTRY), (0..80).map(|i| 2 * (10 + i)).sum(), 160));
        assert_eq!((&sums[1], &sums[20]), (&sum(Some("99"), 218, 2), &sum(Some("80"), 180, 2)));
        assert_eq!(sums[21], sum(None, 1, 1));
    }
}
