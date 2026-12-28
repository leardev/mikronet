//! IDS rules file: lists, detector params, templates, flow conditions, connection rules, merge
//! and the reloading rule store (IdsRuleSet, IdsRuleConditions, IdsRuleTemplate, ConnectionRules,
//! IdsRuleStore).

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use arc_swap::ArcSwap;
use chrono::Utc;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Map, Value};

use super::models::*;
use super::services::PublicServices;
use super::threat_intel::ThreatLookup;
use crate::models::Ts;
use crate::polling::dto::ActiveConnectionDto;
use crate::services::net::{is_public_ip_str, normalize_ip};

pub const EMBEDDED_RULES: &str = include_str!("../../data/ids-rules.json");

#[derive(Debug, Clone)]
pub struct RuleError(pub String);

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type R<T> = Result<T, RuleError>;

fn err<T>(m: impl Into<String>) -> R<T> {
    Err(RuleError(m.into()))
}

/// "0.##"
pub fn fmt_2(v: f64) -> String {
    let s = format!("{:.2}", (v * 100.0).round() / 100.0);
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" { "0".into() } else { s }
}

fn num_str(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

/// Strips // and /* */ comments and trailing commas (JsonCommentHandling.Skip + AllowTrailingCommas).
pub fn strip_jsonc(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '/' {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && i + 1 < b.len() && b[i + 1] == '*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if c == ',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_whitespace() {
                j += 1;
            }
            if j < b.len() && (b[j] == '}' || b[j] == ']') {
                i += 1;
            } else {
                out.push(c);
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn as_str<'a>(v: Option<&'a Value>, path: &str) -> R<Option<&'a str>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => err(format!("{path}: must be a string")),
    }
}

fn as_bool(v: Option<&Value>, path: &str) -> R<Option<bool>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        _ => err(format!("{path}: must be true or false")),
    }
}

// ---------------------------------------------------------------- lists

#[derive(Default, Debug)]
pub struct RuleLists {
    values: HashMap<String, Vec<String>>,
    maps: HashMap<String, HashMap<String, String>>,
}

static LIST_NAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_-]*$").unwrap());

fn scalar(v: &Value, path: &str) -> R<String> {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(num_str(n.as_f64().unwrap_or(0.0))),
        _ => err(format!("{path}: expected a string or a number")),
    }
}

impl RuleLists {
    fn parse(lists: Option<&Map<String, Value>>) -> R<Self> {
        let mut r = RuleLists::default();
        let Some(lists) = lists else { return Ok(r) };
        for (name, node) in lists {
            if name.starts_with('_') {
                continue;
            }
            let path = format!("lists.{name}");
            if !LIST_NAME_RE.is_match(name) {
                return err(format!("{path}: list names use letters, digits, '-' and '_'"));
            }
            match node {
                Value::Array(a) => {
                    let items = a.iter().enumerate().map(|(i, x)| scalar(x, &format!("{path}[{i}]"))).collect::<R<Vec<_>>>()?;
                    r.values.insert(name.clone(), items);
                }
                Value::Object(m) => {
                    let mut dict = HashMap::new();
                    let mut keys = vec![];
                    for (k, v) in m {
                        dict.insert(k.to_lowercase(), scalar(v, &format!("{path}.{k}"))?);
                        keys.push(k.clone());
                    }
                    r.maps.insert(name.clone(), dict);
                    r.values.insert(name.clone(), keys);
                }
                _ => return err(format!("{path}: a list is an array or an object")),
            }
        }
        Ok(r)
    }

    pub fn map_lookup(&self, name: &str, key: &str) -> Option<String> {
        self.maps.get(name)?.get(&key.to_lowercase()).cloned()
    }

    pub fn has_map(&self, name: &str) -> bool {
        self.maps.contains_key(name)
    }

    pub fn resolve(&self, node: Option<&Value>, path: &str) -> R<Vec<String>> {
        match node {
            Some(Value::Array(a)) => {
                let mut out = vec![];
                for (i, n) in a.iter().enumerate() {
                    out.extend(self.resolve(Some(n), &format!("{path}[{i}]"))?);
                }
                Ok(out)
            }
            Some(Value::String(s)) if s.starts_with('@') => match self.values.get(&s[1..]) {
                Some(l) => Ok(l.clone()),
                None => {
                    let mut known: Vec<String> = self.values.keys().map(|k| format!("@{k}")).collect();
                    known.sort();
                    err(format!("{path}: unknown list '{s}' (known: {})", known.join(", ")))
                }
            },
            Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => Ok(vec![scalar(v, path)?]),
            _ => err(format!("{path}: expected a value, an array or an \"@list\" reference")),
        }
    }
}

// ---------------------------------------------------------------- quantities, severities

static QUANTITY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?P<n>[0-9]+(?:\.[0-9]+)?)\s*(?P<u>[A-Za-z]*)\s*$").unwrap());

pub fn parse_quantity(node: Option<&Value>, path: &str) -> R<f64> {
    match node {
        Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or(0.0)),
        Some(Value::String(s)) => {
            if let Some(m) = QUANTITY_RE.captures(s) {
                let n: f64 = m["n"].parse().unwrap_or(0.0);
                let f = match m["u"].to_lowercase().as_str() {
                    "" | "b" | "s" => Some(1.0),
                    "k" | "kb" => Some(1024.0),
                    "mb" => Some(1024.0 * 1024.0),
                    "gb" => Some(1024.0f64.powi(3)),
                    "tb" => Some(1024.0f64.powi(4)),
                    "m" | "min" => Some(60.0),
                    "h" => Some(3600.0),
                    "d" => Some(86400.0),
                    _ => None,
                };
                if let Some(f) = f {
                    return Ok(n * f);
                }
            }
            err(format!("{path}: expected a number, optionally with a unit (B, KB, MB, GB, TB, s, m, h, d)"))
        }
        _ => err(format!("{path}: expected a number, optionally with a unit (B, KB, MB, GB, TB, s, m, h, d)")),
    }
}

/// None = "intel" (severity from the worst matching feed)
#[derive(Debug, Clone, Copy)]
pub struct RuleSeverity(pub Option<i32>);

impl RuleSeverity {
    pub fn parse(text: &str, path: &str, allow_intel: bool) -> R<Self> {
        match text.to_lowercase().as_str() {
            "info" => Ok(RuleSeverity(Some(INFO))),
            "warning" => Ok(RuleSeverity(Some(WARNING))),
            "critical" => Ok(RuleSeverity(Some(CRITICAL))),
            "intel" if allow_intel => Ok(RuleSeverity(None)),
            _ => err(format!("{path}: expected info, warning, critical{}", if allow_intel { " or intel" } else { "" })),
        }
    }
    pub fn parse_fixed(node: Option<&Value>, path: &str) -> R<i32> {
        let Some(s) = as_str(node, path)? else { return err(format!("{path}: required")) };
        Ok(Self::parse(s, path, false)?.0.unwrap())
    }
}

// ---------------------------------------------------------------- detector params

#[derive(Default, Debug, Clone)]
pub struct RuleParams {
    numbers: HashMap<String, f64>,
    strings: HashMap<String, Vec<String>>,
    sets: HashMap<String, HashSet<String>>,
}

impl RuleParams {
    pub fn number(&self, n: &str, fallback: f64) -> f64 {
        self.numbers.get(n).copied().unwrap_or(fallback)
    }
    pub fn int(&self, n: &str, fallback: i64) -> i64 {
        self.numbers.get(n).map(|v| v.round_ties_even() as i64).unwrap_or(fallback)
    }
    pub fn minutes(&self, n: &str, fallback: f64) -> chrono::Duration {
        chrono::Duration::milliseconds((self.number(n, fallback) * 60_000.0) as i64)
    }
    pub fn strings(&self, n: &str) -> &[String] {
        self.strings.get(n).map(Vec::as_slice).unwrap_or(&[])
    }
    /// Case-insensitive membership
    pub fn set_contains(&self, n: &str, v: &str) -> bool {
        self.sets.get(n).is_some_and(|s| s.contains(&v.to_lowercase()))
    }
}

fn param_schema(rule: &str) -> Option<&'static [(&'static str, bool)]> {
    // (name, is_number)
    Some(match rule {
        rule_ids::DNS_THREAT => &[("ignoreSuffixes", false)],
        rule_ids::DNS_TUNNEL => &[("windowMinutes", true), ("uniqueNames", true), ("avgLength", true), ("minLabelLength", true), ("allowlist", false)],
        rule_ids::DGA => &[("windowMinutes", true), ("domains", true), ("minLabelLength", true), ("minEntropy", true), ("maxVowelRatio", true), ("minDigitRatio", true)],
        rule_ids::LOGIN_FAILURE => &[("windowMinutes", true), ("warningCount", true), ("criticalCount", true)],
        rule_ids::ROUTER_LOGIN => &[("ignoreServiceAccountVia", false)],
        rule_ids::CONFIG_CHANGE => &[("sensitiveAreas", false)],
        rule_ids::FIREWALL_LOG => &[("windowMinutes", true), ("scanPorts", true)],
        rule_ids::ADDRESS_LIST => &[("patterns", false)],
        rule_ids::ARP_CONFLICT => &[("memoryMinutes", true)],
        rule_ids::ARP_MULTI_IP => &[("threshold", true)],
        rule_ids::ROUTER_HARDENING => &[("ignoreChecks", false)],
        _ => return None,
    })
}

/// Built-in rules that were removed: dns-category needed the Cloudflare integration, which is gone.
const RETIRED_RULES: &[&str] = &["dns-category"];

const DETECTORS: &[&str] = &[
    rule_ids::DNS_THREAT,
    rule_ids::DNS_TUNNEL,
    rule_ids::DGA,
    rule_ids::LOGIN_FAILURE,
    rule_ids::ROUTER_LOGIN,
    rule_ids::CONFIG_CHANGE,
    rule_ids::FIREWALL_LOG,
    rule_ids::ADDRESS_LIST,
    rule_ids::ARP_CONFLICT,
    rule_ids::ARP_MULTI_IP,
    rule_ids::ROUTER_HARDENING,
];

impl RuleParams {
    fn parse(rule: &str, obj: Option<&Map<String, Value>>, path: &str, lists: &RuleLists) -> R<Self> {
        let Some(schema) = param_schema(rule) else {
            return err(format!("{path}: there is no built-in detector '{rule}' (known: {})", DETECTORS.join(", ")));
        };
        let mut r = RuleParams::default();
        let Some(obj) = obj else { return Ok(r) };
        for (name, node) in obj {
            if name.starts_with('_') {
                continue;
            }
            let p = format!("{path}.params.{name}");
            let Some((_, is_num)) = schema.iter().find(|(n, _)| n == name) else {
                return err(format!("{p}: unknown parameter (known: {})", schema.iter().map(|s| s.0).collect::<Vec<_>>().join(", ")));
            };
            if *is_num {
                let v = parse_quantity(Some(node), &p)?;
                if v < 0.0 {
                    return err(format!("{p}: must not be negative"));
                }
                r.numbers.insert(name.clone(), v);
            } else {
                let vals = lists.resolve(Some(node), &p)?;
                r.sets.insert(name.clone(), vals.iter().map(|s| s.to_lowercase()).collect());
                r.strings.insert(name.clone(), vals);
            }
        }
        Ok(r)
    }
}

// ---------------------------------------------------------------- templates

#[derive(Debug, Clone)]
pub enum TVal {
    Null,
    Str(String),
    Num(f64),
    List(Vec<String>),
}

#[derive(Debug, Clone)]
enum Part {
    Lit(String),
    Ph { name: String, format: Option<String>, arg: Option<String>, arg2: Option<String> },
}

#[derive(Debug, Clone)]
pub struct Template {
    parts: Vec<Part>,
}

const FORMATS: &[&str] = &["bytes", "rate", "n", "list", "paren", "ports", "hours", "map", "colon"];

impl Template {
    pub fn parse(text: &str, path: &str, names: &HashSet<String>, lists: &RuleLists) -> R<Self> {
        let mut parts = vec![];
        let mut lit = String::new();
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] != '{' {
                lit.push(chars[i]);
                i += 1;
                continue;
            }
            let Some(close) = chars[i..].iter().position(|c| *c == '}').map(|p| p + i) else {
                return err(format!("{path}: unclosed '{{' in \"{text}\""));
            };
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(&mut lit)));
            }
            let body: String = chars[i + 1..close].iter().collect();
            let (name, spec) = match body.find('|') {
                Some(p) => (body[..p].trim().to_string(), Some(body[p + 1..].to_string())),
                None => (body.trim().to_string(), None),
            };
            if !names.contains(&name) {
                let mut known: Vec<&String> = names.iter().collect();
                known.sort();
                return err(format!(
                    "{path}: unknown placeholder {{{name}}} (known: {})",
                    known.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ));
            }
            let (mut format, mut arg, mut arg2) = (None, None, None);
            if let Some(spec) = spec {
                let sp: Vec<&str> = spec.split(':').collect();
                let f = sp[0].trim().to_string();
                arg = sp.get(1).map(|s| s.to_string());
                arg2 = sp.get(2).map(|s| s.to_string());
                if !FORMATS.contains(&f.as_str()) {
                    return err(format!("{path}: unknown format |{f} (known: {})", FORMATS.join(", ")));
                }
                if (f == "n" || f == "ports") && arg.as_ref().is_none_or(|a| a.trim().is_empty()) {
                    return err(format!("{path}: |{f} needs a noun, e.g. {{{name}|{f}:port}}"));
                }
                if f == "map" && arg.as_ref().is_none_or(|a| !lists.has_map(a)) {
                    return err(format!("{path}: |map needs the name of a map list, e.g. |map:riskyPorts"));
                }
                format = Some(f);
            }
            parts.push(Part::Ph { name, format, arg, arg2 });
            i = close + 1;
        }
        if !lit.is_empty() {
            parts.push(Part::Lit(lit));
        }
        Ok(Template { parts })
    }

    pub fn render(&self, lists: &RuleLists, resolve: &dyn Fn(&str) -> TVal) -> String {
        let mut s = String::new();
        for p in &self.parts {
            match p {
                Part::Lit(l) => s.push_str(l),
                Part::Ph { name, format, arg, arg2 } => s.push_str(&format_val(resolve(name), format.as_deref(), arg.as_deref(), arg2.as_deref(), lists)),
            }
        }
        s
    }
}

fn tval_text(v: &TVal) -> String {
    match v {
        TVal::Null => String::new(),
        TVal::Str(s) => s.clone(),
        TVal::Num(d) => {
            if d.fract() == 0.0 {
                format!("{}", *d as i64)
            } else {
                fmt_2(*d)
            }
        }
        TVal::List(l) => l.join(", "),
    }
}

fn numbered(v: &TVal, noun: &str) -> String {
    let items: Vec<String> = match v {
        TVal::List(l) => l.clone(),
        other => {
            let t = tval_text(other);
            if t.is_empty() { vec![] } else { vec![t] }
        }
    };
    match items.len() {
        0 => String::new(),
        1 => format!("{noun} {}", items[0]),
        n => format!("{noun}s {}{}", items.iter().take(5).cloned().collect::<Vec<_>>().join(", "), if n > 5 { ", …" } else { "" }),
    }
}

fn format_val(v: TVal, format: Option<&str>, arg: Option<&str>, arg2: Option<&str>, lists: &RuleLists) -> String {
    let num = |v: &TVal| if let TVal::Num(n) = v { Some(*n) } else { None };
    match format {
        None => tval_text(&v),
        Some("bytes") => num(&v).map(|b| format_bytes(b as i64)).unwrap_or_default(),
        Some("rate") => num(&v).map(|b| format!("{}/s", format_bytes(b as i64))).unwrap_or_default(),
        Some("n") => {
            let n = num(&v).map(|x| x as i64).unwrap_or(if let TVal::List(l) = &v { l.len() as i64 } else { 0 });
            match arg2 {
                Some(a2) => plural2(n, arg.unwrap_or(""), a2),
                None => plural(n, arg.unwrap_or("")),
            }
        }
        Some("list") => match &v {
            TVal::List(l) => {
                let head = l.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
                if l.len() > 3 { format!("{head} +{}", l.len() - 3) } else { head }
            }
            other => tval_text(other),
        },
        Some("ports") => numbered(&v, arg.unwrap_or("")),
        Some("paren") => {
            let inner = match arg {
                Some(a) => numbered(&v, a),
                None => tval_text(&v),
            };
            if inner.is_empty() { String::new() } else { format!(" ({inner})") }
        }
        Some("hours") => num(&v).map(|s| format!("{}h", (s / 3600.0) as i64)).unwrap_or_default(),
        Some("map") => {
            let key = tval_text(&v);
            lists.map_lookup(arg.unwrap_or(""), &key).unwrap_or(key)
        }
        Some("colon") => {
            let c = tval_text(&v);
            if c.is_empty() { String::new() } else { format!(":{c}") }
        }
        _ => tval_text(&v),
    }
}

// ---------------------------------------------------------------- flows

pub struct EvalCtx<'a> {
    pub intel: &'a dyn ThreatLookup,
    public: &'a PublicServices,
    cache: RefCell<HashMap<(String, Option<i32>, Option<String>, Option<String>), Arc<Vec<ThreatMatch>>>>,
}

impl<'a> EvalCtx<'a> {
    pub fn new(intel: &'a dyn ThreatLookup, public: &'a PublicServices) -> Self {
        EvalCtx { intel, public, cache: RefCell::new(HashMap::new()) }
    }
    fn intel_for(&self, c: &ActiveConnectionDto) -> Arc<Vec<ThreatMatch>> {
        let key = (c.peer_ip.clone(), c.port, c.domain.clone(), c.cname_target.clone());
        if let Some(v) = self.cache.borrow().get(&key) {
            return v.clone();
        }
        let mut m = self.intel.match_ip(&c.peer_ip, c.port);
        for d in conn_domains(c) {
            m.extend(self.intel.match_domain(d));
        }
        let m = Arc::new(m);
        self.cache.borrow_mut().insert(key, m.clone());
        m
    }
}

pub struct FlowFacts<'a> {
    pub conn: &'a ActiveConnectionDto,
    pub client_key: String,
    pub label: String,
    pub age_seconds: Option<f64>,
    ctx: &'a EvalCtx<'a>,
    public_peer: OnceCell<bool>,
    intel: OnceCell<Arc<Vec<ThreatMatch>>>,
}

impl<'a> FlowFacts<'a> {
    pub fn new(conn: &'a ActiveConnectionDto, client_key: String, label: String, age: Option<f64>, ctx: &'a EvalCtx<'a>) -> Self {
        FlowFacts { conn, client_key, label, age_seconds: age, ctx, public_peer: OnceCell::new(), intel: OnceCell::new() }
    }
    pub fn public_peer(&self) -> bool {
        *self.public_peer.get_or_init(|| is_public_ip_str(&self.conn.peer_ip))
    }
    /// Whether it uses a service that an admin marked as public.
    fn public_service(&self) -> bool {
        self.conn.is_inbound
            && !self.ctx.public.is_empty()
            && self.conn.port.is_some_and(|p| self.ctx.public.contains(&(self.conn.client_ip.clone(), self.conn.protocol.to_uppercase(), p)))
    }
    pub fn intel(&self) -> Arc<Vec<ThreatMatch>> {
        self.intel.get_or_init(|| if self.public_peer() { self.ctx.intel_for(self.conn) } else { Arc::new(vec![]) }).clone()
    }
}

type NumField = fn(&FlowFacts) -> Option<f64>;
type TextField = fn(&FlowFacts) -> Option<String>;

fn number_field(name: &str) -> Option<NumField> {
    Some(match name {
        "port" => |f| f.conn.port.map(|p| p as f64),
        "txBytes" => |f| Some(f.conn.tx_bytes as f64),
        "rxBytes" => |f| Some(f.conn.rx_bytes as f64),
        "totalBytes" => |f| Some(f.conn.total_bytes as f64),
        "rate" => |f| Some((f.conn.rx_rate + f.conn.tx_rate) as f64),
        "connections" => |f| Some(f.conn.connection_count as f64),
        "age" => |f| f.age_seconds,
        "ageHours" => |f| f.age_seconds.map(|a| a / 3600.0),
        "uploadRatio" => |f| Some(f.conn.tx_bytes as f64 / (f.conn.rx_bytes.max(1)) as f64),
        _ => return None,
    })
}

const NUMBER_FIELDS: &[&str] = &["port", "txBytes", "rxBytes", "totalBytes", "rate", "connections", "age", "ageHours", "uploadRatio"];
const TEXT_FIELDS: &[&str] = &["client", "clientIp", "peer", "port", "domain", "host", "protocol", "direction", "application", "flow"];

fn text_field(name: &str) -> Option<TextField> {
    Some(match name {
        "client" => |f| Some(f.client_key.clone()),
        "clientIp" => |f| Some(f.conn.client_ip.clone()),
        "peer" => |f| Some(f.conn.peer_ip.clone()),
        "port" => |f| f.conn.port.map(|p| p.to_string()),
        "domain" => |f| f.conn.domain.clone(),
        "host" => |f| Some(f.conn.domain.clone().unwrap_or_else(|| f.conn.peer_ip.clone())),
        "protocol" => |f| Some(f.conn.protocol.clone()),
        "direction" => |f| Some(if f.conn.is_inbound { "inbound" } else { "outbound" }.into()),
        "application" => |f| Some(f.conn.application.clone()),
        "flow" => |f| Some(f.conn.id.clone()),
        _ => return None,
    })
}

static UNCLASSIFIED_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(TCP|UDP|ICMP|GRE|ESP)(/\d+)?$").unwrap());

pub fn is_unclassified(app: &str) -> bool {
    UNCLASSIFIED_RE.is_match(app)
}

/// Glob with '*' (AddressListRules.MatchesPattern)
pub fn matches_pattern(name: &str, pattern: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    let lname = name.to_lowercase();
    let parts: Vec<String> = pattern.split('*').map(|p| p.to_lowercase()).collect();
    let mut pos = 0usize;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        let Some(idx) = lname[pos..].find(part.as_str()).map(|x| x + pos) else { return false };
        if i == 0 && idx != 0 {
            return false;
        }
        pos = idx + part.len();
    }
    parts.last().is_some_and(|p| p.is_empty()) || pos == lname.len()
}

#[derive(Debug, Clone)]
pub struct IntelFilter {
    include: Vec<String>,
    exclude: Vec<String>,
}

impl IntelFilter {
    pub fn accepts(&self, m: &ThreatMatch) -> bool {
        (self.include.is_empty() || self.include.iter().any(|p| matches_pattern(&m.category, p)))
            && !self.exclude.iter().any(|p| matches_pattern(&m.category, p))
    }
    pub fn apply(&self, ms: &[ThreatMatch]) -> Vec<ThreatMatch> {
        ms.iter().filter(|m| self.accepts(m)).cloned().collect()
    }
}

type TestFn = Arc<dyn Fn(&FlowFacts) -> bool + Send + Sync>;
type ExplainFn = Arc<dyn Fn(&FlowFacts) -> Vec<String> + Send + Sync>;

#[derive(Clone)]
pub struct FlowCondition {
    test: TestFn,
    cost: i32,
    intel: Option<IntelFilter>,
    describe: String,
    explain: ExplainFn,
}

impl FlowCondition {
    fn new(test: TestFn, cost: i32) -> Self {
        FlowCondition { test, cost, intel: None, describe: String::new(), explain: Arc::new(|_| vec![]) }
    }
    pub fn always() -> Self {
        Self::new(Arc::new(|_| true), 0)
    }
    pub fn test(&self, f: &FlowFacts) -> bool {
        (self.test)(f)
    }

    pub fn compile(node: Option<&Value>, path: &str, lists: &RuleLists) -> R<Self> {
        Self::compile_in(node, path, lists, false)
    }

    /// Compiles a condition that is negated (under an odd number of `not`s, or an `exclude`).
    /// Domain matchers then require every name of the connection to match: the queried name is
    /// chosen by the client, so it may make a detection fire but never satisfy an exception.
    fn compile_in(node: Option<&Value>, path: &str, lists: &RuleLists, negated: bool) -> R<Self> {
        let Some(Value::Object(obj)) = node else { return err(format!("{path}: a condition is an object of field matchers")) };
        let mut parts = vec![];
        for (key, value) in obj {
            if key.starts_with('_') {
                continue;
            }
            let p = format!("{path}.{key}");
            let items = |v: &Value| -> R<Vec<FlowCondition>> {
                match v {
                    Value::Array(a) if !a.is_empty() => {
                        a.iter().enumerate().map(|(i, n)| FlowCondition::compile_in(Some(n), &format!("{p}[{i}]"), lists, negated)).collect()
                    }
                    _ => err(format!("{p}: expected a non-empty array of conditions")),
                }
            };
            let c = match key.as_str() {
                "all" => and(items(value)?),
                "any" => or(items(value)?),
                "not" => not(FlowCondition::compile_in(Some(value), &p, lists, !negated)?),
                "direction" => match as_str(Some(value), &p)? {
                    Some("inbound") => Self::new(Arc::new(|f| f.conn.is_inbound), 1),
                    Some("outbound") => Self::new(Arc::new(|f| !f.conn.is_inbound), 1),
                    _ => return err(format!("{p}: expected \"inbound\" or \"outbound\"")),
                },
                "protocol" => text_set(lists.resolve(Some(value), &p)?, |f| Some(f.conn.protocol.clone())),
                "port" => port_cond(value, &p, lists)?,
                "peer" => match as_str(Some(value), &p)? {
                    Some("public") => Self::new(Arc::new(|f| f.public_peer()), 2),
                    Some("private") => Self::new(Arc::new(|f| !f.public_peer()), 2),
                    _ => return err(format!("{p}: expected \"public\" or \"private\"")),
                },
                "peerIp" => {
                    let m = IpMatcher::parse(&lists.resolve(Some(value), &p)?, &p)?;
                    Self::new(Arc::new(move |f| m.contains(&f.conn.peer_ip)), 3)
                }
                "clientIp" => {
                    let m = IpMatcher::parse(&lists.resolve(Some(value), &p)?, &p)?;
                    Self::new(Arc::new(move |f| m.contains(&f.conn.client_ip)), 3)
                }
                "client" => client_cond(lists.resolve(Some(value), &p)?, &p)?,
                "domain" => domain_cond(value, &p, lists, negated)?,
                "application" => text_set(lists.resolve(Some(value), &p)?, |f| Some(f.conn.application.clone())),
                "unclassified" => flag(Some(value), &p, |f| is_unclassified(&f.conn.application))?,
                "publicService" => flag(Some(value), &p, |f| f.public_service())?,
                "tcpState" => text_set(lists.resolve(Some(value), &p)?, |f| f.conn.tcp_state.clone()),
                "txBytes" | "rxBytes" | "totalBytes" | "rate" | "connections" | "age" | "uploadRatio" => {
                    let t = NumberTest::parse(Some(value), &p)?;
                    let field = number_field(key).unwrap();
                    Self::new(Arc::new(move |f| t.matches(field(f))), 1)
                }
                "intel" => intel_cond(value, &p, lists)?,
                _ => return err(format!(
                    "{p}: unknown condition (known: all, any, not, direction, protocol, port, peer, peerIp, clientIp, client, domain, application, unclassified, publicService, tcpState, txBytes, rxBytes, totalBytes, rate, connections, age, uploadRatio, intel)"
                )),
            };
            parts.push(if matches!(key.as_str(), "all" | "any" | "not") { c } else { leaf(c, key, value) });
        }
        Ok(and(parts))
    }
}

fn requirement(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Array(a) => {
            if a.len() <= 4 {
                a.iter().map(requirement).collect::<Vec<_>>().join(", ")
            } else {
                format!("{} values", a.len())
            }
        }
        Value::Object(o) => o
            .iter()
            .filter(|(k, _)| !k.starts_with('_'))
            .map(|(k, v)| match k.as_str() {
                "gte" => format!("≥ {}", requirement(v)),
                "gt" => format!("> {}", requirement(v)),
                "lte" => format!("≤ {}", requirement(v)),
                "lt" => format!("< {}", requirement(v)),
                "eq" => format!("= {}", requirement(v)),
                _ => format!("{k} {}", requirement(v)),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn actual(key: &str, f: &FlowFacts, intel: Option<&IntelFilter>) -> String {
    let c = f.conn;
    match key {
        "direction" => if c.is_inbound { "inbound" } else { "outbound" }.into(),
        "protocol" => c.protocol.clone(),
        "port" => c.port.map(|p| p.to_string()).unwrap_or_else(|| "none".into()),
        "peer" | "peerIp" => c.peer_ip.clone(),
        "clientIp" => c.client_ip.clone(),
        "client" => {
            if f.label == c.client_ip {
                c.client_ip.clone()
            } else {
                format!("{} ({})", f.label, c.client_ip)
            }
        }
        "domain" => c.domain.clone().unwrap_or_else(|| "none".into()),
        "application" | "unclassified" => c.application.clone(),
        "publicService" => f.public_service().to_string(),
        "tcpState" => c.tcp_state.clone().unwrap_or_else(|| "none".into()),
        "txBytes" => format_bytes(c.tx_bytes),
        "rxBytes" => format_bytes(c.rx_bytes),
        "totalBytes" => format_bytes(c.total_bytes),
        "rate" => format!("{}/s", format_bytes(c.rx_rate + c.tx_rate)),
        "connections" => c.connection_count.to_string(),
        "age" => match f.age_seconds {
            Some(a) if a >= 3600.0 => format!("{}h", fmt_0_1(a / 3600.0)),
            Some(a) => format!("{}m", (a / 60.0).round() as i64),
            None => "unknown".into(),
        },
        "uploadRatio" => format!("{}×", fmt_0_1(c.tx_bytes as f64 / c.rx_bytes.max(1) as f64)),
        "intel" => {
            let all = f.intel();
            let ms = match intel {
                Some(i) => i.apply(&all),
                None => (*all).clone(),
            };
            let mut feeds: Vec<String> = vec![];
            for m in ms {
                let s = format!("{} ({})", m.feed_name, m.category);
                if !feeds.contains(&s) {
                    feeds.push(s);
                }
            }
            if feeds.is_empty() { "not listed".into() } else { feeds.join(", ") }
        }
        _ => String::new(),
    }
}

fn leaf(mut c: FlowCondition, key: &str, value: &Value) -> FlowCondition {
    let req = requirement(value);
    let is_set = value.is_array() || value.as_str().is_some_and(|s| s.starts_with('@'));
    c.describe = format!("{key} {req}");
    let key = key.to_string();
    let intel = c.intel.clone();
    c.explain = Arc::new(move |f| {
        let a = actual(&key, f, intel.as_ref());
        if req == "exists false" {
            return vec![format!("no {key}")];
        }
        let first = req.chars().next();
        vec![if first.is_some_and(|ch| "≥>≤<=".contains(ch)) {
            format!("{key} {a} {req}")
        } else if is_set {
            format!("{key} {a} ∈ {req}")
        } else if a.eq_ignore_ascii_case(&req) {
            format!("{key} {a}")
        } else {
            format!("{key} {a} ({req})")
        }]
    });
    c
}

pub fn and(conds: Vec<FlowCondition>) -> FlowCondition {
    let mut parts = conds;
    parts.sort_by_key(|c| c.cost);
    match parts.len() {
        0 => FlowCondition::always(),
        1 => parts.pop().unwrap(),
        _ => {
            let intel = parts.iter().find_map(|c| c.intel.clone());
            let cost = parts.iter().map(|c| c.cost).sum();
            let describe = parts.iter().map(|c| c.describe.clone()).collect::<Vec<_>>().join(" and ");
            let parts = Arc::new(parts);
            let p2 = parts.clone();
            FlowCondition {
                test: Arc::new(move |f| parts.iter().all(|c| c.test(f))),
                cost,
                intel,
                describe,
                explain: Arc::new(move |f| p2.iter().flat_map(|c| (c.explain)(f)).collect()),
            }
        }
    }
}

fn or(conds: Vec<FlowCondition>) -> FlowCondition {
    let mut parts = conds;
    parts.sort_by_key(|c| c.cost);
    let intel = parts.iter().find_map(|c| c.intel.clone());
    let cost = parts.iter().map(|c| c.cost).sum();
    let describe = format!("any of ({})", parts.iter().map(|c| c.describe.clone()).collect::<Vec<_>>().join(" | "));
    let parts = Arc::new(parts);
    let p2 = parts.clone();
    FlowCondition {
        test: Arc::new(move |f| parts.iter().any(|c| c.test(f))),
        cost,
        intel,
        describe,
        explain: Arc::new(move |f| p2.iter().find(|c| c.test(f)).map(|c| (c.explain)(f)).unwrap_or_default()),
    }
}

fn not(inner: FlowCondition) -> FlowCondition {
    let d = format!("not {}", inner.describe);
    let d2 = d.clone();
    let cost = inner.cost;
    FlowCondition { test: Arc::new(move |f| !inner.test(f)), cost, intel: None, describe: d, explain: Arc::new(move |_| vec![d2.clone()]) }
}

fn flag(node: Option<&Value>, path: &str, t: fn(&FlowFacts) -> bool) -> R<FlowCondition> {
    let Some(expected) = as_bool(node, path)? else { return err(format!("{path}: must be true or false")) };
    Ok(FlowCondition::new(Arc::new(move |f| t(f) == expected), 2))
}

fn text_set(values: Vec<String>, field: TextField) -> FlowCondition {
    let set: HashSet<String> = values.into_iter().map(|v| v.to_lowercase()).collect();
    FlowCondition::new(Arc::new(move |f| field(f).is_some_and(|v| set.contains(&v.to_lowercase()))), 2)
}

fn port_cond(node: &Value, path: &str, lists: &RuleLists) -> R<FlowCondition> {
    if node.is_object() {
        let t = NumberTest::parse(Some(node), path)?;
        return Ok(FlowCondition::new(Arc::new(move |f| t.matches(f.conn.port.map(|p| p as f64))), 1));
    }
    let mut ports = HashSet::new();
    let mut ranges = vec![];
    for item in lists.resolve(Some(node), path)? {
        if let Some(d) = item.find('-').filter(|d| *d > 0)
            && let (Ok(a), Ok(b)) = (item[..d].parse::<i32>(), item[d + 1..].parse::<i32>())
            && a <= b
        {
            ranges.push((a, b));
            continue;
        }
        match item.parse::<i32>() {
            Ok(p) if (0..=65535).contains(&p) => {
                ports.insert(p);
            }
            _ => return err(format!("{path}: '{item}' is not a port or a range like 1000-2000")),
        }
    }
    Ok(FlowCondition::new(
        Arc::new(move |f| match f.conn.port {
            Some(p) => ports.contains(&p) || ranges.iter().any(|(a, b)| p >= *a && p <= *b),
            None => false,
        }),
        1,
    ))
}

fn client_cond(values: Vec<String>, path: &str) -> R<FlowCondition> {
    let mut names = HashSet::new();
    let mut cidrs = vec![];
    for v in values {
        if v.contains('/') {
            cidrs.push(v);
        } else {
            names.insert(v.to_lowercase());
        }
    }
    let m = IpMatcher::parse(&cidrs, path)?;
    Ok(FlowCondition::new(
        Arc::new(move |f| {
            let has = |s: &str| names.contains(&s.to_lowercase());
            has(&f.label)
                || has(&f.conn.client_ip)
                || has(&f.client_key)
                || f.conn.client_mac.as_ref().is_some_and(|m| has(m))
                || f.conn.client_name.as_ref().is_some_and(|n| has(n))
                || m.contains(&f.conn.client_ip)
        }),
        3,
    ))
}

/// The names a connection's peer is known by: the name the client looked up and, when that is a
/// CNAME alias, the address record's own name.
fn conn_domains(c: &ActiveConnectionDto) -> impl Iterator<Item = &str> {
    [c.domain.as_deref(), c.cname_target.as_deref()].into_iter().flatten().filter(|d| !d.is_empty())
}

/// Whether the connection's names satisfy `pred`. A detection holds when any name does, so an
/// unlisted alias can't hide a listed target; a negated condition (an exception) only when every
/// name does, so an alias the client chose can't create an exception either.
fn names_match(c: &ActiveConnectionDto, negated: bool, pred: impl Fn(&str) -> bool) -> bool {
    let mut names = conn_domains(c).peekable();
    if negated { names.peek().is_some() && names.all(pred) } else { names.any(pred) }
}

fn domain_cond(node: &Value, path: &str, lists: &RuleLists, negated: bool) -> R<FlowCondition> {
    let Value::Object(obj) = node else { return Ok(suffix(lists.resolve(Some(node), path)?, negated)) };
    let mut parts = vec![];
    for (key, value) in obj {
        if key.starts_with('_') {
            continue;
        }
        let p = format!("{path}.{key}");
        parts.push(match key.as_str() {
            "exists" => flag(Some(value), &p, |f| conn_domains(f.conn).next().is_some())?,
            "suffix" => suffix(lists.resolve(Some(value), &p)?, negated),
            "contains" => {
                let vals: Vec<String> = lists.resolve(Some(value), &p)?.into_iter().map(|v| v.to_lowercase()).collect();
                FlowCondition::new(
                    Arc::new(move |f| {
                        names_match(f.conn, negated, |d| {
                            let d = d.to_lowercase();
                            vals.iter().any(|v| d.contains(v.as_str()))
                        })
                    }),
                    3,
                )
            }
            "label" | "labelPrefix" => {
                let prefix = key == "labelPrefix";
                let vals: Vec<String> = lists.resolve(Some(value), &p)?.into_iter().map(|v| v.to_lowercase()).collect();
                let set: HashSet<String> = vals.iter().cloned().collect();
                FlowCondition::new(
                    Arc::new(move |f| {
                        names_match(f.conn, negated, |d| {
                            d.to_lowercase().split('.').any(|l| if prefix { vals.iter().any(|v| l.starts_with(v.as_str())) } else { set.contains(l) })
                        })
                    }),
                    3,
                )
            }
            "regex" => {
                let Some(text) = as_str(Some(value), &p)? else { return err(format!("{p}: required")) };
                let re = regex::RegexBuilder::new(text)
                    .case_insensitive(true)
                    .size_limit(1 << 20)
                    .build()
                    .map_err(|e| RuleError(format!("{p}: invalid regex: {e}")))?;
                FlowCondition::new(Arc::new(move |f| names_match(f.conn, negated, |d| re.is_match(d))), 5)
            }
            _ => return err(format!("{p}: unknown domain matcher (known: exists, suffix, contains, label, labelPrefix, regex)")),
        });
    }
    Ok(and(parts))
}

fn suffix(values: Vec<String>, negated: bool) -> FlowCondition {
    let set: HashSet<String> = values.iter().map(|v| v.trim().trim_start_matches('.').trim_end_matches('.').to_lowercase()).collect();
    FlowCondition::new(
        Arc::new(move |f| {
            names_match(f.conn, negated, |d| {
                let lower = d.trim_end_matches('.').to_lowercase();
                let mut s = lower.as_str();
                loop {
                    if set.contains(s) {
                        return true;
                    }
                    match s.find('.') {
                        Some(i) => s = &s[i + 1..],
                        None => return false,
                    }
                }
            })
        }),
        3,
    )
}

fn intel_cond(node: &Value, path: &str, lists: &RuleLists) -> R<FlowCondition> {
    let filter = match node {
        Value::Bool(false) => return Ok(FlowCondition::new(Arc::new(|f| f.intel().is_empty()), 10)),
        Value::Bool(true) => IntelFilter { include: vec![], exclude: vec![] },
        Value::Object(o) => {
            for k in o.keys() {
                if !k.starts_with('_') && k != "category" && k != "excludeCategory" {
                    return err(format!("{path}.{k}: unknown (expected category, excludeCategory)"));
                }
            }
            IntelFilter {
                include: if o.get("category").is_some() { lists.resolve(o.get("category"), &format!("{path}.category"))? } else { vec![] },
                exclude: if o.get("excludeCategory").is_some() {
                    lists.resolve(o.get("excludeCategory"), &format!("{path}.excludeCategory"))?
                } else {
                    vec![]
                },
            }
        }
        _ => return err(format!("{path}: expected true, false or {{\"category\": [...], \"excludeCategory\": [...]}}")),
    };
    let f2 = filter.clone();
    let mut c = FlowCondition::new(Arc::new(move |f| f.intel().iter().any(|m| f2.accepts(m))), 10);
    c.intel = Some(filter);
    Ok(c)
}

#[derive(Debug, Clone)]
pub struct NumberTest {
    checks: Vec<(String, f64)>,
    pub minimum_required: f64,
}

impl std::fmt::Display for NumberTest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s: Vec<String> = self
            .checks
            .iter()
            .map(|(op, v)| {
                let sym = match op.as_str() {
                    "gt" => ">",
                    "gte" => "≥",
                    "lt" => "<",
                    "lte" => "≤",
                    _ => "=",
                };
                format!("{sym} {}", fmt_2(*v))
            })
            .collect();
        f.write_str(&s.join(", "))
    }
}

impl NumberTest {
    pub fn parse(node: Option<&Value>, path: &str) -> R<Self> {
        let mut checks = vec![];
        if let Some(Value::Object(o)) = node {
            for (op, v) in o {
                if op.starts_with('_') {
                    continue;
                }
                if !matches!(op.as_str(), "gt" | "gte" | "lt" | "lte" | "eq") {
                    return err(format!("{path}.{op}: unknown comparison (expected gt, gte, lt, lte, eq)"));
                }
                checks.push((op.clone(), parse_quantity(Some(v), &format!("{path}.{op}"))?));
            }
            if checks.is_empty() {
                return err(format!("{path}: empty comparison"));
            }
        } else {
            checks.push(("eq".into(), parse_quantity(node, path)?));
        }
        let min = checks.iter().filter(|c| matches!(c.0.as_str(), "gte" | "gt" | "eq")).map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
        Ok(NumberTest { checks, minimum_required: min })
    }

    pub fn matches(&self, v: Option<f64>) -> bool {
        let Some(v) = v else { return false };
        self.checks.iter().all(|(op, x)| match op.as_str() {
            "gt" => v > *x,
            "gte" => v >= *x,
            "lt" => v < *x,
            "lte" => v <= *x,
            _ => (v - x).abs() < 1e-9,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct IpMatcher {
    exact: HashSet<String>,
    ranges: Vec<(u128, u128)>,
}

impl IpMatcher {
    pub fn parse(values: &[String], path: &str) -> R<Self> {
        let mut m = IpMatcher::default();
        for raw in values {
            let t = raw.trim();
            match t.find('/') {
                None => match t.parse::<IpAddr>() {
                    Ok(a) => {
                        m.exact.insert(a.to_string().to_lowercase());
                    }
                    Err(_) => return err(format!("{path}: '{t}' is not an IP address or CIDR")),
                },
                Some(s) => {
                    let (Ok(addr), Ok(prefix)) = (t[..s].parse::<IpAddr>(), t[s + 1..].parse::<u32>()) else {
                        return err(format!("{path}: '{t}' is not a CIDR block"));
                    };
                    let bits = if addr.is_ipv4() { 32 } else { 128 };
                    if prefix > bits {
                        return err(format!("{path}: '{t}' has an invalid prefix length"));
                    }
                    let host = bits - prefix;
                    let mask: u128 = if host == 0 { 0 } else if host == 128 { u128::MAX } else { (1u128 << host) - 1 };
                    let start = ip_to_u128(&addr) & !mask;
                    m.ranges.push((start, start | mask));
                }
            }
        }
        Ok(m)
    }

    pub fn contains(&self, ip: &str) -> bool {
        if self.exact.contains(&ip.to_lowercase()) {
            return true;
        }
        let Ok(mut addr) = ip.parse::<IpAddr>() else { return false };
        if let IpAddr::V6(v6) = addr
            && let Some(v4) = v6.to_ipv4_mapped()
        {
            addr = IpAddr::V4(v4);
        }
        if !self.exact.is_empty() && self.exact.contains(&addr.to_string().to_lowercase()) {
            return true;
        }
        if self.ranges.is_empty() {
            return false;
        }
        let v = ip_to_u128(&addr);
        self.ranges.iter().any(|(a, b)| v >= *a && v <= *b)
    }
}

// ---------------------------------------------------------------- connection rules

const MAX_RULE_EVIDENCE: usize = 25;

type AggFn = Arc<dyn Fn(&[&FlowFacts]) -> f64 + Send + Sync>;

#[derive(Clone)]
struct Aggregate {
    name: String,
    compute: AggFn,
    at_most_count: bool,
}

#[derive(Clone)]
struct Case {
    when: FlowCondition,
    title: Option<Template>,
    detail: Option<Template>,
    severity: Option<RuleSeverity>,
    max_severity: Option<i32>,
}

#[derive(Clone)]
pub struct ConnectionRule {
    pub id: String,
    pub suppressed_by: Vec<String>,
    match_: FlowCondition,
    exclude: Vec<FlowCondition>,
    group_by: Vec<TextField>,
    group_by_names: String,
    aggregates: Vec<Aggregate>,
    having: Vec<(Aggregate, NumberTest)>,
    metric: Option<String>,
    metric_field: Option<NumField>,
    severity: RuleSeverity,
    max_severity: Option<i32>,
    escalate: Vec<(f64, i32)>,
    cases: Vec<Case>,
    title: Template,
    detail: Template,
    persist: bool,
    flag_flows: bool,
    intel: Option<IntelFilter>,
}

const BUILTIN_NAMES: &[&str] = &[
    "client", "host", "peer", "domain", "port", "protocol", "country", "asName", "application", "hosts", "ports", "peers", "feeds", "metric", "count",
    "txBytes", "rxBytes", "totalBytes", "rate", "connections", "age", "ageHours",
];
const RULE_KEYS: &[&str] = &[
    "match", "exclude", "groupBy", "aggregate", "having", "metric", "maxSeverity", "escalate", "cases", "alertTitle", "detail", "suppressedBy", "persist",
    "flagFlows",
];
const COMMON_KEYS: &[&str] = &["id", "title", "source", "description", "severity", "enabled", "detector", "params"];

fn compile_aggregate(spec: &Value, path: &str, lists: &RuleLists) -> R<AggFn> {
    let usage = || {
        RuleError(format!(
            "{path}: expected one of {{\"count\": true}}, {{\"countDistinct\": field}}, {{\"sum\": field}}, {{\"max\": field}}, {{\"fraction\": condition}}, {{\"any\": condition}}"
        ))
    };
    let Value::Object(o) = spec else { return Err(usage()) };
    let entries: Vec<(&String, &Value)> = o.iter().filter(|(k, _)| !k.starts_with('_')).collect();
    if entries.len() != 1 {
        return Err(usage());
    }
    let (kind, arg) = entries[0];
    let p = format!("{path}.{kind}");
    let text = || -> R<TextField> {
        as_str(Some(arg), &p)?.and_then(text_field).ok_or_else(|| RuleError(format!("{p}: expected one of {}", TEXT_FIELDS.join(", "))))
    };
    let num = || -> R<NumField> {
        as_str(Some(arg), &p)?.and_then(number_field).ok_or_else(|| RuleError(format!("{p}: expected one of {}", NUMBER_FIELDS.join(", "))))
    };
    Ok(match kind.as_str() {
        "count" => Arc::new(|fl| fl.len() as f64),
        "countDistinct" => {
            let t = text()?;
            Arc::new(move |fl| fl.iter().filter_map(|f| t(f).map(|v| v.to_lowercase())).collect::<HashSet<_>>().len() as f64)
        }
        "sum" => {
            let n = num()?;
            Arc::new(move |fl| fl.iter().map(|f| n(f).unwrap_or(0.0)).sum())
        }
        "max" => {
            let n = num()?;
            Arc::new(move |fl| fl.iter().map(|f| n(f).unwrap_or(0.0)).fold(f64::NEG_INFINITY, f64::max))
        }
        "fraction" => {
            let c = FlowCondition::compile(Some(arg), &p, lists)?;
            Arc::new(move |fl| if fl.is_empty() { 0.0 } else { fl.iter().filter(|f| c.test(f)).count() as f64 / fl.len() as f64 })
        }
        "any" => {
            let c = FlowCondition::compile(Some(arg), &p, lists)?;
            Arc::new(move |fl| if fl.iter().any(|f| c.test(f)) { 1.0 } else { 0.0 })
        }
        _ => return err(format!("{p}: unknown aggregation (expected count, countDistinct, sum, max, fraction, any)")),
    })
}

impl ConnectionRule {
    fn compile(id: &str, severity: RuleSeverity, obj: &Map<String, Value>, path: &str, lists: &RuleLists) -> R<Self> {
        for k in obj.keys() {
            if !k.starts_with('_') && !RULE_KEYS.contains(&k.as_str()) && !COMMON_KEYS.contains(&k.as_str()) {
                return err(format!("{path}.{k}: unknown rule field (known: {})", [COMMON_KEYS, RULE_KEYS].concat().join(", ")));
            }
        }
        let match_ = match obj.get("match") {
            Some(m) => FlowCondition::compile(Some(m), &format!("{path}.match"), lists)?,
            None => FlowCondition::always(),
        };
        let exclude = match obj.get("exclude") {
            None => vec![],
            Some(Value::Array(a)) => {
                a.iter().enumerate().map(|(i, n)| FlowCondition::compile_in(Some(n), &format!("{path}.exclude[{i}]"), lists, true)).collect::<R<_>>()?
            }
            Some(v @ Value::Object(_)) => vec![FlowCondition::compile_in(Some(v), &format!("{path}.exclude"), lists, true)?],
            Some(_) => return err(format!("{path}.exclude: expected a condition or an array of conditions")),
        };
        let (mut group_by, mut group_by_names): (Vec<TextField>, String) = (vec![text_field("client").unwrap()], "client".into());
        if obj.get("groupBy").is_some() {
            let names = lists.resolve(obj.get("groupBy"), &format!("{path}.groupBy"))?;
            group_by_names = names.join(", ");
            group_by = names
                .iter()
                .map(|g| {
                    text_field(g).ok_or_else(|| RuleError(format!("{path}.groupBy: unknown field '{g}' (known: {})", TEXT_FIELDS.join(", "))))
                })
                .collect::<R<_>>()?;
            if group_by.is_empty() || group_by.len() > 4 {
                return err(format!("{path}.groupBy: name one to 4 fields"));
            }
        }
        let mut names: HashSet<String> = BUILTIN_NAMES.iter().map(|s| s.to_string()).collect();
        let mut aggregates = vec![];
        match obj.get("aggregate") {
            None => {}
            Some(Value::Object(a)) => {
                for (name, spec) in a {
                    if name.starts_with('_') {
                        continue;
                    }
                    if !names.insert(name.clone()) {
                        return err(format!("{path}.aggregate.{name}: clashes with a built-in or earlier name"));
                    }
                    let at_most = spec.as_object().is_some_and(|o| o.contains_key("count") || o.contains_key("countDistinct"));
                    aggregates.push(Aggregate {
                        name: name.clone(),
                        compute: compile_aggregate(spec, &format!("{path}.aggregate.{name}"), lists)?,
                        at_most_count: at_most,
                    });
                }
            }
            Some(_) => return err(format!("{path}.aggregate: must be an object of named aggregations")),
        }
        let mut having = vec![];
        match obj.get("having") {
            None => {}
            Some(Value::Object(h)) => {
                for (k, v) in h {
                    if k.starts_with('_') {
                        continue;
                    }
                    let Some(a) = aggregates.iter().find(|a| a.name == *k) else {
                        return err(format!("{path}.having.{k}: not an aggregate of this rule"));
                    };
                    having.push((a.clone(), NumberTest::parse(Some(v), &format!("{path}.having.{k}"))?));
                }
            }
            Some(_) => return err(format!("{path}.having: must be an object")),
        }
        let mut metric = None;
        let mut metric_field = None;
        if let Some(m) = as_str(obj.get("metric"), &format!("{path}.metric"))? {
            if !aggregates.iter().any(|a| a.name == m) && number_field(m).is_none() {
                return err(format!(
                    "{path}.metric: '{m}' is neither an aggregate of this rule nor a numeric field ({})",
                    NUMBER_FIELDS.join(", ")
                ));
            }
            metric = Some(m.to_string());
            metric_field = number_field(m);
        }
        let max_severity = match obj.get("maxSeverity") {
            Some(v) if !v.is_null() => Some(RuleSeverity::parse_fixed(Some(v), &format!("{path}.maxSeverity"))?),
            _ => None,
        };
        let mut escalate = vec![];
        if let Some(Value::Array(e)) = obj.get("escalate") {
            if metric.is_none() {
                return err(format!("{path}.escalate: needs a metric to compare"));
            }
            for (i, n) in e.iter().enumerate() {
                let Value::Object(o) = n else {
                    return err(format!("{path}.escalate[{i}]: expected {{\"gte\": n, \"severity\": \"critical\"}}"));
                };
                escalate.push((
                    parse_quantity(o.get("gte"), &format!("{path}.escalate[{i}].gte"))?,
                    RuleSeverity::parse_fixed(o.get("severity"), &format!("{path}.escalate[{i}].severity"))?,
                ));
            }
        }
        let title_text = match as_str(obj.get("alertTitle"), &format!("{path}.alertTitle"))? {
            Some(t) => t.to_string(),
            None => as_str(obj.get("title"), &format!("{path}.title"))?.unwrap_or_default().to_string(),
        };
        let title = Template::parse(&title_text, &format!("{path}.alertTitle"), &names, lists)?;
        let Some(detail_text) = as_str(obj.get("detail"), &format!("{path}.detail"))? else {
            return err(format!("{path}.detail: required"));
        };
        let detail = Template::parse(detail_text, &format!("{path}.detail"), &names, lists)?;
        let mut cases = vec![];
        match obj.get("cases") {
            None => {}
            Some(Value::Array(cs)) => {
                for (i, n) in cs.iter().enumerate() {
                    let p = format!("{path}.cases[{i}]");
                    let Value::Object(c) = n else { return err(format!("{p}: must be an object")) };
                    for k in c.keys() {
                        if !k.starts_with('_') && !matches!(k.as_str(), "when" | "alertTitle" | "detail" | "severity" | "maxSeverity") {
                            return err(format!("{p}.{k}: unknown (expected when, alertTitle, detail, severity, maxSeverity)"));
                        }
                    }
                    cases.push(Case {
                        when: FlowCondition::compile(c.get("when"), &format!("{p}.when"), lists)?,
                        title: as_str(c.get("alertTitle"), &format!("{p}.alertTitle"))?
                            .map(|t| Template::parse(t, &format!("{p}.alertTitle"), &names, lists))
                            .transpose()?,
                        detail: as_str(c.get("detail"), &format!("{p}.detail"))?
                            .map(|t| Template::parse(t, &format!("{p}.detail"), &names, lists))
                            .transpose()?,
                        severity: as_str(c.get("severity"), &format!("{p}.severity"))?
                            .map(|s| RuleSeverity::parse(s, &format!("{p}.severity"), true))
                            .transpose()?,
                        max_severity: match c.get("maxSeverity") {
                            Some(v) if !v.is_null() => Some(RuleSeverity::parse_fixed(Some(v), &format!("{p}.maxSeverity"))?),
                            _ => None,
                        },
                    });
                }
            }
            Some(_) => return err(format!("{path}.cases: must be an array")),
        }
        let intel = match_.intel.clone();
        Ok(ConnectionRule {
            id: id.to_string(),
            suppressed_by: if obj.get("suppressedBy").is_some() { lists.resolve(obj.get("suppressedBy"), &format!("{path}.suppressedBy"))? } else { vec![] },
            match_,
            exclude,
            group_by,
            group_by_names,
            aggregates,
            having,
            metric,
            metric_field,
            severity,
            max_severity,
            escalate,
            cases,
            title,
            detail,
            persist: as_bool(obj.get("persist"), &format!("{path}.persist"))?.unwrap_or(true),
            flag_flows: as_bool(obj.get("flagFlows"), &format!("{path}.flagFlows"))?.unwrap_or(true),
            intel,
        })
    }

    fn key_of(&self, f: &FlowFacts) -> Vec<Option<String>> {
        self.group_by.iter().map(|g| g(f)).collect()
    }

    pub fn evaluate(&self, flows: &[FlowFacts], now: Ts, lists: &RuleLists) -> Vec<IdsFinding> {
        let mut order: Vec<Vec<Option<String>>> = vec![];
        let mut groups: HashMap<Vec<Option<String>>, Vec<&FlowFacts>> = HashMap::new();
        for f in flows {
            if !self.match_.test(f) || self.exclude.iter().any(|x| x.test(f)) {
                continue;
            }
            let k = self.key_of(f);
            groups
                .entry(k.clone())
                .or_insert_with(|| {
                    order.push(k);
                    vec![]
                })
                .push(f);
        }
        let mut out = vec![];
        for k in order {
            let g = &groups[&k];
            if let Some(f) = self.build(&k, g, now, lists) {
                out.push(f);
            }
        }
        out
    }

    fn intel_matches(&self, f: &FlowFacts) -> Vec<ThreatMatch> {
        let all = f.intel();
        match &self.intel {
            Some(i) => i.apply(&all),
            None => (*all).clone(),
        }
    }

    fn build(&self, key: &[Option<String>], group: &[&FlowFacts], now: Ts, lists: &RuleLists) -> Option<IdsFinding> {
        for (a, t) in &self.having {
            if a.at_most_count && t.minimum_required > group.len() as f64 {
                return None;
            }
        }
        let mut values: HashMap<String, f64> = HashMap::new();
        for (a, t) in &self.having {
            let v = (a.compute)(group);
            if !t.matches(Some(v)) {
                return None;
            }
            values.insert(a.name.clone(), v);
        }
        for a in &self.aggregates {
            if !values.contains_key(&a.name) {
                values.insert(a.name.clone(), (a.compute)(group));
            }
        }
        let metric: Option<f64> = self.metric.as_ref().map(|m| {
            values.get(m).copied().unwrap_or_else(|| group.iter().map(|f| self.metric_field.unwrap()(f).unwrap_or(0.0)).fold(f64::NEG_INFINITY, f64::max))
        });
        let mut ordered: Vec<&FlowFacts> = group.to_vec();
        if ordered.len() > 1 {
            ordered.sort_by(|a, b| {
                b.conn.connection_count.cmp(&a.conn.connection_count).then(b.conn.total_bytes.cmp(&a.conn.total_bytes)).then(a.conn.port.cmp(&b.conn.port))
            });
        }
        let mut matched: Option<&Case> = None;
        let mut rep = ordered[0];
        for c in &self.cases {
            if let Some(hit) = ordered.iter().find(|f| c.when.test(f)) {
                matched = Some(c);
                rep = hit;
                break;
            }
        }
        let mut why: Vec<String> = (self.match_.explain)(rep);
        if group.len() > 1 {
            why.push(format!("{} flows grouped by {}", group.len(), self.group_by_names));
        }
        for (a, t) in &self.having {
            why.push(format!("{} {} {t}", a.name, fmt_2(values[&a.name])));
        }
        if let Some(m) = matched {
            why.push(format!("case {}", m.when.describe));
        }
        let rule_sev = matched.and_then(|m| m.severity).unwrap_or(self.severity);
        let mut severity = match rule_sev.0 {
            Some(s) => s,
            None => group.iter().flat_map(|f| self.intel_matches(f)).map(|m| m.severity).max().unwrap_or(WARNING),
        };
        if rule_sev.0.is_none() {
            why.push(format!("severity {} from the worst matching feed", severity_name(severity)));
        }
        for (at_least, raised) in &self.escalate {
            if metric.is_some_and(|m| m < *at_least) || *raised <= severity {
                continue;
            }
            severity = *raised;
            why.push(format!(
                "escalated to {}: {} {} ≥ {}",
                severity_name(*raised),
                self.metric.clone().unwrap_or_default(),
                metric.map(fmt_2).unwrap_or_default(),
                fmt_2(*at_least)
            ));
        }
        if let Some(cap) = matched.and_then(|m| m.max_severity).or(self.max_severity)
            && severity > cap
        {
            severity = cap;
            why.push(format!("capped at {}", severity_name(cap)));
        }
        let distinct = |it: Vec<String>| -> Vec<String> {
            let mut seen = HashSet::new();
            it.into_iter().filter(|s| seen.insert(s.to_lowercase())).collect()
        };
        let resolve = |name: &str| -> TVal {
            if let Some(v) = values.get(name) {
                return TVal::Num(*v);
            }
            let c = rep.conn;
            let opt = |s: Option<String>| s.map(TVal::Str).unwrap_or(TVal::Null);
            match name {
                "client" => TVal::Str(rep.label.clone()),
                "host" => TVal::Str(
                    group.iter().find(|f| f.conn.peer_ip == c.peer_ip && f.conn.domain.is_some()).and_then(|f| f.conn.domain.clone()).unwrap_or_else(|| c.peer_ip.clone()),
                ),
                "peer" => TVal::Str(c.peer_ip.clone()),
                "domain" => opt(c.domain.clone()),
                "port" => c.port.map(|p| TVal::Num(p as f64)).unwrap_or(TVal::Null),
                "protocol" => TVal::Str(c.protocol.clone()),
                "country" => opt(c.country_name.clone()),
                "asName" => opt(c.as_name.clone()),
                "application" => TVal::Str(c.application.clone()),
                "hosts" => TVal::List(distinct(ordered.iter().map(|f| f.conn.domain.clone().unwrap_or_else(|| f.conn.peer_ip.clone())).collect())),
                "ports" => {
                    let mut ps: Vec<i32> = group.iter().filter_map(|f| f.conn.port).collect();
                    ps.sort();
                    ps.dedup();
                    TVal::List(ps.into_iter().map(|p| p.to_string()).collect())
                }
                "peers" => TVal::List(distinct(ordered.iter().map(|f| f.conn.peer_ip.clone()).collect())),
                "feeds" => TVal::List(distinct(group.iter().flat_map(|f| self.intel_matches(f)).map(|m| m.feed_name).collect())),
                "metric" => metric.map(TVal::Num).unwrap_or(TVal::Null),
                "count" => TVal::Num(group.len() as f64),
                "age" => group.iter().filter_map(|f| f.age_seconds).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))).map(TVal::Num).unwrap_or(TVal::Null),
                "ageHours" => group
                    .iter()
                    .filter_map(|f| f.age_seconds)
                    .fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))))
                    .map(|a| TVal::Num(a / 3600.0))
                    .unwrap_or(TVal::Null),
                "txBytes" | "rxBytes" | "totalBytes" | "rate" | "connections" => {
                    let f = number_field(name).unwrap();
                    TVal::Num(group.iter().map(|x| f(x).unwrap_or(0.0)).sum())
                }
                _ => TVal::Null,
            }
        };
        let title = matched.and_then(|m| m.title.as_ref()).unwrap_or(&self.title).render(lists, &resolve);
        let detail = matched.and_then(|m| m.detail.as_ref()).unwrap_or(&self.detail).render(lists, &resolve);
        let first = group[0];
        let uniform = |field: &dyn Fn(&FlowFacts) -> Option<String>| -> Option<String> {
            let v = field(group[0])?;
            if group.iter().skip(1).all(|f| field(f).is_some_and(|x| x.eq_ignore_ascii_case(&v))) { Some(v) } else { None }
        };
        let client_key = uniform(&|f| Some(f.client_key.clone()));
        let key_str = match key.len() {
            1 => key[0].clone().unwrap_or_else(|| "-".into()),
            _ => key.iter().map(|k| k.clone().unwrap_or_else(|| "-".into())).collect::<Vec<_>>().join("|"),
        };
        let mut f = IdsFinding::new(format!("{}|{key_str}", self.id), self.id.clone(), severity, title, detail);
        f.device_id = Some(first.conn.device_id);
        f.client_ip = client_key.as_ref().map(|_| first.conn.client_ip.clone());
        f.client_mac = client_key.as_ref().and_then(|_| first.conn.client_mac.as_ref().map(|m| m.to_uppercase()));
        f.client_key = client_key;
        f.peer_ip = uniform(&|x| Some(x.conn.peer_ip.clone()));
        f.peer_domain = uniform(&|x| x.conn.domain.clone());
        f.port = if group.iter().all(|x| x.conn.port == first.conn.port) { first.conn.port } else { None };
        f.source_port = if group.iter().all(|x| x.conn.source_port == first.conn.source_port) { first.conn.source_port } else { None };
        f.protocol = uniform(&|x| Some(x.conn.protocol.clone())).map(|p| p.to_uppercase());
        f.inbound = if group.iter().all(|x| x.conn.is_inbound == first.conn.is_inbound) { Some(first.conn.is_inbound) } else { None };
        f.metric = metric;
        f.why = why;
        f.persist = self.persist;
        f.flow_ids = if !self.flag_flows { vec![] } else { group.iter().map(|x| x.conn.id.clone()).collect() };
        f.evidence = ordered.iter().take(MAX_RULE_EVIDENCE).map(|x| connection_evidence(x.conn, now)).collect();
        Some(f)
    }
}

pub fn connection_evidence(c: &ActiveConnectionDto, now: Ts) -> IdsEvidence {
    IdsEvidence {
        time: Some(now),
        client_ip: Some(c.client_ip.clone()),
        peer_ip: Some(c.peer_ip.clone()),
        port: c.port,
        protocol: Some(c.protocol.clone()),
        domain: c.domain.clone(),
        application: Some(c.application.clone()),
        tx_bytes: Some(c.tx_bytes),
        rx_bytes: Some(c.rx_bytes),
        connections: Some(c.connection_count),
        state: c.tcp_state.clone(),
        country: c.country_code.clone(),
        note: if c.is_inbound { Some("inbound (port forward)".into()) } else { None },
    }
}

pub fn client_key_of(c: &ActiveConnectionDto) -> String {
    c.client_mac.as_ref().map(|m| m.to_uppercase()).unwrap_or_else(|| normalize_ip(&c.client_ip).unwrap_or_else(|| c.client_ip.clone()))
}

// ---------------------------------------------------------------- rule set

pub struct IdsRule {
    pub id: String,
    pub title: String,
    pub source: String,
    pub description: String,
    pub severity: i32,
    pub enabled: bool,
    pub detector: bool,
    pub params: RuleParams,
    pub connection: Option<ConnectionRule>,
}

pub struct IdsRuleSet {
    pub rules: Vec<IdsRule>,
    pub lists: RuleLists,
    empty: RuleParams,
}

static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,49}$").unwrap());

impl IdsRuleSet {
    pub fn default_json() -> Value {
        serde_json::from_str(EMBEDDED_RULES).expect("embedded ids-rules.json")
    }

    pub fn find(&self, id: &str) -> Option<&IdsRule> {
        self.rules.iter().find(|r| r.id == id)
    }
    pub fn is_enabled(&self, id: &str) -> bool {
        self.find(id).is_none_or(|r| r.enabled)
    }
    pub fn params(&self, id: &str) -> &RuleParams {
        self.find(id).map(|r| &r.params).unwrap_or(&self.empty)
    }
    pub fn severity_of(&self, id: &str, fallback: i32) -> i32 {
        self.find(id).map(|r| r.severity).unwrap_or(fallback)
    }
    pub fn connection_rules(&self) -> impl Iterator<Item = &ConnectionRule> {
        self.rules.iter().filter(|r| r.enabled).filter_map(|r| r.connection.as_ref())
    }

    pub fn parse(root: &Value) -> R<Self> {
        let Value::Object(root) = root else { return err("the file must contain a JSON object") };
        for k in root.keys() {
            if !k.starts_with('_') && !matches!(k.as_str(), "lists" | "rules" | "$schema") {
                return err(format!("{k}: unknown top-level key (expected lists, rules)"));
            }
        }
        let lists = match root.get("lists") {
            None | Some(Value::Null) => RuleLists::parse(None)?,
            Some(Value::Object(o)) => RuleLists::parse(Some(o))?,
            Some(_) => return err("lists: must be an object"),
        };
        let Some(Value::Array(arr)) = root.get("rules") else { return err("rules: must be an array") };
        let mut rules = vec![];
        let mut ids = HashSet::new();
        for (i, n) in arr.iter().enumerate() {
            let Value::Object(obj) = n else { return err(format!("rules[{i}]: must be an object")) };
            let id = obj.get("id").and_then(|v| v.as_str());
            let path = match id {
                Some(id) => format!("rules[{i}] ({id})"),
                None => format!("rules[{i}]"),
            };
            let Some(id) = id.filter(|id| ID_RE.is_match(id)) else {
                return err(format!("{path}.id: required, at most 50 lowercase letters, digits and '-'"));
            };
            if !ids.insert(id.to_string()) {
                return err(format!("{path}.id: duplicate rule id"));
            }
            rules.push(Self::parse_rule(id, obj, &path, &lists)?);
        }
        for r in rules.iter().filter_map(|r| r.connection.as_ref()) {
            for o in &r.suppressed_by {
                if !ids.contains(o) {
                    return err(format!("rules ({}).suppressedBy: unknown rule '{o}'", r.id));
                }
            }
        }
        Ok(IdsRuleSet { rules, lists, empty: RuleParams::default() })
    }

    fn parse_rule(id: &str, obj: &Map<String, Value>, path: &str, lists: &RuleLists) -> R<IdsRule> {
        let detector = as_bool(obj.get("detector"), &format!("{path}.detector"))?.unwrap_or(false);
        let Some(sev_text) = as_str(obj.get("severity"), &format!("{path}.severity"))? else {
            return err(format!("{path}.severity: required"));
        };
        let severity = RuleSeverity::parse(sev_text, &format!("{path}.severity"), !detector)?;
        if detector {
            for k in obj.keys() {
                if !k.starts_with('_') && !COMMON_KEYS.contains(&k.as_str()) {
                    return err(format!("{path}.{k}: not used by detector rules (they only take {})", COMMON_KEYS.join(", ")));
                }
            }
        } else if obj.get("params").is_some() {
            return err(format!("{path}.params: only detector rules take params"));
        }
        let Some(title) = as_str(obj.get("title"), &format!("{path}.title"))? else { return err(format!("{path}.title: required")) };
        Ok(IdsRule {
            id: id.to_string(),
            title: title.to_string(),
            source: as_str(obj.get("source"), &format!("{path}.source"))?.map(str::to_string).unwrap_or_else(|| {
                if detector { "Other".into() } else { "Connections".into() }
            }),
            description: as_str(obj.get("description"), &format!("{path}.description"))?.unwrap_or("").to_string(),
            severity: severity.0.unwrap_or(CRITICAL),
            enabled: as_bool(obj.get("enabled"), &format!("{path}.enabled"))?.unwrap_or(true),
            detector,
            params: if detector { RuleParams::parse(id, obj.get("params").and_then(|p| p.as_object()), path, lists)? } else { RuleParams::default() },
            connection: if detector { None } else { Some(ConnectionRule::compile(id, severity, obj, path, lists)?) },
        })
    }

    /// Merges a rules file over the built-in rules. Overrides of retired rules are skipped, so a file
    /// written for an older version still loads.
    pub fn merge(defaults: &Value, overlay: &Value) -> R<Value> {
        let mut result = defaults.clone();
        let Value::Object(ov) = overlay else { return err("the file must contain a JSON object") };
        for (key, value) in ov {
            if key.starts_with('_') || key == "$schema" {
                continue;
            }
            match key.as_str() {
                "lists" => {
                    let Value::Object(ol) = value else { return err("lists: must be an object") };
                    let r = result.as_object_mut().unwrap();
                    if !r.get("lists").is_some_and(|l| l.is_object()) {
                        r.insert("lists".into(), Value::Object(Map::new()));
                    }
                    let lists = r.get_mut("lists").unwrap().as_object_mut().unwrap();
                    for (name, items) in ol {
                        if let Some(target) = name.strip_suffix('+') {
                            match (lists.get_mut(target), items) {
                                (Some(Value::Array(existing)), Value::Array(extra)) => existing.extend(extra.iter().cloned()),
                                _ => return err(format!("lists.{name}: can only append an array to an existing array list '{target}'")),
                            }
                        } else if items.is_null() {
                            lists.remove(name);
                        } else {
                            lists.insert(name.clone(), items.clone());
                        }
                    }
                }
                "rules" => {
                    let Value::Array(or) = value else { return err("rules: must be an array") };
                    let r = result.as_object_mut().unwrap();
                    if !r.get("rules").is_some_and(|l| l.is_array()) {
                        r.insert("rules".into(), Value::Array(vec![]));
                    }
                    let rules = r.get_mut("rules").unwrap().as_array_mut().unwrap();
                    for (i, patch) in or.iter().enumerate() {
                        let id = patch.as_object().and_then(|o| o.get("id")).and_then(|v| v.as_str());
                        let Some(id) = id else { return err(format!("rules[{i}]: each override needs an \"id\"")) };
                        if RETIRED_RULES.contains(&id) {
                            continue;
                        }
                        match rules.iter_mut().find(|r| r.get("id").and_then(|v| v.as_str()) == Some(id)) {
                            Some(existing) => merge_patch(existing, patch),
                            None => rules.push(patch.clone()),
                        }
                    }
                }
                _ => return err(format!("{key}: unknown top-level key (expected lists, rules)")),
            }
        }
        Ok(result)
    }
}

fn merge_patch(target: &mut Value, patch: &Value) {
    let (Some(t), Some(p)) = (target.as_object_mut(), patch.as_object()) else { return };
    for (k, v) in p {
        if v.is_null() {
            t.remove(k);
        } else if v.is_object() && t.get(k).is_some_and(|e| e.is_object()) {
            merge_patch(t.get_mut(k).unwrap(), v);
        } else {
            t.insert(k.clone(), v.clone());
        }
    }
}

// ---------------------------------------------------------------- store

#[derive(Clone, Debug)]
pub struct RuleFileStatus {
    pub path: Option<String>,
    pub exists: bool,
    pub loaded_at: Ts,
    pub file_modified_at: Option<Ts>,
    pub error: Option<String>,
    pub customized_rules: Vec<String>,
}

struct StoreState {
    rules: Arc<IdsRuleSet>,
    effective: Value,
    status: RuleFileStatus,
    stamp: (bool, Option<SystemTime>, u64),
}

pub struct IdsRuleStore {
    path: Option<PathBuf>,
    state: ArcSwap<StoreState>,
    lock: Mutex<()>,
}

static DEFAULT_SET: LazyLock<Arc<IdsRuleSet>> =
    LazyLock::new(|| Arc::new(IdsRuleSet::parse(&IdsRuleSet::default_json()).expect("built-in IDS rules must be valid")));

fn default_state(path: Option<&PathBuf>) -> StoreState {
    StoreState {
        rules: DEFAULT_SET.clone(),
        effective: IdsRuleSet::default_json(),
        status: RuleFileStatus {
            path: path.map(|p| p.display().to_string()),
            exists: false,
            loaded_at: Utc::now(),
            file_modified_at: None,
            error: None,
            customized_rules: vec![],
        },
        stamp: (false, None, 0),
    }
}

impl IdsRuleStore {
    pub fn new(path: Option<String>) -> Self {
        let path = path.filter(|p| !p.is_empty()).map(|p| std::path::absolute(&p).unwrap_or_else(|_| PathBuf::from(p)));
        let s = IdsRuleStore { state: ArcSwap::from_pointee(default_state(path.as_ref())), path, lock: Mutex::new(()) };
        s.reload();
        s
    }

    pub fn current(&self) -> Arc<IdsRuleSet> {
        self.state.load().rules.clone()
    }
    pub fn status(&self) -> RuleFileStatus {
        self.state.load().status.clone()
    }
    pub fn effective_json(&self) -> String {
        serde_json::to_string_pretty(&self.state.load().effective).unwrap_or_default()
    }

    fn stamp(&self) -> (bool, Option<SystemTime>, u64) {
        match self.path.as_ref().and_then(|p| std::fs::metadata(p).ok()) {
            Some(m) if m.is_file() => (true, m.modified().ok(), m.len()),
            _ => (false, None, 0),
        }
    }

    pub fn reload_if_changed(&self) -> bool {
        if self.path.is_none() || self.stamp() == self.state.load().stamp {
            return false;
        }
        self.reload();
        true
    }

    pub fn reload(&self) -> RuleFileStatus {
        let _g = self.lock.lock();
        let stamp = self.stamp();
        let Some(path) = self.path.clone().filter(|_| stamp.0) else {
            if self.state.load().stamp.0 {
                tracing::info!("IDS rules file {:?} is gone; using the built-in rules", self.path);
            }
            let mut d = default_state(self.path.as_ref());
            d.stamp = stamp;
            self.state.store(Arc::new(d));
            return self.status();
        };
        let modified: Option<Ts> = stamp.1.map(chrono::DateTime::<Utc>::from);
        let result: Result<(IdsRuleSet, Value, Vec<String>), String> = (|| {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let overlay: Value = serde_json::from_str(&strip_jsonc(&text)).map_err(|e| format!("Invalid JSON at line {}: {e}", e.line()))?;
            if !overlay.is_object() {
                return Err("the file must contain a JSON object".to_string());
            }
            let merged = IdsRuleSet::merge(&IdsRuleSet::default_json(), &overlay).map_err(|e| e.0)?;
            let rules = IdsRuleSet::parse(&merged).map_err(|e| e.0)?;
            let customized = overlay
                .get("rules")
                .and_then(|r| r.as_array())
                .map(|a| a.iter().filter_map(|r| r.get("id").and_then(|v| v.as_str()).map(str::to_string)).collect())
                .unwrap_or_default();
            Ok((rules, merged, customized))
        })();
        match result {
            Ok((rules, merged, customized)) => {
                tracing::info!("Loaded IDS rules from {} ({} customised, {} total)", path.display(), customized.len(), rules.rules.len());
                self.state.store(Arc::new(StoreState {
                    rules: Arc::new(rules),
                    effective: merged,
                    status: RuleFileStatus {
                        path: Some(path.display().to_string()),
                        exists: true,
                        loaded_at: Utc::now(),
                        file_modified_at: modified,
                        error: None,
                        customized_rules: customized,
                    },
                    stamp,
                }));
            }
            Err(e) => {
                tracing::warn!("IDS rules file {} was not loaded, keeping the previous rules: {e}", path.display());
                let cur = self.state.load();
                let mut status = cur.status.clone();
                status.path = Some(path.display().to_string());
                status.exists = true;
                status.file_modified_at = modified;
                status.error = Some(e);
                self.state.store(Arc::new(StoreState { rules: cur.rules.clone(), effective: cur.effective.clone(), status, stamp }));
            }
        }
        self.status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_rules_parse() {
        let s = IdsRuleSet::parse(&IdsRuleSet::default_json()).unwrap();
        assert_eq!(s.rules.len(), 33);
        assert!(s.connection_rules().count() >= 15);
        assert!(!s.params(rule_ids::ADDRESS_LIST).strings("patterns").is_empty());
    }
    #[test]
    fn merge_and_patterns() {
        let o: Value = serde_json::from_str(&strip_jsonc(r#"{ "rules": [ { "id": "dns-doh", "enabled": false }, ], // c
            "lists": { "miningDomains+": ["pool.example.net"] } }"#))
        .unwrap();
        let m = IdsRuleSet::merge(&IdsRuleSet::default_json(), &o).unwrap();
        let s = IdsRuleSet::parse(&m).unwrap();
        assert!(!s.is_enabled("dns-doh"));
        assert!(matches_pattern("port-scanners", "port-scan*"));
        assert!(!matches_pattern("xport-scanners", "port-scan*"));
        assert!(matches_pattern("tor-exit", "tor-*"));
        assert_eq!(fmt_2(2.5), "2.5");
        assert_eq!(fmt_2(3.0), "3");
    }
}
