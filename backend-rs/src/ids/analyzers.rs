//! Event-stream detectors: DNS queries, router log lines, ARP snapshots, address lists and
//! router hardening checks.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::LazyLock;

use parking_lot::Mutex;
use regex::Regex;
use uuid::Uuid;

use super::models::*;
use super::rules::{IdsRuleSet, RuleParams, matches_pattern};
use super::threat_intel::ThreatLookup;
use crate::models::Ts;
use crate::polling::routeros_client::Row;
use crate::polling::service::parse_routeros_duration;
use crate::polling::types::{Ipv6Neighbors, PolledArpEntry};
use crate::services::net::is_public_ip_str;
use crate::services::router_logs::RouterLogEntry;

#[derive(Debug, Clone)]
pub struct ClientRef {
    pub key: String,
    pub mac: Option<String>,
    pub label: String,
}

const MAX_TRACKED_KEYS: usize = 20_000;
const SECOND_LEVEL: &[&str] = &["co", "com", "net", "org", "gov", "ac", "edu", "ne", "or", "go", "gob", "nic", "mil"];

pub fn base_domain(domain: &str) -> String {
    let labels: Vec<&str> = domain.split('.').collect();
    if labels.len() <= 2 {
        return domain.to_string();
    }
    let n = labels.len();
    if labels[n - 1].len() == 2 && SECOND_LEVEL.contains(&labels[n - 2]) {
        return labels[n - 3..].join(".");
    }
    format!("{}.{}", labels[n - 2], labels[n - 1])
}

pub fn entropy(s: &str) -> f64 {
    let n = s.chars().count();
    if n == 0 {
        return 0.0;
    }
    let mut counts: HashMap<char, usize> = HashMap::new();
    for c in s.chars() {
        *counts.entry(c).or_default() += 1;
    }
    counts.values().map(|c| *c as f64 / n as f64).map(|p| -p * p.log2()).sum()
}

pub fn looks_generated(label: &str, p: &RuleParams) -> bool {
    let len = label.chars().count();
    if (len as i64) < p.int("minLabelLength", 12) || label.chars().any(|c| !c.is_ascii_alphanumeric()) {
        return false;
    }
    if entropy(label) < p.number("minEntropy", 3.4) {
        return false;
    }
    let vowels = label.chars().filter(|c| "aeiou".contains(*c)).count();
    let digits = label.chars().filter(|c| c.is_ascii_digit()).count();
    let letters = len - digits;
    let vr = if letters == 0 { 0.0 } else { vowels as f64 / letters as f64 };
    vr < p.number("maxVowelRatio", 0.25) || digits as f64 / len as f64 >= p.number("minDigitRatio", 0.3)
}

struct TunnelState {
    start: Ts,
    names: HashSet<String>,
    total_len: usize,
}

#[derive(Default)]
struct DnsInner {
    tunnel: HashMap<(String, String), TunnelState>,
    dga: HashMap<String, (Ts, HashSet<String>)>,
}

#[derive(Default)]
pub struct DnsAnalyzer {
    inner: Mutex<DnsInner>,
}

impl DnsAnalyzer {
    #[allow(clippy::too_many_arguments, reason = "called once per DNS query; a parameter struct would only move the same fields")]
    pub fn observe(
        &self,
        set: &IdsRuleSet,
        intel: &dyn ThreatLookup,
        resolve: &dyn Fn(&str) -> ClientRef,
        client_ip: &str,
        domain: &str,
        qtype: &str,
        now: Ts,
    ) -> Vec<IdsFinding> {
        let domain = domain.trim().trim_end_matches('.').to_lowercase();
        if domain.is_empty() || !domain.contains('.') {
            return vec![];
        }
        if set.params(rule_ids::DNS_THREAT).strings("ignoreSuffixes").iter().any(|s| domain.ends_with(&s.to_lowercase())) {
            return vec![];
        }
        let tunnel = set.params(rule_ids::DNS_TUNNEL);
        let tunnel_window = tunnel.minutes("windowMinutes", 5.0);
        let tunnel_unique = tunnel.int("uniqueNames", 100);
        let dga = set.params(rule_ids::DGA);
        let dga_window = dga.minutes("windowMinutes", 10.0);
        let client = resolve(client_ip);
        let mut out = vec![];
        let base = |key: String, rule: &str, sev: i32, title: &str, detail: String| {
            let mut f = IdsFinding::new(key, rule, sev, title, detail);
            f.client_key = Some(client.key.clone());
            f.client_ip = Some(client_ip.to_string());
            f.client_mac = client.mac.clone();
            let mut e = IdsEvidence::at(now);
            e.client_ip = Some(client_ip.to_string());
            e.domain = Some(domain.clone());
            e.note = Some(qtype.to_string());
            f.evidence = vec![e];
            f.append_evidence = true;
            f
        };
        let matches = intel.match_domain(&domain);
        if !matches.is_empty() {
            let mut feeds: Vec<String> = vec![];
            for m in &matches {
                if !feeds.contains(&m.feed_name) {
                    feeds.push(m.feed_name.clone());
                }
            }
            let mut f = base(
                format!("dns-intel|{}|{domain}", client.key),
                rule_ids::DNS_THREAT,
                matches.iter().map(|m| m.severity).max().unwrap(),
                "Blocklisted domain lookup",
                format!("{} looked up {domain} — listed by {}", client.label, feeds.join(", ")),
            );
            f.peer_domain = Some(domain.clone());
            out.push(f);
        }
        let bd = base_domain(&domain);
        let mut g = self.inner.lock();
        let sub_len = domain.len().saturating_sub(bd.len() + 1);
        if domain.len() > bd.len() && sub_len as i64 >= tunnel.int("minLabelLength", 10) && !tunnel.set_contains("allowlist", &bd) {
            let key = (client_ip.to_lowercase(), bd.clone());
            let max_names = (tunnel_unique * 4) as usize;
            let tracked = match g.tunnel.get_mut(&key) {
                Some(s) if now - s.start <= tunnel_window => Some(s),
                existing => {
                    if existing.is_none() && g.tunnel.len() >= MAX_TRACKED_KEYS {
                        None
                    } else {
                        g.tunnel.insert(key.clone(), TunnelState { start: now, names: HashSet::new(), total_len: 0 });
                        g.tunnel.get_mut(&key)
                    }
                }
            };
            if let Some(s) = tracked {
                let sub = domain[..sub_len].to_lowercase();
                if s.names.len() < max_names && s.names.insert(sub.clone()) {
                    s.total_len += sub.len();
                }
                let unique = s.names.len() as i64;
                let avg = s.total_len as f64 / s.names.len() as f64;
                if unique >= tunnel_unique && avg >= tunnel.number("avgLength", 20.0) {
                    let mut f = base(
                        format!("dns-tunnel|{}|{bd}", client.key),
                        rule_ids::DNS_TUNNEL,
                        set.severity_of(rule_ids::DNS_TUNNEL, WARNING),
                        "Possible DNS tunnelling",
                        format!(
                            "{} queried {} of {bd} (avg {} chars) within {} minutes",
                            client.label,
                            plural(unique, "unique subdomain"),
                            avg.round() as i64,
                            tunnel_window.num_minutes()
                        ),
                    );
                    f.peer_domain = Some(bd.clone());
                    f.metric = Some(unique as f64);
                    out.push(f);
                }
            }
        }
        if let Some(dot) = bd.find('.')
            && dot as i64 >= dga.int("minLabelLength", 12) && looks_generated(&bd[..dot], dga)
        {
            let k = client_ip.to_lowercase();
            let reset = g.dga.get(&k).is_none_or(|(s, _)| now - *s > dga_window);
            if reset {
                g.dga.insert(k.clone(), (now, HashSet::new()));
            }
            let st = g.dga.get_mut(&k).unwrap();
            st.1.insert(bd.clone());
            if st.1.len() as i64 >= dga.int("domains", 10) {
                let eg: Vec<String> = st.1.iter().take(3).cloned().collect();
                let mut f = base(
                    format!("dga|{}", client.key),
                    rule_ids::DGA,
                    set.severity_of(rule_ids::DGA, WARNING),
                    "Possible DGA lookups",
                    format!(
                        "{} resolved {} within {} minutes, e.g. {}",
                        client.label,
                        plural(st.1.len() as i64, "random-looking domain"),
                        dga_window.num_minutes(),
                        eg.join(", ")
                    ),
                );
                f.metric = Some(st.1.len() as f64);
                out.push(f);
            }
        }
        out
    }

    pub fn prune(&self, set: &IdsRuleSet, now: Ts) {
        let tw = set.params(rule_ids::DNS_TUNNEL).minutes("windowMinutes", 5.0);
        let dw = set.params(rule_ids::DGA).minutes("windowMinutes", 10.0);
        let mut g = self.inner.lock();
        g.tunnel.retain(|_, s| now - s.start <= tw);
        g.dga.retain(|_, s| now - s.0 <= dw);
    }
}

// ---------------------------------------------------------------- router log

static LOGIN_FAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)login failure for user (?P<user>\S+) from (?P<ip>[0-9a-fA-F.:]+) via (?P<via>\S+)").unwrap());
static LOGIN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)user (?P<user>\S+) logged in from (?P<ip>[0-9a-fA-F.:]+) via (?P<via>\S+)").unwrap());
static CONFIG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?P<what>.+?) (?P<action>added|changed|removed|moved) by (?P<who>\S+)(?: \((?P<cmd>.+)\))?\s*$").unwrap());
static FW_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?P<prefix>.*?)\s+)?(?P<chain>[\w-]+): in:(?P<in>\S+) out:(?P<out>[^,]*),.*?proto (?P<proto>[A-Za-z0-9-]+)[^,]*, (?P<src>\S+?)->(?P<dst>\S+?),").unwrap()
});

const MAX_TRACKED_SOURCES: usize = 500;

struct FwState {
    start: Ts,
    hits: i64,
    ports: HashSet<i32>,
    sources: HashSet<String>,
}

#[derive(Default)]
struct LogInner {
    failures: HashMap<String, VecDeque<Ts>>,
    firewall: HashMap<String, FwState>,
}

#[derive(Default)]
pub struct RouterLogAnalyzer {
    inner: Mutex<LogInner>,
}

pub fn split_endpoint(text: &str) -> (Option<String>, Option<i32>) {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix('[') {
        let Some(close) = rest.find(']') else { return (None, None) };
        let ip = &rest[..close];
        let port = rest.get(close + 2..).and_then(|p| p.parse().ok());
        return if ip.parse::<IpAddr>().is_ok() { (Some(ip.to_string()), port) } else { (None, None) };
    }
    let colons = t.matches(':').count();
    if colons == 1 {
        let c = t.find(':').unwrap();
        return match (t[..c].parse::<IpAddr>(), t[c + 1..].parse::<i32>()) {
            (Ok(_), Ok(p)) => (Some(t[..c].to_string()), Some(p)),
            _ => (None, None),
        };
    }
    if t.parse::<IpAddr>().is_ok() {
        return (Some(t.to_string()), None);
    }
    if let Some(c) = t.rfind(':').filter(|c| *c > 0)
        && let (Ok(p), Ok(_)) = (t[c + 1..].parse::<i32>(), t[..c].parse::<IpAddr>())
    {
        return (Some(t[..c].to_string()), Some(p));
    }
    (None, None)
}

impl RouterLogAnalyzer {
    pub fn observe(
        &self,
        set: &IdsRuleSet,
        resolve: &dyn Fn(&str) -> ClientRef,
        is_service_account: &dyn Fn(&str) -> bool,
        entry: &RouterLogEntry,
    ) -> Vec<IdsFinding> {
        let now = entry.timestamp;
        let msg = entry.message.trim();
        let evidence = || {
            let mut e = IdsEvidence::at(now);
            e.note = Some(truncate(&format!("{}: {msg}", entry.topics), 400));
            e
        };
        let lower = msg.to_lowercase();
        if entry.topics.to_lowercase().contains("firewall") {
            return match FW_RE.captures(msg) {
                Some(c) => self.on_firewall(set, resolve, &c, now, evidence()).into_iter().collect(),
                None => vec![],
            };
        }
        if lower.contains("login failure")
            && let Some(c) = LOGIN_FAIL_RE.captures(msg)
        {
            return vec![self.on_login_failure(set, resolve, &c, now, evidence())];
        }
        if lower.contains("logged in")
            && let Some(c) = LOGIN_RE.captures(msg)
        {
            return self.on_login(set, resolve, is_service_account, &c, evidence()).into_iter().collect();
        }
        if lower.contains(" by ")
            && let Some(c) = CONFIG_RE.captures(msg)
        {
            return vec![on_config_change(&c, evidence(), set.params(rule_ids::CONFIG_CHANGE).strings("sensitiveAreas"))];
        }
        vec![]
    }

    fn with_client(f: &mut IdsFinding, resolve: &dyn Fn(&str) -> ClientRef, ip: &str) {
        let c = resolve(ip);
        f.client_key = Some(c.key);
        f.client_ip = Some(ip.to_string());
        f.client_mac = c.mac;
    }

    fn on_login_failure(&self, set: &IdsRuleSet, resolve: &dyn Fn(&str) -> ClientRef, m: &regex::Captures, now: Ts, mut ev: IdsEvidence) -> IdsFinding {
        let (ip, user, via) = (&m["ip"], &m["user"], &m["via"]);
        let p = set.params(rule_ids::LOGIN_FAILURE);
        let window = p.minutes("windowMinutes", 10.0);
        let warning = p.int("warningCount", 5);
        let count = {
            let mut g = self.inner.lock();
            if !g.failures.contains_key(&ip.to_lowercase()) && g.failures.len() >= MAX_TRACKED_SOURCES {
                Self::prune_locked(&mut g, set, now);
            }
            let q = g.failures.entry(ip.to_lowercase()).or_default();
            q.push_back(now);
            while q.front().is_some_and(|t| now - *t > window) {
                q.pop_front();
            }
            q.len() as i64
        };
        let public = is_public_ip_str(ip);
        let sev = if count >= p.int("criticalCount", 20) {
            CRITICAL
        } else if public || count >= warning {
            WARNING
        } else {
            INFO
        };
        let source = if public { ip.to_string() } else { resolve(ip).label };
        let mut f = IdsFinding::new(
            format!("login-fail|{ip}"),
            rule_ids::LOGIN_FAILURE,
            sev,
            if count >= warning { "Router login brute force" } else { "Router login failure" },
            format!("{} from {source} via {via} in {} minutes (last user: {user})", plural(count, "failed login"), window.num_minutes()),
        );
        f.metric = Some(count as f64);
        ev.client_ip = if public { None } else { Some(ip.to_string()) };
        ev.peer_ip = if public { Some(ip.to_string()) } else { None };
        f.evidence = vec![ev];
        f.append_evidence = true;
        if public {
            f.peer_ip = Some(ip.to_string());
        } else {
            Self::with_client(&mut f, resolve, ip);
        }
        f
    }

    fn on_login(
        &self,
        set: &IdsRuleSet,
        resolve: &dyn Fn(&str) -> ClientRef,
        is_svc: &dyn Fn(&str) -> bool,
        m: &regex::Captures,
        mut ev: IdsEvidence,
    ) -> Option<IdsFinding> {
        let (ip, user, via) = (&m["ip"], &m["user"], &m["via"]);
        if is_svc(user) && set.params(rule_ids::ROUTER_LOGIN).set_contains("ignoreServiceAccountVia", via) {
            return None;
        }
        let public = is_public_ip_str(ip);
        let mut f = IdsFinding::new(
            format!("login|{user}|{ip}|{via}"),
            rule_ids::ROUTER_LOGIN,
            if public { WARNING } else { INFO },
            if public { "Router login from the internet" } else { "Router login" },
            format!("User {user} logged in from {} via {via}", if public { ip.to_string() } else { resolve(ip).label }),
        );
        ev.client_ip = if public { None } else { Some(ip.to_string()) };
        ev.peer_ip = if public { Some(ip.to_string()) } else { None };
        f.evidence = vec![ev];
        f.append_evidence = true;
        if public {
            f.peer_ip = Some(ip.to_string());
        } else {
            Self::with_client(&mut f, resolve, ip);
        }
        Some(f)
    }

    fn on_firewall(&self, set: &IdsRuleSet, resolve: &dyn Fn(&str) -> ClientRef, m: &regex::Captures, now: Ts, ev: IdsEvidence) -> Option<IdsFinding> {
        let prefix = m.name("prefix").map(|p| p.as_str().trim().to_string()).filter(|p| !p.is_empty());
        let chain = m["chain"].to_string();
        let proto = m["proto"].to_uppercase();
        let (src, _) = split_endpoint(&m["src"]);
        let (dst, dport) = split_endpoint(&m["dst"]);
        let (src, dst) = (src?, dst?);
        let rule_name = prefix.unwrap_or_else(|| chain.clone());
        let mut key = format!("fwlog|{rule_name}|{src}");
        let fw = set.params(rule_ids::FIREWALL_LOG);
        let window = fw.minutes("windowMinutes", 10.0);
        let (mut hits, ports);
        {
            let mut g = self.inner.lock();
            let lk = key.to_lowercase();
            let fresh = g.firewall.get(&lk).is_none_or(|s| now - s.start > window);
            if fresh {
                if !g.firewall.contains_key(&lk) && g.firewall.len() >= MAX_TRACKED_SOURCES {
                    Self::prune_locked(&mut g, set, now);
                    if g.firewall.len() >= MAX_TRACKED_SOURCES {
                        key = format!("fwlog|{rule_name}|*");
                    }
                }
                let lk2 = key.to_lowercase();
                if g.firewall.get(&lk2).is_none_or(|s| now - s.start > window) {
                    g.firewall.insert(lk2, FwState { start: now, hits: 0, ports: HashSet::new(), sources: HashSet::new() });
                }
            }
            let st = g.firewall.get_mut(&key.to_lowercase()).unwrap();
            st.hits += 1;
            if let Some(p) = dport
                && st.ports.len() < 1000
            {
                st.ports.insert(p);
            }
            hits = st.hits;
            ports = st.ports.len() as i64;
        }
        let src_public = is_public_ip_str(&src);
        let mut aggregated = key.ends_with("|*");
        let scan = !aggregated && ports >= fw.int("scanPorts", 10);
        let dport_txt = dport.map(|p| format!(":{p}")).unwrap_or_default();
        let proto_field = if proto.chars().count() <= 10 { Some(proto.clone()) } else { None };
        if src_public && !scan {
            key = format!("fwlog|{rule_name}|*");
            let sources;
            {
                let mut g = self.inner.lock();
                let lk = key.to_lowercase();
                if g.firewall.get(&lk).is_none_or(|s| now - s.start > window) {
                    g.firewall.insert(lk.clone(), FwState { start: now, hits: 0, ports: HashSet::new(), sources: HashSet::new() });
                }
                let t = g.firewall.get_mut(&lk).unwrap();
                t.hits += 1;
                if t.sources.len() < 10_000 {
                    t.sources.insert(src.to_lowercase());
                }
                hits = t.hits;
                sources = t.sources.len() as i64;
            }
            let mut f = IdsFinding::new(
                key,
                rule_ids::FIREWALL_LOG,
                INFO,
                format!("Firewall: {rule_name}"),
                format!(
                    "{} from {} logged ({chain}), latest {src} → {dst}{dport_txt} {proto}",
                    plural(hits, "packet"),
                    plural2(sources, "internet address", "internet addresses")
                ),
            );
            f.protocol = proto_field;
            f.inbound = Some(true);
            f.metric = Some(hits as f64);
            let mut e = ev;
            e.client_ip = Some(dst.clone());
            e.peer_ip = Some(src.clone());
            e.port = dport;
            e.protocol = Some(proto.clone());
            f.evidence = vec![e];
            f.append_evidence = true;
            return Some(f);
        }
        let _ = &mut aggregated;
        let source = if aggregated {
            "many sources".to_string()
        } else if src_public {
            src.clone()
        } else {
            resolve(&src).label
        };
        let mut f = IdsFinding::new(
            key,
            rule_ids::FIREWALL_LOG,
            if scan { WARNING } else { INFO },
            if scan { format!("Port scan blocked by firewall ({rule_name})") } else { format!("Firewall: {rule_name}") },
            if scan {
                format!("{source} hit {} on {dst} ({chain}, {} logged)", plural(ports, "port"), plural(hits, "packet"))
            } else {
                format!("{source} → {dst}{dport_txt} {proto} ({chain}, {} logged)", plural(hits, "packet"))
            },
        );
        f.protocol = proto_field;
        f.inbound = Some(src_public);
        f.port = if ports == 1 { dport } else { None };
        f.metric = Some(if scan { ports as f64 } else { hits as f64 });
        let mut e = ev;
        e.client_ip = Some(if src_public { dst.clone() } else { src.clone() });
        e.peer_ip = Some(if src_public { src.clone() } else { dst.clone() });
        e.port = dport;
        e.protocol = Some(proto);
        f.evidence = vec![e];
        f.append_evidence = true;
        if aggregated {
            return Some(f);
        }
        if src_public {
            f.peer_ip = Some(src.clone());
            if !is_public_ip_str(&dst) {
                Self::with_client(&mut f, resolve, &dst);
            }
        } else {
            f.peer_ip = Some(dst.clone());
            Self::with_client(&mut f, resolve, &src);
        }
        Some(f)
    }

    pub fn prune(&self, set: &IdsRuleSet, now: Ts) {
        let mut g = self.inner.lock();
        Self::prune_locked(&mut g, set, now);
    }

    fn prune_locked(g: &mut LogInner, set: &IdsRuleSet, now: Ts) {
        let lw = set.params(rule_ids::LOGIN_FAILURE).minutes("windowMinutes", 10.0);
        let fw = set.params(rule_ids::FIREWALL_LOG).minutes("windowMinutes", 10.0);
        g.failures.retain(|_, q| {
            while q.front().is_some_and(|t| now - *t > lw) {
                q.pop_front();
            }
            !q.is_empty()
        });
        g.firewall.retain(|_, s| now - s.start <= fw);
    }
}

fn on_config_change(m: &regex::Captures, ev: IdsEvidence, sensitive: &[String]) -> IdsFinding {
    let what = &m["what"];
    let action = &m["action"];
    let cmd = m.name("cmd").map(|c| c.as_str().to_string());
    let who = &m["who"];
    let actor = match who.rfind("):") {
        Some(c) => &who[c + 2..],
        None => who,
    };
    let (user, ip) = match actor.find('@') {
        Some(a) => (&actor[..a], Some(&actor[a + 1..])),
        None => (actor, None),
    };
    let hay = format!("{what} {}", cmd.clone().unwrap_or_default()).to_lowercase();
    let sens = sensitive.iter().any(|a| hay.contains(&a.to_lowercase()));
    let mut f = IdsFinding::new(
        format!("config|{user}"),
        rule_ids::CONFIG_CHANGE,
        if sens { WARNING } else { INFO },
        if sens { "Sensitive router configuration change" } else { "Router configuration change" },
        format!("{user} {action} {what}{}", cmd.map(|c| format!(": {}", truncate(&c, 200))).unwrap_or_default()),
    );
    f.client_ip = ip.filter(|i| i.parse::<IpAddr>().is_ok()).map(str::to_string);
    f.evidence = vec![ev];
    f.append_evidence = true;
    f
}

// ---------------------------------------------------------------- ARP

/// IPv6 addresses are only added up to this many per router: a host can make up any number of them.
pub const MAX_ARP_MEMORY: usize = 20_000;

fn is_group_mac(mac: &str) -> bool {
    mac.get(..2).and_then(|b| u8::from_str_radix(b, 16).ok()).is_some_and(|b| b & 1 != 0)
}

#[derive(Default)]
pub struct ArpAnalyzer {
    /// The host each address belongs to, and when it was last seen with it
    last_mac: Mutex<HashMap<Uuid, HashMap<String, (String, Ts)>>>,
}

impl ArpAnalyzer {
    /// `is_expected`: an address that may move between hosts, such as a load balancer's.
    #[allow(clippy::too_many_arguments)]
    pub fn observe(
        &self,
        set: &IdsRuleSet,
        device: Uuid,
        entries: &[PolledArpEntry],
        infra: &HashSet<String>,
        resolve_mac: &dyn Fn(&str) -> ClientRef,
        is_expected: &dyn Fn(&str) -> bool,
        now: Ts,
    ) -> Vec<IdsFinding> {
        let threshold = set.params(rule_ids::ARP_MULTI_IP).int("threshold", 5);
        let memory = set.params(rule_ids::ARP_CONFLICT).minutes("memoryMinutes", 30.0);
        let mut out = vec![];
        let mut ip_to_mac: Vec<(String, String)> = vec![];
        let mut mac_to_ips: Vec<(String, Vec<String>)> = vec![];
        for e in entries {
            if !e.is_complete || e.mac_address.is_empty() {
                continue;
            }
            let mac = e.mac_address.to_uppercase();
            if is_group_mac(&mac) {
                continue;
            }
            for ip in e.all_ipv4_addresses.iter() {
                match ip_to_mac.iter_mut().find(|(i, _)| i.eq_ignore_ascii_case(ip)) {
                    Some(x) => x.1 = mac.clone(),
                    None => ip_to_mac.push((ip.clone(), mac.clone())),
                }
                match mac_to_ips.iter_mut().find(|(m, _)| *m == mac) {
                    Some(x) => x.1.push(ip.clone()),
                    None => mac_to_ips.push((mac.clone(), vec![ip.clone()])),
                }
            }
        }
        for (mac, ips) in &mac_to_ips {
            if (ips.len() as i64) < threshold {
                continue;
            }
            let ips: Vec<&String> = ips.iter().filter(|ip| !is_expected(ip)).collect();
            if (ips.len() as i64) < threshold {
                continue;
            }
            let c = resolve_mac(mac);
            let mut f = IdsFinding::new(
                format!("arpmulti|{mac}"),
                rule_ids::ARP_MULTI_IP,
                set.severity_of(rule_ids::ARP_MULTI_IP, WARNING),
                "One MAC answers for many IPs",
                format!(
                    "{} ({mac}) answers ARP for {} — ARP spoofing, a range extender in MAC-NAT mode, or a host with many addresses (Kubernetes, load balancer)",
                    c.label,
                    plural2(ips.len() as i64, "IPv4 address", "IPv4 addresses")
                ),
            );
            f.device_id = Some(device);
            f.client_key = Some(mac.clone());
            f.client_mac = Some(mac.clone());
            f.metric = Some(ips.len() as f64);
            let mut sorted: Vec<String> = ips.into_iter().cloned().collect();
            sorted.sort();
            f.evidence = sorted
                .into_iter()
                .take(25)
                .map(|ip| {
                    let mut e = IdsEvidence::at(now);
                    e.client_ip = Some(ip);
                    e.note = Some(format!("answered by {mac}"));
                    e
                })
                .collect();
            out.push(f);
        }
        let mut g = self.last_mac.lock();
        let last = g.entry(device).or_default();
        for (ip, mac) in &ip_to_mac {
            let k = ip.to_lowercase();
            if let Some((pm, seen)) = last.get(&k)
                && now - *seen <= memory && !pm.eq_ignore_ascii_case(mac) && mac_to_ips.iter().any(|(m, _)| m.eq_ignore_ascii_case(pm))
            {
                out.push(Self::conflict(device, ip, pm, mac, infra, resolve_mac, now));
            }
            last.insert(k, (mac.clone(), now));
        }
        last.retain(|_, (_, s)| now - *s <= memory);
        out
    }

    /// The same check for the router's IPv6 neighbor table. It keeps a host that left for longer than the ARP table, so
    /// only one that is reachable is still there. As an idle one isn't, an address stays with its host until that is
    /// reachable again (a conflict) or forgotten (the address moved).
    pub fn observe_ipv6(&self, set: &IdsRuleSet, device: Uuid, neighbors: &Ipv6Neighbors, infra: &HashSet<String>, resolve_mac: &dyn Fn(&str) -> ClientRef, now: Ts) -> Vec<IdsFinding> {
        let memory = set.params(rule_ids::ARP_CONFLICT).minutes("memoryMinutes", 30.0);
        let mut hosts: BTreeMap<String, String> = BTreeMap::new();
        for (ip, mac) in neighbors.addresses.iter().filter(|(_, mac)| !is_group_mac(mac)) {
            let ip = ip.to_string();
            // On two interfaces, one of the entries can be an old one
            if neighbors.reachable.contains(mac) || !hosts.contains_key(&ip) {
                hosts.insert(ip, mac.to_uppercase());
            }
        }
        let mut out = vec![];
        let mut g = self.last_mac.lock();
        let last = g.entry(device).or_default();
        last.retain(|_, (_, s)| now - *s <= memory);
        for (ip, mac) in hosts {
            match last.get(&ip) {
                Some((old, _)) if *old != mac => {
                    if !neighbors.reachable.contains(old) {
                        continue;
                    }
                    out.push(Self::conflict(device, &ip, old, &mac, infra, resolve_mac, now));
                }
                None if last.len() >= MAX_ARP_MEMORY => continue,
                _ => {}
            }
            last.insert(ip, (mac, now));
        }
        out
    }

    fn conflict(device: Uuid, ip: &str, old: &str, new: &str, infra: &HashSet<String>, resolve_mac: &dyn Fn(&str) -> ClientRef, now: Ts) -> IdsFinding {
        let is_infra = infra.contains(&ip.to_lowercase());
        let spoofing = if ip.contains(':') { "IPv6 neighbor spoofing" } else { "ARP spoofing" };
        let mut f = IdsFinding::new(
            format!("arpconflict|{ip}"),
            rule_ids::ARP_CONFLICT,
            if is_infra { CRITICAL } else { WARNING },
            if is_infra { "ARP takeover of a network device" } else { "ARP conflict" },
            format!(
                "{ip} moved from {} ({old}) to {} ({new}) while the old MAC is still on the network — {spoofing}, an address conflict, or a load balancer or failover address (Kubernetes, VRRP)",
                resolve_mac(old).label,
                resolve_mac(new).label
            ),
        );
        f.device_id = Some(device);
        f.client_key = Some(new.to_string());
        f.client_ip = Some(ip.to_string());
        f.client_mac = Some(new.to_string());
        let mut e = IdsEvidence::at(now);
        e.client_ip = Some(ip.to_string());
        e.note = Some(format!("{old} → {new}"));
        f.evidence = vec![e];
        f.append_evidence = true;
        f
    }

    pub fn forget(&self, device: Uuid) {
        self.last_mac.lock().remove(&device);
    }
}

// ---------------------------------------------------------------- address lists, hardening

pub fn address_lists(device: Uuid, rows: &[Row], patterns: &[String], resolve: &dyn Fn(&str) -> ClientRef, now: Ts) -> Vec<IdsFinding> {
    let mut out = vec![];
    let mut per_list: Vec<(String, Vec<(String, Option<String>, Option<String>)>)> = vec![];
    for row in rows {
        if row.get("dynamic").map(String::as_str) != Some("true") {
            continue;
        }
        let (Some(list), Some(addr)) = (row.get("list"), row.get("address")) else { continue };
        if !patterns.iter().any(|p| matches_pattern(list, p)) {
            continue;
        }
        let comment = row.get("comment").cloned();
        let timeout = row.get("timeout").cloned();
        let ip = addr.split('/').next().unwrap_or("");
        if ip.parse::<IpAddr>().is_ok() && !is_public_ip_str(ip) {
            let c = resolve(ip);
            let mut f = IdsFinding::new(
                format!("addrlist|{list}|{ip}"),
                rule_ids::ADDRESS_LIST,
                WARNING,
                format!("LAN host flagged by router ({list})"),
                format!("The router's firewall put {} on address list '{list}'{}", c.label, comment.as_ref().map(|c| format!(" ({c})")).unwrap_or_default()),
            );
            f.device_id = Some(device);
            f.client_key = Some(c.key);
            f.client_ip = Some(ip.to_string());
            f.client_mac = c.mac;
            let mut e = IdsEvidence::at(now);
            e.client_ip = Some(ip.to_string());
            e.note = Some(format!("{list}{}", timeout.as_ref().map(|t| format!(", expires in {t}")).unwrap_or_default()));
            f.evidence = vec![e];
            out.push(f);
            continue;
        }
        match per_list.iter_mut().find(|(l, _)| l.eq_ignore_ascii_case(list)) {
            Some((_, v)) => v.push((addr.clone(), comment, timeout)),
            None => per_list.push((list.clone(), vec![(addr.clone(), comment, timeout)])),
        }
    }
    for (list, entries) in per_list {
        let mut f = IdsFinding::new(
            format!("addrlist|{list}"),
            rule_ids::ADDRESS_LIST,
            INFO,
            format!("Router address list '{list}'"),
            format!(
                "{} currently on '{list}', e.g. {}",
                plural2(entries.len() as i64, "internet address", "internet addresses"),
                entries.iter().take(3).map(|e| e.0.clone()).collect::<Vec<_>>().join(", ")
            ),
        );
        f.device_id = Some(device);
        f.metric = Some(entries.len() as f64);
        let mut sorted = entries.clone();
        sorted.sort_by(|a, b| {
            parse_routeros_duration(b.2.as_deref())
                .unwrap_or(0.0)
                .partial_cmp(&parse_routeros_duration(a.2.as_deref()).unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        f.evidence = sorted
            .into_iter()
            .take(25)
            .map(|(a, c, t)| {
                let mut e = IdsEvidence::at(now);
                e.peer_ip = Some(a.split('/').next().unwrap_or("").to_string());
                e.note = c.or(t.map(|t| format!("expires in {t}")));
                e
            })
            .collect();
        out.push(f);
    }
    out
}

fn is_true(r: &Row, k: &str) -> bool {
    matches!(r.get(k).map(String::as_str), Some("true") | Some("yes"))
}

pub fn router_hardening(device: Uuid, name: &str, tables: &HashMap<String, Vec<Row>>, ignore: &dyn Fn(&str) -> bool, now: Ts) -> Vec<IdsFinding> {
    let mut out = vec![];
    let mut add = |check: &str, sev: i32, title: String, detail: String, note: Option<String>| {
        if ignore(check) {
            return;
        }
        let mut f = IdsFinding::new(format!("hardening|{device}|{check}"), rule_ids::ROUTER_HARDENING, sev, title, detail);
        f.device_id = Some(device);
        let mut e = IdsEvidence::at(now);
        e.note = Some(note.unwrap_or_else(|| check.to_string()));
        f.evidence = vec![e];
        out.push(f);
    };
    if let Some(svcs) = tables.get("/ip/service/print") {
        for s in svcs {
            let Some(n) = s.get("name") else { continue };
            if is_true(s, "disabled") {
                continue;
            }
            let port = s.get("port").cloned();
            let allowed = s.get("address").filter(|a| !a.trim().is_empty());
            let scope = match allowed {
                Some(a) => format!("allowed from {a}"),
                None => "open to every address".into(),
            };
            let label = match n.as_str() {
                "telnet" => "Telnet",
                "ftp" => "FTP",
                "www" => "Web (HTTP)",
                _ => continue,
            };
            let sev = if n == "www" || allowed.is_some() { INFO } else { WARNING };
            add(
                &format!("service-{n}"),
                sev,
                format!("{label} management enabled"),
                format!(
                    "{name} accepts {label} on port {} ({scope}) — it sends the login in clear text; disable it under IP → Services",
                    port.unwrap_or_else(|| "?".into())
                ),
                Some(format!("/ip service {n}: {scope}")),
            );
        }
    }
    let enabled = |p: &str| tables.get(p).is_some_and(|rows| rows.iter().any(|r| is_true(r, "enabled")));
    if enabled("/ip/socks/print") {
        add("socks", WARNING, "SOCKS proxy enabled on the router".into(),
            format!("{name} runs a SOCKS proxy — rarely configured on purpose, and the first thing botnets enable on hijacked MikroTiks; check /ip socks and its users"), None);
    }
    if enabled("/ip/proxy/print") {
        add("web-proxy", INFO, "Web proxy enabled on the router".into(),
            format!("{name} runs the HTTP web proxy — make sure the firewall keeps it off the WAN, hijacked routers use it to relay traffic"), None);
    }
    if enabled("/tool/bandwidth-server/print") {
        add("bandwidth-server", INFO, "Bandwidth-test server enabled".into(),
            format!("{name} answers bandwidth tests — only needed while testing; disable it under Tools → BTest Server"), None);
    }
    if enabled("/ip/upnp/print") {
        add("upnp", INFO, "UPnP enabled".into(), format!("{name} lets any LAN device open port forwards on its own via UPnP"), None);
    }
    if tables.get("/user/print").is_some_and(|u| u.iter().any(|r| r.get("name").map(String::as_str) == Some("admin") && !is_true(r, "disabled"))) {
        add("admin-user", INFO, "Default 'admin' account".into(),
            format!("{name} still has the default 'admin' user — the first name every brute-force attempt tries; create a named admin and disable it"), None);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dns_helpers() {
        assert_eq!(base_domain("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(base_domain("x.y.example.com"), "example.com");
        let p = IdsRuleSet::parse(&IdsRuleSet::default_json()).unwrap();
        assert!(looks_generated("xkqzvbtrpwmnfj", p.params(rule_ids::DGA)));
        assert!(!looks_generated("stackoverflow", p.params(rule_ids::DGA)));
        assert_eq!(split_endpoint("1.2.3.4:80"), (Some("1.2.3.4".into()), Some(80)));
        assert_eq!(split_endpoint("[2001:db8::1]:80"), (Some("2001:db8::1".into()), Some(80)));
    }
}
