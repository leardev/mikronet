//! Local GeoIP + ASN lookups using the IPinfo Lite MMDB database.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use dashmap::DashMap;
use parking_lot::{Mutex, RwLock};
use serde::Deserialize;
use tokio::sync::Notify;

use crate::services::settings;
use crate::state::AppCtx;

const MAX_CACHE_ENTRIES: usize = 100_000;
/// The IPinfo token saved in Settings (encrypted); `GeoIp__Token` / `IPINFO_TOKEN` wins over it.
pub const TOKEN_SETTING: &str = "geoip.token";

/// The code stored for traffic with the internet whose country isn't known.
pub const UNKNOWN_COUNTRY: &str = "??";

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
    /// Woken when the token changes, so the download doesn't wait for the next weekly check
    wake: Notify,
    /// Counts token changes: a newer token downloads even over a fresh file, and an older one's
    /// error is dropped
    token_generation: AtomicU64,
    /// Why the last download failed, for the Settings page; cleared by the next success
    download_error: Mutex<Option<String>>,
}

impl GeoIpService {
    pub fn new(path: Option<String>) -> Self {
        let s = GeoIpService {
            path: path.map(PathBuf::from),
            reader: RwLock::new(None),
            cache: DashMap::new(),
            wake: Notify::new(),
            token_generation: AtomicU64::new(0),
            download_error: Mutex::new(None),
        };
        s.try_load();
        s
    }

    pub fn is_available(&self) -> bool {
        self.reader.read().is_some()
    }

    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    /// Downloads the database now with the current token, even if the stored file is still fresh;
    /// the old token's error no longer applies.
    pub fn request_download(&self) {
        self.token_generation.fetch_add(1, Ordering::SeqCst);
        *self.download_error.lock() = None;
        self.wake.notify_one();
    }

    /// Stores the outcome of a check made for token generation `generation`, unless the token changed since.
    fn set_download_error(&self, generation: u64, error: Option<String>) {
        let mut e = self.download_error.lock();
        if self.token_generation.load(Ordering::SeqCst) == generation {
            *e = error;
        }
    }

    pub fn download_error(&self) -> Option<String> {
        self.download_error.lock().clone()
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

    /// AS organisation name and domain of an IP address; both `None` for host names and private addresses.
    pub fn as_org(&self, ip: &str) -> (Option<String>, Option<String>) {
        self.lookup(ip).map(|g| (g.as_name.clone(), g.as_domain.clone())).unwrap_or_default()
    }

    fn lookup_uncached(&self, ip: &str) -> Option<GeoIpResult> {
        let addr: IpAddr = ip.parse().ok()?;
        if crate::services::net::is_private_ip(&addr) {
            return None;
        }
        let guard = self.reader.read();
        let reader = guard.as_ref()?;
        let rec: Record = reader.lookup(addr).ok()?.decode().ok()??;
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

const UPDATE_INTERVAL: Duration = Duration::from_secs(7 * 24 * 3600);
const RETRY_INTERVAL: Duration = Duration::from_secs(3600);

/// Downloads and periodically refreshes the IPinfo Lite MMDB database. The token is read on every
/// check, so one saved in Settings takes effect without a restart.
pub async fn run_mmdb_update(ctx: AppCtx) {
    tokio::time::sleep(Duration::from_secs(2)).await;
    // A saved token counts as new until a download with it worked
    let mut done_generation = 0;
    loop {
        let generation = ctx.geo.token_generation.load(Ordering::SeqCst);
        let token = settings::token(&ctx.db, &ctx.creds, ctx.config.geoip_token.as_deref(), TOKEN_SETTING).await.unwrap_or_else(|e| {
            tracing::warn!("Reading the IPinfo token failed: {e:#}");
            None
        });
        let wait = match check_database(&ctx.geo, token.as_deref(), generation != done_generation, generation).await {
            Ok(wait) => {
                done_generation = generation;
                wait
            }
            Err(()) => RETRY_INTERVAL,
        };
        let _ = tokio::time::timeout(wait, ctx.geo.wake.notified()).await;
    }
}

/// Downloads the database when it is missing, a week old or `new_token` was saved. `Ok` says when to
/// check again; `Err` means a due download failed.
async fn check_database(geo: &GeoIpService, token: Option<&str>, new_token: bool, generation: u64) -> Result<Duration, ()> {
    let Some(path) = geo.path().cloned() else {
        tracing::warn!("GeoIp:MmdbPath not configured — skipping MMDB download");
        geo.set_download_error(generation, Some("No location is configured for the GeoIP database (GeoIp__MmdbPath).".into()));
        return Ok(UPDATE_INTERVAL);
    };
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        tracing::warn!("No IPinfo token (IPINFO_TOKEN or Settings → Traffic) — skipping MMDB download");
        geo.set_download_error(generation, None);
        return Ok(UPDATE_INTERVAL);
    };
    if let Ok(meta) = std::fs::metadata(&path)
        && let Ok(age) = meta.modified().and_then(|m| m.elapsed().map_err(std::io::Error::other))
    {
        // An unreadable file is downloaded again, like a missing one
        if age < UPDATE_INTERVAL && !new_token && geo.is_available() {
            tracing::info!(
                "MMDB database is {:.1} days old — next update in {:.1} days",
                age.as_secs_f64() / 86400.0,
                (UPDATE_INTERVAL - age).as_secs_f64() / 86400.0
            );
            geo.set_download_error(generation, None);
            return Ok(UPDATE_INTERVAL - age);
        }
        tracing::info!("MMDB database is {:.1} days old — updating", age.as_secs_f64() / 86400.0);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let urls = [
        format!("https://v6.ipinfo.io/data/ipinfo_lite.mmdb?token={token}"),
        format!("https://ipinfo.io/data/ipinfo_lite.mmdb?token={token}"),
    ];
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(super::net::USER_AGENT.as_str())
        .build()
        .unwrap_or_default();
    for (i, url) in urls.iter().enumerate() {
        let host = if i == 0 { "v6.ipinfo.io" } else { "ipinfo.io" };
        tracing::info!("Downloading IPinfo Lite MMDB from {host}...");
        let res: anyhow::Result<()> = async {
            // The URL contains the token
            let resp = http.get(url).send().await.and_then(|r| r.error_for_status()).map_err(reqwest::Error::without_url)?;
            let bytes = resp.bytes().await.map_err(reqwest::Error::without_url)?;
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
                geo.set_download_error(generation, None);
                return Ok(UPDATE_INTERVAL);
            }
            Err(e) if i + 1 < urls.len() => {
                tracing::warn!("Failed to download IPinfo Lite MMDB from {host} — retrying via fallback: {e}")
            }
            Err(e) => {
                tracing::warn!("Failed to download IPinfo Lite MMDB: {e}");
                let status = e.downcast_ref::<reqwest::Error>().and_then(reqwest::Error::status);
                geo.set_download_error(generation, Some(download_error_message(status)));
            }
        }
    }
    Err(())
}

/// What the Settings page shows after a failed download.
fn download_error_message(status: Option<reqwest::StatusCode>) -> String {
    match status {
        Some(s) if s == reqwest::StatusCode::UNAUTHORIZED || s == reqwest::StatusCode::FORBIDDEN => {
            "IPinfo rejected the token. Copy it again from your IPinfo dashboard.".into()
        }
        _ => "Couldn't download the GeoIP database from IPinfo. MikroNet tries again within an hour; the server log has details.".into(),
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
    fn a_rejected_token_is_named_other_failures_are_not() {
        use reqwest::StatusCode;
        for s in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
            assert!(download_error_message(Some(s)).contains("rejected the token"), "{s}");
        }
        for s in [Some(StatusCode::INTERNAL_SERVER_ERROR), None] {
            assert!(download_error_message(s).contains("tries again within an hour"), "{s:?}");
        }
    }

    #[tokio::test]
    async fn a_new_token_wakes_the_download_and_drops_the_old_error() {
        let geo = service();
        geo.set_download_error(0, Some("old".into()));
        geo.request_download();
        assert_eq!(geo.download_error(), None);
        // A download with the old token that ends now doesn't bring its error back
        geo.set_download_error(0, Some("late".into()));
        assert_eq!(geo.download_error(), None);
        tokio::time::timeout(Duration::from_secs(1), geo.wake.notified()).await.expect("woken");
        geo.set_download_error(1, Some("new".into()));
        assert_eq!(geo.download_error().as_deref(), Some("new"));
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
            "169.254.1.1", "::1", "fe80::1", "fec0::1", "fd00::1", "100.64.0.1",
        ];
        for ip in private {
            assert!(service().lookup(ip).is_none(), "{ip}");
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
