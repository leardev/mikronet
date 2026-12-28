//! IDS core types: findings, evidence, threat matches, IP range sets, mutes, text helpers.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::{IdsIncident, IdsSuppression, Ts};
use crate::services::net::{address_range, is_in_range, is_public_ip};

pub const INFO: i32 = 1;
pub const WARNING: i32 = 2;
pub const CRITICAL: i32 = 3;

pub fn severity_name(s: i32) -> &'static str {
    match s {
        1 => "info",
        2 => "warning",
        3 => "critical",
        _ => "info",
    }
}

/// Enum name as .NET prints it ("Info", "Warning", "Critical").
pub fn severity_enum_name(s: i32) -> String {
    match s {
        1 => "Info".into(),
        2 => "Warning".into(),
        3 => "Critical".into(),
        n => n.to_string(),
    }
}

pub fn parse_severity(s: &str) -> Option<i32> {
    match s.trim().to_lowercase().as_str() {
        "info" | "1" => Some(1),
        "warning" | "2" => Some(2),
        "critical" | "3" => Some(3),
        _ => None,
    }
}

/// Stored in IdsIncidents.EvidenceJson with JsonSerializerDefaults.Web (camelCase, nulls kept).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IdsEvidence {
    pub time: Option<Ts>,
    pub client_ip: Option<String>,
    pub peer_ip: Option<String>,
    pub port: Option<i32>,
    pub protocol: Option<String>,
    pub domain: Option<String>,
    pub application: Option<String>,
    pub tx_bytes: Option<i64>,
    pub rx_bytes: Option<i64>,
    pub connections: Option<i32>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub note: Option<String>,
}

impl IdsEvidence {
    pub fn at(t: Ts) -> Self {
        IdsEvidence { time: Some(t), ..Default::default() }
    }

    pub fn to_api(&self) -> serde_json::Value {
        serde_json::json!({
            "time": self.time, "clientIp": self.client_ip, "peerIp": self.peer_ip, "port": self.port, "protocol": self.protocol,
            "domain": self.domain, "application": self.application, "txBytes": self.tx_bytes, "rxBytes": self.rx_bytes,
            "connections": self.connections, "state": self.state, "country": self.country, "note": self.note,
        })
    }
}

#[derive(Debug, Clone)]
pub struct IdsFinding {
    pub key: String,
    pub rule_id: String,
    pub severity: i32,
    pub title: String,
    pub detail: String,
    pub device_id: Option<Uuid>,
    pub client_key: Option<String>,
    pub client_ip: Option<String>,
    pub client_mac: Option<String>,
    pub peer_ip: Option<String>,
    pub peer_domain: Option<String>,
    pub port: Option<i32>,
    pub source_port: Option<i32>,
    pub protocol: Option<String>,
    pub inbound: Option<bool>,
    pub metric: Option<f64>,
    pub flow_ids: Vec<String>,
    pub evidence: Vec<IdsEvidence>,
    pub append_evidence: bool,
    pub why: Vec<String>,
    pub persist: bool,
}

impl IdsFinding {
    pub fn new(key: impl Into<String>, rule_id: impl Into<String>, severity: i32, title: impl Into<String>, detail: impl Into<String>) -> Self {
        IdsFinding {
            key: key.into(),
            rule_id: rule_id.into(),
            severity,
            title: title.into(),
            detail: detail.into(),
            device_id: None,
            client_key: None,
            client_ip: None,
            client_mac: None,
            peer_ip: None,
            peer_domain: None,
            port: None,
            source_port: None,
            protocol: None,
            inbound: None,
            metric: None,
            flow_ids: vec![],
            evidence: vec![],
            append_evidence: false,
            why: vec![],
            persist: true,
        }
    }
}

pub mod rule_ids {
    pub const PORT_SCAN: &str = "port-scan";
    pub const HOST_SWEEP: &str = "host-sweep";
    pub const UNANSWERED: &str = "unanswered";
    pub const CONNECTION_FLOOD: &str = "connection-flood";
    pub const DNS_BYPASS: &str = "dns-bypass";
    pub const DNS_OVER_HTTPS: &str = "dns-doh";
    pub const RISKY_PORT: &str = "risky-port";
    pub const LARGE_UPLOAD: &str = "large-upload";
    pub const UNCLASSIFIED: &str = "unclassified";
    pub const THREAT_INTEL: &str = "threat-intel";
    pub const TOR: &str = "tor";
    pub const OUTBOUND_SMTP: &str = "smtp-outbound";
    pub const MINING: &str = "crypto-mining";
    pub const LATERAL_MOVEMENT: &str = "lateral-movement";
    pub const LONG_LIVED: &str = "long-lived";
    pub const DNS_THREAT: &str = "dns-threat";
    pub const DNS_TUNNEL: &str = "dns-tunnel";
    pub const DGA: &str = "dns-dga";
    pub const LOGIN_FAILURE: &str = "login-failure";
    pub const ROUTER_LOGIN: &str = "router-login";
    pub const CONFIG_CHANGE: &str = "config-change";
    pub const FIREWALL_LOG: &str = "firewall-log";
    pub const ADDRESS_LIST: &str = "address-list";
    pub const ARP_CONFLICT: &str = "arp-conflict";
    pub const ARP_MULTI_IP: &str = "arp-multi-ip";
    pub const ROUTER_HARDENING: &str = "router-hardening";
}

#[derive(Debug, Clone)]
pub struct ThreatMatch {
    pub feed_id: String,
    pub feed_name: String,
    pub severity: i32,
    pub category: String,
}

/// "{n:N0}" with the invariant culture
pub fn n0(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn plural(n: i64, word: &str) -> String {
    format!("{} {word}{}", n0(n), if n == 1 { "" } else { "s" })
}

pub fn plural2(n: i64, word: &str, plural_word: &str) -> String {
    format!("{} {}", n0(n), if n == 1 { word } else { plural_word })
}

pub use crate::format::{fmt_0_1, format_bytes};

/// Also drops the characters PostgreSQL refuses; log lines and names can contain them.
pub fn truncate(s: &str, max: usize) -> String {
    let s = s.replace('\0', "");
    if s.chars().count() <= max { s } else { s.chars().take(max - 1).collect::<String>() + "…" }
}

// ---------------------------------------------------------------- IpRangeSet

#[derive(Debug, Clone, Default)]
pub struct IpRangeSet {
    starts: Vec<u128>,
    ends: Vec<u128>,
}

pub fn ip_to_u128(ip: &IpAddr) -> u128 {
    match ip {
        IpAddr::V4(v4) => 0xffff_0000_0000u128 | u32::from(*v4) as u128,
        IpAddr::V6(v6) => u128::from(*v6),
    }
}

pub fn parse_public_range(text: &str) -> Option<(u128, u128)> {
    let (addr_part, prefix_part) = match text.find('/') {
        Some(i) => (&text[..i], Some(&text[i + 1..])),
        None => (text, None),
    };
    let addr: IpAddr = addr_part.parse().ok()?;
    if !is_public_ip(&addr) {
        return None;
    }
    let is_v4 = addr.is_ipv4();
    let max = if is_v4 { 32 } else { 128 };
    let prefix: u32 = match prefix_part {
        Some(p) => p.parse().ok().filter(|p| *p <= max)?,
        None => max,
    };
    if prefix < if is_v4 { 8 } else { 16 } {
        return None;
    }
    let host_bits = max - prefix;
    let mask: u128 = if host_bits == 0 { 0 } else { (1u128 << host_bits) - 1 };
    let start = ip_to_u128(&addr) & !mask;
    Some((start, start | mask))
}

impl IpRangeSet {
    pub fn build(mut ranges: Vec<(u128, u128)>) -> Self {
        ranges.sort_by_key(|r| r.0);
        let mut starts: Vec<u128> = vec![];
        let mut ends: Vec<u128> = vec![];
        for (s, e) in ranges {
            if let Some(last) = ends.last_mut()
                && (s <= *last || (*last != u128::MAX && s == *last + 1))
            {
                if e > *last {
                    *last = e;
                }
                continue;
            }
            starts.push(s);
            ends.push(e);
        }
        IpRangeSet { starts, ends }
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    pub fn contains_str(&self, ip: &str) -> bool {
        ip.parse::<IpAddr>().map(|a| self.contains(&a)).unwrap_or(false)
    }

    pub fn contains(&self, ip: &IpAddr) -> bool {
        if self.starts.is_empty() {
            return false;
        }
        let v = ip_to_u128(ip);
        match self.starts.binary_search(&v) {
            Ok(_) => true,
            Err(0) => false,
            Err(i) => v <= self.ends[i - 1],
        }
    }
}

// ---------------------------------------------------------------- mutes

#[derive(Debug, Clone)]
pub struct MuteTarget {
    pub rule_id: String,
    pub severity: i32,
    pub client_key: Option<String>,
    pub client_ip: Option<String>,
    pub client_mac: Option<String>,
    pub peer_ip: Option<String>,
    pub peer_domain: Option<String>,
    pub port: Option<i32>,
    pub source_port: Option<i32>,
    pub protocol: Option<String>,
    pub inbound: Option<bool>,
}

impl MuteTarget {
    pub fn of_finding(f: &IdsFinding) -> Self {
        MuteTarget {
            rule_id: f.rule_id.clone(),
            severity: f.severity,
            client_key: f.client_key.clone(),
            client_ip: f.client_ip.clone(),
            client_mac: f.client_mac.clone(),
            peer_ip: f.peer_ip.clone(),
            peer_domain: f.peer_domain.clone(),
            port: f.port,
            source_port: f.source_port,
            protocol: f.protocol.clone(),
            inbound: f.inbound,
        }
    }
    pub fn of_incident(i: &IdsIncident) -> Self {
        MuteTarget {
            rule_id: i.rule_id.clone(),
            severity: i.severity,
            client_key: i.client_key.clone(),
            client_ip: i.client_ip.clone(),
            client_mac: i.client_mac.clone(),
            peer_ip: i.peer_ip.clone(),
            peer_domain: i.peer_domain.clone(),
            port: i.port,
            source_port: i.source_port,
            protocol: i.protocol.clone(),
            inbound: i.inbound,
        }
    }
}

pub const MUTE_PROTOCOLS: &[&str] = &["TCP", "UDP", "ICMP", "GRE", "ESP"];

#[derive(Debug, Clone)]
pub struct IdsMute {
    pub row: IdsSuppression,
    ports: Vec<(i32, i32)>,
    source_ports: Vec<(i32, i32)>,
    /// The networks and address ranges among the clients
    client_ranges: Vec<(IpAddr, IpAddr)>,
}

/// A mute's client that stands for several addresses, unlike a MAC or a single one.
pub fn is_address_range(client: &str) -> bool {
    client.contains(['/', '-'])
}

pub fn has_criteria(s: &IdsSuppression) -> bool {
    !s.rule_ids.is_empty()
        || !s.clients.is_empty()
        || s.peer.is_some()
        || s.ports.is_some()
        || s.source_ports.is_some()
        || s.protocol.is_some()
        || s.direction.is_some()
        || s.max_severity.is_some()
}

pub fn is_rule_only(s: &IdsSuppression) -> bool {
    !s.rule_ids.is_empty()
        && s.clients.is_empty()
        && s.peer.is_none()
        && s.ports.is_none()
        && s.source_ports.is_none()
        && s.protocol.is_none()
        && s.direction.is_none()
        && s.max_severity.is_none()
}

fn parse_ports(spec: Option<&str>) -> Result<Option<Vec<(i32, i32)>>, String> {
    let Some(spec) = spec.filter(|s| !s.trim().is_empty()) else { return Ok(None) };
    let parts: Vec<&str> = spec.split(',').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.len() > 50 {
        return Err("at most 50 ports or ranges".into());
    }
    let mut ranges = vec![];
    for part in parts {
        let (f, t) = match part.find('-') {
            None => (part, part),
            Some(i) => (part[..i].trim(), part[i + 1..].trim()),
        };
        match (f.parse::<i32>(), t.parse::<i32>()) {
            (Ok(a), Ok(b)) if (0..=65535).contains(&a) && (0..=65535).contains(&b) && a <= b => ranges.push((a, b)),
            _ => return Err(format!("'{part}' is not a port (0-65535) or a range like 6000-6100")),
        }
    }
    ranges.sort();
    ranges.dedup();
    Ok(if ranges.is_empty() { None } else { Some(ranges) })
}

pub fn normalize_ports(spec: Option<&str>) -> Result<Option<String>, String> {
    Ok(parse_ports(spec)?.map(|r| r.iter().map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") }).collect::<Vec<_>>().join(",")))
}

fn same(v: &str, c: Option<&String>) -> bool {
    c.is_some_and(|c| c.eq_ignore_ascii_case(v))
}

fn same_or_sub(domain: Option<&String>, parent: &str) -> bool {
    let Some(d) = domain else { return false };
    let (dl, pl) = (d.to_lowercase(), parent.to_lowercase());
    dl.ends_with(&pl) && (dl.len() == pl.len() || dl.as_bytes()[dl.len() - pl.len() - 1] == b'.')
}

impl IdsMute {
    pub fn compile(row: IdsSuppression) -> Self {
        let ports = parse_ports(row.ports.as_deref()).ok().flatten().unwrap_or_default();
        let source_ports = parse_ports(row.source_ports.as_deref()).ok().flatten().unwrap_or_default();
        let client_ranges = row.clients.iter().filter(|c| is_address_range(c)).filter_map(|c| address_range(c)).collect();
        IdsMute { row, ports, source_ports, client_ranges }
    }

    fn covers_address(&self, t: &MuteTarget) -> bool {
        let ip = t.client_ip.as_ref().or(t.client_key.as_ref()).and_then(|ip| ip.parse().ok());
        ip.is_some_and(|ip| self.client_ranges.iter().any(|range| is_in_range(&ip, range)))
    }

    pub fn matches(&self, t: &MuteTarget, now: Ts) -> bool {
        let s = &self.row;
        if !s.enabled || !has_criteria(s) {
            return false;
        }
        if s.expires_at.is_some_and(|e| e <= now) {
            return false;
        }
        if s.max_severity.is_some_and(|m| t.severity > m) {
            return false;
        }
        if !s.rule_ids.is_empty() && !s.rule_ids.contains(&t.rule_id) {
            return false;
        }
        if !s.clients.is_empty()
            && !s.clients.iter().any(|c| same(c, t.client_key.as_ref()) || same(c, t.client_ip.as_ref()) || same(c, t.client_mac.as_ref()))
            && !self.covers_address(t)
        {
            return false;
        }
        if let Some(p) = &s.peer
            && !(same(p, t.peer_ip.as_ref()) || same_or_sub(t.peer_domain.as_ref(), p))
        {
            return false;
        }
        if let Some(p) = &s.protocol
            && !same(p, t.protocol.as_ref())
        {
            return false;
        }
        if let Some(d) = &s.direction
            && t.inbound != Some(d == "inbound")
        {
            return false;
        }
        if !self.ports.is_empty() && !t.port.is_some_and(|p| self.ports.iter().any(|(a, b)| p >= *a && p <= *b)) {
            return false;
        }
        if !self.source_ports.is_empty()
            && let Some(sp) = t.source_port
            && !self.source_ports.iter().any(|(a, b)| sp >= *a && sp <= *b)
        {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        let s = IpRangeSet::build(vec![parse_public_range("8.8.8.0/24").unwrap(), parse_public_range("1.1.1.1").unwrap()]);
        assert!(s.contains_str("8.8.8.8"));
        assert!(s.contains_str("1.1.1.1"));
        assert!(!s.contains_str("1.1.1.2"));
        assert!(parse_public_range("10.0.0.0/8").is_none());
        assert_eq!(normalize_ports(Some("443, 22,6000-6100,22")).unwrap().as_deref(), Some("22,443,6000-6100"));
        assert_eq!(n0(1234567), "1,234,567");
        assert_eq!(format_bytes(1536), "1.5 KB");
    }
}
