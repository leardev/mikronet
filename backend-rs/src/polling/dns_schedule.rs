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
