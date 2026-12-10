//! Names for destination addresses from the router's DNS cache.
//!
//! A lookup of `teams.microsoft.com` is cached as a CNAME chain that ends in an address record
//! for a CDN name (`s-0005.dual-s-msedge.net`). The address alone names the CDN; following the
//! CNAME records backwards gives the name the client asked for, which names the service.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dashmap::DashMap;

const MAX_CNAME_HOPS: usize = 8;
const MAX_ALIASES: usize = 100_000;
/// How long a CNAME seen in one dump is used for addresses in later dumps.
const ALIAS_TTL: Duration = Duration::from_secs(3600);

/// The name shown for an address, and what it was derived from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsName {
    /// The name the client looked up (or the PTR name).
    pub name: String,
    /// The address record's own name when `name` reached it through CNAME records.
    pub cname_target: Option<String>,
    pub from_ptr: bool,
}

impl DnsName {
    /// The address record's own name. LAN clients are named by it, not by an alias pointing at it.
    pub fn record_name(self) -> String {
        self.cname_target.unwrap_or(self.name)
    }
}

/// One record from `/ip/dns/cache/all` or `/ip/dns/static`, lower-cased.
#[derive(Debug, PartialEq, Eq)]
pub enum DnsRecord {
    Address { name: String, ip: String },
    Cname { name: String, target: String },
}

/// Parses a cache or static row. Static entries without a type are address records.
pub fn parse_record(row: &HashMap<String, String>) -> Option<DnsRecord> {
    let name = row.get("name")?.trim_end_matches('.').to_lowercase();
    match row.get("type").map(String::as_str).unwrap_or("A") {
        "A" | "AAAA" => {
            let ip = row.get("data").or(row.get("address"))?.to_lowercase();
            Some(DnsRecord::Address { name, ip })
        }
        "CNAME" => {
            let target = row.get("data").or(row.get("cname"))?.trim_end_matches('.').to_lowercase();
            (!target.is_empty() && target != name).then_some(DnsRecord::Cname { name, target })
        }
        _ => None,
    }
}

/// CNAME records kept across dumps: CNAME and address records expire independently, so one dump
/// can hold an address whose CNAME was seen in an earlier one.
#[derive(Default)]
pub struct CnameAliases(DashMap<String, (Option<String>, Instant)>);

impl CnameAliases {
    /// Turns one dump of cache and static rows into (address, name) pairs.
    pub fn resolve_dump(&self, rows: &[HashMap<String, String>], now: Instant) -> Vec<(String, DnsName)> {
        let records: Vec<DnsRecord> = rows.iter().filter_map(parse_record).collect();
        self.update(
            records.iter().filter_map(|r| match r {
                DnsRecord::Cname { name, target } => Some((name.as_str(), target.as_str())),
                DnsRecord::Address { .. } => None,
            }),
            now,
        );
        records
            .iter()
            .filter_map(|r| match r {
                DnsRecord::Address { name, ip } => Some((ip.clone(), self.name_for(name, now))),
                DnsRecord::Cname { .. } => None,
            })
            .collect()
    }

    /// Records one dump's CNAMEs. A target that several names point at (a shared CDN edge) gets
    /// no alias: any one of them would name the other services' traffic too.
    pub fn update<'a>(&self, cnames: impl IntoIterator<Item = (&'a str, &'a str)>, now: Instant) {
        if self.0.len() > MAX_ALIASES {
            self.0.retain(|_, (_, seen)| now.duration_since(*seen) < ALIAS_TTL);
            if self.0.len() > MAX_ALIASES {
                self.0.clear();
            }
        }
        let mut by_target: HashMap<&str, Vec<&str>> = HashMap::new();
        for (alias, target) in cnames {
            let aliases = by_target.entry(target).or_default();
            if !aliases.contains(&alias) {
                aliases.push(alias);
            }
        }
        for (target, aliases) in by_target {
            let sole = match aliases.as_slice() {
                [only] => Some(only.to_string()),
                _ => None,
            };
            self.0.insert(target.to_string(), (sole, now));
        }
    }

    /// The name at the start of the CNAME chain that ends in `name`, if any.
    pub fn origin(&self, name: &str, now: Instant) -> Option<String> {
        let mut chain = vec![name.to_string()];
        while chain.len() <= MAX_CNAME_HOPS {
            let prev = self.0.get(chain.last()?.as_str()).and_then(|e| {
                let (alias, seen) = e.value();
                alias.clone().filter(|_| now.duration_since(*seen) < ALIAS_TTL)
            });
            let Some(prev) = prev else { break };
            if chain.contains(&prev) {
                break;
            }
            chain.push(prev);
        }
        (chain.len() > 1).then(|| chain.pop()).flatten()
    }

    /// The name for an address record: the name the client asked for, with the record's own name
    /// as the CNAME target when they differ.
    pub fn name_for(&self, record_name: &str, now: Instant) -> DnsName {
        match self.origin(record_name, now) {
            Some(origin) => DnsName { name: origin, cname_target: Some(record_name.to_string()), from_ptr: false },
            None => DnsName { name: record_name.to_string(), cname_target: None, from_ptr: false },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn named(name: &str, target: Option<&str>) -> DnsName {
        DnsName { name: name.into(), cname_target: target.map(str::to_string), from_ptr: false }
    }

    #[test]
    fn parses_cache_and_static_rows() {
        assert_eq!(
            parse_record(&row(&[("name", "WWW.Shop.test"), ("type", "CNAME"), ("data", "shop.cdn.test.")])),
            Some(DnsRecord::Cname { name: "www.shop.test".into(), target: "shop.cdn.test".into() })
        );
        assert_eq!(
            parse_record(&row(&[("name", "edge1.cdn.test"), ("type", "AAAA"), ("data", "2001:DB8::1")])),
            Some(DnsRecord::Address { name: "edge1.cdn.test".into(), ip: "2001:db8::1".into() })
        );
        // static entries: no type means A, CNAME target in `cname`
        assert_eq!(
            parse_record(&row(&[("name", "nas.lan"), ("address", "192.0.2.5")])),
            Some(DnsRecord::Address { name: "nas.lan".into(), ip: "192.0.2.5".into() })
        );
        assert_eq!(
            parse_record(&row(&[("name", "files.lan"), ("type", "CNAME"), ("cname", "nas.lan")])),
            Some(DnsRecord::Cname { name: "files.lan".into(), target: "nas.lan".into() })
        );
        assert_eq!(parse_record(&row(&[("name", "x.test"), ("type", "PTR"), ("data", "y.test")])), None);
        assert_eq!(parse_record(&row(&[("name", "x.test"), ("type", "CNAME"), ("data", "x.test")])), None);
        assert_eq!(parse_record(&row(&[("type", "A"), ("data", "192.0.2.1")])), None);
    }

    #[test]
    fn resolves_a_dump_back_to_the_queried_names() {
        let a = CnameAliases::default();
        let now = Instant::now();
        let rows = [
            row(&[("name", "www.shop.test"), ("type", "CNAME"), ("data", "www.shop.test.edgekey.test")]),
            row(&[("name", "www.shop.test.edgekey.test"), ("type", "CNAME"), ("data", "edge1.cdn.test")]),
            row(&[("name", "edge1.cdn.test"), ("type", "A"), ("data", "192.0.2.10")]),
            row(&[("name", "edge1.cdn.test"), ("type", "AAAA"), ("data", "2001:DB8::10")]),
            row(&[("name", "plain.test"), ("type", "A"), ("data", "192.0.2.20")]),
            row(&[("name", "nas.lan"), ("address", "192.0.2.5")]),
        ];
        assert_eq!(
            a.resolve_dump(&rows, now),
            vec![
                ("192.0.2.10".to_string(), named("www.shop.test", Some("edge1.cdn.test"))),
                ("2001:db8::10".to_string(), named("www.shop.test", Some("edge1.cdn.test"))),
                ("192.0.2.20".to_string(), named("plain.test", None)),
                ("192.0.2.5".to_string(), named("nas.lan", None)),
            ]
        );
        // clients are named by the record itself, connections by the queried name
        assert_eq!(named("www.shop.test", Some("edge1.cdn.test")).record_name(), "edge1.cdn.test");
        assert_eq!(named("nas.lan", None).record_name(), "nas.lan");
    }

    #[test]
    fn keeps_cnames_from_earlier_dumps_for_an_hour() {
        let a = CnameAliases::default();
        let now = Instant::now();
        a.update([("app.shop.test", "edge2.cdn.test")], now);
        a.update([], now);
        assert_eq!(a.origin("edge2.cdn.test", now + Duration::from_secs(60)).as_deref(), Some("app.shop.test"));
        assert_eq!(a.origin("edge2.cdn.test", now + ALIAS_TTL), None);
    }

    #[test]
    fn a_target_shared_by_several_names_gets_none() {
        let a = CnameAliases::default();
        let now = Instant::now();
        a.update([("mail.one.test", "mx.host.test")], now);
        assert_eq!(a.origin("mx.host.test", now).as_deref(), Some("mail.one.test"));
        // a second name now points at the same target: neither may name the other's traffic
        a.update([("mail.two.test", "mx.host.test"), ("mail.one.test", "mx.host.test")], now);
        assert_eq!(a.name_for("mx.host.test", now), named("mx.host.test", None));
        // listed twice (cache and static) is still one name
        a.update([("mail.two.test", "mx.host.test"), ("mail.two.test", "mx.host.test")], now);
        assert_eq!(a.origin("mx.host.test", now).as_deref(), Some("mail.two.test"));
    }

    #[test]
    fn stops_on_loops_and_long_chains() {
        let now = Instant::now();
        let a = CnameAliases::default();
        a.update([("a.test", "b.test"), ("b.test", "a.test")], now);
        assert_eq!(a.origin("b.test", now).as_deref(), Some("a.test"));
        let long = CnameAliases::default();
        let names: Vec<String> = (0..20).map(|i| format!("n{i}.test")).collect();
        long.update(names.windows(2).map(|w| (w[0].as_str(), w[1].as_str())), now);
        assert_eq!(long.origin("n19.test", now).as_deref(), Some(format!("n{}.test", 19 - MAX_CNAME_HOPS).as_str()));
    }
}
