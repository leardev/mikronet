//! Shared, cached MAC/IP → client index.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use parking_lot::Mutex;
use sqlx::{FromRow, PgPool};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::models::Ts;

#[derive(Debug, Clone)]
pub struct ClientIdentity {
    pub id: i64,
    pub mac: String,
    pub name: String,
    pub icon: String,
    pub has_name: bool,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct ClientDirectoryRow {
    pub id: i64,
    pub mac_address: String,
    pub ip_address: Option<String>,
    pub ipv6_address: Option<String>,
    pub link_local_ipv6: Option<String>,
    pub display_name: Option<String>,
    pub hostname: Option<String>,
    pub icon: String,
    pub is_connected: bool,
    pub last_seen_at: Ts,
}

#[derive(Default)]
pub struct ClientDirectorySnapshot {
    by_mac: HashMap<String, Arc<ClientIdentity>>,
    /// Keyed by lower-cased normalized address
    by_ip: HashMap<String, Arc<ClientIdentity>>,
    /// Insertion order of addresses (for Addresses enumeration)
    addresses: Vec<(String, Arc<ClientIdentity>)>,
}

pub fn normalize_ip(ip: &str) -> Option<String> {
    let mut text = ip.trim();
    if let Some(z) = text.find('%') {
        text = &text[..z];
    }
    let addr: IpAddr = text.parse().ok()?;
    Some(match addr {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => v6.to_string(),
        },
        v4 => v4.to_string(),
    })
}

pub fn is_placeholder_mac(mac: &str) -> bool {
    let u = mac.to_uppercase();
    u.starts_with("02:00:") || u.starts_with("02:01:") || u.starts_with("02:FF:")
}

impl ClientDirectorySnapshot {
    pub fn build(mut rows: Vec<ClientDirectoryRow>) -> Self {
        rows.sort_by(|a, b| {
            is_placeholder_mac(&a.mac_address)
                .cmp(&is_placeholder_mac(&b.mac_address))
                .then(b.is_connected.cmp(&a.is_connected))
                .then(b.last_seen_at.cmp(&a.last_seen_at))
        });
        let mut s = ClientDirectorySnapshot::default();
        for r in rows {
            let mac = r.mac_address.to_uppercase();
            let name = r.display_name.clone().or(r.hostname.clone());
            let identity = Arc::new(ClientIdentity {
                id: r.id,
                mac: mac.clone(),
                name: name.clone().unwrap_or_else(|| mac.clone()),
                icon: r.icon.clone(),
                has_name: name.is_some(),
            });
            s.by_mac.entry(mac).or_insert_with(|| identity.clone());
            s.claim(r.ip_address.as_deref(), &identity);
            s.claim(r.link_local_ipv6.as_deref(), &identity);
            if let Some(v6) = &r.ipv6_address {
                for ip in v6.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                    s.claim(Some(ip), &identity);
                }
            }
        }
        s
    }

    fn claim(&mut self, ip: Option<&str>, identity: &Arc<ClientIdentity>) {
        let Some(ip) = ip.filter(|i| !i.trim().is_empty()) else { return };
        let key = normalize_ip(ip).unwrap_or_else(|| ip.trim().to_string());
        let lower = key.to_lowercase();
        if !self.by_ip.contains_key(&lower) {
            self.by_ip.insert(lower, identity.clone());
            self.addresses.push((key, identity.clone()));
        }
    }

    pub fn addresses(&self) -> &[(String, Arc<ClientIdentity>)] {
        &self.addresses
    }

    pub fn find_mac(&self, mac: Option<&str>) -> Option<Arc<ClientIdentity>> {
        let mac = mac?;
        self.by_mac.get(&mac.to_uppercase()).cloned()
    }

    pub fn find_ip(&self, ip: Option<&str>) -> Option<Arc<ClientIdentity>> {
        let ip = ip.filter(|i| !i.is_empty())?;
        if let Some(c) = self.by_ip.get(&ip.to_lowercase()) {
            return Some(c.clone());
        }
        if ip.contains(':') {
            if let Some(n) = normalize_ip(ip) {
                if n != ip {
                    return self.by_ip.get(&n.to_lowercase()).cloned();
                }
            }
        }
        None
    }

    pub fn resolve(&self, mac_or_key: Option<&str>, ip: Option<&str>) -> Option<Arc<ClientIdentity>> {
        self.find_mac(mac_or_key).or_else(|| self.find_ip(mac_or_key)).or_else(|| self.find_ip(ip))
    }
}

pub struct ClientDirectory {
    db: PgPool,
    current: ArcSwap<ClientDirectorySnapshot>,
    built_at: Mutex<Option<Instant>>,
    invalidated: AtomicBool,
    gate: tokio::sync::Mutex<()>,
}

const MAX_AGE: Duration = Duration::from_secs(10);

pub async fn query_rows(db: &PgPool) -> anyhow::Result<Vec<ClientDirectoryRow>> {
    Ok(sqlx::query_as::<_, ClientDirectoryRow>(
        r#"SELECT "Id","MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6","DisplayName","Hostname","Icon","IsConnected","LastSeenAt" FROM "Clients""#,
    )
    .fetch_all(db)
    .await?)
}

impl ClientDirectory {
    pub fn new(db: PgPool) -> Self {
        ClientDirectory {
            db,
            current: ArcSwap::from_pointee(ClientDirectorySnapshot::default()),
            built_at: Mutex::new(None),
            invalidated: AtomicBool::new(true),
            gate: tokio::sync::Mutex::new(()),
        }
    }

    pub fn current(&self) -> Arc<ClientDirectorySnapshot> {
        self.current.load_full()
    }

    pub fn invalidate(&self) {
        self.invalidated.store(true, Ordering::Release);
    }

    fn is_stale(&self) -> bool {
        self.invalidated.load(Ordering::Acquire) || self.built_at.lock().is_none_or(|t| t.elapsed() > MAX_AGE)
    }

    pub async fn get(&self) -> Arc<ClientDirectorySnapshot> {
        if !self.is_stale() {
            return self.current.load_full();
        }
        let _g = self.gate.lock().await;
        if !self.is_stale() {
            return self.current.load_full();
        }
        self.invalidated.store(false, Ordering::Release);
        match query_rows(&self.db).await {
            Ok(rows) => self.current.store(Arc::new(ClientDirectorySnapshot::build(rows))),
            Err(e) => tracing::warn!("Client directory refresh failed: {e}"),
        }
        *self.built_at.lock() = Some(Instant::now());
        self.current.load_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};

    fn now() -> Ts {
        Utc.with_ymd_and_hms(2026, 10, 14, 12, 0, 0).unwrap()
    }

    struct R<'a> {
        id: i64,
        mac: &'a str,
        ip: Option<&'a str>,
        ip6: Option<&'a str>,
        link_local: Option<&'a str>,
        name: Option<&'a str>,
        display_name: Option<&'a str>,
        connected: bool,
        minutes_ago: i64,
    }

    fn r(id: i64, mac: &str) -> R<'_> {
        R { id, mac, ip: None, ip6: None, link_local: None, name: None, display_name: None, connected: true, minutes_ago: 0 }
    }

    impl R<'_> {
        fn row(self) -> ClientDirectoryRow {
            ClientDirectoryRow {
                id: self.id,
                mac_address: self.mac.to_string(),
                ip_address: self.ip.map(str::to_string),
                ipv6_address: self.ip6.map(str::to_string),
                link_local_ipv6: self.link_local.map(str::to_string),
                display_name: self.display_name.map(str::to_string),
                hostname: self.name.map(str::to_string),
                icon: "laptop".into(),
                is_connected: self.connected,
                last_seen_at: now() - Duration::minutes(self.minutes_ago),
            }
        }
    }

    fn name(c: Option<Arc<ClientIdentity>>) -> Option<String> {
        c.map(|c| c.name.clone())
    }

    #[test]
    fn ip_moved_to_docking_station_live_owner_wins() {
        // The laptop's Wi-Fi record still holds the address it had before docking
        let snapshot = ClientDirectorySnapshot::build(vec![
            R { ip: Some("192.168.40.50"), name: Some("laptop-wifi"), connected: false, minutes_ago: 30, ..r(1, "AA:AA:AA:00:00:01") }.row(),
            R { ip: Some("192.168.40.50"), name: Some("dock-desk-3"), ..r(2, "DD:DD:DD:00:00:02") }.row(),
        ]);
        assert_eq!(name(snapshot.find_ip(Some("192.168.40.50"))).as_deref(), Some("dock-desk-3"));
    }

    #[test]
    fn both_offline_most_recently_seen_wins() {
        let snapshot = ClientDirectorySnapshot::build(vec![
            R { ip: Some("192.168.40.50"), name: Some("old"), connected: false, minutes_ago: 600, ..r(1, "AA:AA:AA:00:00:01") }.row(),
            R { ip: Some("192.168.40.50"), name: Some("new"), connected: false, minutes_ago: 5, ..r(2, "BB:BB:BB:00:00:02") }.row(),
        ]);
        assert_eq!(name(snapshot.find_ip(Some("192.168.40.50"))).as_deref(), Some("new"));
    }

    #[test]
    fn real_mac_beats_placeholder_even_when_placeholder_is_newer() {
        let snapshot = ClientDirectorySnapshot::build(vec![
            R { ip: Some("192.168.40.50"), name: Some("placeholder"), ..r(1, "02:00:C0:A8:28:32") }.row(),
            R { ip: Some("192.168.40.50"), name: Some("real"), minutes_ago: 1, ..r(2, "DD:DD:DD:00:00:02") }.row(),
        ]);
        assert_eq!(name(snapshot.find_ip(Some("192.168.40.50"))).as_deref(), Some("real"));
    }

    #[test]
    fn ipv4_ipv6_and_link_local_share_the_macs_name() {
        let snapshot = ClientDirectorySnapshot::build(vec![
            R {
                ip: Some("192.168.40.50"),
                ip6: Some("2001:db8::1, 2001:DB8::abcd"),
                link_local: Some("fe80::1"),
                name: Some("dhcp-name"),
                display_name: Some("Desk 3"),
                ..r(1, "dd:dd:dd:00:00:02")
            }
            .row(),
        ]);
        for ip in ["192.168.40.50", "2001:db8:0::abcd", "fe80::1"] {
            assert_eq!(name(snapshot.find_ip(Some(ip))).as_deref(), Some("Desk 3"), "{ip}");
        }
        assert_eq!(name(snapshot.find_mac(Some("DD:DD:DD:00:00:02"))).as_deref(), Some("Desk 3"));
    }

    #[test]
    fn resolve_prefers_mac_over_address() {
        let snapshot = ClientDirectorySnapshot::build(vec![
            R { ip: Some("192.168.40.50"), name: Some("by-ip"), ..r(1, "AA:AA:AA:00:00:01") }.row(),
            R { ip: Some("192.168.40.60"), name: Some("by-mac"), ..r(2, "BB:BB:BB:00:00:02") }.row(),
        ]);
        assert_eq!(name(snapshot.resolve(Some("BB:BB:BB:00:00:02"), Some("192.168.40.50"))).as_deref(), Some("by-mac"));
        assert_eq!(name(snapshot.resolve(None, Some("192.168.40.50"))).as_deref(), Some("by-ip"));
    }

    #[test]
    fn unnamed_client_falls_back_to_mac_and_says_so() {
        let snapshot = ClientDirectorySnapshot::build(vec![R { ip: Some("192.168.40.50"), ..r(1, "aa:aa:aa:00:00:01") }.row()]);
        let c = snapshot.find_ip(Some("192.168.40.50")).unwrap();
        assert_eq!(c.name, "AA:AA:AA:00:00:01");
        assert!(!c.has_name);
    }
}
