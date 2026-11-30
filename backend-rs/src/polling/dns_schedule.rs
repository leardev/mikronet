//! Decides when to dump the router's DNS cache (DnsCacheSchedule.cs).

use std::collections::HashSet;

use chrono::Duration;
use dashmap::DashMap;
use uuid::Uuid;

use crate::models::Ts;

const MAX_REMEMBERED_MISSES: usize = 50_000;

#[derive(Default)]
pub struct DnsCacheSchedule {
    last_dump: DashMap<Uuid, Ts>,
    checked_misses: DashMap<String, Ts>,
}

impl DnsCacheSchedule {
    pub fn refresh_interval() -> Duration {
        Duration::seconds(60)
    }
    pub fn recheck_after() -> Duration {
        Duration::minutes(10)
    }

    pub fn should_dump<'a>(&self, device: Uuid, now: Ts, peer_ips: impl IntoIterator<Item = &'a str>, is_named: impl Fn(&str) -> bool) -> bool {
        let due = self.last_dump.get(&device).is_none_or(|l| now - *l >= Self::refresh_interval());
        let mut misses = vec![];
        for ip in peer_ips {
            if is_named(ip) {
                continue;
            }
            let key = ip.to_lowercase();
            if self.checked_misses.get(&key).is_some_and(|c| now - *c < Self::recheck_after()) {
                continue;
            }
            misses.push(key);
        }
        if !due && misses.is_empty() {
            return false;
        }
        self.last_dump.insert(device, now);
        for m in misses {
            self.checked_misses.insert(m, now);
        }
        if self.checked_misses.len() > MAX_REMEMBERED_MISSES {
            self.checked_misses.retain(|_, c| now - *c < Self::recheck_after());
        }
        true
    }

    pub fn retain_devices(&self, known: &HashSet<Uuid>) {
        self.last_dump.retain(|k, _| known.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn t0() -> Ts {
        Utc.with_ymd_and_hms(2026, 11, 28, 12, 0, 0).unwrap()
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn first_poll_dumps() {
        let schedule = DnsCacheSchedule::default();
        assert!(schedule.should_dump(Uuid::new_v4(), t0(), NONE, |_| true));
    }

    #[test]
    fn all_peers_named_waits_for_refresh_interval() {
        let (schedule, router) = (DnsCacheSchedule::default(), Uuid::new_v4());
        schedule.should_dump(router, t0(), NONE, |_| true);
        assert!(!schedule.should_dump(router, t0() + Duration::seconds(5), ["1.1.1.1"], |_| true));
        let almost = t0() + DnsCacheSchedule::refresh_interval() - Duration::seconds(1);
        assert!(!schedule.should_dump(router, almost, ["1.1.1.1"], |_| true));
        assert!(schedule.should_dump(router, t0() + DnsCacheSchedule::refresh_interval(), ["1.1.1.1"], |_| true));
    }

    #[test]
    fn new_unnamed_peer_dumps_immediately() {
        let (schedule, router) = (DnsCacheSchedule::default(), Uuid::new_v4());
        schedule.should_dump(router, t0(), NONE, |_| true);
        assert!(schedule.should_dump(router, t0() + Duration::seconds(5), ["142.250.185.78"], |_| false));
    }

    #[test]
    fn peer_still_unnamed_after_dump_does_not_force_a_dump_every_poll() {
        let (schedule, router) = (DnsCacheSchedule::default(), Uuid::new_v4());
        schedule.should_dump(router, t0(), ["203.0.113.9"], |_| false);
        // Direct-IP traffic never gets a DNS name; it must not trigger a dump on each poll
        assert!(!schedule.should_dump(router, t0() + Duration::seconds(5), ["203.0.113.9"], |_| false));
        assert!(!schedule.should_dump(router, t0() + Duration::seconds(55), ["203.0.113.9"], |_| false));
        // ...but a different new peer still does
        assert!(schedule.should_dump(router, t0() + Duration::seconds(10), ["198.51.100.4"], |_| false));
    }

    #[test]
    fn unnamed_peer_is_rechecked_after_recheck_window() {
        let (schedule, router) = (DnsCacheSchedule::default(), Uuid::new_v4());
        schedule.should_dump(router, t0(), ["203.0.113.9"], |_| false);
        // A periodic dump in between doesn't reset the peer's recheck window
        schedule.should_dump(router, t0() + DnsCacheSchedule::refresh_interval(), NONE, |_| true);
        assert!(schedule.should_dump(router, t0() + DnsCacheSchedule::recheck_after(), ["203.0.113.9"], |_| false));
    }

    #[test]
    fn tracks_devices_separately() {
        let (schedule, router, other) = (DnsCacheSchedule::default(), Uuid::new_v4(), Uuid::new_v4());
        schedule.should_dump(router, t0(), NONE, |_| true);
        assert!(schedule.should_dump(other, t0() + Duration::seconds(5), NONE, |_| true));
        assert!(!schedule.should_dump(router, t0() + Duration::seconds(5), NONE, |_| true));
    }
}
