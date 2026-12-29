//! `DuplicateIp`: one IPv4 or IPv6 address answered by two or more MAC addresses.
//!
//! A router's ARP and neighbor tables hold one MAC per address and interface, so a conflict mostly
//! shows as the address switching back and forth between MACs from one poll to the next. One switch
//! is an address that moved (a new DHCP lease, a replaced network card) and is fine; switching back,
//! or on to a third MAC, within [`WINDOW_SECS`] is a conflict. Two MACs in the same reading (on two
//! interfaces) are a conflict at once. The insights debounce then needs it in two readings in a row.
//!
//! Virtual router MACs (VRRP, HSRP) are left out: their address is shared on purpose. So are the addresses an admin
//! listed as shared, whatever MAC answers for them. The router's own
//! addresses never reach this point (the poller drops them from the ARP list).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use chrono::Duration;
use parking_lot::Mutex;
use uuid::Uuid;

use super::normalize_mac;
use crate::models::{Device, Ts};
use crate::polling::types::PolledArpEntry;
use crate::services::insights::{AREA_IP_CONFLICT, Finding, ItemState, Level, apply, load_states, mac_label};
use crate::state::AppCtx;

/// How long a MAC and a switch between MACs count for an address.
pub const WINDOW_SECS: i64 = 600;
/// The conflict list is turned into findings at most this often per device (the device poll runs every
/// few seconds); with the two-reading debounce a conflict must last about a minute before it is an issue.
pub const EVALUATE_EVERY_SECS: i64 = 30;
/// Addresses tracked per router; new ones are skipped at the cap, so a host that answers for a flood of
/// addresses can't grow the memory without bound.
pub const MAX_TRACKED_ADDRESSES: usize = 20_000;
/// Conflicts turned into issues per evaluation; the rest are summed up in one issue ([`MORE_ITEM`]).
pub const MAX_FINDINGS: usize = 50;
/// Item of the summary issue for the conflicts past [`MAX_FINDINGS`].
pub const MORE_ITEM: &str = "more";

/// A MAC that several routers share on purpose: VRRP (IPv4 and IPv6), HSRP v1 and v2, and group
/// (multicast or broadcast) addresses, which never belong to one host.
pub fn is_shared_mac(mac: &str) -> bool {
    let u = mac.to_ascii_uppercase();
    let group = u8::from_str_radix(u.get(..2).unwrap_or("00"), 16).is_ok_and(|b| b & 1 == 1);
    group || u.starts_with("00:00:5E:00:01:") || u.starts_with("00:00:5E:00:02:") || u.starts_with("00:00:0C:07:AC:") || u.starts_with("00:00:0C:9F:F")
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub ip: String,
    /// Every MAC seen for the address within the window, sorted.
    pub macs: Vec<String>,
}

#[derive(Default)]
struct IpHistory {
    current: Option<String>,
    seen: HashMap<String, Ts>,
    switches: VecDeque<Ts>,
    together: bool,
}

#[derive(Default)]
struct DeviceIps {
    ips: HashMap<String, IpHistory>,
    evaluated_at: Option<Ts>,
    /// Start of the history: the first reading this tracker saw (after a restart the history starts
    /// empty), or the first one after a gap longer than [`WINDOW_SECS`] (the old history has expired).
    started_at: Option<Ts>,
    last_observed_at: Option<Ts>,
}

#[derive(Default)]
pub struct IpConflictTracker {
    devices: Mutex<HashMap<Uuid, DeviceIps>>,
}

/// Address (lower case) → MACs answering for it in one reading. Addresses with a shared MAC are dropped.
pub fn addresses(entries: &[PolledArpEntry]) -> HashMap<String, BTreeSet<String>> {
    let mut by_ip: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut shared: HashSet<String> = HashSet::new();
    for e in entries {
        let Some(mac) = normalize_mac(&e.mac_address) else { continue };
        // An incomplete ARP entry is a stale answer, not a host that answers now
        let v4 = e.all_ipv4_addresses.iter().filter(|_| e.is_complete).cloned();
        let v6 = e.ipv6_addresses.iter().flat_map(|s| s.split(',')).filter(|s| !s.is_empty()).map(str::to_string);
        for ip in v4.chain(v6) {
            let ip = ip.to_ascii_lowercase();
            if is_shared_mac(&mac) {
                shared.insert(ip);
                continue;
            }
            by_ip.entry(ip).or_default().insert(mac.clone());
        }
    }
    by_ip.retain(|ip, _| !shared.contains(ip));
    by_ip
}

impl IpConflictTracker {
    /// Adds one reading of a device's ARP and neighbor tables. Returns the device's current conflicts when
    /// they are due for evaluation, `None` in between.
    pub fn observe(&self, device: Uuid, entries: &[PolledArpEntry], now: Ts) -> Option<Vec<Conflict>> {
        let window = Duration::seconds(WINDOW_SECS);
        let mut g = self.devices.lock();
        let d = g.entry(device).or_default();
        // A router that wasn't read for longer than the window comes back without a history: warm up again
        if d.last_observed_at.is_none_or(|at| now - at > window) {
            d.started_at = Some(now);
        }
        d.last_observed_at = Some(now);
        for (ip, macs) in addresses(entries) {
            if d.ips.len() >= MAX_TRACKED_ADDRESSES && !d.ips.contains_key(&ip) {
                continue;
            }
            let h = d.ips.entry(ip).or_default();
            for m in &macs {
                h.seen.insert(m.clone(), now);
            }
            h.together = macs.len() > 1;
            if macs.len() == 1
                && let Some(only) = macs.first()
            {
                if h.current.as_ref().is_some_and(|c| c != only) {
                    h.switches.push_back(now);
                }
                h.current = Some(only.clone());
            }
        }
        for h in d.ips.values_mut() {
            h.seen.retain(|_, at| now - *at <= window);
            while h.switches.front().is_some_and(|at| now - *at > window) {
                h.switches.pop_front();
            }
            if h.seen.values().all(|at| *at < now) {
                // Not in this reading
                h.together = false;
            }
        }
        d.ips.retain(|_, h| !h.seen.is_empty());

        if d.evaluated_at.is_some_and(|at| now - at < Duration::seconds(EVALUATE_EVERY_SECS)) {
            return None;
        }
        d.evaluated_at = Some(now);
        let mut out: Vec<Conflict> = d
            .ips
            .iter()
            .filter(|(_, h)| h.seen.len() > 1 && (h.together || h.switches.len() >= 2))
            .map(|(ip, h)| {
                let mut macs: Vec<String> = h.seen.keys().cloned().collect();
                macs.sort();
                Conflict { ip: ip.clone(), macs }
            })
            .collect();
        out.sort_by(|a, b| a.ip.cmp(&b.ip));
        Some(out)
    }

    /// Whether the device's history is younger than [`WINDOW_SECS`] (just started, or after a restart):
    /// a conflict that flips between MACs isn't seen again yet, so its stored issue must not settle.
    pub fn warming_up(&self, device: Uuid, now: Ts) -> bool {
        self.devices.lock().get(&device).and_then(|d| d.started_at).is_none_or(|at| now - at < Duration::seconds(WINDOW_SECS))
    }

    pub fn retain_devices(&self, known: &HashSet<Uuid>) {
        self.devices.lock().retain(|k, _| known.contains(k));
    }
}

/// Adds a router's ARP and neighbor reading and, when due, turns its conflicts into issues and alerts.
pub async fn evaluate(ctx: &AppCtx, device: &Device, entries: &[PolledArpEntry], now: Ts) {
    let tracker = &ctx.ext.polling.network_alerts.ip_conflicts;
    let Some(mut conflicts) = tracker.observe(device.id, entries, now) else { return };
    let shared = &ctx.ext.shared_addresses;
    conflicts.retain(|c| !shared.contains(&c.ip));
    let warming_up = tracker.warming_up(device.id, now);
    let r = async {
        let prev = load_states(&ctx.db, device.id, &[AREA_IP_CONFLICT]).await?;
        if conflicts.is_empty() && prev.is_empty() {
            return Ok(());
        }
        // Only reached with conflicts or open issues: the directory is not read on every poll
        let clients = ctx.clients.get().await;
        apply(ctx, device, &[AREA_IP_CONFLICT], findings(&conflicts, &prev, warming_up, &|ip| shared.contains(ip), &|m| mac_label(ctx, &clients, m)), now).await
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("Checking {} for duplicate IP addresses failed: {e:#}", device.name);
    }
}

/// Findings for the conflicts of one evaluation; `name` labels a MAC ("AA:BB:… (NAS)"). At most
/// [`MAX_FINDINGS`] conflicts get an issue of their own; the rest share one summary issue. While the
/// tracker is `warming_up`, stored issues it doesn't see (yet) keep their state instead of recovering.
/// Those of addresses that were listed as shared since (`is_shared`) recover in any case.
pub fn findings(conflicts: &[Conflict], prev: &[ItemState], warming_up: bool, is_shared: &dyn Fn(&str) -> bool, name: &dyn Fn(&str) -> String) -> Vec<Finding> {
    let mut out: Vec<Finding> = conflicts
        .iter()
        .take(MAX_FINDINGS)
        .map(|c| {
            let who: Vec<String> = c.macs.iter().map(|m| name(m)).collect();
            let title = format!("{} is used by {} devices", c.ip, c.macs.len());
            let message = format!("{title}: {}", who.join(", "));
            Finding::new(AREA_IP_CONFLICT, c.ip.clone(), c.ip.clone(), Level::Warning).text(title, message).value(Some(c.macs.len() as f64), "").alert("DuplicateIp", true)
        })
        .collect();
    let mut current: HashSet<String> = conflicts.iter().take(MAX_FINDINGS).map(|c| c.ip.clone()).collect();
    if let Some(more) = conflicts.len().checked_sub(MAX_FINDINGS).filter(|n| *n > 0) {
        let title = if more == 1 { "1 more address is used by several devices".to_string() } else { format!("{more} more addresses are used by several devices") };
        out.push(
            Finding::new(AREA_IP_CONFLICT, MORE_ITEM, "More addresses", Level::Warning).text(title.clone(), title).value(Some(more as f64), "").alert("DuplicateIp", true),
        );
        current.insert(MORE_ITEM.to_string());
    }
    if warming_up {
        out.extend(prev.iter().filter(|s| s.area == AREA_IP_CONFLICT && !current.contains(&s.item) && s.level().is_issue() && !is_shared(&s.item)).map(|s| {
            let title = s.title.clone().unwrap_or_else(|| s.label.clone());
            Finding::new(AREA_IP_CONFLICT, s.item.clone(), s.label.clone(), s.level()).text(title.clone(), title).immediate(true).alert("DuplicateIp", true)
        }));
        current.extend(prev.iter().filter(|s| !is_shared(&s.item)).map(|s| s.item.clone()));
    }
    let settled = |s: &ItemState| match s.item.as_str() {
        MORE_ITEM => "No more addresses in conflict".to_string(),
        ip if is_shared(ip) => format!("{ip} is listed as a shared address"),
        ip => format!("{ip} is used by one device again"),
    };
    out.extend(super::settling(prev, AREA_IP_CONFLICT, &current, settled).into_iter().map(|f| f.alert("DuplicateIp", true)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polling::types::CiSet;
    use chrono::Utc;

    fn entry(mac: &str, v4: &[&str], v6: Option<&str>) -> PolledArpEntry {
        let mut all = CiSet::new();
        for ip in v4 {
            all.insert(ip);
        }
        PolledArpEntry {
            mac_address: mac.into(),
            ip_address: v4.first().map(|s| s.to_string()),
            ipv6_addresses: v6.map(str::to_string),
            interface: Some("bridge".into()),
            hostname: None,
            is_complete: true,
            all_ipv4_addresses: all,
            link_local_ipv6: None,
        }
    }

    const A: &str = "AA:AA:AA:AA:AA:01";
    const B: &str = "AA:AA:AA:AA:AA:02";
    const C: &str = "aa:aa:aa:aa:aa:03";

    /// Feeds readings 40 s apart (each one evaluated) and returns the conflicts of the last one.
    fn run(readings: &[Vec<PolledArpEntry>]) -> Vec<Conflict> {
        let t = IpConflictTracker::default();
        let d = Uuid::new_v4();
        let start = Utc::now();
        let mut last = vec![];
        for (i, r) in readings.iter().enumerate() {
            last = t.observe(d, r, start + Duration::seconds(40 * i as i64)).expect("due");
        }
        last
    }

    #[test]
    fn an_address_that_moved_once_is_no_conflict() {
        let c = run(&[vec![entry(A, &["192.168.1.20"], None)], vec![entry(B, &["192.168.1.20"], None)], vec![entry(B, &["192.168.1.20"], None)]]);
        assert!(c.is_empty(), "{c:?}");
    }

    #[test]
    fn switching_back_and_forth_is_a_conflict() {
        let c = run(&[vec![entry(A, &["192.168.1.20"], None)], vec![entry(B, &["192.168.1.20"], None)], vec![entry(A, &["192.168.1.20"], None)]]);
        assert_eq!(c, [Conflict { ip: "192.168.1.20".into(), macs: vec![A.into(), B.into()] }]);
    }

    #[test]
    fn moving_on_to_a_third_mac_is_a_conflict() {
        let c = run(&[vec![entry(A, &["10.0.0.5"], None)], vec![entry(B, &["10.0.0.5"], None)], vec![entry(C, &["10.0.0.5"], None)]]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].macs.len(), 3);
    }

    #[test]
    fn two_macs_in_one_reading_are_a_conflict_at_once() {
        let c = run(&[vec![entry(A, &["192.168.1.20"], None), entry(B, &["192.168.1.20"], None)]]);
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn ipv6_neighbors_count_too() {
        let ip = "2001:db8::20";
        let c = run(&[vec![entry(A, &[], Some(ip))], vec![entry(B, &[], Some("2001:DB8::20,2001:db8::99"))], vec![entry(A, &[], Some(ip))]]);
        assert_eq!(c.iter().map(|c| c.ip.as_str()).collect::<Vec<_>>(), [ip]);
    }

    #[test]
    fn vrrp_and_hsrp_addresses_are_shared_on_purpose() {
        assert!(is_shared_mac("00:00:5e:00:01:0a"));
        assert!(is_shared_mac("00:00:5E:00:02:01"));
        assert!(is_shared_mac("00:00:0C:07:AC:01"));
        assert!(is_shared_mac("01:00:5E:00:00:01"));
        assert!(!is_shared_mac(A));
        let vip = "192.168.1.1";
        let c = run(&[
            vec![entry("00:00:5E:00:01:01", &[vip], None), entry(A, &[vip], None)],
            vec![entry(B, &[vip], None)],
            vec![entry(A, &[vip], None)],
        ]);
        // The virtual MAC excluded the address in the first reading only; it is judged on what follows
        assert!(c.iter().all(|c| !c.macs.iter().any(|m| m.starts_with("00:00:5E"))), "{c:?}");
    }

    #[test]
    fn incomplete_arp_entries_are_ignored() {
        let mut stale = entry(B, &["192.168.1.20"], None);
        stale.is_complete = false;
        let c = run(&[vec![entry(A, &["192.168.1.20"], None), stale]]);
        assert!(c.is_empty());
    }

    #[test]
    fn conflicts_expire_after_the_window() {
        let t = IpConflictTracker::default();
        let d = Uuid::new_v4();
        let s = Utc::now();
        let ip = "192.168.1.20";
        for (i, m) in [A, B, A].iter().enumerate() {
            t.observe(d, &[entry(m, &[ip], None)], s + Duration::seconds(40 * i as i64));
        }
        let later = t.observe(d, &[entry(A, &[ip], None)], s + Duration::seconds(80 + WINDOW_SECS + 1)).unwrap();
        assert!(later.is_empty(), "{later:?}");
    }

    #[test]
    fn evaluation_is_throttled() {
        let t = IpConflictTracker::default();
        let d = Uuid::new_v4();
        let s = Utc::now();
        assert!(t.observe(d, &[], s).is_some());
        assert!(t.observe(d, &[], s + Duration::seconds(5)).is_none());
        assert!(t.observe(d, &[], s + Duration::seconds(EVALUATE_EVERY_SECS)).is_some());
    }

    #[test]
    fn findings_name_the_devices_and_recover() {
        let conflicts = [Conflict { ip: "192.168.1.20".into(), macs: vec![A.into(), B.into()] }];
        let f = findings(&conflicts, &[], false, &|_| false, &|m| format!("host-{}", &m[15..]));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Warning);
        assert_eq!(f[0].title, "192.168.1.20 is used by 2 devices");
        assert_eq!(f[0].message, "192.168.1.20 is used by 2 devices: host-01, host-02");
        assert_eq!(f[0].alert.as_ref().unwrap().event_type, "DuplicateIp");

        let prev = ItemState {
            area: AREA_IP_CONFLICT.into(),
            item: "192.168.1.20".into(),
            label: "192.168.1.20".into(),
            state: "warning".into(),
            since: Utc::now(),
            pending_state: None,
            pending_count: 0,
            title: None,
            ever_up: false,
            last_seen_at: Utc::now(),
        };
        let f = findings(&[], &[prev], false, &|_| false, &|m| m.to_string());
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Normal);
        assert!(f[0].alert.is_some());
    }

    #[test]
    fn a_flood_of_conflicts_is_capped() {
        let conflicts: Vec<Conflict> = (0..MAX_FINDINGS + 10).map(|i| Conflict { ip: format!("10.0.{}.{}", i / 250, i % 250), macs: vec![A.into(), B.into()] }).collect();
        let f = findings(&conflicts, &[], false, &|_| false, &|m| m.to_string());
        assert_eq!(f.len(), MAX_FINDINGS + 1);
        let more = f.last().unwrap();
        assert_eq!(more.item, MORE_ITEM);
        assert_eq!(more.title, "10 more addresses are used by several devices");
        assert_eq!(more.alert.as_ref().unwrap().event_type, "DuplicateIp");
        assert_eq!(findings(&conflicts[..MAX_FINDINGS], &[], false, &|_| false, &|m| m.to_string()).len(), MAX_FINDINGS, "no summary at the cap");
        let one = findings(&conflicts[..MAX_FINDINGS + 1], &[], false, &|_| false, &|m| m.to_string());
        assert_eq!(one.last().unwrap().title, "1 more address is used by several devices");
    }

    #[test]
    fn tracked_addresses_are_capped_per_router() {
        let t = IpConflictTracker::default();
        let d = Uuid::new_v4();
        let flood: Vec<PolledArpEntry> = (0..MAX_TRACKED_ADDRESSES + 100).map(|i| entry(A, &[&format!("10.{}.{}.{}", i / 65536, (i / 256) % 256, i % 256)], None)).collect();
        t.observe(d, &flood, Utc::now());
        assert_eq!(t.devices.lock()[&d].ips.len(), MAX_TRACKED_ADDRESSES);
    }

    #[test]
    fn stored_issues_keep_their_state_while_the_tracker_warms_up() {
        let open = ItemState {
            area: AREA_IP_CONFLICT.into(),
            item: "192.168.1.20".into(),
            label: "192.168.1.20".into(),
            state: "warning".into(),
            since: Utc::now(),
            pending_state: None,
            pending_count: 0,
            title: Some("192.168.1.20 is used by 2 devices".into()),
            ever_up: false,
            last_seen_at: Utc::now(),
        };
        let f = findings(&[], std::slice::from_ref(&open), true, &|_| false, &|m| m.to_string());
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Warning, "kept, no recovery");
        assert!(f[0].immediate);
        let f = findings(&[], std::slice::from_ref(&open), true, &|ip| ip == "192.168.1.20", &|m| m.to_string());
        assert_eq!((f.len(), f[0].level, f[0].message.as_str()), (1, Level::Normal, "192.168.1.20 is listed as a shared address"));
        let f = findings(&[], &[open], false, &|_| false, &|m| m.to_string());
        assert_eq!(f[0].level, Level::Normal, "settles once warmed up");

        let t = IpConflictTracker::default();
        let d = Uuid::new_v4();
        let start = Utc::now();
        assert!(t.warming_up(d, start), "nothing seen yet");
        t.observe(d, &[], start);
        assert!(t.warming_up(d, start + Duration::seconds(WINDOW_SECS - 1)));
        assert!(!t.warming_up(d, start + Duration::seconds(WINDOW_SECS)));

        // Not read for longer than the window: the old history expires, so it warms up again
        t.observe(d, &[], start + Duration::seconds(WINDOW_SECS));
        let back = start + Duration::seconds(3 * WINDOW_SECS);
        t.observe(d, &[], back);
        assert!(t.warming_up(d, back + Duration::seconds(WINDOW_SECS - 1)));
        assert!(!t.warming_up(d, back + Duration::seconds(WINDOW_SECS)));
        // Regular readings don't restart it
        t.observe(d, &[], back + Duration::seconds(WINDOW_SECS));
        assert!(!t.warming_up(d, back + Duration::seconds(WINDOW_SECS + 30)));
    }
}
