//! Turns a connection (protocol, destination port, ASN, resolved hostname) into an application name.
//!
//! All signatures live in `data/app-signatures.json` and are compiled into a single flat list of rules.
//! A rule matches only when *every* condition it declares matches; its score is the sum of the weights
//! of those conditions. The highest scoring rule wins, ties go to the rule declared first.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use arc_swap::ArcSwap;
use dashmap::DashMap;
use once_cell::sync::Lazy;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

const PORT_WEIGHT: i32 = 600;
const GENERIC_PORT_WEIGHT: i32 = 50;
const DOMAIN_WEIGHT: i32 = 500;
const HOST_KEYWORD_WEIGHT: i32 = 400;
const AS_DOMAIN_WEIGHT: i32 = 300;
const AS_NAME_WEIGHT: i32 = 200;
const PROTOCOL_ONLY_WEIGHT: i32 = 20;
const CDN_ORIGIN_PENALTY: i32 = 60;
const BRAND_LABEL_PENALTY: i32 = 120;
const REVERSE_DNS_PENALTY: i32 = 75;
const MAX_FRAGMENT_BONUS: i32 = 40;
const MIN_BRAND_LABEL_LENGTH: usize = 4;
const MAX_CACHE_ENTRIES: usize = 50_000;

pub const EMBEDDED_SIGNATURES: &str = include_str!("../../data/app-signatures.json");

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub app: String,
    pub score: i32,
    pub source: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ExplainResult {
    pub app: String,
    pub source: String,
    pub candidates: Vec<Candidate>,
    /// The winning rule matched on the hostname (domain or keyword), not only on port or ASN.
    pub host_match: bool,
}

#[derive(Debug, Default)]
struct Rule {
    app: String,
    protocols: Vec<String>,
    ports: Vec<i32>,
    ranges: Vec<(i32, i32)>,
    src_ports: Vec<i32>,
    generic: bool,
    as_domains: Vec<String>,
    as_names: Vec<String>,
    domains: Vec<String>,
    host_contains: Vec<String>,
    weight: Option<i32>,
    source: &'static str,
    order: usize,
}

impl Rule {
    fn has_ports(&self) -> bool {
        !self.ports.is_empty() || !self.ranges.is_empty()
    }
    fn has_src_ports(&self) -> bool {
        !self.src_ports.is_empty()
    }
    fn matches_host(&self) -> bool {
        !self.domains.is_empty() || !self.host_contains.is_empty()
    }
    fn has_any_condition(&self) -> bool {
        self.has_ports()
            || self.has_src_ports()
            || !self.protocols.is_empty()
            || !self.as_domains.is_empty()
            || !self.as_names.is_empty()
            || !self.domains.is_empty()
            || !self.host_contains.is_empty()
    }
}

struct Ctx<'a> {
    proto: &'a str,
    port: i32,
    src_port: i32,
    as_domain: Option<String>,
    as_name_upper: Option<String>,
    host: Option<String>,
    origin: Option<String>,
    host_from_ptr: bool,
}

/// Owned cache entry key. Lookups never build one: they hash the borrowed arguments with
/// [`key_hash`] and compare field by field, so a cache hit allocates nothing (like the C# record
/// struct key holding string references).
struct CacheKey {
    proto: String,
    port: i32,
    src_port: i32,
    as_name: Option<String>,
    as_domain: Option<String>,
    host: Option<String>,
    host_from_ptr: bool,
}

impl CacheKey {
    #[allow(clippy::too_many_arguments)]
    fn matches(&self, proto: &str, port: i32, src_port: i32, as_name: Option<&str>, as_domain: Option<&str>, host: Option<&str>, ptr: bool) -> bool {
        self.port == port
            && self.src_port == src_port
            && self.host_from_ptr == ptr
            && self.proto == proto
            && self.as_name.as_deref() == as_name
            && self.as_domain.as_deref() == as_domain
            && self.host.as_deref() == host
    }
}

/// FxHash-style word hasher: much cheaper than SipHash for short keys; DoS resistance is not a
/// concern because a collision only costs a cache miss.
#[derive(Default, Clone, Copy)]
pub struct FxHasher(u64);

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for c in chunks {
            self.add(u64::from_le_bytes(*c));
        }
        if !rest.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(buf));
        }
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.add(v);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// Hasher for maps keyed by an already-mixed u64.
#[derive(Default, Clone, Copy)]
pub struct IdentityHasher(u64);

impl std::hash::Hasher for IdentityHasher {
    fn write(&mut self, _: &[u8]) {
        unreachable!("IdentityHasher only hashes u64 keys")
    }
    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = v;
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn key_hash(proto: &str, port: i32, src_port: i32, as_name: Option<&str>, as_domain: Option<&str>, host: Option<&str>, ptr: bool) -> u64 {
    use std::hash::Hasher;
    let mut h = FxHasher::default();
    h.write(proto.as_bytes());
    h.write_u64(((port as u32 as u64) << 32) | (src_port as u32 as u64) | ((ptr as u64) << 63));
    for (tag, v) in [(1u64, as_name), (2, as_domain), (3, host)] {
        match v {
            Some(v) => {
                h.write_u64(tag << 32 | v.len() as u64);
                h.write(v.as_bytes());
            }
            None => h.write_u64(tag),
        }
    }
    // final avalanche so DashMap's shard bits (high bits) are well distributed
    let x = h.finish();
    (x ^ (x >> 29)).wrapping_mul(0xbf58_476d_1ce4_e5b9) ^ (x >> 32)
}

type CacheMap = DashMap<u64, (CacheKey, Arc<str>, bool), std::hash::BuildHasherDefault<IdentityHasher>>;

#[derive(Default)]
pub struct Classifier {
    rules: Vec<Rule>,
    by_domain_fragment: HashMap<String, Vec<usize>>,
    by_as_domain: HashMap<String, Vec<usize>>,
    by_port: HashMap<i32, Vec<usize>>,
    by_src_port: HashMap<i32, Vec<usize>>,
    port_range_rules: Vec<usize>,
    as_name_rules: Vec<usize>,
    unindexed_rules: Vec<usize>,
    portless_protocols: HashMap<String, String>,
    cdn_suffixes: Vec<String>,
    /// Application → content category key (appCategories)
    app_categories: HashMap<String, String>,
    cache: CacheMap,
    cache_size: AtomicUsize,
    as_name_matches: DashMap<String, Arc<[usize]>>,
    as_name_cache_size: AtomicUsize,
}

static GLOBAL: Lazy<ArcSwap<Classifier>> =
    Lazy::new(|| ArcSwap::from_pointee(Classifier::from_json(EMBEDDED_SIGNATURES).unwrap_or_default()));

/// The process-wide classifier (loaded from the embedded signature file unless replaced).
pub fn global() -> Arc<Classifier> {
    GLOBAL.load_full()
}

pub fn set_global(c: Classifier) {
    GLOBAL.store(Arc::new(c));
}

/// Shorthand for `global().classify(...)`.
pub fn classify(
    protocol: &str,
    port: Option<i32>,
    as_name: Option<&str>,
    as_domain: Option<&str>,
    hostname: Option<&str>,
    host_from_ptr: bool,
    source_port: Option<i32>,
) -> String {
    GLOBAL.load().classify(protocol, port, as_name, as_domain, hostname, host_from_ptr, source_port)
}

/// Shorthand for `global().classify_named(...)`.
#[allow(clippy::too_many_arguments)]
pub fn classify_named(
    protocol: &str,
    port: Option<i32>,
    as_name: Option<&str>,
    as_domain: Option<&str>,
    hostname: Option<&str>,
    cname_target: Option<&str>,
    host_from_ptr: bool,
    source_port: Option<i32>,
) -> String {
    GLOBAL.load().classify_named(protocol, port, as_name, as_domain, hostname, cname_target, host_from_ptr, source_port)
}

pub fn classify_port(protocol: &str, port: Option<i32>) -> String {
    classify(protocol, port, None, None, None, false, None)
}

fn upper_if_needed(v: &str) -> String {
    if v.chars().any(|c| c.is_lowercase()) { v.to_uppercase() } else { v.to_string() }
}
fn lower_if_needed(v: &str) -> String {
    if v.chars().any(|c| c.is_uppercase()) { v.to_lowercase() } else { v.to_string() }
}

fn str_array(e: &Value, name: &str, upper: bool) -> Vec<String> {
    match e.get(name) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str())
            .map(|s| if upper { s.to_uppercase() } else { s.to_lowercase() })
            .collect(),
        _ => vec![],
    }
}

fn int_array(e: &Value, name: &str) -> Vec<i32> {
    match e.get(name) {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_i64()).map(|x| x as i32).collect(),
        _ => vec![],
    }
}

fn parse_rule(e: &Value, source: &'static str) -> Rule {
    Rule {
        app: e.get("app").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        protocols: str_array(e, "protocols", true),
        ports: int_array(e, "ports"),
        ranges: match e.get("ranges") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|r| {
                    let r = r.as_array()?;
                    Some((r.first()?.as_i64()? as i32, r.get(1)?.as_i64()? as i32))
                })
                .collect(),
            _ => vec![],
        },
        src_ports: int_array(e, "srcPorts"),
        generic: e.get("generic").and_then(|v| v.as_bool()).unwrap_or(false),
        as_domains: str_array(e, "asDomains", false),
        as_names: str_array(e, "asNameContains", true),
        domains: str_array(e, "domains", false),
        host_contains: str_array(e, "hostContains", false),
        weight: e.get("weight").and_then(|v| v.as_i64()).map(|v| v as i32),
        source,
        order: 0,
    }
}

#[derive(Default)]
struct Best {
    rule: Option<usize>,
    score: i32,
}

impl Classifier {
    pub fn from_json(json: &str) -> anyhow::Result<Classifier> {
        let root: Value = serde_json::from_str(json)?;
        let mut rules: Vec<Rule> = Vec::new();
        let add = |rules: &mut Vec<Rule>, mut r: Rule| {
            if !r.has_any_condition() {
                return;
            }
            r.order = rules.len();
            rules.push(r);
        };

        if let Some(Value::Array(a)) = root.get("rules") {
            for r in a {
                add(&mut rules, parse_rule(r, "rules"));
            }
        }
        if let Some(Value::Array(a)) = root.get("portRules").and_then(|p| p.get("rules")) {
            for r in a {
                add(&mut rules, parse_rule(r, "portRules"));
            }
        }
        if let Some(Value::Object(o)) = root.get("domainPatterns") {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                let domains = v
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.to_lowercase()).collect())
                    .unwrap_or_default();
                add(&mut rules, Rule { app: k.clone(), domains, source: "domainPatterns", ..Default::default() });
            }
        }
        if let Some(Value::Object(o)) = root.get("asDomains") {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                add(
                    &mut rules,
                    Rule {
                        app: v.as_str().unwrap_or_default().to_string(),
                        as_domains: vec![k.to_lowercase()],
                        source: "asDomains",
                        ..Default::default()
                    },
                );
            }
        }
        if let Some(Value::Object(o)) = root.get("asNameKeywords") {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                add(
                    &mut rules,
                    Rule {
                        app: v.as_str().unwrap_or_default().to_string(),
                        as_names: vec![k.to_uppercase()],
                        source: "asNameKeywords",
                        ..Default::default()
                    },
                );
            }
        }
        let mut portless = HashMap::new();
        if let Some(Value::Object(o)) = root.get("portlessProtocols").and_then(|p| p.get("map")) {
            for (k, v) in o {
                if k.starts_with('_') {
                    continue;
                }
                portless.insert(k.to_uppercase(), v.as_str().unwrap_or_default().to_string());
            }
        }
        let cdn_suffixes = match root.get("cdnSuffixes").and_then(|c| c.get("suffixes")) {
            Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str()).map(|s| s.to_lowercase()).collect(),
            _ => vec![],
        };

        let mut app_categories = HashMap::new();
        if let Some(Value::Object(o)) = root.get("appCategories") {
            for (category, apps) in o {
                for app in apps.as_array().into_iter().flatten().filter_map(|a| a.as_str()) {
                    app_categories.insert(app.to_string(), category.clone());
                }
            }
        }

        let mut c = Classifier { portless_protocols: portless, cdn_suffixes, app_categories, ..Default::default() };
        c.build_index(rules);
        tracing::info!(
            "[ApplicationClassifier] Compiled {} rules ({} explicit), {} portless protocols, {} CDN suffixes",
            c.rules.len(),
            c.rules.iter().filter(|r| r.source == "rules").count(),
            c.portless_protocols.len(),
            c.cdn_suffixes.len()
        );
        Ok(c)
    }

    fn build_index(&mut self, rules: Vec<Rule>) {
        fn push<K: std::hash::Hash + Eq>(m: &mut HashMap<K, Vec<usize>>, k: K, i: usize) {
            m.entry(k).or_default().push(i);
        }
        for (i, rule) in rules.iter().enumerate() {
            let indexable = !rule.domains.is_empty() && rule.domains.iter().all(|d| !d.is_empty() && !d.starts_with('*'));
            if indexable {
                for f in &rule.domains {
                    push(&mut self.by_domain_fragment, f.clone(), i);
                }
            } else if !rule.as_domains.is_empty() {
                for d in &rule.as_domains {
                    push(&mut self.by_as_domain, d.clone(), i);
                }
            } else if !rule.ranges.is_empty() {
                self.port_range_rules.push(i);
            } else if !rule.ports.is_empty() {
                for p in &rule.ports {
                    push(&mut self.by_port, *p, i);
                }
            } else if !rule.src_ports.is_empty() {
                for p in &rule.src_ports {
                    push(&mut self.by_src_port, *p, i);
                }
            } else if !rule.as_names.is_empty() {
                self.as_name_rules.push(i);
            } else {
                self.unindexed_rules.push(i);
            }
        }
        self.rules = rules;
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// The content category key of an application, as listed in appCategories.
    pub fn category_of_app(&self, app: &str) -> Option<&str> {
        self.app_categories.get(app).map(String::as_str)
    }

    /// The application a looked-up domain belongs to and its content category, from the hostname signatures
    /// alone (as an HTTPS connection to it). None when no hostname signature knows the domain. Bypasses the
    /// classification cache, so names sent to the API can't evict the entries the pollers rely on.
    pub fn categorize_domain(&self, domain: &str) -> Option<(String, String)> {
        let ctx = self.build_ctx("TCP", 443, 0, None, None, Some(domain), false);
        let rule = &self.rules[self.select_best(&ctx, None).rule?];
        if !rule.matches_host() {
            return None;
        }
        let category = self.category_of_app(&rule.app)?.to_string();
        Some((rule.app.clone(), category))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn classify(
        &self,
        protocol: &str,
        port: Option<i32>,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&str>,
        host_from_ptr: bool,
        source_port: Option<i32>,
    ) -> String {
        self.classify_cached(protocol, port, as_name, as_domain, hostname, host_from_ptr, source_port).0
    }

    /// Classifies a connection whose `hostname` (the name the client looked up) is a CNAME alias of
    /// `cname_target` (the name the address record belongs to, often a CDN). The name the client
    /// asked for identifies the service, the target only the hoster, so a hostname signature for
    /// `hostname` wins; without one the target is classified exactly as before.
    #[allow(clippy::too_many_arguments)]
    pub fn classify_named(
        &self,
        protocol: &str,
        port: Option<i32>,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&str>,
        cname_target: Option<&str>,
        host_from_ptr: bool,
        source_port: Option<i32>,
    ) -> String {
        if let (Some(h), Some(t)) = (hostname, cname_target)
            && h != t
        {
            let (app, host_match) = self.classify_cached(protocol, port, as_name, as_domain, Some(h), false, source_port);
            if host_match {
                return app;
            }
            return self.classify(protocol, port, as_name, as_domain, Some(t), host_from_ptr, source_port);
        }
        self.classify(protocol, port, as_name, as_domain, hostname.or(cname_target), host_from_ptr, source_port)
    }

    /// The app, and whether the winning rule matched on the hostname.
    #[allow(clippy::too_many_arguments)]
    fn classify_cached(
        &self,
        protocol: &str,
        port: Option<i32>,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&str>,
        host_from_ptr: bool,
        source_port: Option<i32>,
    ) -> (String, bool) {
        let proto: std::borrow::Cow<str> =
            if protocol.bytes().any(|c| c.is_ascii_lowercase()) || !protocol.is_ascii() { upper_if_needed(protocol).into() } else { protocol.into() };
        let p = port.filter(|p| *p > 0).unwrap_or(0);
        let sp = source_port.filter(|p| *p > 0).unwrap_or(0);
        let hash = key_hash(&proto, p, sp, as_name, as_domain, hostname, host_from_ptr);
        if let Some(hit) = self.cache.get(&hash) {
            let (k, app, host_match) = hit.value();
            if k.matches(&proto, p, sp, as_name, as_domain, hostname, host_from_ptr) {
                return (app.to_string(), *host_match);
            }
        }
        let proto = proto.into_owned();
        let key = CacheKey {
            proto: proto.clone(),
            port: p,
            src_port: sp,
            as_name: as_name.map(str::to_string),
            as_domain: as_domain.map(str::to_string),
            host: hostname.map(str::to_string),
            host_from_ptr,
        };
        let (app, host_match) = if is_diagnostic(&proto) {
            (self.fallback(&proto, 0), false)
        } else {
            let ctx = self.build_ctx(&proto, p, sp, as_name, as_domain, hostname, host_from_ptr);
            match self.select_best(&ctx, None).rule {
                Some(i) => (self.rules[i].app.clone(), self.rules[i].matches_host()),
                None => (self.fallback(&proto, p), false),
            }
        };
        if self.cache_size.load(Ordering::Relaxed) >= MAX_CACHE_ENTRIES {
            self.cache.clear();
            self.cache_size.store(0, Ordering::Relaxed);
        }
        if self.cache.insert(hash, (key, Arc::from(app.as_str()), host_match)).is_none() {
            self.cache_size.fetch_add(1, Ordering::Relaxed);
        }
        (app, host_match)
    }

    /// [`Self::explain`] with the same choice between hostname and CNAME target as
    /// [`Self::classify_named`]. Also returns the name the result is based on.
    #[allow(clippy::too_many_arguments)]
    pub fn explain_named<'a>(
        &self,
        protocol: &str,
        port: Option<i32>,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&'a str>,
        cname_target: Option<&'a str>,
        max_candidates: usize,
        host_from_ptr: bool,
        source_port: Option<i32>,
    ) -> (ExplainResult, Option<&'a str>) {
        if let (Some(h), Some(t)) = (hostname, cname_target)
            && h != t
        {
            let r = self.explain(protocol, port, as_name, as_domain, Some(h), max_candidates, false, source_port);
            if r.host_match {
                return (r, Some(h));
            }
            return (self.explain(protocol, port, as_name, as_domain, Some(t), max_candidates, host_from_ptr, source_port), Some(t));
        }
        let name = hostname.or(cname_target);
        (self.explain(protocol, port, as_name, as_domain, name, max_candidates, host_from_ptr, source_port), name)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn explain(
        &self,
        protocol: &str,
        port: Option<i32>,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&str>,
        max_candidates: usize,
        host_from_ptr: bool,
        source_port: Option<i32>,
    ) -> ExplainResult {
        let proto = upper_if_needed(protocol);
        let p = port.filter(|p| *p > 0).unwrap_or(0);
        let sp = source_port.filter(|p| *p > 0).unwrap_or(0);
        if is_diagnostic(&proto) {
            return ExplainResult { app: self.fallback(&proto, 0), source: "diagnostic".into(), candidates: vec![], host_match: false };
        }
        let ctx = self.build_ctx(&proto, p, sp, as_name, as_domain, hostname, host_from_ptr);
        let mut candidates = Vec::new();
        let best = self.select_best(&ctx, Some(&mut candidates));
        // Stable sort, like LINQ OrderByDescending
        candidates.sort_by_key(|a| std::cmp::Reverse(a.score));
        candidates.truncate(max_candidates.max(1));
        match best.rule {
            None => ExplainResult { app: self.fallback(&proto, p), source: "fallback".into(), candidates, host_match: false },
            Some(i) => ExplainResult {
                app: self.rules[i].app.clone(),
                source: self.rules[i].source.to_string(),
                candidates,
                host_match: self.rules[i].matches_host(),
            },
        }
    }

    /// Classify using the port/protocol alone. None when no port rule matches.
    pub fn classify_by_port(&self, proto: &str, port: i32) -> Option<String> {
        let proto = upper_if_needed(proto);
        let ctx = Ctx {
            proto: &proto,
            port,
            src_port: 0,
            as_domain: None,
            as_name_upper: None,
            host: None,
            origin: None,
            host_from_ptr: false,
        };
        self.select_best(&ctx, None).rule.map(|i| self.rules[i].app.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_ctx<'a>(
        &self,
        proto: &'a str,
        port: i32,
        src_port: i32,
        as_name: Option<&str>,
        as_domain: Option<&str>,
        hostname: Option<&str>,
        host_from_ptr: bool,
    ) -> Ctx<'a> {
        let host = hostname
            .filter(|h| !h.trim().is_empty())
            .map(|h| lower_if_needed(h.trim().trim_end_matches('.')));
        let origin = host.as_deref().and_then(|h| self.extract_cdn_origin(h));
        Ctx {
            proto,
            port,
            src_port,
            as_domain: as_domain.filter(|d| !d.trim().is_empty()).map(|d| lower_if_needed(d.trim())),
            as_name_upper: as_name.filter(|n| !n.trim().is_empty()).map(upper_if_needed),
            host,
            origin,
            host_from_ptr,
        }
    }

    fn select_best(&self, ctx: &Ctx, mut collect: Option<&mut Vec<Candidate>>) -> Best {
        let mut best = Best::default();
        for &i in &self.unindexed_rules {
            self.score(i, ctx, &mut best, collect.as_deref_mut());
        }
        for &i in &self.port_range_rules {
            self.score(i, ctx, &mut best, collect.as_deref_mut());
        }
        if ctx.port > 0
            && let Some(list) = self.by_port.get(&ctx.port)
        {
            for &i in list {
                self.score(i, ctx, &mut best, collect.as_deref_mut());
            }
        }
        if ctx.src_port > 0
            && let Some(list) = self.by_src_port.get(&ctx.src_port)
        {
            for &i in list {
                self.score(i, ctx, &mut best, collect.as_deref_mut());
            }
        }
        if let Some(d) = &ctx.as_domain
            && let Some(list) = self.by_as_domain.get(d)
        {
            for &i in list {
                self.score(i, ctx, &mut best, collect.as_deref_mut());
            }
        }
        if let Some(name) = &ctx.as_name_upper
            && !self.as_name_rules.is_empty()
        {
            let matches: Arc<[usize]> = match self.as_name_matches.get(name) {
                Some(m) => m.value().clone(),
                None => {
                    let m: Arc<[usize]> = self
                        .as_name_rules
                        .iter()
                        .copied()
                        .filter(|&i| self.rules[i].as_names.iter().any(|n| name.contains(n.as_str())))
                        .collect();
                    if self.as_name_cache_size.load(Ordering::Relaxed) >= MAX_CACHE_ENTRIES {
                        self.as_name_matches.clear();
                        self.as_name_cache_size.store(0, Ordering::Relaxed);
                    }
                    if self.as_name_matches.insert(name.clone(), m.clone()).is_none() {
                        self.as_name_cache_size.fetch_add(1, Ordering::Relaxed);
                    }
                    m
                }
            };
            for &i in matches.iter() {
                self.score(i, ctx, &mut best, collect.as_deref_mut());
            }
        }
        if let Some(host) = &ctx.host {
            let mut scored: Vec<usize> = Vec::with_capacity(4);
            self.evaluate_domain_rules(host, &mut scored, ctx, &mut best, collect.as_deref_mut());
            if let Some(origin) = &ctx.origin {
                self.evaluate_domain_rules(origin, &mut scored, ctx, &mut best, collect);
            }
        }
        best
    }

    fn evaluate_domain_rules(
        &self,
        hostname: &str,
        scored: &mut Vec<usize>,
        ctx: &Ctx,
        best: &mut Best,
        mut collect: Option<&mut Vec<Candidate>>,
    ) {
        let mut start = 0usize;
        loop {
            if let Some(list) = self.by_domain_fragment.get(&hostname[start..]) {
                for &i in list {
                    if scored.contains(&i) {
                        continue;
                    }
                    scored.push(i);
                    self.score(i, ctx, best, collect.as_deref_mut());
                }
            }
            match hostname[start..].find('.') {
                Some(d) => start += d + 1,
                None => break,
            }
        }
    }

    fn score(&self, i: usize, ctx: &Ctx, best: &mut Best, collect: Option<&mut Vec<Candidate>>) {
        let rule = &self.rules[i];
        let mut evidence = if collect.is_some() { Some(Vec::with_capacity(4)) } else { None };
        let Some(score) = try_score(rule, ctx, evidence.as_mut()) else { return };
        if let Some(c) = collect {
            c.push(Candidate {
                app: rule.app.clone(),
                score,
                source: rule.source.to_string(),
                evidence: evidence.unwrap_or_default(),
            });
        }
        let better = match best.rule {
            None => true,
            Some(b) => score > best.score || (score == best.score && rule.order < self.rules[b].order),
        };
        if better {
            best.rule = Some(i);
            best.score = score;
        }
    }

    fn extract_cdn_origin(&self, hostname: &str) -> Option<String> {
        for s in &self.cdn_suffixes {
            if hostname.len() > s.len() && hostname.ends_with(s.as_str()) {
                return Some(hostname[..hostname.len() - s.len()].to_string());
            }
        }
        None
    }

    fn fallback(&self, proto: &str, port: i32) -> String {
        if port <= 0 {
            return self.portless_protocols.get(&proto.to_uppercase()).cloned().unwrap_or_else(|| proto.to_string());
        }
        format!("{proto}/{port}")
    }
}

/// Pings and the like, by the protocol's name in upper case.
pub(crate) fn is_diagnostic(proto: &str) -> bool {
    matches!(proto, "ICMP" | "ICMPV6" | "IPV6-ICMP")
}

fn try_score(rule: &Rule, ctx: &Ctx, mut evidence: Option<&mut Vec<String>>) -> Option<i32> {
    let mut score = 0;
    if !rule.protocols.is_empty() && !rule.protocols.iter().any(|p| p == ctx.proto) {
        return None;
    }
    if rule.has_ports() {
        if ctx.port <= 0 || !matches_port(rule, ctx.port) {
            return None;
        }
        score += if rule.generic { GENERIC_PORT_WEIGHT } else { PORT_WEIGHT };
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("port {}/{}", ctx.proto, ctx.port));
        }
    } else if rule.has_src_ports() {
        if ctx.src_port <= 0 || !rule.src_ports.contains(&ctx.src_port) {
            return None;
        }
        score += if rule.generic { GENERIC_PORT_WEIGHT } else { PORT_WEIGHT };
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("srcPort {}/{}", ctx.proto, ctx.src_port));
        }
    } else if !rule.protocols.is_empty() {
        score += PROTOCOL_ONLY_WEIGHT;
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("protocol {}", ctx.proto));
        }
    }

    if !rule.as_domains.is_empty() {
        let d = ctx.as_domain.as_ref()?;
        if !rule.as_domains.iter().any(|x| x == d) {
            return None;
        }
        score += AS_DOMAIN_WEIGHT;
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("asDomain {d}"));
        }
    }

    if !rule.as_names.is_empty() {
        let name = ctx.as_name_upper.as_ref()?;
        let hit = rule.as_names.iter().find(|n| name.contains(n.as_str()))?;
        score += AS_NAME_WEIGHT;
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("asName ~ {hit}"));
        }
    }

    if !rule.host_contains.is_empty() {
        let host = ctx.host.as_ref()?;
        let hit = rule.host_contains.iter().find(|k| {
            host.contains(k.as_str()) || ctx.origin.as_ref().is_some_and(|o| o.contains(k.as_str()))
        })?;
        score += HOST_KEYWORD_WEIGHT + (hit.len() as i32).min(MAX_FRAGMENT_BONUS);
        if ctx.host_from_ptr {
            score -= REVERSE_DNS_PENALTY;
        }
        if let Some(e) = evidence.as_deref_mut() {
            e.push(format!("host ~ {hit}{}", if ctx.host_from_ptr { " (PTR)" } else { "" }));
        }
    }

    if !rule.domains.is_empty() {
        let (ds, frag) = try_score_domains(&rule.domains, ctx)?;
        score += ds;
        if let Some(e) = evidence {
            e.push(format!("domain {frag}{}", if ctx.host_from_ptr { " (PTR)" } else { "" }));
        }
    }

    if let Some(w) = rule.weight {
        score = w;
    }
    Some(score)
}

fn matches_port(rule: &Rule, port: i32) -> bool {
    rule.ports.contains(&port) || rule.ranges.iter().any(|(f, t)| port >= *f && port <= *t)
}

fn try_score_domains<'r>(fragments: &'r [String], ctx: &Ctx) -> Option<(i32, &'r str)> {
    let host = ctx.host.as_ref()?;
    let mut score = -1;
    let mut fragment = "";
    for f in fragments {
        let bonus = (f.len() as i32).min(MAX_FRAGMENT_BONUS);
        let candidate = if matches_domain(host, f) {
            DOMAIN_WEIGHT + bonus
        } else if ctx.origin.as_ref().is_some_and(|o| matches_domain(o, f)) {
            DOMAIN_WEIGHT + bonus - CDN_ORIGIN_PENALTY
        } else if let Some(bl) = ctx.origin.as_ref().and_then(|o| matches_brand_label(o, f)) {
            DOMAIN_WEIGHT + (bl as i32).min(MAX_FRAGMENT_BONUS) - BRAND_LABEL_PENALTY
        } else {
            continue;
        };
        if candidate > score {
            score = candidate;
            fragment = f;
        }
    }
    if score >= 0 && ctx.host_from_ptr {
        score -= REVERSE_DNS_PENALTY;
    }
    if score >= 0 { Some((score, fragment)) } else { None }
}

pub fn matches_domain(hostname: &str, pattern: &str) -> bool {
    if let Some(rest) = pattern.strip_prefix('*') {
        return hostname.contains(rest);
    }
    if hostname.len() == pattern.len() {
        return hostname == pattern;
    }
    hostname.len() > pattern.len()
        && hostname.as_bytes()[hostname.len() - pattern.len() - 1] == b'.'
        && hostname.ends_with(pattern)
}

fn matches_brand_label(origin: &str, pattern: &str) -> Option<usize> {
    if pattern.is_empty() || pattern.starts_with('*') {
        return None;
    }
    let dot = pattern.rfind('.')?;
    if dot == 0 {
        return None;
    }
    let brand = &pattern[..dot];
    if brand.len() < MIN_BRAND_LABEL_LENGTH {
        return None;
    }
    let m = origin == brand
        || (origin.len() > brand.len()
            && origin.as_bytes()[origin.len() - brand.len() - 1] == b'.'
            && origin.ends_with(brand));
    if m { Some(brand.len()) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c() -> Arc<Classifier> {
        global()
    }

    #[test]
    fn apple_push() {
        let r = c().classify("TCP", Some(5223), Some("APPLE-ENGINEERING"), Some("apple.com"), None, false, None);
        assert_eq!(r, "Apple Push Notifications");
    }

    #[test]
    fn spotify_cdn() {
        let r = c().classify(
            "TCP",
            Some(443),
            Some("AKAMAI-AS"),
            Some("akamai.com"),
            Some("audio-ak-spotify-com.akamaized.net"),
            false,
            None,
        );
        assert_eq!(r, "Spotify");
    }

    #[test]
    fn fallback_port() {
        assert_eq!(c().classify("tcp", Some(54321), None, None, None, false, None), "TCP/54321");
        assert_eq!(c().classify("ICMP", Some(0), Some("GOOGLE"), None, None, false, None), "ICMP");
    }

    #[test]
    fn ssh() {
        assert_eq!(classify_port("TCP", Some(22)), "SSH");
    }

    #[test]
    fn domain_match() {
        assert!(matches_domain("foo.t.co", "t.co"));
        assert!(!matches_domain("reddit.co", "t.co"));
        assert!(matches_domain("speedtest.wol.example.de", "*speedtest."));
    }
}

#[cfg(test)]
#[path = "classifier_tests.rs"]
mod signature_tests;
