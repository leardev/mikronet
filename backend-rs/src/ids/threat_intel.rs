//! Public threat-intel blocklists (IPs, CIDRs, domains), cached on disk and matched in memory.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use chrono::Utc;
use dashmap::DashMap;
use regex::Regex;
use std::sync::Arc;

use super::models::*;
use crate::models::Ts;
use crate::services::net::is_public_ip;
use crate::state::AppCtx;

pub const AUTH_KEY_PLACEHOLDER: &str = "{authKey}";
pub const ABUSECH_AUTH_KEY_SETTING: &str = "ids.feed.abusech.authKey";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Ip,
    Domain,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    Plain,
    SpamhausJson,
    Hosts,
    Onionoo,
    UrlhausCsv,
    ThreatFoxJson,
}

pub struct Feed {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub kind: Kind,
    pub format: Format,
    pub severity: i32,
    pub category: &'static str,
    pub urls: &'static [&'static str],
    pub info_url: &'static str,
}

impl Feed {
    pub fn requires_auth_key(&self) -> bool {
        self.urls.iter().any(|u| u.contains(AUTH_KEY_PLACEHOLDER))
    }
}

pub static FEEDS: &[Feed] = &[
    Feed { id: "spamhaus-drop", name: "Spamhaus DROP", description: "Netblocks hijacked or leased by spam and cybercrime operations. Free for non-commercial use.",
        kind: Kind::Ip, format: Format::SpamhausJson, severity: CRITICAL, category: "hijacked",
        urls: &["https://www.spamhaus.org/drop/drop_v4.json", "https://www.spamhaus.org/drop/drop_v6.json"], info_url: "https://www.spamhaus.org/blocklists/do-not-route-or-peer/" },
    Feed { id: "firehol-level1", name: "FireHOL Level 1", description: "Aggregate of the most reliable attack/abuse lists, safe for blocking.",
        kind: Kind::Ip, format: Format::Plain, severity: WARNING, category: "abuse",
        urls: &["https://raw.githubusercontent.com/firehol/blocklist-ipsets/master/firehol_level1.netset"], info_url: "https://iplists.firehol.org/?ipset=firehol_level1" },
    Feed { id: "feodo", name: "abuse.ch Feodo Tracker", description: "Botnet command-and-control servers (Dridex, Emotet, QakBot…).",
        kind: Kind::Ip, format: Format::Plain, severity: CRITICAL, category: "botnet-c2",
        urls: &["https://feodotracker.abuse.ch/downloads/ipblocklist.txt"], info_url: "https://feodotracker.abuse.ch/" },
    Feed { id: "urlhaus", name: "abuse.ch URLhaus", description: "Hosts currently distributing malware. Needs a free abuse.ch Auth-Key.",
        kind: Kind::Domain, format: Format::UrlhausCsv, severity: CRITICAL, category: "malware",
        urls: &["https://urlhaus-api.abuse.ch/v2/files/exports/{authKey}/recent.csv"], info_url: "https://urlhaus.abuse.ch/" },
    Feed { id: "threatfox", name: "abuse.ch ThreatFox", description: "Domains of malware C2 and payload infrastructure. Needs a free abuse.ch Auth-Key.",
        kind: Kind::Domain, format: Format::ThreatFoxJson, severity: CRITICAL, category: "malware",
        urls: &["https://threatfox-api.abuse.ch/v2/files/exports/{authKey}/recent.json"], info_url: "https://threatfox.abuse.ch/" },
    Feed { id: "tor-exit", name: "Tor exit nodes", description: "Addresses that relay Tor traffic to the internet — inbound connections from these are anonymous.",
        kind: Kind::Ip, format: Format::Plain, severity: INFO, category: "tor-exit",
        urls: &["https://check.torproject.org/torbulkexitlist"], info_url: "https://metrics.torproject.org/" },
    Feed { id: "tor-relay", name: "Tor relays", description: "OR ports of all running Tor relays — outbound connections to these mean a Tor client on the LAN. Other services on the same host (often a Bitcoin node) don't match.",
        kind: Kind::Ip, format: Format::Onionoo, severity: WARNING, category: "tor-relay",
        urls: &["https://onionoo.torproject.org/details?type=relay&running=true&fields=or_addresses"], info_url: "https://metrics.torproject.org/" },
];

const SHARED_HOSTS: &[&str] = &[
    "github.com", "githubusercontent.com", "raw.githubusercontent.com", "google.com", "drive.google.com", "docs.google.com", "dropbox.com",
    "dl.dropboxusercontent.com", "discord.com", "discordapp.com", "cdn.discordapp.com", "onedrive.live.com", "1drv.ms", "bitbucket.org", "gitlab.com",
    "mediafire.com", "pastebin.com", "sharepoint.com", "amazonaws.com", "cloudfront.net", "azureedge.net", "windows.net",
];

static SPAMHAUS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""cidr"\s*:\s*"([^"]+)""#).unwrap());
static ONIONOO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""or_addresses"\s*:\s*\[((?:\s*"[^"]*"\s*,?)*)\s*\]"#).unwrap());
static QUOTED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]+)""#).unwrap());

#[derive(Default, Clone)]
struct FeedState {
    ips: IpRangeSet,
    endpoints: Option<HashMap<String, HashSet<i32>>>,
    domains: HashSet<String>,
    entries: usize,
    updated_at: Option<Ts>,
    error: Option<String>,
    loaded: bool,
}

pub struct FeedStatus {
    pub feed: &'static Feed,
    pub enabled: bool,
    pub entries: usize,
    pub updated_at: Option<Ts>,
    pub error: Option<String>,
}

/// Threat-intel matches for a peer, as connection rules see them.
pub trait ThreatLookup {
    fn match_ip(&self, ip: &str, port: Option<i32>) -> Vec<ThreatMatch>;
    fn match_domain(&self, domain: &str) -> Vec<ThreatMatch>;
}

/// No feeds loaded.
pub struct NoThreatIntel;

impl ThreatLookup for NoThreatIntel {
    fn match_ip(&self, _: &str, _: Option<i32>) -> Vec<ThreatMatch> {
        vec![]
    }
    fn match_domain(&self, _: &str) -> Vec<ThreatMatch> {
        vec![]
    }
}

impl ThreatLookup for ThreatIntel {
    fn match_ip(&self, ip: &str, port: Option<i32>) -> Vec<ThreatMatch> {
        ThreatIntel::match_ip(self, ip, port)
    }
    fn match_domain(&self, domain: &str) -> Vec<ThreatMatch> {
        ThreatIntel::match_domain(self, domain)
    }
}

pub struct ThreatIntel {
    states: DashMap<&'static str, Arc<FeedState>>,
    enabled: ArcSwap<HashSet<String>>,
    auth_key: ArcSwap<Option<String>>,
    cache_dir: PathBuf,
    wake: tokio::sync::Notify,
    force: AtomicBool,
    gate: tokio::sync::Mutex<()>,
}

pub fn setting_key(id: &str) -> String {
    format!("ids.feed.{id}.enabled")
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let host = if host.starts_with('[') { host.split(']').next()?.trim_start_matches('[') } else { host.split(':').next()? };
    if host.is_empty() { None } else { Some(host.to_lowercase()) }
}

pub fn parse_entries(format: Format, content: &str) -> Vec<String> {
    match format {
        Format::SpamhausJson => SPAMHAUS_RE.captures_iter(content).map(|c| c[1].to_string()).collect(),
        Format::Onionoo => parse_onionoo(content).into_iter().map(|(ip, _)| ip).collect(),
        Format::UrlhausCsv => content
            .split('\n')
            .filter_map(|raw| {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let f: Vec<&str> = line.split("\",\"").collect();
                if f.len() < 4 || !f[3].trim_matches('"').eq_ignore_ascii_case("online") {
                    return None;
                }
                host_of(f[2].trim_matches('"'))
            })
            .collect(),
        Format::ThreatFoxJson => {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(content) else { return vec![] };
            let mut out = vec![];
            if let Some(o) = v.as_object() {
                for arr in o.values().filter_map(|x| x.as_array()) {
                    for ioc in arr {
                        let (Some(t), Some(val)) = (ioc.get("ioc_type").and_then(|x| x.as_str()), ioc.get("ioc_value").and_then(|x| x.as_str())) else { continue };
                        if val.trim().is_empty() {
                            continue;
                        }
                        match t {
                            "domain" => out.push(val.trim().to_string()),
                            "url" => {
                                if let Some(h) = host_of(val.trim()) {
                                    out.push(h);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            out
        }
        _ => content
            .split('\n')
            .filter_map(|raw| {
                let line = match raw.find(['#', ';']) {
                    Some(i) => &raw[..i],
                    None => raw,
                };
                let tokens: Vec<&str> = line.split([' ', '\t', ',']).filter(|t| !t.is_empty()).collect();
                if tokens.is_empty() {
                    return None;
                }
                if format == Format::Hosts { tokens.get(1).map(|s| s.to_string()) } else { Some(tokens[0].to_string()) }
            })
            .collect(),
    }
}

pub fn parse_onionoo(content: &str) -> Vec<(String, i32)> {
    let mut out = vec![];
    for list in ONIONOO_RE.captures_iter(content) {
        for q in QUOTED_RE.captures_iter(&list[1]) {
            let ep = &q[1];
            let Some(colon) = ep.rfind(':').filter(|c| *c > 0) else { continue };
            let Ok(port) = ep[colon + 1..].parse() else { continue };
            let mut host = &ep[..colon];
            if host.starts_with('[') && host.ends_with(']') {
                host = &host[1..host.len() - 1];
            }
            out.push((host.to_string(), port));
        }
    }
    out
}

fn parse(feed: &Feed, content: &str, updated: Ts) -> FeedState {
    let mut s = FeedState { updated_at: Some(updated), loaded: true, ..Default::default() };
    if feed.format == Format::Onionoo {
        let mut eps: HashMap<String, HashSet<i32>> = HashMap::new();
        for (ip, port) in parse_onionoo(content) {
            let Ok(addr) = ip.parse::<IpAddr>() else { continue };
            if !is_public_ip(&addr) {
                continue;
            }
            if eps.entry(addr.to_string().to_lowercase()).or_default().insert(port) {
                s.entries += 1;
            }
        }
        s.endpoints = Some(eps);
    } else if feed.kind == Kind::Ip {
        let ranges: Vec<(u128, u128)> = parse_entries(feed.format, content).iter().filter_map(|e| parse_public_range(e.trim())).collect();
        s.entries = ranges.len();
        s.ips = IpRangeSet::build(ranges);
    } else {
        for e in parse_entries(feed.format, content) {
            let d = e.trim().trim_end_matches('.').to_lowercase();
            if d.is_empty() || !d.contains('.') || d == "localhost" || d.parse::<IpAddr>().is_ok() {
                continue;
            }
            if SHARED_HOSTS.contains(&d.as_str()) || SHARED_HOSTS.contains(&super::analyzers::base_domain(&d).as_str()) {
                continue;
            }
            s.domains.insert(d);
        }
        s.entries = s.domains.len();
    }
    s
}

pub fn contains_domain_or_parent(set: &HashSet<String>, domain: &str) -> bool {
    if set.is_empty() {
        return false;
    }
    let lower = domain.trim_end_matches('.').to_lowercase();
    let mut d = lower.as_str();
    loop {
        if set.contains(d) {
            return true;
        }
        let Some(dot) = d.find('.') else { return false };
        if !d[dot + 1..].contains('.') {
            return false;
        }
        d = &d[dot + 1..];
    }
}

impl ThreatIntel {
    pub fn new(geoip_path: Option<&str>) -> Self {
        let dir = std::env::var("ThreatIntel__CachePath").ok().map(PathBuf::from).unwrap_or_else(|| {
            let base = geoip_path.and_then(|p| PathBuf::from(p).parent().map(|d| d.to_path_buf())).filter(|d| !d.as_os_str().is_empty());
            base.unwrap_or_else(std::env::temp_dir).join("threat-intel")
        });
        ThreatIntel {
            states: DashMap::new(),
            enabled: ArcSwap::from_pointee(HashSet::new()),
            auth_key: ArcSwap::from_pointee(None),
            cache_dir: dir,
            wake: tokio::sync::Notify::new(),
            force: AtomicBool::new(false),
            gate: tokio::sync::Mutex::new(()),
        }
    }

    pub fn has_auth_key(&self) -> bool {
        self.auth_key.load().is_some()
    }

    /// Applies a feed toggle right away, so the response reflects it before the background refresh runs.
    pub fn set_enabled(&self, id: &str, on: bool) {
        let mut next = (**self.enabled.load()).clone();
        if on {
            next.insert(id.to_string());
        } else {
            next.remove(id);
        }
        self.enabled.store(Arc::new(next));
    }

    /// Applies a new or removed abuse.ch Auth-Key right away (empty removes it).
    pub fn set_auth_key(&self, key: &str) {
        self.auth_key.store(Arc::new((!key.is_empty()).then(|| key.to_string())));
    }

    pub fn request_refresh(&self, force: bool) {
        if force {
            self.force.store(true, Ordering::Release);
        }
        self.wake.notify_one();
    }

    pub fn status(&self) -> Vec<FeedStatus> {
        let enabled = self.enabled.load();
        FEEDS
            .iter()
            .map(|f| {
                let s = self.states.get(f.id).map(|s| s.clone());
                FeedStatus {
                    feed: f,
                    enabled: enabled.contains(f.id),
                    entries: s.as_ref().map(|s| s.entries).unwrap_or(0),
                    updated_at: s.as_ref().and_then(|s| s.updated_at),
                    error: s.and_then(|s| s.error.clone()),
                }
            })
            .collect()
    }

    pub fn match_ip(&self, ip: &str, port: Option<i32>) -> Vec<ThreatMatch> {
        let Ok(addr) = ip.parse::<IpAddr>() else { return vec![] };
        if !is_public_ip(&addr) {
            return vec![];
        }
        let mut out = vec![];
        for f in FEEDS.iter().filter(|f| f.kind == Kind::Ip) {
            let Some(s) = self.states.get(f.id) else { continue };
            if !s.loaded {
                continue;
            }
            let hit = match &s.endpoints {
                Some(eps) => port.is_some_and(|p| eps.get(&addr.to_string().to_lowercase()).is_some_and(|ps| ps.contains(&p))),
                None => s.ips.contains(&addr),
            };
            if hit {
                out.push(ThreatMatch { feed_id: f.id.into(), feed_name: f.name.into(), severity: f.severity, category: f.category.into() });
            }
        }
        out
    }

    pub fn match_domain(&self, domain: &str) -> Vec<ThreatMatch> {
        let mut out = vec![];
        for f in FEEDS.iter().filter(|f| f.kind == Kind::Domain) {
            let Some(s) = self.states.get(f.id) else { continue };
            if s.loaded && contains_domain_or_parent(&s.domains, domain) {
                out.push(ThreatMatch { feed_id: f.id.into(), feed_name: f.name.into(), severity: f.severity, category: f.category.into() });
            }
        }
        out
    }

    pub async fn run(ctx: AppCtx) {
        tokio::time::sleep(Duration::from_secs(20)).await;
        let me = &ctx.ext.ids.intel;
        loop {
            let mut wait = Duration::from_secs(1800);
            if !ctx.modules.get().await.security() {
                wait = Duration::from_secs(60);
            } else if let Err(e) = me.refresh(&ctx, me.force.swap(false, Ordering::AcqRel)).await {
                tracing::warn!("Threat-intel refresh failed: {e:#}");
            }
            let _ = tokio::time::timeout(wait, me.wake.notified()).await;
        }
    }

    pub async fn refresh(&self, ctx: &AppCtx, force: bool) -> anyhow::Result<()> {
        let _g = self.gate.lock().await;
        let enabled = self.load_settings(ctx).await?;
        for f in FEEDS.iter().filter(|f| !enabled.contains(f.id)) {
            self.states.remove(f.id);
        }
        // At the same time, so one slow feed doesn't hold back the others
        futures::future::join_all(FEEDS.iter().filter(|f| enabled.contains(f.id)).map(|f| self.refresh_feed(f, force))).await;
        Ok(())
    }

    /// Reads which feeds are on and the abuse.ch Auth-Key.
    pub async fn load_settings(&self, ctx: &AppCtx) -> anyhow::Result<HashSet<String>> {
        let s = crate::services::settings::with_prefix(&ctx.db, "ids.feed.").await?;
        let enabled: HashSet<String> =
            FEEDS.iter().filter(|f| s.get(&setting_key(f.id)).map(String::as_str).unwrap_or("true") == "true").map(|f| f.id.to_string()).collect();
        self.enabled.store(Arc::new(enabled.clone()));
        let key = ctx.config.abusech_auth_key.clone().or_else(|| {
            s.get(ABUSECH_AUTH_KEY_SETTING).filter(|k| !k.trim().is_empty()).map(|k| ctx.creds.unprotect(k)).filter(|k| !k.is_empty())
        });
        self.auth_key.store(Arc::new(key));
        Ok(enabled)
    }

    async fn refresh_feed(&self, feed: &'static Feed, force: bool) {
        let current = self.states.get(feed.id).map(|s| s.clone());
        let path = self.cache_dir.join(format!("{}.txt", feed.id));
        let mtime = std::fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        let age = mtime.and_then(|m| m.elapsed().ok());
        let mtime_utc = mtime.map(chrono::DateTime::<Utc>::from);
        if !force && age.is_some_and(|a| a < Duration::from_secs(6 * 3600)) {
            if current.as_ref().is_some_and(|c| c.loaded) {
                return;
            }
            if let Ok(text) = tokio::fs::read_to_string(&path).await {
                let cached = parse(feed, &text, mtime_utc.unwrap_or_else(Utc::now));
                if cached.entries > 0 {
                    self.states.insert(feed.id, Arc::new(cached));
                    return;
                }
            }
        }
        let res: anyhow::Result<(FeedState, String)> = async {
            let key = (**self.auth_key.load()).clone();
            if feed.requires_auth_key() && key.is_none() {
                anyhow::bail!("Needs a free abuse.ch Auth-Key (auth.abuse.ch) — abuse.ch no longer serves this list anonymously");
            }
            let http = feed_client(READ_TIMEOUT)?;
            let mut body = String::new();
            for u in feed.urls {
                let url = u.replace(AUTH_KEY_PLACEHOLDER, &urlencoding::encode(key.as_deref().unwrap_or("")));
                // The URL can contain the Auth-Key, and the error is shown to viewers
                let resp = http.get(&url).send().await.map_err(download_error)?;
                if !resp.status().is_success() {
                    anyhow::bail!("Response status code does not indicate success: {} ({}).", resp.status().as_u16(), resp.status().canonical_reason().unwrap_or(""));
                }
                body.push_str(&read_capped(resp, MAX_FEED_BYTES).await?);
                body.push('\n');
            }
            let fresh = parse(feed, &body, Utc::now());
            if fresh.entries == 0 {
                anyhow::bail!("Feed parsed to zero entries");
            }
            Ok((fresh, body))
        }
        .await;
        match res {
            Ok((fresh, body)) => {
                tracing::info!("Threat-intel feed {} loaded: {} entries", feed.id, fresh.entries);
                self.states.insert(feed.id, Arc::new(fresh));
                let _ = tokio::fs::create_dir_all(&self.cache_dir).await;
                if let Err(e) = tokio::fs::write(&path, body).await {
                    tracing::debug!("Could not cache feed {} to {}: {e}", feed.id, path.display());
                }
            }
            Err(e) => {
                tracing::warn!("Threat-intel feed {} download failed: {e}", feed.id);
                let mut state = current.map(|c| (*c).clone()).unwrap_or_default();
                if !state.loaded
                    && let Ok(text) = tokio::fs::read_to_string(&path).await
                {
                    state = parse(feed, &text, mtime_utc.unwrap_or_else(Utc::now));
                }
                let m = e.to_string();
                state.error = Some(m.chars().take(300).collect());
                self.states.insert(feed.id, Arc::new(state));
            }
        }
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest silence between two chunks of a feed: abuse.ch sends its exports slowly, so the whole download isn't limited by this
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// Per download (a feed can have several URLs). The largest feed is a few MiB; this only stops a broken or hostile server
const MAX_FEED_BYTES: usize = 64 << 20;

fn feed_client(read_timeout: Duration) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(read_timeout)
        .timeout(DOWNLOAD_TIMEOUT)
        .user_agent(crate::services::net::USER_AGENT.as_str())
        .build()
}

/// The body as text, refused once it passes `max` bytes.
async fn read_capped(mut resp: reqwest::Response, max: usize) -> anyhow::Result<String> {
    let too_big = || anyhow::anyhow!("The feed is larger than {} MiB, so it was not loaded.", max >> 20);
    if resp.content_length().is_some_and(|n| n > max as u64) {
        return Err(too_big());
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(download_error)? {
        if body.len() + chunk.len() > max {
            return Err(too_big());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8(body).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// A download error for the feed list, without the URL (it can contain the Auth-Key). reqwest reports a
/// time-out while reading the body as "error decoding response body", so time-outs are named as such.
fn download_error(e: reqwest::Error) -> anyhow::Error {
    if e.is_connect() && e.is_timeout() {
        anyhow::anyhow!("Could not connect to the server within {} s. It is retried on the next refresh.", CONNECT_TIMEOUT.as_secs())
    } else if e.is_timeout() {
        anyhow::anyhow!(
            "The download timed out: the server sent nothing for {} s or took longer than {} minutes. It is retried on the next refresh.",
            READ_TIMEOUT.as_secs(),
            DOWNLOAD_TIMEOUT.as_secs() / 60
        )
    } else {
        e.without_url().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A local server that answers one request with `head` (status line, headers and the start of the body),
    /// sends `rest` in chunks, then stays silent.
    async fn feed_server(head: &'static [u8], rest: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let _ = sock.write_all(head).await;
            for c in rest.chunks(64 << 10) {
                if sock.write_all(c).await.is_err() {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        format!("http://{addr}/recent.csv")
    }

    async fn get(url: &str) -> reqwest::Response {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        feed_client(Duration::from_millis(200)).unwrap().get(url).send().await.unwrap()
    }

    /// The server sends the headers and then goes quiet: the body read times out, which reqwest
    /// reports as "error decoding response body". The feed error must say it timed out.
    #[tokio::test]
    async fn a_stalled_body_is_reported_as_a_time_out() {
        let url = feed_server(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n# partial", vec![]).await;
        let e = read_capped(get(&url).await, MAX_FEED_BYTES).await.unwrap_err();
        assert!(e.to_string().starts_with("The download timed out: the server sent nothing for 60 s or took longer than 10 minutes"), "{e}");
    }

    #[tokio::test]
    async fn a_feed_over_the_size_limit_is_refused() {
        // Announced too large
        let url = feed_server(b"HTTP/1.1 200 OK\r\ncontent-length: 3145728\r\n\r\n", vec![]).await;
        let e = read_capped(get(&url).await, 2 << 20).await.unwrap_err();
        assert_eq!(e.to_string(), "The feed is larger than 2 MiB, so it was not loaded.");
        // Not announced, and passes the limit while it is read
        let url = feed_server(b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n", vec![b'x'; 3 << 20]).await;
        let e = read_capped(get(&url).await, 2 << 20).await.unwrap_err();
        assert_eq!(e.to_string(), "The feed is larger than 2 MiB, so it was not loaded.");
        // Within the limit
        let url = feed_server(b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\n1.2.3.4\r\n", vec![]).await;
        assert_eq!(read_capped(get(&url).await, 2 << 20).await.unwrap(), "1.2.3.4\r\n");
    }
    #[test]
    fn feeds() {
        let e = parse_onionoo(r#"{"relays":[{"or_addresses":["1.2.3.4:9001","[2001:db8::1]:443"]}]}"#);
        assert_eq!(e, vec![("1.2.3.4".to_string(), 9001), ("2001:db8::1".to_string(), 443)]);
        let p = parse_entries(Format::Plain, "# c\n1.2.3.0/24 ; x\n\n5.6.7.8\n");
        assert_eq!(p, vec!["1.2.3.0/24", "5.6.7.8"]);
        let set: HashSet<String> = ["evil.example.com".to_string()].into_iter().collect();
        assert!(contains_domain_or_parent(&set, "a.evil.example.com"));
        assert!(!contains_domain_or_parent(&set, "example.com"));
        assert_eq!(host_of("https://a.b.c:8080/x?y").as_deref(), Some("a.b.c"));
    }

    #[test]
    fn parse_entries_handles_every_feed_format() {
        assert_eq!(
            parse_entries(Format::SpamhausJson, "{\"cidr\":\"1.10.16.0/20\",\"sblid\":\"SBL256894\",\"rir\":\"apnic\"}\n{\"type\":\"metadata\",\"records\":1}"),
            ["1.10.16.0/20"]
        );
        assert_eq!(parse_entries(Format::Plain, "# Feodo\n#\n162.243.103.246\n"), ["162.243.103.246"]);
        assert_eq!(parse_entries(Format::Hosts, "# URLhaus\n127.0.0.1\tevil.example\n"), ["evil.example"]);
        assert_eq!(
            parse_entries(Format::Onionoo, r#"{"relays":[{"or_addresses":["185.220.101.5:9001","[2001:db8::1]:9001"]}]}"#),
            ["185.220.101.5", "2001:db8::1"]
        );
    }

    #[test]
    fn parse_urlhaus_csv_keeps_hosts_of_online_urls() {
        let csv = r#"################################################################
# abuse.ch URLhaus Database Dump (CSV - recent URLs only)      #
# id,dateadded,url,url_status,last_online,threat,tags,urlhaus_link,reporter
"3001","2026-10-23 10:00:00","http://evil.example/bin.sh","online","2026-10-23 10:05:00","malware_download","elf","https://urlhaus.abuse.ch/url/3001/","r"
"3002","2026-10-23 09:00:00","https://gone.example/x.exe","offline","","malware_download","exe","https://urlhaus.abuse.ch/url/3002/","r"
"3003","2026-10-23 08:00:00","http://203.0.113.9:8080/i","online","","malware_download","mozi","https://urlhaus.abuse.ch/url/3003/","r"
"#;
        assert_eq!(parse_entries(Format::UrlhausCsv, csv), ["evil.example", "203.0.113.9"]);
    }

    #[test]
    fn parse_threatfox_json_reads_domain_and_url_iocs() {
        let json = r#"{
          "1": [{ "ioc_value": "c2.evil.example", "ioc_type": "domain", "threat_type": "botnet_cc" }],
          "2": [{ "ioc_value": "https://payload.example/a.zip", "ioc_type": "url" }],
          "3": [{ "ioc_value": "198.51.100.7:443", "ioc_type": "ip:port" }],
          "4": [{ "ioc_value": "d41d8cd98f00b204e9800998ecf8427e", "ioc_type": "md5_hash" }]
        }"#;
        assert_eq!(parse_entries(Format::ThreatFoxJson, json), ["c2.evil.example", "payload.example"]);
    }

    #[test]
    fn abuse_ch_feeds_require_auth_key_others_do_not() {
        let mut keyed: Vec<&str> = FEEDS.iter().filter(|f| f.requires_auth_key()).map(|f| f.id).collect();
        keyed.sort();
        assert_eq!(keyed, ["threatfox", "urlhaus"]);
    }

    #[tokio::test]
    async fn tor_relay_feed_matches_only_advertised_or_ports() {
        // A fresh cached feed file is used without downloading: the real parse + match path, offline
        let dir = std::env::temp_dir().join(format!("ids-feeds-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tor-relay.txt"), r#"{"relays":[{"or_addresses":["185.220.101.5:9001","[2a0b:f4c2::5]:443"]}]}"#).unwrap();
        let mut intel = ThreatIntel::new(None);
        intel.cache_dir = dir.clone();
        let feed = FEEDS.iter().find(|f| f.id == "tor-relay").unwrap();
        intel.refresh_feed(feed, false).await;

        let tor = |ip: &str, port: Option<i32>| intel.match_ip(ip, port).iter().any(|m| m.category == "tor-relay");
        assert!(tor("185.220.101.5", Some(9001)));
        assert!(tor("2a0b:f4c2:0::5", Some(443)));
        // A Bitcoin node (8333) on the same host is not Tor traffic
        assert!(!tor("185.220.101.5", Some(8333)));
        assert!(!tor("185.220.101.5", None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
