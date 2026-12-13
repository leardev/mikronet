//! Mikrotik SwitchOS devices: HTTP Digest + JavaScript-object `.b` endpoints.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{anyhow, bail};
use md5::{Digest, Md5};
use regex::Regex;

use super::types::*;

#[derive(Debug, Clone)]
pub enum JsValue {
    Int(i64),
    Str(String),
    List(Vec<JsValue>),
    Raw(String),
}

pub type JsObject = HashMap<String, JsValue>;

static PROP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\w+):((?:\[[^\]]*\]|'[^']*'|0x[\da-fA-F]+|\d+))(?:,|$)").unwrap());
static OBJ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^}]+\}").unwrap());
static ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:'[^']*'|0x[\da-fA-F]+|\d+)").unwrap());
static DIGEST_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(\w+)="?([^",]+)"?"#).unwrap());

/// More ports than any switch has. The count comes from the device, and looping to a corrupt one never ends.
pub(super) const MAX_PORTS: i64 = 256;

fn parse_scalar(v: &str) -> JsValue {
    if let Some(digits) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X"))
        && let Ok(h) = i64::from_str_radix(digits, 16)
    {
        return JsValue::Int(h);
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return JsValue::Str(v[1..v.len() - 1].to_string());
    }
    if let Ok(n) = v.parse::<i64>() {
        return JsValue::Int(n);
    }
    JsValue::Raw(v.to_string())
}

fn parse_value(v: &str) -> JsValue {
    if v.starts_with('[') && v.len() >= 2 {
        let inner = &v[1..v.len() - 1];
        return JsValue::List(ITEM_RE.find_iter(inner).map(|m| parse_scalar(m.as_str().trim())).collect());
    }
    parse_scalar(v)
}

pub fn parse_js_object(input: &str) -> JsObject {
    let mut s = input.trim();
    s = s.strip_prefix('{').unwrap_or(s);
    s = s.strip_suffix('}').unwrap_or(s);
    let mut out = JsObject::new();
    for c in PROP_RE.captures_iter(s) {
        out.insert(c[1].to_string(), parse_value(c[2].trim()));
    }
    out
}

pub fn parse_js_array(input: &str) -> Vec<JsObject> {
    let mut s = input.trim();
    s = s.strip_prefix('[').unwrap_or(s);
    s = s.strip_suffix(']').unwrap_or(s);
    if s.trim().is_empty() {
        return vec![];
    }
    OBJ_RE.find_iter(s).map(|m| parse_js_object(m.as_str())).collect()
}

pub fn decode_hex_string(v: Option<&JsValue>) -> String {
    let Some(JsValue::Str(h)) = v else { return String::new() };
    if h.is_empty() {
        return String::new();
    }
    let Ok(bytes) = hex::decode(h) else { return String::new() };
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim().to_string()
}

pub fn decode_mac(v: Option<&JsValue>) -> Option<String> {
    let Some(JsValue::Str(h)) = v else { return None };
    if h.len() != 12 || !h.is_ascii() {
        return None;
    }
    Some((0..6).map(|i| h[i * 2..i * 2 + 2].to_uppercase()).collect::<Vec<_>>().join(":"))
}

pub fn decode_ip(v: Option<&JsValue>) -> Option<String> {
    let Some(JsValue::Int(ip)) = v else { return None };
    if *ip == 0 {
        return None;
    }
    Some(format!("{}.{}.{}.{}", ip & 0xFF, (ip >> 8) & 0xFF, (ip >> 16) & 0xFF, (ip >> 24) & 0xFF))
}

pub fn get_long(o: &JsObject, k: &str, def: i64) -> i64 {
    match o.get(k) {
        Some(JsValue::Int(i)) => *i,
        _ => def,
    }
}

fn get_list<'a>(o: &'a JsObject, k: &str) -> &'a [JsValue] {
    match o.get(k) {
        Some(JsValue::List(l)) => l,
        _ => &[],
    }
}

fn get_long_list(o: &JsObject, k: &str) -> Vec<i64> {
    get_list(o, k).iter().map(|v| if let JsValue::Int(i) = v { *i } else { 0 }).collect()
}

fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

pub struct SwOsClient {
    http: reqwest::Client,
}

impl SwOsClient {
    pub fn new() -> Self {
        SwOsClient {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .pool_max_idle_per_host(0)
                .http1_only()
                .build()
                .unwrap_or_default(),
        }
    }

    async fn fetch_raw(&self, base: &str, path: &str, user: &str, pass: &str) -> anyhow::Result<String> {
        let url = format!("{base}{path}");
        let probe = self.http.get(&url).send().await?;
        if probe.status() == reqwest::StatusCode::OK {
            return Ok(probe.text().await?);
        }
        let status = probe.status();
        let header = probe.headers().get("www-authenticate").and_then(|h| h.to_str().ok()).map(str::to_string);
        let _ = probe.text().await;
        if status != reqwest::StatusCode::UNAUTHORIZED {
            bail!("SwOS {path}: unexpected status {status}");
        }
        let header = header.ok_or_else(|| anyhow!("SwOS {path}: 401 but no WWW-Authenticate header"))?;
        let (mut realm, mut nonce, mut qop) = (None, None, None);
        for c in DIGEST_RE.captures_iter(&header) {
            match c[1].to_lowercase().as_str() {
                "realm" => realm = Some(c[2].to_string()),
                "nonce" => nonce = Some(c[2].to_string()),
                "qop" => qop = Some(c[2].to_string()),
                _ => {}
            }
        }
        let realm = realm.ok_or_else(|| anyhow!("Digest: missing realm"))?;
        let nonce = nonce.ok_or_else(|| anyhow!("Digest: missing nonce"))?;
        let ha1 = md5_hex(&format!("{user}:{realm}:{pass}"));
        let ha2 = md5_hex(&format!("GET:{path}"));
        let cnonce = &uuid::Uuid::new_v4().simple().to_string()[..16];
        let nc = "00000001";
        let auth = if qop.as_deref().is_some_and(|q| q.contains("auth")) {
            let resp = md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"));
            format!(
                "Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{path}\", cnonce=\"{cnonce}\", nc={nc}, qop=auth, response=\"{resp}\""
            )
        } else {
            let resp = md5_hex(&format!("{ha1}:{nonce}:{ha2}"));
            format!("Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{path}\", response=\"{resp}\"")
        };
        let r = self.http.get(&url).header("Authorization", auth).send().await?;
        if r.status() == reqwest::StatusCode::UNAUTHORIZED {
            bail!("SwOS {path}: authentication failed");
        }
        Ok(r.error_for_status()?.text().await?)
    }

    pub async fn fetch_object(&self, base: &str, path: &str, u: &str, p: &str) -> anyhow::Result<JsObject> {
        Ok(parse_js_object(&self.fetch_raw(base, path, u, p).await?))
    }

    pub async fn fetch_array(&self, base: &str, path: &str, u: &str, p: &str) -> anyhow::Result<Vec<JsObject>> {
        Ok(parse_js_array(&self.fetch_raw(base, path, u, p).await?))
    }
}

impl Default for SwOsClient {
    fn default() -> Self {
        Self::new()
    }
}

fn port_name(names: &[JsValue], i: i64, port_count: i64, sfp_offset: i64, sfp_count: i64) -> String {
    let mut name = if i >= 0 && (i as usize) < names.len() {
        decode_hex_string(Some(&names[i as usize]))
    } else {
        format!("Port{}", i + 1)
    };
    if name.trim().is_empty() && i >= 0 && i < port_count {
        name = if i >= sfp_offset && i < sfp_offset + sfp_count { format!("SFP{}", i - sfp_offset + 1) } else { format!("Port{}", i + 1) };
    }
    name
}

pub async fn poll(ctx: &DevicePollContext<'_>) -> anyhow::Result<DevicePollResult> {
    let d = ctx.device;
    let base = format!("http://{}:{}", d.host, d.port);
    let c = SwOsClient::new();
    let (u, p) = (d.username.as_str(), ctx.password.as_str());
    let sys = c.fetch_object(&base, "/sys.b", u, p).await?;
    let model = decode_hex_string(sys.get("brd"));
    let version = decode_hex_string(sys.get("ver"));
    let serial = decode_hex_string(sys.get("sid"));
    let mac = decode_mac(sys.get("mac"));
    let uptime = get_long(&sys, "upt", 0) / 100;
    let ip = decode_ip(sys.get("ip"));

    let link = c.fetch_object(&base, "/link.b", u, p).await?;
    let port_count = get_long(&link, "prt", 0).clamp(0, MAX_PORTS);
    let sfp_count = get_long(&link, "sfp", 0).clamp(0, MAX_PORTS);
    let sfp_offset = get_long(&link, "sfpo", port_count - sfp_count).clamp(0, MAX_PORTS);
    let link_bits = get_long(&link, "lnk", 0);
    let names = get_list(&link, "nm").to_vec();

    let mut lan = CiSet::new();
    let mut own = CiSet::new();
    if let Some(ip) = &ip {
        own.insert(ip);
    }
    for i in 0..port_count {
        let name = if (i as usize) < names.len() {
            let n = decode_hex_string(Some(&names[i as usize]));
            if n.trim().is_empty() {
                if i >= sfp_offset && i < sfp_offset + sfp_count { format!("SFP{}", i - sfp_offset + 1) } else { format!("Port{}", i + 1) }
            } else {
                n
            }
        } else {
            format!("Port{}", i + 1)
        };
        if i < 63 && (link_bits & (1i64 << i)) != 0 {
            lan.insert(&name);
        }
    }
    // Port statistics are read (like the .NET poller) but not reported
    if let Ok(stats) = c.fetch_object(&base, "/stats.b", u, p).await {
        let _ = (get_long_list(&stats, "rb"), get_long_list(&stats, "tb"));
    }

    let mut arp = vec![];
    if let Ok(hosts) = c.fetch_array(&base, "/!dhost.b", u, p).await {
        for h in hosts {
            let Some(hmac) = decode_mac(h.get("adr")) else { continue };
            let idx = get_long(&h, "prt", 0);
            let iface = if idx >= 0 && idx < port_count {
                port_name(&names, idx, port_count, sfp_offset, sfp_count)
            } else {
                format!("Port{}", idx.saturating_add(1))
            };
            if mac.as_ref().is_some_and(|m| m.eq_ignore_ascii_case(&hmac)) {
                continue;
            }
            let norm = hmac.replace(':', "").to_uppercase();
            let known = ctx.known_mac_ips.and_then(|k| k.get(&norm));
            let ip4 = known.map(|k| k.ip4.clone());
            let mut all = CiSet::new();
            if let Some(i) = &ip4 {
                all.insert(i);
            }
            arp.push(PolledArpEntry {
                mac_address: hmac,
                is_complete: ip4.is_some(),
                ip_address: ip4,
                ipv6_addresses: known.and_then(|k| k.ip6.clone()),
                interface: Some(iface),
                hostname: known.and_then(|k| k.hostname.clone()),
                all_ipv4_addresses: all,
                link_local_ipv6: None,
            });
        }
    }
    Ok(DevicePollResult {
        model: Some(model),
        firmware_version: Some(version),
        serial_number: Some(serial),
        mac_address: mac,
        uptime_seconds: Some(uptime),
        arp_entries: arp,
        lan_interfaces: lan,
        own_ip_addresses: own,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse() {
        let o = parse_js_object("{id:'4353533332362d3234472d32532b',upt:0x1234,ip:0x0564080a,nm:['506f727431','']}");
        assert_eq!(decode_hex_string(o.get("id")), "CSS326-24G-2S+");
        assert_eq!(get_long(&o, "upt", 0), 0x1234);
        assert_eq!(decode_ip(o.get("ip")).as_deref(), Some("10.8.100.5"));
        assert_eq!(get_list(&o, "nm").len(), 2);
        let a = parse_js_array("[{adr:'744d2820005f',prt:0x01},{adr:'744d2820005e',prt:0x02}]");
        assert_eq!(a.len(), 2);
        assert_eq!(decode_mac(a[0].get("adr")).as_deref(), Some("74:4D:28:20:00:5F"));
    }

    #[test]
    fn non_ascii_replies_do_not_panic() {
        let o = parse_js_object("{a:'é',b:['é','ü'],mac:'éééééé'}");
        assert!(matches!(o.get("a"), Some(JsValue::Str(s)) if s == "é"));
        assert_eq!(decode_mac(o.get("mac")), None);
    }

    fn int(o: &JsObject, k: &str) -> i64 {
        match o.get(k) {
            Some(JsValue::Int(i)) => *i,
            other => panic!("{k}: expected int, got {other:?}"),
        }
    }

    fn string(o: &JsObject, k: &str) -> String {
        match o.get(k) {
            Some(JsValue::Str(v)) => v.clone(),
            other => panic!("{k}: expected string, got {other:?}"),
        }
    }

    #[test]
    fn parse_js_object_parses_system_response() {
        let o = parse_js_object(
            "{upt:0x4181ce91,mac:'744d2820005f',brd:'4353533332362d3234472d32532b',ver:'322e3138',temp:0x00000037,ip:0x0564080a}",
        );
        assert_eq!(int(&o, "upt"), 0x4181ce91);
        assert_eq!(string(&o, "mac"), "744d2820005f");
        assert_eq!(string(&o, "brd"), "4353533332362d3234472d32532b");
        assert_eq!(int(&o, "temp"), 0x37);
        assert_eq!(int(&o, "ip"), 0x0564080a);
    }

    #[test]
    fn parse_js_object_parses_array_values() {
        let o = parse_js_object("{prt:0x1a,sfp:0x02,nm:['537769746368203033','506f72742032']}");
        assert_eq!(int(&o, "prt"), 0x1a);
        assert_eq!(int(&o, "sfp"), 0x02);
        let names: Vec<String> = get_list(&o, "nm")
            .iter()
            .map(|v| if let JsValue::Str(s) = v { s.clone() } else { panic!("{v:?}") })
            .collect();
        assert_eq!(names, ["537769746368203033", "506f72742032"]);
    }

    #[test]
    fn parse_js_array_parses_dynamic_hosts() {
        let a = parse_js_array("[{adr:'789a18d571a6',vid:0x0001,prt:0x18},{adr:'fc671f8c8043',vid:0x0096,prt:0x00}]");
        assert_eq!(a.len(), 2);
        assert_eq!(string(&a[0], "adr"), "789a18d571a6");
        assert_eq!(int(&a[0], "vid"), 1);
        assert_eq!(int(&a[0], "prt"), 0x18);
        assert_eq!(string(&a[1], "adr"), "fc671f8c8043");
        assert_eq!(int(&a[1], "vid"), 0x96);
    }

    #[test]
    fn parse_js_array_empty() {
        assert!(parse_js_array("[]").is_empty());
    }

    #[test]
    fn decode_hex_string_decodes_utf8() {
        let s = |v: &str| decode_hex_string(Some(&JsValue::Str(v.into())));
        assert_eq!(s("4353533332362d3234472d32532b"), "CSS326-24G-2S+");
        assert_eq!(s("737730312e6578616d706c652e636f6d"), "sw01.example.com");
        assert_eq!(s("322e3138"), "2.18");
        assert_eq!(decode_hex_string(None), "");
        assert_eq!(s(""), "");
    }

    #[test]
    fn decode_mac_formats_correctly() {
        assert_eq!(decode_mac(Some(&JsValue::Str("744d2820005f".into()))).as_deref(), Some("74:4D:28:20:00:5F"));
        assert_eq!(decode_mac(Some(&JsValue::Str("short".into()))), None);
        assert_eq!(decode_mac(None), None);
    }

    #[test]
    fn decode_ip_is_little_endian() {
        assert_eq!(decode_ip(Some(&JsValue::Int(0x0564080a))).as_deref(), Some("10.8.100.5"));
        assert_eq!(decode_ip(Some(&JsValue::Int(0))), None);
        assert_eq!(decode_ip(None), None);
    }

    #[test]
    fn get_long_returns_value_or_default() {
        let o = JsObject::from([("upt".to_string(), JsValue::Int(100)), ("str".to_string(), JsValue::Str("text".into()))]);
        assert_eq!(get_long(&o, "upt", 0), 100);
        assert_eq!(get_long(&o, "missing", 0), 0);
        assert_eq!(get_long(&o, "missing", 42), 42);
        assert_eq!(get_long(&o, "str", 0), 0); // a non-number returns the default
    }

    #[test]
    fn get_long_list_returns_values() {
        let o = parse_js_object("{spd:[0x02,0x07,0x03]}");
        assert_eq!(get_long_list(&o, "spd"), [2, 7, 3]);
    }

    #[test]
    fn parse_js_object_keeps_bitmask_values() {
        let o = parse_js_object("{en:0x030002c1,lnk:0x030002c1}");
        let en = int(&o, "en");
        assert_ne!(en & 1, 0); // port 1 (bit 0)
        assert_ne!(en & (1 << 6), 0); // port 7 (bit 6)
    }
}
