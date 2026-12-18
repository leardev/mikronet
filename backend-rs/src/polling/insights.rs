//! Read-only RouterOS state beyond the basics: PoE, SFP optics, port counters, VPN, routing
//! protocols, queues and firewall counters.
//!
//! Every area is read independently: a router without the package, without the feature configured
//! or without permission for a menu yields an empty (or failed) area, never a failed poll.

use serde::{Deserialize, Serialize};

use super::routeros_client::{RouterOsClient, Row};

fn get<'a>(row: &'a Row, key: &str) -> Option<&'a str> {
    row.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// The first non-empty value among several key spellings (RouterOS 6 vs 7).
fn first<'a>(row: &'a Row, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| get(row, k))
}

fn text(row: &Row, keys: &[&str]) -> Option<String> {
    first(row, keys).map(str::to_string)
}

fn flag(row: &Row, key: &str) -> bool {
    matches!(get(row, key), Some("true" | "yes"))
}

/// A number with an optional unit suffix ("-7.3dBm", "24.1V", "180mA", "3.5W", "45C").
pub fn number(v: Option<&str>) -> Option<f64> {
    let v = v?.trim();
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+')).unwrap_or(v.len());
    v[..end].parse::<f64>().ok().filter(|n| n.is_finite())
}

fn int(v: Option<&str>) -> Option<i64> {
    v?.trim().parse().ok()
}

/// "upload/download" pairs such as `rate=1000/2000` or `bytes=5/6`.
fn pair(v: Option<&str>) -> (Option<i64>, Option<i64>) {
    match v.and_then(|s| s.split_once('/')) {
        Some((a, b)) => (bits(a), bits(b)),
        None => (None, None),
    }
}

/// "10M", "1500k", "1G", "0" → bits (or plain counts).
pub fn bits(v: &str) -> Option<i64> {
    let v = v.trim();
    let (num, mult) = match v.chars().last()? {
        'k' | 'K' => (&v[..v.len() - 1], 1_000f64),
        'M' => (&v[..v.len() - 1], 1_000_000f64),
        'G' => (&v[..v.len() - 1], 1_000_000_000f64),
        _ => (v, 1f64),
    };
    num.parse::<f64>().ok().map(|n| (n * mult) as i64)
}

/// RouterOS durations: "1w2d3h4m5s", "45s340ms", "00:01:23", "2d00:01:23".
pub fn duration_secs(v: Option<&str>) -> Option<f64> {
    let v = v?.trim();
    if v.is_empty() || v == "never" {
        return None;
    }
    if v.contains(':') {
        let (days, clock) = match v.split_once('d') {
            Some((d, rest)) => (d.parse::<f64>().ok()?, rest),
            None => (0.0, v),
        };
        let parts: Vec<f64> = clock.split(':').map(|p| p.parse::<f64>().ok()).collect::<Option<_>>()?;
        let secs = parts.iter().fold(0.0, |acc, p| acc * 60.0 + p);
        return Some(days * 86400.0 + secs);
    }
    let (mut total, mut cur, mut saw) = (0f64, String::new(), false);
    let mut chars = v.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            cur.push(c);
            continue;
        }
        let n: f64 = cur.parse().ok()?;
        cur.clear();
        let mult = match c {
            'w' => 604800.0,
            'd' => 86400.0,
            'h' => 3600.0,
            'm' if chars.peek() == Some(&'s') => {
                chars.next();
                0.001
            }
            'm' => 60.0,
            's' => 1.0,
            'u' if chars.peek() == Some(&'s') => {
                chars.next();
                0.000_001
            }
            _ => return None,
        };
        total += n * mult;
        saw = true;
    }
    if !cur.is_empty() {
        total += cur.parse::<f64>().ok()?;
        saw = true;
    }
    saw.then_some(total)
}

// ---------- PoE ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoePort {
    pub interface: String,
    /// "auto-on", "forced-on", "off"
    pub mode: Option<String>,
    /// "powered-on", "waiting-for-load", "short-circuit", "overload", "voltage-too-low", "current-too-low", "disabled", …
    pub status: Option<String>,
    pub voltage: Option<f64>,
    pub current_ma: Option<f64>,
    pub power_w: Option<f64>,
}

impl PoePort {
    pub fn is_fault(&self) -> bool {
        matches!(self.status.as_deref(), Some("short-circuit" | "overload" | "voltage-too-low" | "current-too-low"))
    }
}

/// Merges `/interface/ethernet/poe/print` (settings) with its `monitor` (live values).
pub fn parse_poe(settings: &[Row], monitor: &[Row]) -> Vec<PoePort> {
    let mut out: Vec<PoePort> = settings
        .iter()
        .filter_map(|r| {
            Some(PoePort {
                interface: get(r, "name")?.to_string(),
                mode: text(r, &["poe-out"]),
                status: None,
                voltage: None,
                current_ma: None,
                power_w: None,
            })
        })
        .collect();
    for m in monitor {
        let Some(name) = get(m, "name") else { continue };
        let idx = match out.iter().position(|p| p.interface == name) {
            Some(i) => i,
            None => {
                out.push(PoePort { interface: name.into(), mode: text(m, &["poe-out"]), status: None, voltage: None, current_ma: None, power_w: None });
                out.len() - 1
            }
        };
        let p = &mut out[idx];
        p.status = text(m, &["poe-out-status"]);
        p.voltage = number(get(m, "poe-out-voltage"));
        p.current_ma = number(get(m, "poe-out-current"));
        p.power_w = number(get(m, "poe-out-power"));
        if p.mode.is_none() {
            p.mode = text(m, &["poe-out"]);
        }
    }
    out
}

// ---------- Ports: link, SFP optics, counters ----------

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SfpModule {
    pub vendor: Option<String>,
    pub part_number: Option<String>,
    pub serial: Option<String>,
    pub module_type: Option<String>,
    pub wavelength_nm: Option<f64>,
    pub temperature_c: Option<f64>,
    pub supply_voltage: Option<f64>,
    pub tx_bias_ma: Option<f64>,
    pub tx_power_dbm: Option<f64>,
    pub rx_power_dbm: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    pub name: String,
    /// RouterOS interface type ("ether", "vlan", "bridge", "wg", …).
    pub kind: String,
    pub comment: Option<String>,
    pub running: bool,
    pub disabled: bool,
    /// "1Gbps", "10Gbps" (ethernet monitor)
    pub rate: Option<String>,
    pub full_duplex: Option<bool>,
    pub link_downs: Option<i64>,
    pub last_link_down: Option<String>,
    pub last_link_up: Option<String>,
    pub rx_bytes: Option<i64>,
    pub tx_bytes: Option<i64>,
    pub rx_errors: Option<i64>,
    pub tx_errors: Option<i64>,
    pub rx_drops: Option<i64>,
    pub tx_drops: Option<i64>,
    /// CRC/FCS errors (ethernet stats)
    pub fcs_errors: Option<i64>,
    /// Set when an SFP module is present.
    pub sfp: Option<SfpModule>,
}

/// Interface types worth listing on a port view (no dynamic tunnels per PPP user).
fn is_port_kind(kind: &str) -> bool {
    matches!(kind, "ether" | "wlan" | "wifi" | "vlan" | "bridge" | "bond" | "wg" | "eoip" | "gre-tunnel" | "ipip-tunnel" | "vxlan" | "pppoe-out" | "lte" | "cap")
}

/// `/interface/print` (counters), `/interface/ethernet/print stats` and `/interface/ethernet/monitor`.
pub fn parse_ports(interfaces: &[Row], ethernet_stats: &[Row], monitor: &[Row]) -> Vec<Port> {
    let mut ports: Vec<Port> = interfaces
        .iter()
        .filter(|r| !flag(r, "dynamic") || get(r, "type") == Some("wg"))
        .filter_map(|r| {
            let kind = get(r, "type").unwrap_or("").to_string();
            if !is_port_kind(&kind) {
                return None;
            }
            Some(Port {
                name: get(r, "name")?.to_string(),
                kind,
                comment: text(r, &["comment"]),
                running: flag(r, "running"),
                disabled: flag(r, "disabled"),
                link_downs: int(get(r, "link-downs")),
                last_link_down: text(r, &["last-link-down-time"]),
                last_link_up: text(r, &["last-link-up-time"]),
                rx_bytes: int(get(r, "rx-byte")),
                tx_bytes: int(get(r, "tx-byte")),
                rx_errors: int(get(r, "rx-error")),
                tx_errors: int(get(r, "tx-error")),
                rx_drops: int(get(r, "rx-drop")),
                tx_drops: int(get(r, "tx-drop")),
                ..Default::default()
            })
        })
        .collect();
    for s in ethernet_stats {
        let Some(p) = get(s, "name").and_then(|n| ports.iter_mut().find(|p| p.name == n)) else { continue };
        p.fcs_errors = int(first(s, &["rx-fcs-error", "rx-fcs-errors"]));
    }
    for m in monitor {
        let Some(p) = get(m, "name").and_then(|n| ports.iter_mut().find(|p| p.name == n)) else { continue };
        p.rate = text(m, &["rate"]);
        p.full_duplex = get(m, "full-duplex").map(|v| v == "true" || v == "yes");
        if flag(m, "sfp-module-present") {
            p.sfp = Some(SfpModule {
                vendor: text(m, &["sfp-vendor-name"]),
                part_number: text(m, &["sfp-vendor-part-number"]),
                serial: text(m, &["sfp-vendor-serial"]),
                module_type: text(m, &["sfp-type"]),
                wavelength_nm: number(get(m, "sfp-wavelength")),
                temperature_c: number(get(m, "sfp-temperature")),
                supply_voltage: number(get(m, "sfp-supply-voltage")),
                tx_bias_ma: number(get(m, "sfp-tx-bias-current")),
                tx_power_dbm: number(get(m, "sfp-tx-power")),
                rx_power_dbm: number(get(m, "sfp-rx-power")),
            });
        }
    }
    ports
}

// ---------- VPN ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireGuardPeer {
    /// RouterOS row id, stable while the peer exists.
    pub id: String,
    pub interface: Option<String>,
    /// Peer name (7.15+) or comment.
    pub name: Option<String>,
    pub public_key: Option<String>,
    pub endpoint: Option<String>,
    /// An endpoint is configured on the router (site-to-site); without one the peer only connects
    /// when its client does (road warrior), so being idle is not a fault.
    pub endpoint_configured: bool,
    pub allowed_address: Option<String>,
    /// Seconds since the last handshake; `None` = never.
    pub last_handshake_secs: Option<f64>,
    pub rx_bytes: Option<i64>,
    pub tx_bytes: Option<i64>,
    pub disabled: bool,
}

/// A peer counts as up when its last handshake is at most this old (WireGuard re-keys every 2 min).
pub const WIREGUARD_UP_WITHIN_SECS: f64 = 180.0;

impl WireGuardPeer {
    pub fn is_up(&self) -> bool {
        self.is_up_within(WIREGUARD_UP_WITHIN_SECS)
    }

    pub fn is_up_within(&self, secs: f64) -> bool {
        !self.disabled && self.last_handshake_secs.is_some_and(|s| s <= secs)
    }
}

pub fn parse_wireguard_peers(rows: &[Row]) -> Vec<WireGuardPeer> {
    rows.iter()
        .map(|r| {
            let endpoint = match (first(r, &["current-endpoint-address", "endpoint-address"]), first(r, &["current-endpoint-port", "endpoint-port"])) {
                (Some(a), Some(p)) if p != "0" => Some(if a.contains(':') { format!("[{a}]:{p}") } else { format!("{a}:{p}") }),
                (Some(a), _) => Some(a.to_string()),
                _ => None,
            };
            WireGuardPeer {
                id: get(r, ".id").unwrap_or_default().to_string(),
                interface: text(r, &["interface"]),
                name: text(r, &["name", "comment"]),
                public_key: text(r, &["public-key"]),
                endpoint,
                endpoint_configured: get(r, "endpoint-address").is_some(),
                allowed_address: text(r, &["allowed-address"]),
                last_handshake_secs: duration_secs(get(r, "last-handshake")),
                rx_bytes: int(get(r, "rx")),
                tx_bytes: int(get(r, "tx")),
                disabled: flag(r, "disabled"),
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IpsecPeer {
    /// Configured peer name, or the remote address for active peers without one.
    pub name: String,
    pub remote_address: Option<String>,
    pub local_address: Option<String>,
    /// "established", "connecting", …; `None` = configured but not active.
    pub state: Option<String>,
    pub uptime_secs: Option<f64>,
    pub rx_bytes: Option<i64>,
    pub tx_bytes: Option<i64>,
    pub configured: bool,
    /// Responder only: waits for the other side, so "not connected" is normal.
    pub passive: bool,
}

impl IpsecPeer {
    pub fn is_up(&self) -> bool {
        self.state.as_deref() == Some("established")
    }
}

/// Configured peers (`/ip/ipsec/peer`) joined with `/ip/ipsec/active-peers` by name or address.
pub fn parse_ipsec(configured: &[Row], active: &[Row]) -> Vec<IpsecPeer> {
    let mut out: Vec<IpsecPeer> = configured
        .iter()
        .filter(|r| !flag(r, "disabled"))
        .filter_map(|r| {
            let name = text(r, &["name", "address"])?;
            Some(IpsecPeer {
                name,
                remote_address: text(r, &["address"]).map(|a| a.split('/').next().unwrap_or(&a).to_string()),
                local_address: text(r, &["local-address"]),
                state: None,
                uptime_secs: None,
                rx_bytes: None,
                tx_bytes: None,
                configured: true,
                passive: flag(r, "passive"),
            })
        })
        .collect();
    for a in active {
        let remote = text(a, &["remote-address"]);
        let peer_name = text(a, &["peer"]);
        let found = out.iter().position(|p| {
            peer_name.as_deref().is_some_and(|n| n == p.name) || (remote.is_some() && p.remote_address == remote)
        });
        let entry = IpsecPeer {
            name: peer_name.clone().or_else(|| remote.clone()).unwrap_or_default(),
            remote_address: remote.clone(),
            local_address: text(a, &["local-address"]),
            state: text(a, &["state"]),
            uptime_secs: duration_secs(get(a, "uptime")),
            rx_bytes: int(get(a, "rx-bytes")),
            tx_bytes: int(get(a, "tx-bytes")),
            configured: false,
            passive: false,
        };
        match found {
            Some(i) => {
                let p = &mut out[i];
                p.state = entry.state;
                p.uptime_secs = entry.uptime_secs;
                p.rx_bytes = entry.rx_bytes;
                p.tx_bytes = entry.tx_bytes;
                if p.local_address.is_none() {
                    p.local_address = entry.local_address;
                }
            }
            None => out.push(entry),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PppSession {
    pub name: String,
    /// "pppoe", "l2tp", "sstp", "ovpn", "pptp"
    pub service: Option<String>,
    pub caller_id: Option<String>,
    pub address: Option<String>,
    pub uptime_secs: Option<f64>,
}

pub fn parse_ppp_active(rows: &[Row]) -> Vec<PppSession> {
    rows.iter()
        .filter_map(|r| {
            Some(PppSession {
                name: get(r, "name")?.to_string(),
                service: text(r, &["service"]),
                caller_id: text(r, &["caller-id"]),
                address: text(r, &["address"]),
                uptime_secs: duration_secs(get(r, "uptime")),
            })
        })
        .collect()
}

// ---------- Routing ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BgpSession {
    pub name: String,
    pub remote_address: Option<String>,
    pub remote_as: Option<String>,
    /// "established", "idle", "active", "connect", "opensent", "openconfirm"
    pub state: String,
    pub uptime_secs: Option<f64>,
    pub prefixes_received: Option<i64>,
    pub prefixes_sent: Option<i64>,
    pub disabled: bool,
}

impl BgpSession {
    pub fn is_up(&self) -> bool {
        self.state == "established"
    }
}

/// RouterOS 7 `/routing/bgp/session` or RouterOS 6 `/routing/bgp/peer`.
pub fn parse_bgp(rows: &[Row]) -> Vec<BgpSession> {
    rows.iter()
        .filter_map(|r| {
            let name = text(r, &["name", "remote.address", "remote-address"])?;
            let established = flag(r, "established") || get(r, "state") == Some("established");
            let state = match get(r, "state") {
                Some(s) => s.to_ascii_lowercase(),
                None if established => "established".into(),
                None => "idle".into(),
            };
            Some(BgpSession {
                name,
                remote_address: text(r, &["remote.address", "remote-address"]),
                remote_as: text(r, &["remote.as", "remote-as"]),
                state,
                uptime_secs: duration_secs(get(r, "uptime")),
                prefixes_received: int(first(r, &["prefix-count", "remote.prefix-count"])),
                prefixes_sent: int(first(r, &["local.prefix-count", "updates-sent"])),
                disabled: flag(r, "disabled"),
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OspfNeighbor {
    pub router_id: String,
    pub address: Option<String>,
    pub interface: Option<String>,
    /// "Full", "2-Way", "Init", "ExStart", "Exchange", "Loading", "Down"
    pub state: String,
    pub adjacency_secs: Option<f64>,
    pub state_changes: Option<i64>,
}

impl OspfNeighbor {
    pub fn is_up(&self) -> bool {
        self.state.eq_ignore_ascii_case("full")
    }
}

pub fn parse_ospf(rows: &[Row]) -> Vec<OspfNeighbor> {
    rows.iter()
        .filter_map(|r| {
            Some(OspfNeighbor {
                router_id: text(r, &["router-id"])?,
                address: text(r, &["address"]),
                interface: text(r, &["interface"]),
                state: text(r, &["state"]).unwrap_or_else(|| "Down".into()),
                adjacency_secs: duration_secs(get(r, "adjacency")),
                state_changes: int(get(r, "state-changes")),
            })
        })
        .collect()
}

// ---------- Queues ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub id: String,
    pub name: String,
    /// "simple" or "tree"
    pub kind: String,
    /// Simple queue target or tree parent.
    pub target: Option<String>,
    pub comment: Option<String>,
    /// Upload / download limits in bit/s (simple queues); trees have a single `max_limit_down`.
    pub max_limit_up: Option<i64>,
    pub max_limit_down: Option<i64>,
    pub rate_up: Option<i64>,
    pub rate_down: Option<i64>,
    pub bytes_up: Option<i64>,
    pub bytes_down: Option<i64>,
    pub dropped_up: Option<i64>,
    pub dropped_down: Option<i64>,
    pub queued_packets: Option<i64>,
    pub disabled: bool,
}

pub fn parse_simple_queues(rows: &[Row]) -> Vec<Queue> {
    rows.iter()
        .filter(|r| !flag(r, "dynamic"))
        .filter_map(|r| {
            let (max_up, max_down) = pair(get(r, "max-limit"));
            let (rate_up, rate_down) = pair(get(r, "rate"));
            let (bytes_up, bytes_down) = pair(get(r, "bytes"));
            let (dropped_up, dropped_down) = pair(get(r, "dropped"));
            let (q_up, q_down) = pair(get(r, "queued-packets"));
            Some(Queue {
                id: get(r, ".id").unwrap_or_default().to_string(),
                name: get(r, "name")?.to_string(),
                kind: "simple".into(),
                target: text(r, &["target"]),
                comment: text(r, &["comment"]),
                max_limit_up: max_up.filter(|v| *v > 0),
                max_limit_down: max_down.filter(|v| *v > 0),
                rate_up,
                rate_down,
                bytes_up,
                bytes_down,
                dropped_up,
                dropped_down,
                queued_packets: match (q_up, q_down) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                },
                disabled: flag(r, "disabled"),
            })
        })
        .collect()
}

pub fn parse_queue_tree(rows: &[Row]) -> Vec<Queue> {
    rows.iter()
        .filter_map(|r| {
            Some(Queue {
                id: get(r, ".id").unwrap_or_default().to_string(),
                name: get(r, "name")?.to_string(),
                kind: "tree".into(),
                target: text(r, &["parent"]),
                comment: text(r, &["comment"]),
                max_limit_up: None,
                max_limit_down: get(r, "max-limit").and_then(bits).filter(|v| *v > 0),
                rate_up: None,
                rate_down: get(r, "rate").and_then(bits),
                bytes_up: None,
                bytes_down: int(get(r, "bytes")),
                dropped_up: None,
                dropped_down: int(get(r, "dropped")),
                queued_packets: int(get(r, "queued-packets")),
                disabled: flag(r, "disabled"),
            })
        })
        .collect()
}

// ---------- Firewall ----------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FirewallRule {
    pub id: String,
    /// 1-based position in the filter table (order matters).
    pub position: usize,
    pub chain: String,
    pub action: String,
    pub jump_target: Option<String>,
    pub comment: Option<String>,
    /// Short match description, e.g. "tcp dst-port 22 from WAN".
    pub summary: String,
    pub packets: Option<i64>,
    pub bytes: Option<i64>,
    pub disabled: bool,
    pub dynamic: bool,
}

const MATCH_KEYS: &[(&str, &str)] = &[
    ("protocol", ""),
    ("src-address", "src"),
    ("dst-address", "dst"),
    ("src-address-list", "src-list"),
    ("dst-address-list", "dst-list"),
    ("src-port", "sport"),
    ("dst-port", "dport"),
    ("in-interface", "in"),
    ("in-interface-list", "in-list"),
    ("out-interface", "out"),
    ("out-interface-list", "out-list"),
    ("connection-state", "state"),
    ("connection-nat-state", "nat-state"),
];

pub fn parse_firewall_filter(rows: &[Row]) -> Vec<FirewallRule> {
    rows.iter()
        .enumerate()
        .filter_map(|(i, r)| {
            let summary: Vec<String> = MATCH_KEYS
                .iter()
                .filter_map(|(k, label)| {
                    get(r, k).map(|v| if label.is_empty() { v.to_string() } else { format!("{label} {v}") })
                })
                .collect();
            Some(FirewallRule {
                id: get(r, ".id")?.to_string(),
                position: i + 1,
                chain: text(r, &["chain"]).unwrap_or_default(),
                action: text(r, &["action"]).unwrap_or_else(|| "accept".into()),
                jump_target: text(r, &["jump-target"]),
                comment: text(r, &["comment"]),
                summary: if summary.is_empty() { "any".into() } else { summary.join(" · ") },
                packets: int(get(r, "packets")),
                bytes: int(get(r, "bytes")),
                disabled: flag(r, "disabled"),
                dynamic: flag(r, "dynamic"),
            })
        })
        .collect()
}

// ---------- Reading ----------

/// One area's outcome: rows, or why they could not be read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "status", content = "data")]
pub enum Area<T> {
    Ok(T),
    /// The menu is missing (package not installed, older RouterOS) or the user may not read it.
    Unavailable(String),
}

impl<T> Area<T> {
    pub fn ok(&self) -> Option<&T> {
        match self {
            Area::Ok(t) => Some(t),
            Area::Unavailable(_) => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Insights {
    pub poe: Option<Area<Vec<PoePort>>>,
    pub ports: Option<Area<Vec<Port>>>,
    pub wireguard: Option<Area<Vec<WireGuardPeer>>>,
    pub ipsec: Option<Area<Vec<IpsecPeer>>>,
    pub ppp: Option<Area<Vec<PppSession>>>,
    pub bgp: Option<Area<Vec<BgpSession>>>,
    pub ospf: Option<Area<Vec<OspfNeighbor>>>,
    pub queues: Option<Area<Vec<Queue>>>,
    pub firewall: Option<Area<Vec<FirewallRule>>>,
    /// `/ip/dhcp-server/alert` (routers): unknown DHCP servers the router detected.
    pub dhcp_alerts: Option<Area<Vec<crate::services::network_alerts::rogue_dhcp::DhcpAlert>>>,
}

impl Insights {
    pub fn is_empty(&self) -> bool {
        self.poe.is_none()
            && self.ports.is_none()
            && self.wireguard.is_none()
            && self.ipsec.is_none()
            && self.ppp.is_none()
            && self.bgp.is_none()
            && self.ospf.is_none()
            && self.queues.is_none()
            && self.firewall.is_none()
            && self.dhcp_alerts.is_none()
    }
}

async fn rows(c: &mut RouterOsClient, command: &str, words: &[&str]) -> Result<Vec<Row>, String> {
    c.execute_optional(command, words).await.map_err(|e| e.to_string())
}

fn area<T>(r: Result<T, String>) -> Option<Area<T>> {
    Some(match r {
        Ok(t) => Area::Ok(t),
        Err(e) => Area::Unavailable(e),
    })
}

/// Seconds between reads of the slow areas (health, ports, PoE, firewall) and the fast ones
/// (VPN, routing, queues).
pub const SLOW_INTERVAL_SECS: u64 = 60;
pub const FAST_INTERVAL_SECS: u64 = 30;

/// Ports and PoE (all RouterOS devices) plus firewall counters and DHCP alerts (routers).
pub async fn read_slow(c: &mut RouterOsClient, is_router: bool, out: &mut Insights) {
    let ifaces = rows(c, "/interface/print", &["=stats="]).await;
    let ether_names: Vec<String> = match &ifaces {
        Ok(r) => r.iter().filter(|r| get(r, "type") == Some("ether")).filter_map(|r| text(r, &["name"])).collect(),
        Err(_) => vec![],
    };
    let monitor = if ether_names.is_empty() {
        vec![]
    } else {
        let numbers = format!("=numbers={}", ether_names.join(","));
        rows(c, "/interface/ethernet/monitor", &[&numbers, "=once="]).await.unwrap_or_default()
    };
    let ether_stats = rows(c, "/interface/ethernet/print", &["=stats=", "=.proplist=name,rx-fcs-error"]).await.unwrap_or_default();
    out.ports = area(ifaces.map(|i| parse_ports(&i, &ether_stats, &monitor)));

    out.poe = area(match rows(c, "/interface/ethernet/poe/print", &[]).await {
        Ok(settings) if settings.is_empty() => Ok(vec![]),
        Ok(settings) => {
            let names: Vec<&str> = settings.iter().filter_map(|r| get(r, "name")).collect();
            let numbers = format!("=numbers={}", names.join(","));
            let mon = rows(c, "/interface/ethernet/poe/monitor", &[&numbers, "=once="]).await.unwrap_or_default();
            Ok(parse_poe(&settings, &mon))
        }
        Err(e) => Err(e),
    });
    if is_router {
        out.firewall = area(rows(c, "/ip/firewall/filter/print", &["=stats="]).await.map(|r| parse_firewall_filter(&r)));
        out.dhcp_alerts =
            area(rows(c, "/ip/dhcp-server/alert/print", &[]).await.map(|r| crate::services::network_alerts::rogue_dhcp::parse_dhcp_alerts(&r)));
    }
}

/// VPN, routing and queues (routers only).
pub async fn read_fast(c: &mut RouterOsClient, out: &mut Insights) {
    out.wireguard = area(rows(c, "/interface/wireguard/peers/print", &[]).await.map(|r| parse_wireguard_peers(&r)));
    let ipsec_cfg = rows(c, "/ip/ipsec/peer/print", &[]).await;
    let ipsec_active = rows(c, "/ip/ipsec/active-peers/print", &[]).await;
    out.ipsec = area(match (ipsec_cfg, ipsec_active) {
        (Ok(cfg), Ok(act)) => Ok(parse_ipsec(&cfg, &act)),
        (Ok(cfg), Err(_)) => Ok(parse_ipsec(&cfg, &[])),
        (Err(e), _) => Err(e),
    });
    out.ppp = area(rows(c, "/ppp/active/print", &[]).await.map(|r| parse_ppp_active(&r)));
    out.bgp = area(match rows(c, "/routing/bgp/session/print", &[]).await {
        Ok(r) => Ok(parse_bgp(&r)),
        // RouterOS 6
        Err(_) => rows(c, "/routing/bgp/peer/print", &[]).await.map(|r| parse_bgp(&r)),
    });
    out.ospf = area(rows(c, "/routing/ospf/neighbor/print", &[]).await.map(|r| parse_ospf(&r)));
    let simple = rows(c, "/queue/simple/print", &["=stats="]).await;
    let tree = rows(c, "/queue/tree/print", &["=stats="]).await;
    out.queues = area(match (simple, tree) {
        (Err(e), Err(_)) => Err(e),
        (s, t) => {
            let mut q = parse_simple_queues(&s.unwrap_or_default());
            q.extend(parse_queue_tree(&t.unwrap_or_default()));
            Ok(q)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn numbers_with_units() {
        assert_eq!(number(Some("-7.3dBm")), Some(-7.3));
        assert_eq!(number(Some("24.1V")), Some(24.1));
        assert_eq!(number(Some("180mA")), Some(180.0));
        assert_eq!(number(Some("45C")), Some(45.0));
        assert_eq!(number(Some("n/a")), None);
        assert_eq!(bits("10M"), Some(10_000_000));
        assert_eq!(bits("1500k"), Some(1_500_000));
        assert_eq!(bits("0"), Some(0));
    }

    #[test]
    fn durations() {
        assert_eq!(duration_secs(Some("1m23s")), Some(83.0));
        assert_eq!(duration_secs(Some("1w2d3h4m5s")), Some(604800.0 + 172800.0 + 10800.0 + 240.0 + 5.0));
        assert_eq!(duration_secs(Some("45s340ms")), Some(45.34));
        assert_eq!(duration_secs(Some("00:01:23")), Some(83.0));
        assert_eq!(duration_secs(Some("2d00:00:10")), Some(172810.0));
        assert_eq!(duration_secs(Some("never")), None);
        assert_eq!(duration_secs(Some("")), None);
        assert_eq!(duration_secs(Some("abc")), None);
    }

    #[test]
    fn poe_merges_settings_and_monitor() {
        let settings = vec![row(&[("name", "ether2"), ("poe-out", "auto-on")]), row(&[("name", "ether3"), ("poe-out", "off")])];
        let monitor = vec![row(&[
            ("name", "ether2"),
            ("poe-out", "auto-on"),
            ("poe-out-status", "powered-on"),
            ("poe-out-voltage", "53.4V"),
            ("poe-out-current", "102mA"),
            ("poe-out-power", "5.4W"),
        ])];
        let p = parse_poe(&settings, &monitor);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].status.as_deref(), Some("powered-on"));
        assert_eq!(p[0].power_w, Some(5.4));
        assert_eq!(p[1].mode.as_deref(), Some("off"));
        assert!(!p[0].is_fault());
        let faulty = PoePort { status: Some("short-circuit".into()), ..p[0].clone() };
        assert!(faulty.is_fault());
    }

    #[test]
    fn ports_join_counters_fcs_and_sfp() {
        let ifaces = vec![
            row(&[("name", "ether1"), ("type", "ether"), ("running", "true"), ("link-downs", "3"), ("rx-error", "5"), ("rx-byte", "100")]),
            row(&[("name", "sfp-sfpplus1"), ("type", "ether"), ("running", "true")]),
            row(&[("name", "<pppoe-bob>"), ("type", "pppoe-in"), ("dynamic", "true")]),
            row(&[("name", "bridge"), ("type", "bridge"), ("running", "true")]),
        ];
        let stats = vec![row(&[("name", "ether1"), ("rx-fcs-error", "12")])];
        let monitor = vec![
            row(&[("name", "ether1"), ("rate", "1Gbps"), ("full-duplex", "true")]),
            row(&[
                ("name", "sfp-sfpplus1"),
                ("rate", "10Gbps"),
                ("sfp-module-present", "true"),
                ("sfp-vendor-name", "FS"),
                ("sfp-wavelength", "1310nm"),
                ("sfp-temperature", "41C"),
                ("sfp-tx-power", "-2.1dBm"),
                ("sfp-rx-power", "-21.4dBm"),
            ]),
        ];
        let p = parse_ports(&ifaces, &stats, &monitor);
        assert_eq!(p.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["ether1", "sfp-sfpplus1", "bridge"]);
        assert_eq!(p[0].fcs_errors, Some(12));
        assert_eq!(p[0].link_downs, Some(3));
        assert_eq!(p[0].full_duplex, Some(true));
        let sfp = p[1].sfp.as_ref().unwrap();
        assert_eq!(sfp.rx_power_dbm, Some(-21.4));
        assert_eq!(sfp.wavelength_nm, Some(1310.0));
        assert!(p[2].sfp.is_none());
    }

    #[test]
    fn wireguard_peer_up_by_handshake_age() {
        let rows = vec![
            row(&[(".id", "*1"), ("interface", "wg0"), ("comment", "branch-a"), ("current-endpoint-address", "203.0.113.5"), ("current-endpoint-port", "51820"), ("last-handshake", "1m5s"), ("rx", "1000")]),
            row(&[(".id", "*2"), ("interface", "wg0"), ("name", "laptop"), ("last-handshake", "3h2m")]),
            row(&[(".id", "*3"), ("interface", "wg0")]),
        ];
        let p = parse_wireguard_peers(&rows);
        assert_eq!(p[0].endpoint.as_deref(), Some("203.0.113.5:51820"));
        assert_eq!(p[0].name.as_deref(), Some("branch-a"));
        assert!(p[0].is_up());
        assert!(!p[0].endpoint_configured, "only a current endpoint");
        assert!(!p[1].is_up());
        assert!(!p[2].is_up(), "never handshaken");
        let configured = parse_wireguard_peers(&[row(&[(".id", "*4"), ("endpoint-address", "198.51.100.4"), ("endpoint-port", "13231")])]);
        assert!(configured[0].endpoint_configured);
        assert_eq!(configured[0].endpoint.as_deref(), Some("198.51.100.4:13231"));
    }

    #[test]
    fn ipsec_joins_configured_and_active_peers() {
        let cfg = vec![
            row(&[("name", "hq"), ("address", "198.51.100.1/32")]),
            row(&[("name", "dr"), ("address", "198.51.100.2/32")]),
            row(&[("name", "roadwarrior"), ("passive", "true")]),
        ];
        let active = vec![row(&[("peer", "hq"), ("remote-address", "198.51.100.1"), ("state", "established"), ("uptime", "2h"), ("rx-bytes", "10")])];
        let p = parse_ipsec(&cfg, &active);
        assert_eq!(p.len(), 3);
        assert!(p[0].is_up());
        assert_eq!(p[0].uptime_secs, Some(7200.0));
        assert!(!p[1].is_up(), "configured but not active");
        assert!(p[2].passive);
    }

    #[test]
    fn bgp_v7_and_v6() {
        let v7 = vec![
            row(&[("name", "upstream-1"), ("remote.address", "192.0.2.1"), ("remote.as", "64500"), ("established", "true"), ("uptime", "3d"), ("prefix-count", "950000")]),
            row(&[("name", "upstream-2"), ("remote.address", "192.0.2.2"), ("remote.as", "64501")]),
        ];
        let s = parse_bgp(&v7);
        assert!(s[0].is_up());
        assert_eq!(s[0].prefixes_received, Some(950000));
        assert_eq!(s[1].state, "idle");
        let v6 = vec![row(&[("name", "peer1"), ("remote-address", "10.0.0.1"), ("remote-as", "65000"), ("state", "active")])];
        let s = parse_bgp(&v6);
        assert_eq!(s[0].state, "active");
        assert!(!s[0].is_up());
    }

    #[test]
    fn ospf_neighbors() {
        let n = parse_ospf(&[row(&[("router-id", "10.255.0.2"), ("address", "10.0.12.2"), ("interface", "ether5"), ("state", "Full"), ("adjacency", "1h")])]);
        assert!(n[0].is_up());
        assert_eq!(n[0].adjacency_secs, Some(3600.0));
    }

    #[test]
    fn queues_simple_and_tree() {
        let simple = vec![row(&[
            (".id", "*1"),
            ("name", "guest"),
            ("target", "192.168.50.0/24"),
            ("max-limit", "10M/50M"),
            ("rate", "2000000/40000000"),
            ("dropped", "3/40"),
            ("queued-packets", "1/2"),
        ])];
        let q = parse_simple_queues(&simple);
        assert_eq!(q[0].max_limit_up, Some(10_000_000));
        assert_eq!(q[0].max_limit_down, Some(50_000_000));
        assert_eq!(q[0].rate_down, Some(40_000_000));
        assert_eq!(q[0].dropped_down, Some(40));
        assert_eq!(q[0].queued_packets, Some(3));
        let tree = parse_queue_tree(&[row(&[(".id", "*A"), ("name", "voip"), ("parent", "global"), ("max-limit", "0"), ("rate", "64000")])]);
        assert_eq!(tree[0].max_limit_down, None, "0 means unlimited");
        assert_eq!(tree[0].rate_down, Some(64000));
    }

    #[test]
    fn firewall_rules_keep_position_and_summarize_matches() {
        let rows = vec![
            row(&[(".id", "*2"), ("chain", "input"), ("action", "accept"), ("connection-state", "established,related"), ("packets", "1000"), ("bytes", "50000")]),
            row(&[(".id", "*5"), ("chain", "input"), ("action", "drop"), ("protocol", "tcp"), ("dst-port", "22"), ("in-interface-list", "WAN"), ("comment", "no ssh"), ("packets", "0")]),
            row(&[(".id", "*6"), ("chain", "forward"), ("action", "drop")]),
        ];
        let r = parse_firewall_filter(&rows);
        assert_eq!(r[1].position, 2);
        assert_eq!(r[1].summary, "tcp · dport 22 · in-list WAN");
        assert_eq!(r[1].packets, Some(0));
        assert_eq!(r[2].summary, "any");
    }
}
