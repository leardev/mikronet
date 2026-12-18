//! `RogueDhcp`: a DHCP server the router does not know answers on the network.
//!
//! RouterOS detects them itself once `/ip dhcp-server alert` is set up for an interface: servers whose
//! offers it sees there and that are not in `valid-server` are listed in `unknown-server` until
//! `alert-timeout` passes. MikroNet reads that list with the other slow insight areas (routers only).
//!
//! IPv4 only: RouterOS has no detection of unknown DHCPv6 servers or rogue router advertisements, and
//! the router's API shows no other servers' answers to read instead.

use std::collections::HashSet;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::normalize_mac;
use crate::polling::routeros_client::Row;
use crate::services::insights::{AREA_DHCP, Finding, ItemState, Level};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnknownServer {
    pub mac: Option<String>,
    pub ip: Option<String>,
}

impl UnknownServer {
    /// The item key: the MAC, or the address when RouterOS gave no MAC.
    pub fn key(&self) -> Option<&str> {
        self.mac.as_deref().or(self.ip.as_deref())
    }
}

/// Unknown servers per interface that get an issue (and an alert) of their own. A DHCP starvation tool
/// that answers from random MACs would otherwise raise one critical alert per MAC; the rest share one
/// summary issue per interface.
pub const MAX_PER_INTERFACE: usize = 10;
/// Unknown servers read per interface; the rest of a longer list is ignored.
pub const MAX_PARSED: usize = 1000;
/// Item suffix of an interface's summary issue ("bridge|more").
pub const MORE: &str = "more";

/// One `/ip/dhcp-server/alert` entry.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DhcpAlert {
    pub interface: String,
    pub disabled: bool,
    pub unknown_servers: Vec<UnknownServer>,
}

/// The `unknown-server` value: MACs and addresses separated by commas or spaces, an address following
/// the MAC of the same server ("AA:BB:CC:DD:EE:FF/192.168.1.2" and "mac=… ip=…" work too).
pub fn parse_unknown_servers(v: &str) -> Vec<UnknownServer> {
    let mut out: Vec<UnknownServer> = vec![];
    for token in v.split([',', ' ', ';', '/', '\t']).filter(|t| !t.is_empty()) {
        let token = token.split_once('=').map_or(token, |(_, v)| v).trim_matches('"');
        if let Some(mac) = normalize_mac(token) {
            out.push(UnknownServer { mac: Some(mac), ip: None });
        } else if let Ok(ip) = token.parse::<IpAddr>() {
            match out.last_mut() {
                Some(s) if s.ip.is_none() && s.mac.is_some() => s.ip = Some(ip.to_string()),
                _ => out.push(UnknownServer { mac: None, ip: Some(ip.to_string()) }),
            }
        }
    }
    let mut seen = HashSet::new();
    out.retain(|s| s.key().is_some_and(|k| seen.insert(k.to_string())));
    out.truncate(MAX_PARSED);
    out
}

pub fn parse_dhcp_alerts(rows: &[Row]) -> Vec<DhcpAlert> {
    rows.iter()
        .filter_map(|r| {
            Some(DhcpAlert {
                interface: r.get("interface")?.clone(),
                disabled: r.get("disabled").is_some_and(|v| v == "true" || v == "yes"),
                unknown_servers: r.get("unknown-server").map(|v| parse_unknown_servers(v)).unwrap_or_default(),
            })
        })
        .collect()
}

/// Findings for one reading; `name` labels a MAC ("AA:BB:… (TP-Link)").
pub fn findings(alerts: &[DhcpAlert], prev: &[ItemState], name: &dyn Fn(&str) -> String) -> Vec<Finding> {
    let mut out = vec![];
    let mut current = HashSet::new();
    for a in alerts.iter().filter(|a| !a.disabled) {
        let mut shown = 0;
        let mut more = 0;
        for s in &a.unknown_servers {
            let Some(key) = s.key() else { continue };
            let item = format!("{}|{key}", a.interface);
            if current.contains(&item) {
                continue;
            }
            // When one of the shown servers goes away, the next one past the cap gets an issue and an alert
            // of its own: intended (it is a new server to look at), and the rule's cooldown limits them
            if shown == MAX_PER_INTERFACE {
                more += 1;
                continue;
            }
            current.insert(item.clone());
            shown += 1;
            let who = match (&s.mac, &s.ip) {
                (Some(m), Some(ip)) => format!("{} at {ip}", name(m)),
                (Some(m), None) => name(m),
                (None, Some(ip)) => ip.clone(),
                (None, None) => continue,
            };
            let title = format!("Unknown DHCP server on {}: {who}", a.interface);
            // Clients that take its offer get wrong addresses, gateway or DNS: no need to wait for a second reading
            out.push(
                Finding::new(AREA_DHCP, item, format!("DHCP on {}", a.interface), Level::Critical)
                    .text(title.clone(), title)
                    .immediate(true)
                    .alert("RogueDhcp", true),
            );
        }
        if more > 0 {
            let item = format!("{}|{MORE}", a.interface);
            let title = if more == 1 { format!("1 more unknown DHCP server on {}", a.interface) } else { format!("{more} more unknown DHCP servers on {}", a.interface) };
            current.insert(item.clone());
            out.push(
                Finding::new(AREA_DHCP, item, format!("DHCP on {}", a.interface), Level::Critical)
                    .text(title.clone(), title)
                    .immediate(true)
                    .alert("RogueDhcp", true),
            );
        }
    }
    out.extend(
        super::settling(prev, AREA_DHCP, &current, |s| format!("{} no longer seen", s.title.as_deref().unwrap_or(&s.label)))
            .into_iter()
            .map(|f| f.alert("RogueDhcp", true)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn unknown_server_lists_in_several_notations() {
        assert_eq!(parse_unknown_servers(""), []);
        assert_eq!(
            parse_unknown_servers("6c:3b:6b:00:00:01,192.168.88.2"),
            [UnknownServer { mac: Some("6C:3B:6B:00:00:01".into()), ip: Some("192.168.88.2".into()) }]
        );
        let two = parse_unknown_servers("6C:3B:6B:00:00:01/10.0.0.2, 6C:3B:6B:00:00:02");
        assert_eq!(two.len(), 2);
        assert_eq!(two[1], UnknownServer { mac: Some("6C:3B:6B:00:00:02".into()), ip: None });
        let kv = parse_unknown_servers("mac=6C:3B:6B:00:00:01 ip=\"10.0.0.2\"");
        assert_eq!(kv[0].ip.as_deref(), Some("10.0.0.2"));
        // Duplicates and junk are dropped
        assert_eq!(parse_unknown_servers("6C:3B:6B:00:00:01 6c:3b:6b:00:00:01 nonsense").len(), 1);
        assert_eq!(parse_unknown_servers("10.0.0.9")[0].key(), Some("10.0.0.9"));
    }

    #[test]
    fn alert_entries_parse() {
        let a = parse_dhcp_alerts(&[
            row(&[("interface", "bridge"), ("unknown-server", "6C:3B:6B:00:00:01")]),
            row(&[("interface", "vlan20"), ("disabled", "true")]),
            row(&[("valid-server", "x")]),
        ]);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].unknown_servers.len(), 1);
        assert!(a[1].disabled);
    }

    #[test]
    fn unknown_servers_are_critical_at_once_and_recover() {
        let alerts = [
            DhcpAlert { interface: "bridge".into(), disabled: false, unknown_servers: parse_unknown_servers("6C:3B:6B:00:00:01,192.168.88.2") },
            DhcpAlert { interface: "guest".into(), disabled: true, unknown_servers: parse_unknown_servers("6C:3B:6B:00:00:09") },
        ];
        let f = findings(&alerts, &[], &|m| format!("TP-Link ({m})"));
        assert_eq!(f.len(), 1, "disabled entries are skipped");
        assert_eq!(f[0].item, "bridge|6C:3B:6B:00:00:01");
        assert_eq!(f[0].level, Level::Critical);
        assert!(f[0].immediate);
        assert_eq!(f[0].title, "Unknown DHCP server on bridge: TP-Link (6C:3B:6B:00:00:01) at 192.168.88.2");

        let prev = ItemState {
            area: AREA_DHCP.into(),
            item: f[0].item.clone(),
            label: f[0].label.clone(),
            state: "critical".into(),
            since: Utc::now(),
            pending_state: None,
            pending_count: 0,
            title: Some(f[0].title.clone()),
            ever_up: false,
            last_seen_at: Utc::now(),
        };
        let gone = findings(&[], &[prev], &|m| m.to_string());
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].level, Level::Normal);
        assert!(!gone[0].immediate, "recovery is debounced");
        assert!(gone[0].message.ends_with("no longer seen"));
    }

    #[test]
    fn a_flood_of_unknown_servers_is_capped_per_interface() {
        let list: Vec<String> = (0..MAX_PER_INTERFACE + 5).map(|i| format!("6C:3B:6B:00:00:{i:02X}")).collect();
        let alerts = [
            DhcpAlert { interface: "bridge".into(), disabled: false, unknown_servers: parse_unknown_servers(&list.join(",")) },
            DhcpAlert { interface: "vlan20".into(), disabled: false, unknown_servers: parse_unknown_servers("6C:3B:6B:00:00:01") },
        ];
        let f = findings(&alerts, &[], &|m| m.to_string());
        assert_eq!(f.len(), MAX_PER_INTERFACE + 2, "10 on bridge, its summary, one on vlan20");
        let more = &f[MAX_PER_INTERFACE];
        assert_eq!(more.item, "bridge|more");
        assert_eq!(more.title, "5 more unknown DHCP servers on bridge");
        let one = [DhcpAlert { interface: "bridge".into(), disabled: false, unknown_servers: parse_unknown_servers(&list[..MAX_PER_INTERFACE + 1].join(",")) }];
        assert_eq!(findings(&one, &[], &|m| m.to_string())[MAX_PER_INTERFACE].title, "1 more unknown DHCP server on bridge");
        assert_eq!(more.level, Level::Critical);
        assert!(more.alert.is_some());
        assert_eq!(f.last().unwrap().item, "vlan20|6C:3B:6B:00:00:01");

        // Fewer servers later: the summary settles with the others
        let prev: Vec<ItemState> = f
            .iter()
            .map(|x| ItemState {
                area: AREA_DHCP.into(),
                item: x.item.clone(),
                label: x.label.clone(),
                state: "critical".into(),
                since: Utc::now(),
                pending_state: None,
                pending_count: 0,
                title: Some(x.title.clone()),
                ever_up: false,
                last_seen_at: Utc::now(),
            })
            .collect();
        let few = [DhcpAlert { interface: "bridge".into(), disabled: false, unknown_servers: parse_unknown_servers(&list[..2].join(",")) }];
        let f = findings(&few, &prev, &|m| m.to_string());
        let summary = f.iter().find(|x| x.item == "bridge|more").expect("settles");
        assert_eq!(summary.level, Level::Normal);
        assert!(summary.alert.is_some());
    }

    #[test]
    fn long_unknown_server_lists_are_cut() {
        let list: Vec<String> = (0..MAX_PARSED + 50).map(|i| format!("02:00:00:00:{:02X}:{:02X}", i / 256, i % 256)).collect();
        assert_eq!(parse_unknown_servers(&list.join(",")).len(), MAX_PARSED);
    }
}
