//! Network alerts that are not about one device's hardware: an IP address used by two devices
//! (`DuplicateIp`), an unknown DHCP server (`RogueDhcp`), a port running below its usual speed
//! (`LinkSpeedDrop`) and a client uploading far more than usual (`UploadAnomaly`).
//!
//! The first three are device issues like the ones in [`crate::services::insights`]: they go through its
//! debounce, appear on the device and the Problems page, and alert on escalation and recovery.
//! `UploadAnomaly` is about a client, so it is a plain alert from a job of its own.

use std::collections::HashSet;

use crate::services::insights::{Finding, ItemState, Level};

pub mod ip_conflict;
pub mod link_speed;
pub mod rogue_dhcp;
pub mod upload;

/// In-memory state of the detectors, kept by the polling service.
#[derive(Default)]
pub struct NetworkAlertState {
    pub ip_conflicts: ip_conflict::IpConflictTracker,
    pub usual_speeds: link_speed::UsualSpeedCache,
}

impl NetworkAlertState {
    pub fn retain_devices(&self, known: &HashSet<uuid::Uuid>) {
        self.ip_conflicts.retain_devices(known);
        self.usual_speeds.retain_devices(known);
    }
}

/// Normal findings for the stored items of `area` that the latest reading no longer reports but that
/// still are, or are becoming, an issue. They then recover through the debounce (with a recovery alert)
/// instead of disappearing; settled items are left out and dropped.
pub fn settling(prev: &[ItemState], area: &'static str, current: &HashSet<String>, message: impl Fn(&ItemState) -> String) -> Vec<Finding> {
    prev.iter()
        .filter(|s| s.area == area && !current.contains(&s.item) && (s.level().is_issue() || s.pending_state.is_some()))
        .map(|s| Finding::new(area, s.item.clone(), s.label.clone(), Level::Normal).text(s.title.clone().unwrap_or_else(|| s.label.clone()), message(s)))
        .collect()
}

/// "AA:BB:CC:DD:EE:FF" for a MAC address in any common notation, `None` for anything else.
pub fn normalize_mac(s: &str) -> Option<String> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.')).collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) || s.len() > 17 {
        return None;
    }
    let hex = hex.to_ascii_uppercase();
    Some((0..6).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn state(item: &str, s: &str, pending: Option<&str>) -> ItemState {
        ItemState {
            area: "ip_conflict".into(),
            item: item.into(),
            label: item.into(),
            state: s.into(),
            since: Utc::now(),
            pending_state: pending.map(str::to_string),
            pending_count: pending.map_or(0, |_| 1),
            title: Some(format!("{item} title")),
            ever_up: false,
            last_seen_at: Utc::now(),
        }
    }

    #[test]
    fn settling_restates_open_and_pending_items_only() {
        let prev = [state("a", "warning", None), state("b", "normal", Some("warning")), state("c", "normal", None), state("d", "warning", None)];
        let current: HashSet<String> = ["d".to_string()].into();
        let f = settling(&prev, "ip_conflict", &current, |s| format!("{} ok", s.item));
        let items: Vec<&str> = f.iter().map(|f| f.item.as_str()).collect();
        assert_eq!(items, ["a", "b"]);
        assert!(f.iter().all(|f| f.level == Level::Normal));
        assert_eq!(f[0].message, "a ok");
        assert_eq!(f[0].title, "a title");
    }

    #[test]
    fn macs_are_normalized() {
        assert_eq!(normalize_mac("aa-bb-cc-dd-ee-ff").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(normalize_mac("AA:BB:CC:DD:EE:FF").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(normalize_mac("aabb.ccdd.eeff").as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(normalize_mac("192.168.1.1"), None);
        assert_eq!(normalize_mac("AA:BB:CC:DD:EE"), None);
        assert_eq!(normalize_mac("GG:BB:CC:DD:EE:FF"), None);
    }
}
