//! Shared network helpers and the cached forward resolver.

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use dashmap::DashMap;

/// User-Agent of every request to an outside service, so their operators can tell what is calling them.
pub static USER_AGENT: LazyLock<String> =
    LazyLock::new(|| format!("MikroNet/{} (+https://github.com/leardev/mikronet)", *crate::version::APP_VERSION));

pub fn is_link_local_ip(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => {
            let b = v4.octets();
            b[0] == 169 && b[1] == 254
        }
        Ok(IpAddr::V6(v6)) => {
            let b = v6.octets();
            b[0] == 0xFE && (b[1] & 0xC0) == 0x80
        }
        Err(_) => false,
    }
}

/// First octet of a MAC in any common notation ("aa:bb:…", "aa-bb-…", "aabb.cc…", "aabbcc…").
fn mac_first_octet(mac: &str) -> Option<u8> {
    u8::from_str_radix(mac.trim().get(..2)?, 16).ok()
}

/// Locally administered bit (0x02) of the first octet set: VMs, containers, randomized addresses.
pub fn is_locally_administered_mac(mac: &str) -> bool {
    mac_first_octet(mac).is_some_and(|b| b & 0x02 != 0)
}

/// Locally administered unicast MAC: the randomized private Wi-Fi addresses phones and laptops use.
pub fn is_randomized_mac(mac: &str) -> bool {
    mac_first_octet(mac).is_some_and(|b| b & 0x02 != 0 && b & 0x01 == 0)
}

/// A MAC MikroNet makes up for a client without one (a router's own row, a lease without a MAC).
pub fn is_placeholder_mac(mac: &str) -> bool {
    let u = mac.to_uppercase();
    u.starts_with("02:00:") || u.starts_with("02:01:") || u.starts_with("02:FF:")
}

/// A client's private (randomized) MAC; MikroNet's own placeholders don't count.
pub fn is_randomized_client_mac(mac: &str) -> bool {
    is_randomized_mac(mac) && !is_placeholder_mac(mac)
}

/// Canonical text form of an IP address for use as a lookup key: trims, drops a `/prefix`, `[brackets]`
/// and a `%zone`, and maps IPv4-mapped IPv6 (`::ffff:a.b.c.d`) to plain IPv4. `None` if not an IP.
pub fn normalize_ip(raw: &str) -> Option<String> {
    let mut t = raw.trim();
    if let Some(i) = t.find('/') {
        t = &t[..i];
    }
    if let Some(inner) = t.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
        t = inner;
    }
    if let Some(i) = t.find('%') {
        t = &t[..i];
    }
    let addr: IpAddr = t.parse().ok()?;
    Some(match addr {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => v6.to_string(),
        },
        v4 => v4.to_string(),
    })
}

/// The first and last address of a network (`10.0.0.0/24`), a range (`10.0.0.5-10.0.0.9`) or a single address.
pub fn address_range(spec: &str) -> Option<(IpAddr, IpAddr)> {
    let (first, last) = match spec.split_once('-') {
        Some((a, b)) => (a.trim().parse().ok()?, b.trim().parse().ok()?),
        None => match spec.trim().parse::<ipnet::IpNet>() {
            Ok(net) => (net.network(), net.broadcast()),
            Err(_) => spec.trim().parse().map(|ip| (ip, ip)).ok()?,
        },
    };
    (first.is_ipv4() == last.is_ipv4() && first <= last).then_some((first, last))
}

pub fn is_in_range(ip: &IpAddr, (first, last): &(IpAddr, IpAddr)) -> bool {
    ip.is_ipv4() == first.is_ipv4() && first <= ip && ip <= last
}

/// LAN-side address: loopback, RFC 1918, CGNAT (100.64/10), link-local, IPv6 ULA (fc00::/7) or site-local.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(*ip, IpAddr::V4),
        a => *a,
    };
    if ip.is_loopback() {
        return true;
    }
    match ip {
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            (s & 0xffc0) == 0xfe80 || (s & 0xffc0) == 0xfec0 || (s & 0xfe00) == 0xfc00
        }
        IpAddr::V4(v4) => {
            let b = v4.octets();
            match b[0] {
                10 => true,
                172 => (16..=31).contains(&b[1]),
                192 => b[1] == 168,
                169 => b[1] == 254,
                100 => (64..=127).contains(&b[1]),
                _ => false,
            }
        }
    }
}

pub fn is_public_ip_str(ip: &str) -> bool {
    ip.parse::<IpAddr>().map(|a| is_public_ip(&a)).unwrap_or(false)
}

pub fn is_public_ip(addr: &IpAddr) -> bool {
    let addr = match addr {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => *addr,
        },
        a => *a,
    };
    match addr {
        IpAddr::V6(v6) => (v6.octets()[0] & 0xE0) == 0x20,
        IpAddr::V4(v4) => {
            let b = v4.octets();
            match b[0] {
                0 | 10 | 127 => false,
                x if x >= 224 => false,
                100 => b[1] < 64 || b[1] > 127,
                169 => b[1] != 254,
                172 => b[1] < 16 || b[1] > 31,
                192 => b[1] != 168,
                _ => true,
            }
        }
    }
}

const TTL: Duration = Duration::from_secs(300);
static CACHE: LazyLock<DashMap<String, (Vec<IpAddr>, Instant)>> = LazyLock::new(DashMap::new);

/// Forward lookup with a 5-minute in-process cache; IP literals pass straight through.
pub async fn resolve_cached(host: &str) -> std::io::Result<Vec<IpAddr>> {
    resolve_with(host, Instant::now(), |h| async move {
        Ok(tokio::net::lookup_host((h.as_str(), 0)).await?.map(|s| s.ip()).collect())
    })
    .await
}

/// [`resolve_cached`] with the clock and the resolver passed in. Failed and empty answers are not
/// cached.
async fn resolve_with<F, Fut>(host: &str, now: Instant, lookup: F) -> std::io::Result<Vec<IpAddr>>
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = std::io::Result<Vec<IpAddr>>>,
{
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    let key = host.to_lowercase();
    if let Some(e) = CACHE.get(&key)
        && e.1 > now
    {
        return Ok(e.0.clone());
    }
    let addrs = lookup(host.to_string()).await?;
    if !addrs.is_empty() {
        CACHE.insert(key, (addrs.clone(), now + TTL));
    }
    Ok(addrs)
}

/// Bounded concurrency for outbound resolutions.
pub static ICON_FETCH_GATE: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(8));
pub static PTR_LOOKUP_GATE: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(PTR_LOOKUP_CONCURRENCY));
pub const PTR_LOOKUP_CONCURRENCY: usize = 16;

/// The host name of the first PTR record in a reverse lookup.
pub fn first_ptr(lookup: &hickory_resolver::lookup::Lookup) -> Option<&hickory_proto::rr::Name> {
    lookup.answers().iter().find_map(|r| match &r.data {
        hickory_proto::rr::RData::PTR(ptr) => Some(&ptr.0),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_ranges() {
        let ends = |spec: &str| address_range(spec).map(|(a, b)| (a.to_string(), b.to_string()));
        let of = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(ends("10.0.0.5/24"), of("10.0.0.0", "10.0.0.255"));
        assert_eq!(ends("10.0.0.5 - 10.0.0.9"), of("10.0.0.5", "10.0.0.9"));
        assert_eq!(ends("2001:db8::7"), of("2001:db8::7", "2001:db8::7"));
        assert_eq!(ends("2001:db8::/126"), of("2001:db8::", "2001:db8::3"));
        for wrong in ["10.0.0.0/33", "10.0.0.9-10.0.0.5", "10.0.0.5-2001:db8::7", "nas", "AA-BB-CC-00-00-01", ""] {
            assert_eq!(ends(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn public() {
        assert!(is_public_ip_str("8.8.8.8"));
        assert!(!is_public_ip_str("192.168.1.1"));
        assert!(!is_public_ip_str("100.64.0.1"));
        assert!(is_public_ip_str("2a00:1450::1"));
        assert!(!is_public_ip_str("fd00::1"));
        assert!(is_locally_administered_mac("02:00:00:00:00:01"));
        assert!(!is_locally_administered_mac("00:0C:42:00:00:01"));
    }

    #[test]
    fn link_local_ip() {
        let cases = [
            ("169.254.1.1", true),
            ("169.254.0.0", true),
            ("169.254.255.255", true),
            ("192.168.1.1", false),
            ("10.0.0.1", false),
            ("fe80::1", true),
            ("fe80::abcd:1234", true),
            ("2001:db8::1", false),
            ("::1", false),
            ("not-an-ip", false),
            ("", false),
        ];
        for (ip, expected) in cases {
            assert_eq!(is_link_local_ip(ip), expected, "{ip}");
        }
    }

    #[test]
    fn locally_administered_mac() {
        let cases = [
            ("02:00:00:00:00:01", true),  // locally administered (bit 1 set)
            ("06:AA:BB:CC:DD:EE", true),
            ("0A:00:00:00:00:01", true),
            ("00:11:22:33:44:55", false), // universally administered
            ("04:00:00:00:00:01", false), // bit 2 set, not bit 1
            ("A4:83:E7:12:34:56", false), // typical real NIC
            ("02-00-00-00-00-01", true),  // dash separator
            ("00-11-22-33-44-55", false),
            ("", false),
            ("X", false),
            ("03:00:00:00:00:01", true), // multicast, but the bit is set
            ("02aa.bbcc.ddee", true),    // Cisco notation
            ("é2:00:00:00:00:01", false), // not a char boundary at 2
        ];
        for (mac, expected) in cases {
            assert_eq!(is_locally_administered_mac(mac), expected, "{mac}");
        }
    }

    #[test]
    fn randomized_mac() {
        let cases = [
            ("02:2A:00:60:20:4E", true), // randomized private Wi-Fi address
            ("DA:A1:19:00:00:01", true),
            ("3e:22:fb:00:00:01", true),
            ("00:0C:42:12:34:56", false), // Mikrotik OUI
            ("B8:27:EB:00:00:01", false),
            ("03:00:00:00:00:01", false), // multicast, not a host
            ("", false),
            ("zz:00:00:00:00:00", false),
        ];
        for (mac, expected) in cases {
            assert_eq!(is_randomized_mac(mac), expected, "{mac}");
        }
    }

    #[test]
    fn normalize_ip_canonicalizes_keys() {
        let cases = [
            (" 10.0.0.1 ", Some("10.0.0.1")),
            ("10.0.0.1/24", Some("10.0.0.1")),
            ("FE80::1%bridge", Some("fe80::1")),
            ("[2001:DB8::1]", Some("2001:db8::1")),
            ("2001:db8::1/64", Some("2001:db8::1")),
            ("::ffff:192.168.1.5", Some("192.168.1.5")),
            ("", None),
            ("host.example", None),
        ];
        for (raw, expected) in cases {
            assert_eq!(normalize_ip(raw).as_deref(), expected, "{raw}");
        }
    }

    #[test]
    fn private_ip() {
        for ip in [
            "10.0.0.1", "172.16.0.1", "172.31.255.255", "192.168.1.100", "127.0.0.1", "169.254.1.1", "100.64.0.1", "100.127.255.255",
            "::1", "fe80::1", "fec0::1", "fd12:3456::1", "fc00::1", "::ffff:10.0.0.1",
        ] {
            assert!(is_private_ip(&ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "192.169.0.1", "100.128.0.1", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(!is_private_ip(&ip.parse().unwrap()), "{ip}");
        }
    }

    // The cache is process-wide, so these use names no other test resolves

    fn ips(v: &[&str]) -> Vec<IpAddr> {
        v.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[tokio::test]
    async fn repeated_lookups_hit_the_resolver_once() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let lookup = |_: String| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Ok(ips(&["157.240.0.35"])) }
        };
        let now = Instant::now();
        let first = resolve_with("cache-hit.test", now, lookup).await.unwrap();
        let second = resolve_with("CACHE-HIT.test", now, lookup).await.unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(first, second);
    }

    #[tokio::test]
    async fn failed_or_empty_answers_are_not_cached() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let empty = |_: String| {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Ok(vec![]) }
        };
        let now = Instant::now();
        assert!(resolve_with("empty-answer.test", now, empty).await.unwrap().is_empty());
        assert!(resolve_with("empty-answer.test", now, empty).await.unwrap().is_empty());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);

        let failing = |_: String| async { Err(std::io::Error::other("SERVFAIL")) };
        assert!(resolve_with("throws.test", now, failing).await.is_err());
        let recovered = resolve_with("throws.test", now, |_| async { Ok(ips(&["127.0.0.1"])) }).await.unwrap();
        assert_eq!(recovered, ips(&["127.0.0.1"]));
    }

    #[tokio::test]
    async fn answers_expire_after_the_ttl() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let lookup = |_: String| {
            let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            async move { Ok(ips(&[&format!("10.0.0.{n}")])) }
        };
        let start = Instant::now();
        resolve_with("expiry.test", start, lookup).await.unwrap();
        let still_cached = resolve_with("expiry.test", start + TTL - Duration::from_secs(1), lookup).await.unwrap();
        let refreshed = resolve_with("expiry.test", start + TTL + Duration::from_secs(1), lookup).await.unwrap();
        assert_eq!(still_cached, ips(&["10.0.0.1"]));
        assert_eq!(refreshed, ips(&["10.0.0.2"]));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn callers_cannot_corrupt_the_cached_answer() {
        let lookup = |_: String| async { Ok(ips(&["192.0.2.1", "192.0.2.2"])) };
        let now = Instant::now();
        let mut first = resolve_with("mutation.test", now, lookup).await.unwrap();
        first[0] = "203.0.113.66".parse().unwrap();
        let third = resolve_with("mutation.test", now, lookup).await.unwrap();
        assert_eq!(third, ips(&["192.0.2.1", "192.0.2.2"]));
    }

    #[tokio::test]
    async fn ip_literals_skip_the_resolver() {
        let result = resolve_with("2001:db8::1", Instant::now(), |_| async { panic!("must not resolve") }).await.unwrap();
        assert_eq!(result, ips(&["2001:db8::1"]));
    }

    #[test]
    fn user_agent() {
        assert_eq!(*USER_AGENT, "MikroNet/dev (+https://github.com/leardev/mikronet)");
        assert!(reqwest::header::HeaderValue::from_str(&USER_AGENT).is_ok());
    }
}
