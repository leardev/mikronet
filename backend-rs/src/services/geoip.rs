//! Local GeoIP + ASN lookups using the IPinfo Lite MMDB database.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use dashmap::DashMap;
use parking_lot::RwLock;
use serde::Deserialize;

const MAX_CACHE_ENTRIES: usize = 100_000;

#[derive(Debug, Clone, Default)]
pub struct GeoIpResult {
    pub country_code: String,
    pub country_name: Option<String>,
    pub continent_code: Option<String>,
    pub continent: Option<String>,
    pub asn: Option<String>,
    pub as_name: Option<String>,
    pub as_domain: Option<String>,
}

#[derive(Deserialize)]
struct Record {
    country_code: Option<String>,
    country: Option<String>,
    continent_code: Option<String>,
    continent: Option<String>,
    asn: Option<serde_json::Value>,
    as_name: Option<String>,
    as_domain: Option<String>,
}

pub struct GeoIpService {
    path: Option<PathBuf>,
    reader: RwLock<Option<maxminddb::Reader<Vec<u8>>>>,
    cache: DashMap<String, Option<Arc<GeoIpResult>>>,
}

impl GeoIpService {
    pub fn new(path: Option<String>) -> Self {
        let s = GeoIpService { path: path.map(PathBuf::from), reader: RwLock::new(None), cache: DashMap::new() };
        s.try_load();
        s
    }

    pub fn is_available(&self) -> bool {
        self.reader.read().is_some()
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    fn try_load(&self) {
        match &self.path {
            Some(p) if p.exists() => match maxminddb::Reader::open_readfile(p) {
                Ok(r) => {
                    *self.reader.write() = Some(r);
                    tracing::info!("GeoIP database loaded from {}", p.display());
                }
                Err(e) => tracing::warn!("Failed to load GeoIP database from {}: {e}", p.display()),
            },
            p => tracing::warn!(
                "GeoIP database not found at '{}'. Geo lookups will be unavailable.",
                p.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "(not configured)".into())
            ),
        }
    }

    pub fn reload(&self) {
        *self.reader.write() = None;
        self.try_load();
        self.cache.clear();
    }

    pub fn lookup(&self, ip: &str) -> Option<Arc<GeoIpResult>> {
        if self.reader.read().is_none() {
            return None;
        }
        if let Some(c) = self.cache.get(ip) {
            return c.value().clone();
        }
        let r = self.lookup_uncached(ip).map(Arc::new);
        if self.cache.len() >= MAX_CACHE_ENTRIES {
            self.cache.clear();
        }
        self.cache.insert(ip.to_string(), r.clone());
        r
    }

    fn lookup_uncached(&self, ip: &str) -> Option<GeoIpResult> {
        let addr: IpAddr = ip.parse().ok()?;
        if is_private_ip(&addr) {
            return None;
        }
        let guard = self.reader.read();
        let reader = guard.as_ref()?;
        let rec: Record = reader.lookup(addr).ok()?;
        let cc = rec.country_code.filter(|c| !c.is_empty())?;
        Some(GeoIpResult {
            country_code: cc.chars().take(2).collect(),
            country_name: rec.country,
            continent_code: rec.continent_code,
            continent: rec.continent,
            asn: rec.asn.map(|v| match v {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            }),
            as_name: rec.as_name,
            as_domain: rec.as_domain,
        })
    }
}

fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            (s[0] & 0xffc0) == 0xfe80 || (s[0] & 0xffc0) == 0xfec0 || v6.is_loopback()
        }
        IpAddr::V4(v4) => {
            let b = v4.octets();
            match b[0] {
                10 | 127 => true,
                172 => (16..=31).contains(&b[1]),
                192 => b[1] == 168,
                169 => b[1] == 254,
                _ => false,
            }
        }
    }
}

/// Downloads and periodically refreshes the IPinfo Lite MMDB database.
pub async fn run_mmdb_update(geo: Arc<GeoIpService>, token: Option<String>) {
    const UPDATE_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);
    tokio::time::sleep(Duration::from_secs(2)).await;
    loop {
        try_download(&geo, token.as_deref()).await;
        tokio::time::sleep(UPDATE_INTERVAL).await;
    }
}

async fn try_download(geo: &GeoIpService, token: Option<&str>) {
    let Some(path) = geo.path().cloned() else {
        tracing::warn!("GeoIp:MmdbPath not configured — skipping MMDB download");
        return;
    };
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        tracing::warn!("GeoIp:Token (IPINFO_TOKEN) not configured — skipping MMDB download");
        return;
    };
    let interval = Duration::from_secs(7 * 24 * 3600);
    if let Ok(meta) = std::fs::metadata(&path) {
        if let Ok(age) = meta.modified().and_then(|m| m.elapsed().map_err(std::io::Error::other)) {
            if age < interval {
                tracing::info!(
                    "MMDB database is {:.1} days old — next update in {:.1} days",
                    age.as_secs_f64() / 86400.0,
                    (interval - age).as_secs_f64() / 86400.0
                );
                return;
            }
            tracing::info!("MMDB database is {:.1} days old — updating", age.as_secs_f64() / 86400.0);
        }
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let urls = [
        format!("https://v6.ipinfo.io/data/ipinfo_lite.mmdb?token={token}"),
        format!("https://ipinfo.io/data/ipinfo_lite.mmdb?token={token}"),
    ];
    let http = reqwest::Client::builder().timeout(Duration::from_secs(300)).build().unwrap_or_default();
    for (i, url) in urls.iter().enumerate() {
        let host = if i == 0 { "v6.ipinfo.io" } else { "ipinfo.io" };
        tracing::info!("Downloading IPinfo Lite MMDB from {host}...");
        let res: anyhow::Result<()> = async {
            let resp = http.get(url).send().await?.error_for_status()?;
            let bytes = resp.bytes().await?;
            let tmp = path.with_extension("mmdb.tmp");
            tokio::fs::write(&tmp, &bytes).await?;
            tokio::fs::rename(&tmp, &path).await?;
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                tracing::info!("IPinfo Lite MMDB downloaded to {}", path.display());
                geo.reload();
                return;
            }
            Err(e) if i + 1 < urls.len() => {
                tracing::warn!("Failed to download IPinfo Lite MMDB from {host} — retrying via fallback: {e}")
            }
            Err(e) => tracing::warn!("Failed to download IPinfo Lite MMDB: {e}"),
        }
    }
}

/// App name → favicon domain and vendor keyword → favicon domain, from app-signatures.json.
#[derive(Default)]
pub struct IconService {
    icon_domains: std::collections::HashMap<String, String>,
    vendor_domains: Vec<(String, String)>,
}

impl IconService {
    pub fn from_json(json: &str) -> Self {
        let mut s = IconService::default();
        let Ok(root) = serde_json::from_str::<serde_json::Value>(json) else { return s };
        if let Some(o) = root.get("iconDomains").and_then(|v| v.as_object()) {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                if let Some(d) = v.as_str() {
                    s.icon_domains.insert(k.to_lowercase(), d.to_string());
                }
            }
        }
        if let Some(o) = root.get("vendorDomains").and_then(|v| v.as_object()) {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                if let Some(d) = v.as_str() {
                    s.vendor_domains.push((k.clone(), d.to_string()));
                }
            }
        }
        tracing::info!(
            "[IconService] Loaded {} icon domains, {} vendor domains",
            s.icon_domains.len(),
            s.vendor_domains.len()
        );
        s
    }

    pub fn icon_domain(&self, name: &str) -> Option<&str> {
        self.icon_domains.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn vendor_domain(&self, vendor: &str) -> Option<&str> {
        let lower = vendor.to_lowercase();
        self.vendor_domains.iter().find(|(k, _)| lower.contains(k.as_str())).map(|(_, d)| d.as_str())
    }

    pub fn icon_domain_names(&self) -> impl Iterator<Item = &String> {
        self.icon_domains.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service() -> GeoIpService {
        GeoIpService::new(Some("/nonexistent/path.mmdb".into()))
    }

    #[test]
    fn without_database_is_unavailable_and_returns_nothing() {
        let geo = service();
        assert!(!geo.is_available());
        assert!(geo.lookup("8.8.8.8").is_none());
        assert!(geo.lookup("not-an-ip").is_none());
        assert!(geo.lookup("").is_none());
    }

    #[test]
    fn reload_without_file_stays_unavailable() {
        let geo = service();
        geo.reload();
        assert!(!geo.is_available());
    }

    #[test]
    fn private_and_local_addresses_are_never_looked_up() {
        let private = [
            "10.0.0.1", "10.255.255.255", "172.16.0.1", "172.31.255.255", "192.168.0.1", "192.168.1.100", "127.0.0.1",
            "169.254.1.1", "::1", "fe80::1", "fec0::1",
        ];
        for ip in private {
            assert!(is_private_ip(&ip.parse().unwrap()), "{ip}");
            assert!(service().lookup(ip).is_none(), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "192.169.0.1", "2001:4860:4860::8888"] {
            assert!(!is_private_ip(&ip.parse().unwrap()), "{ip}");
        }
    }

    fn icons() -> IconService {
        IconService::from_json(
            r#"{
                "iconDomains": { "HTTPS": "google.com", "Steam": "steampowered.com", "Discord": "discord.com" },
                "vendorDomains": { "apple": "apple.com", "samsung": "samsung.com", "microsoft": "microsoft.com" }
            }"#,
        )
    }

    #[test]
    fn icon_domain_is_case_insensitive() {
        let icons = icons();
        for name in ["Steam", "steam", "STEAM"] {
            assert_eq!(icons.icon_domain(name), Some("steampowered.com"), "{name}");
        }
        assert_eq!(icons.icon_domain("UnknownApp"), None);
    }

    #[test]
    fn vendor_domain_matches_a_case_insensitive_substring() {
        let icons = icons();
        assert_eq!(icons.vendor_domain("Apple Inc."), Some("apple.com"));
        assert_eq!(icons.vendor_domain("Samsung Electronics"), Some("samsung.com"));
        assert_eq!(icons.vendor_domain("APPLE"), Some("apple.com"));
        assert_eq!(icons.vendor_domain("MICROSOFT Corporation"), Some("microsoft.com"));
        assert_eq!(icons.vendor_domain("Unknown Vendor Corp"), None);
    }

    #[test]
    fn invalid_or_empty_mappings_resolve_nothing() {
        assert_eq!(IconService::from_json("not json").icon_domain("Steam"), None);
        assert_eq!(IconService::default().icon_domain("Steam"), None);
    }

    #[test]
    fn embedded_signatures_have_icon_mappings() {
        let icons = IconService::from_json(crate::services::classifier::EMBEDDED_SIGNATURES);
        assert!(icons.icon_domain("Netflix").is_some());
        assert!(icons.vendor_domain("Apple, Inc.").is_some());
    }
}
