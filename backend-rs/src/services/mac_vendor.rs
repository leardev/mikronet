//! MAC OUI vendor lookup (built-in table + Wireshark manuf download).

use dashmap::DashMap;
use std::sync::atomic::{AtomicBool, Ordering};

pub const BUILT_IN: &[(&str, &str)] = &[
    ("00:03:93", "Apple"),
    ("00:05:02", "Apple"),
    ("00:0A:27", "Apple"),
    ("00:0A:95", "Apple"),
    ("00:0D:93", "Apple"),
    ("00:10:FA", "Apple"),
    ("00:11:24", "Apple"),
    ("00:14:51", "Apple"),
    ("00:16:CB", "Apple"),
    ("00:17:F2", "Apple"),
    ("00:19:E3", "Apple"),
    ("00:1B:63", "Apple"),
    ("00:1C:B3", "Apple"),
    ("00:1D:4F", "Apple"),
    ("00:1E:52", "Apple"),
    ("00:1E:C2", "Apple"),
    ("00:1F:5B", "Apple"),
    ("00:1F:F3", "Apple"),
    ("00:21:E9", "Apple"),
    ("00:22:41", "Apple"),
    ("00:23:12", "Apple"),
    ("00:23:32", "Apple"),
    ("00:23:6C", "Apple"),
    ("00:23:DF", "Apple"),
    ("00:24:36", "Apple"),
    ("00:25:00", "Apple"),
    ("00:25:4B", "Apple"),
    ("00:25:BC", "Apple"),
    ("00:26:08", "Apple"),
    ("00:26:4A", "Apple"),
    ("00:26:B0", "Apple"),
    ("00:26:BB", "Apple"),
    ("00:30:65", "Apple"),
    ("00:3E:E1", "Apple"),
    ("00:50:E4", "Apple"),
    ("00:56:CD", "Apple"),
    ("00:6D:52", "Apple"),
    ("00:88:65", "Apple"),
    ("00:B3:62", "Apple"),
    ("00:C6:10", "Apple"),
    ("00:CD:FE", "Apple"),
    ("00:DB:70", "Apple"),
    ("00:F4:B9", "Apple"),
    ("00:F7:6F", "Apple"),
    ("04:0C:CE", "Apple"),
    ("04:15:52", "Apple"),
    ("04:1E:64", "Apple"),
    ("04:26:65", "Apple"),
    ("04:48:9A", "Apple"),
    ("04:4B:ED", "Apple"),
    ("04:52:F3", "Apple"),
    ("04:54:53", "Apple"),
    ("04:69:F8", "Apple"),
    ("04:D3:CF", "Apple"),
    ("04:DB:56", "Apple"),
    ("04:E5:36", "Apple"),
    ("04:F1:3E", "Apple"),
    ("04:F7:E4", "Apple"),
    ("00:09:18", "Samsung"),
    ("00:0D:AE", "Samsung"),
    ("00:12:47", "Samsung"),
    ("00:12:FB", "Samsung"),
    ("00:13:77", "Samsung"),
    ("00:15:99", "Samsung"),
    ("00:16:32", "Samsung"),
    ("00:16:6B", "Samsung"),
    ("00:17:C9", "Samsung"),
    ("00:17:D5", "Samsung"),
    ("00:18:AF", "Samsung"),
    ("00:1A:8A", "Samsung"),
    ("00:1B:98", "Samsung"),
    ("00:1C:43", "Samsung"),
    ("00:1D:25", "Samsung"),
    ("00:1D:F6", "Samsung"),
    ("00:1E:E1", "Samsung"),
    ("00:1E:E2", "Samsung"),
    ("00:1F:CC", "Samsung"),
    ("00:1F:CD", "Samsung"),
    ("00:21:19", "Samsung"),
    ("00:21:D1", "Samsung"),
    ("00:21:D2", "Samsung"),
    ("00:23:39", "Samsung"),
    ("00:23:3A", "Samsung"),
    ("00:23:99", "Samsung"),
    ("00:23:D6", "Samsung"),
    ("00:23:D7", "Samsung"),
    ("00:24:54", "Samsung"),
    ("00:24:90", "Samsung"),
    ("00:24:91", "Samsung"),
    ("00:25:66", "Samsung"),
    ("00:26:37", "Samsung"),
    ("00:26:5D", "Samsung"),
    ("00:1A:11", "Google"),
    ("08:9E:08", "Google Nest"),
    ("18:D6:C7", "Google Nest"),
    ("1C:F2:9A", "Google"),
    ("30:FD:38", "Google"),
    ("34:68:95", "Google"),
    ("3C:5A:B4", "Google"),
    ("44:07:0B", "Google"),
    ("48:D6:D5", "Google"),
    ("54:60:09", "Google"),
    ("58:CB:52", "Google"),
    ("6C:AD:F8", "Google Nest"),
    ("94:EB:2C", "Google"),
    ("A4:77:33", "Google"),
    ("A4:C6:39", "Google"),
    ("F4:F5:D8", "Google"),
    ("F4:F5:E8", "Google"),
    ("00:03:FF", "Microsoft"),
    ("00:0D:3A", "Microsoft"),
    ("00:12:5A", "Microsoft"),
    ("00:15:5D", "Microsoft"),
    ("00:17:FA", "Microsoft"),
    ("00:1D:D8", "Microsoft"),
    ("00:22:48", "Microsoft"),
    ("00:25:AE", "Microsoft"),
    ("00:50:F2", "Microsoft"),
    ("28:18:78", "Microsoft"),
    ("7C:1E:52", "Microsoft"),
    ("B4:0E:DE", "Microsoft"),
    ("C8:3F:26", "Microsoft"),
    ("C8:5B:76", "Xbox"),
    ("00:02:B3", "Intel"),
    ("00:03:47", "Intel"),
    ("00:04:23", "Intel"),
    ("00:07:E9", "Intel"),
    ("00:0C:F1", "Intel"),
    ("00:0E:0C", "Intel"),
    ("00:0E:35", "Intel"),
    ("00:11:11", "Intel"),
    ("00:12:F0", "Intel"),
    ("00:13:02", "Intel"),
    ("00:13:20", "Intel"),
    ("00:13:CE", "Intel"),
    ("00:13:E8", "Intel"),
    ("00:15:00", "Intel"),
    ("00:15:17", "Intel"),
    ("00:16:6F", "Intel"),
    ("00:16:76", "Intel"),
    ("00:16:EA", "Intel"),
    ("00:16:EB", "Intel"),
    ("00:18:DE", "Intel"),
    ("00:19:D1", "Intel"),
    ("00:19:D2", "Intel"),
    ("00:1B:21", "Intel"),
    ("00:1B:77", "Intel"),
    ("00:1C:BF", "Intel"),
    ("00:1C:C0", "Intel"),
    ("00:1D:E0", "Intel"),
    ("00:1D:E1", "Intel"),
    ("00:1E:64", "Intel"),
    ("00:1E:65", "Intel"),
    ("00:1F:3B", "Intel"),
    ("00:1F:3C", "Intel"),
    ("00:20:7B", "Intel"),
    ("00:21:5C", "Intel"),
    ("00:21:5D", "Intel"),
    ("00:21:6A", "Intel"),
    ("00:21:6B", "Intel"),
    ("00:22:FA", "Intel"),
    ("00:22:FB", "Intel"),
    ("00:23:14", "Intel"),
    ("00:23:15", "Intel"),
    ("00:24:D6", "Intel"),
    ("00:24:D7", "Intel"),
    ("00:26:C6", "Intel"),
    ("00:26:C7", "Intel"),
    ("00:27:10", "Intel"),
    ("00:15:6D", "Ubiquiti"),
    ("00:27:22", "Ubiquiti"),
    ("04:18:D6", "Ubiquiti"),
    ("18:E8:29", "Ubiquiti"),
    ("24:5A:4C", "Ubiquiti"),
    ("24:A4:3C", "Ubiquiti"),
    ("44:D9:E7", "Ubiquiti"),
    ("68:72:51", "Ubiquiti"),
    ("74:83:C2", "Ubiquiti"),
    ("78:8A:20", "Ubiquiti"),
    ("80:2A:A8", "Ubiquiti"),
    ("B4:FB:E4", "Ubiquiti"),
    ("DC:9F:DB", "Ubiquiti"),
    ("E0:63:DA", "Ubiquiti"),
    ("F0:9F:C2", "Ubiquiti"),
    ("FC:EC:DA", "Ubiquiti"),
    ("00:0C:42", "Mikrotik"),
    ("2C:C8:1B", "Mikrotik"),
    ("4C:5E:0C", "Mikrotik"),
    ("48:A9:8A", "Mikrotik"),
    ("64:D1:54", "Mikrotik"),
    ("6C:3B:6B", "Mikrotik"),
    ("74:4D:28", "Mikrotik"),
    ("B8:69:F4", "Mikrotik"),
    ("C4:AD:34", "Mikrotik"),
    ("CC:2D:E0", "Mikrotik"),
    ("D4:01:C3", "Mikrotik"),
    ("DC:2C:6E", "Mikrotik"),
    ("E4:8D:8C", "Mikrotik"),
    ("00:23:CD", "TP-Link"),
    ("00:27:19", "TP-Link"),
    ("10:FE:ED", "TP-Link"),
    ("14:CC:20", "TP-Link"),
    ("14:CF:92", "TP-Link"),
    ("18:A6:F7", "TP-Link"),
    ("1C:3B:F3", "TP-Link"),
    ("30:B5:C2", "TP-Link"),
    ("50:3E:AA", "TP-Link"),
    ("54:C8:0F", "TP-Link"),
    ("5C:E9:31", "TP-Link"),
    ("60:E3:27", "TP-Link"),
    ("64:56:01", "TP-Link"),
    ("64:70:02", "TP-Link"),
    ("78:44:76", "TP-Link"),
    ("90:F6:52", "TP-Link"),
    ("94:D9:B3", "TP-Link"),
    ("A0:F3:C1", "TP-Link"),
    ("AC:84:C6", "TP-Link"),
    ("B0:4E:26", "TP-Link"),
    ("B0:95:75", "TP-Link"),
    ("C0:25:E9", "TP-Link"),
    ("C0:4A:00", "TP-Link"),
    ("C0:E4:2D", "TP-Link"),
    ("D4:6E:0E", "TP-Link"),
    ("D8:07:B6", "TP-Link"),
    ("EC:08:6B", "TP-Link"),
    ("F4:F2:6D", "TP-Link"),
    ("F8:D1:11", "TP-Link"),
    ("00:04:1F", "Sony"),
    ("00:13:A9", "Sony"),
    ("00:1A:80", "Sony"),
    ("00:1D:0D", "Sony"),
    ("00:1F:A7", "Sony"),
    ("00:24:8D", "Sony"),
    ("04:5D:4B", "Sony PlayStation"),
    ("28:0D:FC", "Sony PlayStation"),
    ("70:9E:29", "Sony PlayStation"),
    ("A8:E3:EE", "Sony PlayStation"),
    ("00:09:BF", "Nintendo"),
    ("00:16:56", "Nintendo"),
    ("00:17:AB", "Nintendo"),
    ("00:19:1D", "Nintendo"),
    ("00:19:FD", "Nintendo"),
    ("00:1A:E9", "Nintendo"),
    ("00:1B:7A", "Nintendo"),
    ("00:1C:BE", "Nintendo"),
    ("00:1D:BC", "Nintendo"),
    ("00:1E:35", "Nintendo"),
    ("00:1F:32", "Nintendo"),
    ("00:1F:C5", "Nintendo"),
    ("00:21:47", "Nintendo"),
    ("00:21:BD", "Nintendo"),
    ("00:22:4C", "Nintendo"),
    ("00:22:AA", "Nintendo"),
    ("00:22:D7", "Nintendo"),
    ("00:23:31", "Nintendo"),
    ("00:23:CC", "Nintendo"),
    ("00:24:1E", "Nintendo"),
    ("00:24:44", "Nintendo"),
    ("00:24:F3", "Nintendo"),
    ("00:25:A0", "Nintendo"),
    ("00:26:59", "Nintendo"),
    ("2C:10:C1", "Nintendo"),
    ("34:AF:2C", "Nintendo"),
    ("40:F4:07", "Nintendo"),
    ("58:BD:A3", "Nintendo"),
    ("78:A2:A0", "Nintendo"),
    ("8C:CD:E8", "Nintendo"),
    ("98:41:5C", "Nintendo"),
    ("98:B6:E9", "Nintendo"),
    ("A4:5C:27", "Nintendo"),
    ("A4:C0:E1", "Nintendo"),
    ("B8:AE:6E", "Nintendo"),
    ("CC:FB:65", "Nintendo"),
    ("D8:6B:F7", "Nintendo"),
    ("E0:E7:51", "Nintendo"),
    ("E8:4E:CE", "Nintendo"),
    ("00:FC:8B", "Amazon"),
    ("0C:47:C9", "Amazon"),
    ("10:CE:A9", "Amazon"),
    ("14:91:82", "Amazon"),
    ("18:74:2E", "Amazon"),
    ("24:4C:E3", "Amazon"),
    ("34:D2:70", "Amazon Echo"),
    ("38:F7:3D", "Amazon"),
    ("40:A2:DB", "Amazon"),
    ("44:65:0D", "Amazon"),
    ("4C:EF:C0", "Amazon"),
    ("50:DC:E7", "Amazon"),
    ("68:37:E9", "Amazon"),
    ("68:54:FD", "Amazon"),
    ("6C:56:97", "Amazon"),
    ("74:C2:46", "Amazon"),
    ("84:D6:D0", "Amazon"),
    ("8C:C8:CD", "Amazon Ring"),
    ("A0:02:DC", "Amazon"),
    ("AC:63:BE", "Amazon"),
    ("B0:FC:36", "Amazon"),
    ("B4:7C:9C", "Amazon"),
    ("C8:3A:6B", "Amazon Ring"),
    ("CC:F7:35", "Amazon"),
    ("F0:F0:A4", "Amazon"),
    ("00:0E:58", "Sonos"),
    ("34:7E:5C", "Sonos"),
    ("48:A6:B8", "Sonos"),
    ("5C:AA:FD", "Sonos"),
    ("78:28:CA", "Sonos"),
    ("94:9F:3E", "Sonos"),
    ("B8:E9:37", "Sonos"),
    ("08:05:81", "Roku"),
    ("10:59:32", "Roku"),
    ("20:EF:BD", "Roku"),
    ("84:EA:ED", "Roku"),
    ("AC:3A:7A", "Roku"),
    ("B0:A7:37", "Roku"),
    ("B8:3E:59", "Roku"),
    ("C8:3A:35", "Roku"),
    ("D0:4D:C6", "Roku"),
    ("D8:31:34", "Roku"),
    ("DC:3A:5E", "Roku"),
    ("00:01:E6", "HP"),
    ("00:02:A5", "HP"),
    ("00:04:EA", "HP"),
    ("00:08:02", "HP"),
    ("00:09:2D", "HP"),
    ("00:0A:57", "HP"),
    ("00:0B:CD", "HP"),
    ("00:0D:9D", "HP"),
    ("00:0E:7F", "HP"),
    ("00:0F:20", "HP"),
    ("00:0F:61", "HP"),
    ("00:10:83", "HP"),
    ("00:11:0A", "HP"),
    ("00:11:85", "HP"),
    ("00:12:79", "HP"),
    ("00:13:21", "HP"),
    ("00:14:38", "HP"),
    ("00:14:C2", "HP"),
    ("00:15:60", "HP"),
    ("00:16:35", "HP"),
    ("00:17:08", "HP"),
    ("00:17:A4", "HP"),
    ("00:18:FE", "HP"),
    ("00:19:BB", "HP"),
    ("00:06:5B", "Dell"),
    ("00:08:74", "Dell"),
    ("00:0B:DB", "Dell"),
    ("00:0D:56", "Dell"),
    ("00:0F:1F", "Dell"),
    ("00:11:43", "Dell"),
    ("00:12:3F", "Dell"),
    ("00:13:72", "Dell"),
    ("00:14:22", "Dell"),
    ("00:15:C5", "Dell"),
    ("00:16:F0", "Dell"),
    ("00:18:8B", "Dell"),
    ("00:19:B9", "Dell"),
    ("00:1A:A0", "Dell"),
    ("00:1C:23", "Dell"),
    ("00:1D:09", "Dell"),
    ("00:1E:4F", "Dell"),
    ("00:1E:C9", "Dell"),
    ("00:21:70", "Dell"),
    ("00:21:9B", "Dell"),
    ("00:22:19", "Dell"),
    ("00:23:AE", "Dell"),
    ("00:24:E8", "Dell"),
    ("00:25:64", "Dell"),
    ("00:26:B9", "Dell"),
    ("28:CD:C1", "Raspberry Pi"),
    ("B8:27:EB", "Raspberry Pi"),
    ("D8:3A:DD", "Raspberry Pi"),
    ("DC:A6:32", "Raspberry Pi"),
    ("E4:5F:01", "Raspberry Pi"),
    ("08:3A:F2", "Espressif"),
    ("0C:DC:7E", "Espressif"),
    ("10:52:1C", "Espressif"),
    ("10:97:BD", "Espressif"),
    ("24:0A:C4", "Espressif"),
    ("24:6F:28", "Espressif"),
    ("24:A1:60", "Espressif"),
    ("24:B2:DE", "Espressif"),
    ("2C:F4:32", "Espressif"),
    ("30:AE:A4", "Espressif"),
    ("3C:61:05", "Espressif"),
    ("3C:71:BF", "Espressif"),
    ("40:22:D8", "Espressif"),
    ("48:3F:DA", "Espressif"),
    ("4C:11:AE", "Espressif"),
    ("4C:EB:D6", "Espressif"),
    ("54:43:B2", "Espressif"),
    ("58:BF:25", "Espressif"),
    ("5C:CF:7F", "Espressif"),
    ("60:01:94", "Espressif"),
    ("68:67:25", "Espressif"),
    ("7C:9E:BD", "Espressif"),
    ("7C:DF:A1", "Espressif"),
    ("80:7D:3A", "Espressif"),
    ("84:0D:8E", "Espressif"),
    ("84:CC:A8", "Espressif"),
    ("84:F3:EB", "Espressif"),
    ("8C:AA:B5", "Espressif"),
    ("90:38:0C", "Espressif"),
    ("94:B5:55", "Espressif"),
    ("94:B9:7E", "Espressif"),
    ("98:CD:AC", "Espressif"),
    ("A0:20:A6", "Espressif"),
    ("A4:CF:12", "Espressif"),
    ("A8:03:2A", "Espressif"),
    ("AC:67:B2", "Espressif"),
    ("B4:E6:2D", "Espressif"),
    ("BC:DD:C2", "Espressif"),
    ("C4:4F:33", "Espressif"),
    ("C4:5B:BE", "Espressif"),
    ("C8:2B:96", "Espressif"),
    ("CC:50:E3", "Espressif"),
    ("D8:A0:1D", "Espressif"),
    ("D8:BF:C0", "Espressif"),
    ("DC:4F:22", "Espressif"),
    ("E0:98:06", "Espressif"),
    ("E8:DB:84", "Espressif"),
    ("EC:FA:BC", "Espressif"),
    ("F0:08:D1", "Espressif"),
    ("F4:CF:A2", "Espressif"),
    ("10:D5:61", "Tuya"),
    ("D8:1E:05", "Tuya"),
    ("00:17:88", "Philips Hue"),
    ("EC:B5:FA", "Philips Hue"),
];

pub struct MacVendorService {
    db: DashMap<String, String>,
    loaded: AtomicBool,
    load_lock: tokio::sync::Mutex<()>,
}

impl Default for MacVendorService {
    fn default() -> Self {
        Self::new()
    }
}

fn normalize_prefix(p: &str) -> String {
    p.to_uppercase().replace('-', ":")
}

impl MacVendorService {
    pub fn new() -> Self {
        let db = DashMap::new();
        for (p, v) in BUILT_IN {
            db.insert(normalize_prefix(p), v.to_string());
        }
        MacVendorService { db, loaded: AtomicBool::new(false), load_lock: tokio::sync::Mutex::new(()) }
    }

    pub fn lookup(&self, mac: Option<&str>) -> Option<String> {
        let mac = mac?;
        if mac.trim().is_empty() || mac.len() < 8 || !mac.is_char_boundary(8) {
            return None;
        }
        self.db.get(&normalize_prefix(&mac[..8])).map(|v| v.value().clone())
    }

    /// Locally-administered unicast MAC (randomized private Wi-Fi addresses, VMs, containers).
    pub fn is_locally_administered(mac: Option<&str>) -> bool {
        let Some(mac) = mac else { return false };
        if mac.trim().is_empty() || mac.len() < 2 || !mac.is_char_boundary(2) {
            return false;
        }
        match u8::from_str_radix(&mac[..2], 16) {
            Ok(first) => (first & 0x02) != 0 && (first & 0x01) == 0,
            Err(_) => false,
        }
    }

    pub async fn try_load_full_database(&self) {
        if self.loaded.load(Ordering::Acquire) {
            return;
        }
        let _g = self.load_lock.lock().await;
        if self.loaded.load(Ordering::Acquire) {
            return;
        }
        tracing::info!("Downloading IEEE OUI database...");
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build().unwrap_or_default();
        let resp = match client.get("https://www.wireshark.org/download/automated/data/manuf").send().await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("Failed to download OUI database, using built-in vendors only: {e}");
                return;
            }
        };
        if !resp.status().is_success() {
            tracing::warn!("Failed to download OUI database: {}", resp.status());
            return;
        }
        let Ok(content) = resp.text().await else { return };
        let mut count = 0;
        for line in content.split('\n') {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            if parts.len() < 2 {
                continue;
            }
            let prefix = parts[0].trim();
            if prefix.contains('/') {
                continue;
            }
            let vendor = if parts.len() >= 3 && !parts[2].trim().is_empty() { parts[2].trim() } else { parts[1].trim() };
            if prefix.len() >= 8 && prefix.is_char_boundary(8) && !vendor.is_empty() {
                self.db.insert(normalize_prefix(&prefix[..8]), vendor.to_string());
                count += 1;
            }
        }
        tracing::info!("Loaded {count} OUI entries from IEEE database");
        self.loaded.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_missing_or_short_mac_is_none() {
        let service = MacVendorService::new();
        assert_eq!(service.lookup(None), None);
        assert_eq!(service.lookup(Some("")), None);
        assert_eq!(service.lookup(Some("00:11")), None);
    }

    #[test]
    fn lookup_built_in_vendors() {
        let service = MacVendorService::new();
        let cases = [
            ("00:03:93:AA:BB:CC", "Apple"),
            ("00:05:02:11:22:33", "Apple"),
            ("00:0C:42:AB:CD:EF", "Mikrotik"),
            ("2C:C8:1B:11:22:33", "Mikrotik"),
            ("00:09:18:11:22:33", "Samsung"),
            ("00:15:6D:AA:BB:CC", "Ubiquiti"),
            ("00:23:CD:11:22:33", "TP-Link"),
            ("00:03:FF:11:22:33", "Microsoft"),
            ("C8:5B:76:11:22:33", "Xbox"),
            ("04:5D:4B:11:22:33", "Sony PlayStation"),
            ("00:09:BF:11:22:33", "Nintendo"),
            ("08:9E:08:11:22:33", "Google Nest"),
            ("34:D2:70:11:22:33", "Amazon Echo"),
            ("00:0E:58:11:22:33", "Sonos"),
            ("08:05:81:11:22:33", "Roku"),
        ];
        for (mac, vendor) in cases {
            assert_eq!(service.lookup(Some(mac)).as_deref(), Some(vendor), "{mac}");
        }
    }

    #[test]
    fn lookup_is_case_insensitive() {
        let service = MacVendorService::new();
        assert_eq!(service.lookup(Some("00:03:93:AA:BB:CC")), service.lookup(Some("00:03:93:aa:bb:cc")));
    }

    #[test]
    fn lookup_unknown_mac_is_none() {
        assert_eq!(MacVendorService::new().lookup(Some("FF:FF:FF:AA:BB:CC")), None);
    }

    #[test]
    fn is_locally_administered_detects_randomized_macs() {
        let cases = [
            (Some("02:2A:00:60:20:4E"), true), // randomized private Wi-Fi address
            (Some("DA:A1:19:00:00:01"), true),
            (Some("3e:22:fb:00:00:01"), true),
            (Some("00:0C:42:12:34:56"), false), // Mikrotik OUI
            (Some("B8:27:EB:00:00:01"), false),
            (Some("03:00:00:00:00:01"), false), // multicast, not a host
            (Some(""), false),
            (None, false),
            (Some("zz:00:00:00:00:00"), false),
        ];
        for (mac, expected) in cases {
            assert_eq!(MacVendorService::is_locally_administered(mac), expected, "{mac:?}");
        }
    }
}
