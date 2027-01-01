//! Addresses an admin listed as shared: they move between hosts on purpose, such as those of a load balancer, a
//! failover pair or a cluster. Nothing in the ARP table tells such a move from spoofing or a conflict, so MikroNet
//! has to be told. It never takes one for a host's own address, and finds out by itself which host has it.

use std::collections::HashMap;
use std::net::IpAddr;

use arc_swap::ArcSwap;
use chrono::Duration;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::ids::models::{IpRangeSet, ip_to_u128};
use crate::models::Ts;
use crate::polling::types::PolledArpEntry;
use crate::services::net::address_range;

/// Addresses whose host is remembered; a range can be far larger than what is in use.
const MAX_HOLDERS: usize = 1000;
/// How long the last host of an address nobody answers for any more is remembered.
const HOLDER_HOURS: i64 = 24;
/// A host seen this recently still has the address: a router drops one that is idle from its tables after a while.
const CURRENT_MINUTES: i64 = 10;

#[derive(Debug, Clone, FromRow, Serialize, Deserialize)]
#[sqlx(rename_all = "PascalCase")]
#[serde(rename_all = "camelCase")]
pub struct SharedAddress {
    pub id: Uuid,
    pub name: String,
    pub addresses: Vec<String>,
}

/// The host that last answered for a shared address.
#[derive(Debug, Clone, PartialEq)]
pub struct Holder {
    pub ip: IpAddr,
    pub mac: String,
    pub last_seen_at: Ts,
    pub is_current: bool,
}

#[derive(Default)]
struct Listed {
    all: IpRangeSet,
    /// First and last address of each range, with the name of its entry
    named: Vec<(u128, u128, String)>,
}

#[derive(Default)]
pub struct SharedAddresses {
    listed: ArcSwap<Listed>,
    holders: Mutex<HashMap<IpAddr, (String, Ts)>>,
    /// One at a time, so that what was read last is also kept last
    reloading: tokio::sync::Mutex<()>,
}

fn ranges(entry: &SharedAddress) -> impl Iterator<Item = (u128, u128)> {
    entry.addresses.iter().filter_map(|a| address_range(a)).map(|(first, last)| (ip_to_u128(&first), ip_to_u128(&last)))
}

pub async fn load(db: &PgPool) -> anyhow::Result<Vec<SharedAddress>> {
    Ok(sqlx::query_as::<_, SharedAddress>(r#"SELECT "Id", "Name", "Addresses" FROM "SharedAddresses" ORDER BY lower("Name"), "Id""#).fetch_all(db).await?)
}

impl SharedAddresses {
    pub async fn reload(&self, db: &PgPool) -> anyhow::Result<()> {
        let _one_at_a_time = self.reloading.lock().await;
        self.set(&load(db).await?);
        Ok(())
    }

    fn set(&self, entries: &[SharedAddress]) {
        let named: Vec<_> = entries.iter().flat_map(|e| ranges(e).map(|(first, last)| (first, last, e.name.clone()))).collect();
        let all = IpRangeSet::build(named.iter().map(|(first, last, _)| (*first, *last)).collect());
        self.listed.store(std::sync::Arc::new(Listed { all, named }));
    }

    pub fn contains(&self, ip: &str) -> bool {
        self.listed.load().all.contains_str(ip)
    }

    /// Whether the address is listed by itself, not just as a part of a network or range.
    pub fn is_listed_alone(&self, ip: &str) -> bool {
        let Ok(ip) = ip.parse() else { return false };
        let ip = ip_to_u128(&ip);
        self.listed.load().named.iter().any(|(first, last, _)| *first == ip && *last == ip)
    }

    /// The name of the entry with the address; that of the smallest range if several have it.
    pub fn name_of(&self, ip: &str) -> Option<String> {
        let ip = ip_to_u128(&ip.parse().ok()?);
        let listed = self.listed.load();
        listed.named.iter().filter(|(first, last, _)| (*first..=*last).contains(&ip)).min_by_key(|(first, last, _)| last - first).map(|(_, _, name)| name.clone())
    }

    /// Remembers which hosts answer for the shared addresses in a router's ARP and neighbor tables.
    pub fn observe(&self, entries: &[PolledArpEntry], now: Ts) {
        let listed = self.listed.load();
        if listed.all.is_empty() {
            return;
        }
        let mut holders = self.holders.lock();
        holders.retain(|ip, (_, at)| listed.all.contains(ip) && now - *at < Duration::hours(HOLDER_HOURS));
        for e in entries {
            let v4 = e.all_ipv4_addresses.iter().filter(|_| e.is_complete).map(String::as_str);
            let v6 = e.ipv6_addresses.iter().flat_map(|s| s.split(','));
            for ip in v4.chain(v6).filter_map(|ip| ip.parse::<IpAddr>().ok()).filter(|ip| listed.all.contains(ip)) {
                if holders.len() < MAX_HOLDERS || holders.contains_key(&ip) {
                    holders.insert(ip, (e.mac_address.to_uppercase(), now));
                }
            }
        }
    }

    /// The known hosts of an entry's addresses: first those that have one now, in the order of the addresses.
    pub fn holders_of(&self, entry: &SharedAddress, now: Ts) -> Vec<Holder> {
        let of = IpRangeSet::build(ranges(entry).collect());
        let mut found: Vec<Holder> = self
            .holders
            .lock()
            .iter()
            .filter(|(ip, (_, at))| of.contains(ip) && now - *at < Duration::hours(HOLDER_HOURS))
            .map(|(ip, (mac, at))| Holder { ip: *ip, mac: mac.clone(), last_seen_at: *at, is_current: now - *at < Duration::minutes(CURRENT_MINUTES) })
            .collect();
        found.sort_by_key(|h| (!h.is_current, h.ip));
        found
    }

    /// Whether a client's main address can become `new`: a shared one doesn't replace its own.
    pub fn may_replace(&self, current: Option<&str>, new: &str) -> bool {
        !self.contains(new) || current.is_none_or(|ip| self.contains(ip))
    }

    /// The address a client goes by: one that stays with it rather than a shared one, as far as it is known. `previous`
    /// is what it went by so far; its own address can be missing in the ARP table while it holds a shared one. Unless
    /// it `is_taken`: another client answers for it now.
    pub fn own_address(&self, polled: &PolledArpEntry, previous: Option<&str>, is_taken: impl Fn(&str) -> bool) -> Option<String> {
        let first = polled.ip_address.as_deref()?;
        if !self.contains(first) {
            return Some(first.to_string());
        }
        let is_own = |ip: &&str| !ip.is_empty() && !self.contains(ip);
        let previous = previous.filter(is_own);
        let v4 = &polled.all_ipv4_addresses;
        let own = if v4.is_empty() {
            polled.ipv6_addresses.iter().flat_map(|s| s.split(',')).find(is_own).or(previous)
        } else {
            // Never an IPv6 one: a client with IPv4 goes by that. The set has no order, and a client with several
            // addresses must not switch between them from poll to poll
            let lowest = || v4.iter().map(String::as_str).filter(is_own).min_by_key(|ip| ip.parse::<IpAddr>().ok());
            let unseen = || previous.filter(|ip| !ip.contains(':') && !is_taken(ip));
            previous.filter(|ip| v4.contains(ip)).or_else(lowest).or_else(unseen)
        };
        Some(own.unwrap_or(first).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polling::types::CiSet;
    use chrono::Utc;

    fn shared(entries: &[(&str, &[&str])]) -> (SharedAddresses, Vec<SharedAddress>) {
        let entries: Vec<_> =
            entries.iter().map(|(name, a)| SharedAddress { id: Uuid::new_v4(), name: name.to_string(), addresses: a.iter().map(|a| a.to_string()).collect() }).collect();
        let s = SharedAddresses::default();
        s.set(&entries);
        (s, entries)
    }

    fn arp(mac: &str, v4: &[&str], v6: &[&str]) -> PolledArpEntry {
        PolledArpEntry {
            mac_address: mac.into(),
            ip_address: v4.first().or(v6.first()).map(|s| s.to_string()),
            ipv6_addresses: (!v6.is_empty()).then(|| v6.join(",")),
            interface: None,
            hostname: None,
            is_complete: !v4.is_empty(),
            all_ipv4_addresses: v4.iter().collect::<CiSet>(),
            link_local_ipv6: None,
        }
    }

    #[test]
    fn names_go_by_the_smallest_range_of_either_family() {
        let (s, _) = shared(&[("Pool", &["10.0.0.192/27", "2001:db8::/120"]), ("Ingress", &["10.0.0.200", "2001:db8::10-2001:db8::1f"])]);
        for (ip, name) in [
            ("10.0.0.201", Some("Pool")), ("10.0.0.200", Some("Ingress")), ("2001:DB8:0::10", Some("Ingress")), ("2001:db8::1", Some("Pool")),
            ("10.0.0.191", None), ("2001:db8:1::1", None), ("10.0.0.200-10.0.0.201", None), ("", None),
        ] {
            assert_eq!(s.name_of(ip).as_deref(), name, "{ip}");
            assert_eq!(s.contains(ip), name.is_some(), "{ip}");
        }
    }

    #[test]
    fn a_shared_address_does_not_replace_an_own_one() {
        let (s, _) = shared(&[("VIP", &["10.0.0.200", "10.0.0.201", "10.0.0.0/30"])]);
        assert!(!s.may_replace(Some("10.0.0.20"), "10.0.0.200"));
        for (current, new) in [(None, "10.0.0.200"), (Some("10.0.0.201"), "10.0.0.200"), (Some("10.0.0.20"), "10.0.0.21"), (Some("10.0.0.200"), "10.0.0.20")] {
            assert!(s.may_replace(current, new), "{current:?} {new}");
        }
        assert_eq!(["10.0.0.200", "10.0.0.1", "10.0.0.20", ""].map(|ip| s.is_listed_alone(ip)), [true, false, false, false]);
    }

    #[test]
    fn a_client_goes_by_its_own_address() {
        let (s, _) = shared(&[("VIP", &["10.0.0.200", "2001:db8::200"])]);
        let own = |v4: &[&str], v6: &[&str], previous| s.own_address(&arp("A", v4, v6), previous, |ip| ip == "10.0.0.99");
        assert_eq!(own(&["10.0.0.200", "10.0.0.20"], &[], None).as_deref(), Some("10.0.0.20"));
        assert_eq!(own(&["10.0.0.20", "10.0.0.200"], &[], Some("10.0.0.19")).as_deref(), Some("10.0.0.20"));
        // Several of its own: always the same one
        let several = ["10.0.0.200", "10.0.0.31", "10.0.0.4", "10.0.0.30"];
        assert_eq!(own(&several, &[], None).as_deref(), Some("10.0.0.4"));
        assert_eq!(own(&several, &[], Some("10.0.0.30")).as_deref(), Some("10.0.0.30"));
        // Only the shared one is in the table
        assert_eq!(own(&["10.0.0.200"], &[], Some("10.0.0.20")).as_deref(), Some("10.0.0.20"));
        assert_eq!(own(&["10.0.0.200"], &[], Some("10.0.0.99")).as_deref(), Some("10.0.0.200"), "another client has it now");
        // With IPv4, an IPv6 address is never the main one
        assert_eq!(own(&["10.0.0.200"], &["2001:db8::20"], Some("")).as_deref(), Some("10.0.0.200"));
        assert_eq!(own(&["10.0.0.200"], &["2001:db8::20"], Some("2001:db8::20")).as_deref(), Some("10.0.0.200"));
        assert_eq!(own(&[], &["2001:db8::200", "2001:db8::20"], None).as_deref(), Some("2001:db8::20"));
        // A virtual router's MAC has no other address
        assert_eq!(own(&["10.0.0.200"], &[], None).as_deref(), Some("10.0.0.200"));
        assert_eq!(own(&["10.0.0.200"], &[], Some("10.0.0.200")).as_deref(), Some("10.0.0.200"));
    }

    #[test]
    fn the_host_of_a_shared_address_follows_the_arp_table() {
        let (s, entries) = shared(&[("VIP", &["10.0.0.200", "2001:db8::200"]), ("Other", &["10.0.0.9"])]);
        let start = Utc::now();
        s.observe(&[arp("aa:01", &["10.0.0.20", "10.0.0.200"], &["2001:db8::200"])], start);
        let macs = |at: usize, hours: i64| s.holders_of(&entries[at], start + Duration::hours(hours)).into_iter().map(|h| (h.ip.to_string(), h.mac)).collect::<Vec<_>>();
        assert_eq!(macs(0, 0), [("10.0.0.200".to_string(), "AA:01".to_string()), ("2001:db8::200".into(), "AA:01".into())]);
        assert!(macs(1, 0).is_empty());
        let mut stale = arp("aa:01", &["10.0.0.200"], &[]);
        stale.is_complete = false;
        s.observe(&[arp("aa:02", &["10.0.0.200"], &[]), stale], start + Duration::hours(1));
        assert_eq!(macs(0, 1)[0].1, "AA:02");
        let current: Vec<bool> = s.holders_of(&entries[0], start + Duration::hours(1)).iter().map(|h| h.is_current).collect();
        assert_eq!(current, [true, false]);
        // Those that have an address now come first
        s.observe(&[arp("aa:01", &[], &["2001:db8::200"])], start + Duration::hours(2));
        assert_eq!(macs(0, 2)[0].0, "2001:db8::200");
        // Forgotten after a day, also while no router is read
        assert_eq!(macs(0, 1 + HOLDER_HOURS).len(), 1);
        assert_eq!(macs(0, 2 + HOLDER_HOURS).len(), 0);
    }

    #[test]
    fn a_large_range_is_remembered_up_to_a_limit() {
        let (s, entries) = shared(&[("Pool", &["10.0.0.0/16"])]);
        let ips: Vec<String> = (0..MAX_HOLDERS + 5).map(|i| format!("10.0.{}.{}", i / 256, i % 256)).collect();
        s.observe(&[arp("AA:01", &ips.iter().map(String::as_str).collect::<Vec<_>>(), &[])], Utc::now());
        assert_eq!(s.holders_of(&entries[0], Utc::now()).len(), MAX_HOLDERS);
        // Once it isn't listed any more, it leaves room for others
        let vip = SharedAddress { id: Uuid::new_v4(), name: "VIP".into(), addresses: vec!["10.9.0.200".into()] };
        s.set(std::slice::from_ref(&vip));
        s.observe(&[arp("AA:02", &["10.9.0.200"], &[])], Utc::now());
        assert_eq!(s.holders_of(&vip, Utc::now()).len(), 1);
    }
}
