//! Poller interface types (IDevicePoller.cs).

use std::collections::HashMap;
use std::net::Ipv6Addr;

use crate::models::Device;

/// Case-insensitive string set that remembers the first spelling inserted.
#[derive(Default, Clone, Debug)]
pub struct CiSet(HashMap<String, String>);

impl<S: AsRef<str>> FromIterator<S> for CiSet {
    fn from_iter<I: IntoIterator<Item = S>>(items: I) -> Self {
        let mut set = Self::default();
        items.into_iter().for_each(|i| {
            set.insert(i.as_ref());
        });
        set
    }
}

impl CiSet {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn insert(&mut self, s: &str) -> bool {
        let k = s.to_lowercase();
        if self.0.contains_key(&k) {
            return false;
        }
        self.0.insert(k, s.to_string());
        true
    }
    pub fn contains(&self, s: &str) -> bool {
        self.0.contains_key(&s.to_lowercase())
    }
    pub fn remove(&mut self, s: &str) -> bool {
        self.0.remove(&s.to_lowercase()).is_some()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.0.values()
    }
    pub fn extend<'a>(&mut self, it: impl IntoIterator<Item = &'a String>) {
        for s in it {
            self.insert(s);
        }
    }
    pub fn except_with(&mut self, other: &CiSet) {
        self.0.retain(|k, _| !other.0.contains_key(k));
    }
    pub fn join(&self, sep: &str) -> String {
        self.0.values().cloned().collect::<Vec<_>>().join(sep)
    }
}

/// Case-insensitive string map.
#[derive(Default, Clone, Debug)]
pub struct CiMap<V>(HashMap<String, (String, V)>);

impl<V> CiMap<V> {
    pub fn new() -> Self {
        CiMap(HashMap::new())
    }
    pub fn insert(&mut self, k: &str, v: V) {
        self.0.insert(k.to_lowercase(), (k.to_string(), v));
    }
    pub fn get(&self, k: &str) -> Option<&V> {
        self.0.get(&k.to_lowercase()).map(|(_, v)| v)
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut V> {
        self.0.get_mut(&k.to_lowercase()).map(|(_, v)| v)
    }
    pub fn contains_key(&self, k: &str) -> bool {
        self.0.contains_key(&k.to_lowercase())
    }
    pub fn remove(&mut self, k: &str) -> Option<V> {
        self.0.remove(&k.to_lowercase()).map(|(_, v)| v)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.values().map(|(k, v)| (k, v))
    }
    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.values().map(|(_, v)| v)
    }
    pub fn entry_or_insert_with(&mut self, k: &str, f: impl FnOnce() -> V) -> &mut V {
        &mut self.0.entry(k.to_lowercase()).or_insert_with(|| (k.to_string(), f())).1
    }
}

#[derive(Clone, Debug)]
pub struct KnownMacInfo {
    pub ip4: String,
    pub ip6: Option<String>,
    pub hostname: Option<String>,
}

pub struct DevicePollContext<'a> {
    pub device: &'a Device,
    pub password: String,
    pub known_mac_ips: Option<&'a CiMap<KnownMacInfo>>,
    pub collect_topology: bool,
}

#[derive(Clone, Debug, Default)]
pub struct PolledWanInfo {
    pub ip_address: Option<String>,
    pub gateway: Option<String>,
    pub dns1: Option<String>,
    pub dns2: Option<String>,
    pub dns3: Option<String>,
    pub dns4: Option<String>,
    pub interface: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub ipv6_address: Option<String>,
    pub ipv6_gateway: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PolledArpEntry {
    pub mac_address: String,
    pub ip_address: Option<String>,
    pub ipv6_addresses: Option<String>,
    pub interface: Option<String>,
    pub hostname: Option<String>,
    pub is_complete: bool,
    pub all_ipv4_addresses: CiSet,
    pub link_local_ipv6: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PolledNeighbor {
    pub local_interface: String,
    pub remote_identity: Option<String>,
    pub remote_ip: Option<String>,
    pub remote_interface: Option<String>,
    pub remote_platform: Option<String>,
    pub remote_mac: Option<String>,
}

#[derive(Clone, Debug)]
pub struct PolledBridgeHost {
    pub mac_address: String,
    pub interface: String,
    pub vlan_id: Option<i32>,
}

#[derive(Clone, Debug)]
pub struct PolledVlan {
    pub vlan_id: i32,
    pub name: Option<String>,
    pub tagged_ports: Vec<String>,
    pub untagged_ports: Vec<String>,
}

/// What a router's tables say about the hosts of IPv6 addresses.
#[derive(Clone, Debug, Default)]
pub struct Ipv6Neighbors {
    /// Every address on the LAN with its MAC; a [`PolledArpEntry`] only has the first few of a host.
    pub addresses: Vec<(Ipv6Addr, String)>,
    /// The MACs that answered the router just now, for any address of either family (link-local ones, too). The entries
    /// of a host that left stay in the tables for a while.
    pub reachable: CiSet,
}

#[derive(Clone, Debug, Default)]
pub struct DevicePollResult {
    pub cpu_usage: Option<f64>,
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    pub uptime_seconds: Option<i64>,
    pub model: Option<String>,
    pub firmware_version: Option<String>,
    pub serial_number: Option<String>,
    pub mac_address: Option<String>,
    pub arp_entries: Vec<PolledArpEntry>,
    pub unresolved_arp_ips: CiSet,
    pub ipv6_neighbors: Ipv6Neighbors,
    pub neighbors: Vec<PolledNeighbor>,
    pub bridge_hosts: Vec<PolledBridgeHost>,
    pub vlans: Vec<PolledVlan>,
    pub dhcp_hostnames: CiMap<String>,
    pub dhcp_vendor_classes: CiMap<String>,
    pub dhcp_bound_macs: CiSet,
    pub lan_interfaces: CiSet,
    pub own_ip_addresses: CiSet,
    pub wan_info: Option<PolledWanInfo>,
    /// DER certificate presented over TLS and the negotiated version (RouterOS over `api-ssl` only).
    pub tls_certificate: Option<Vec<u8>>,
    pub tls_version: Option<String>,
    /// Hardware sensors when they were read this poll (every [`SLOW_INTERVAL`](super::routeros::SLOW_INTERVAL)).
    pub health: Option<super::insights::Area<Vec<super::health::HealthSensor>>>,
    /// Insight areas read this poll.
    pub insights: super::insights::Insights,
}
