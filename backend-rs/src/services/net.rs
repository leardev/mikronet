//! Shared network helpers and the cached forward resolver.

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use dashmap::DashMap;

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

pub fn is_locally_administered_mac(mac: &str) -> bool {
    if mac.len() < 2 {
        return false;
    }
    let sep = if mac.contains(':') { ':' } else { '-' };
    let Some(idx) = mac.find(sep) else { return false };
    let first = &mac[..idx];
    if first.len() != 2 {
        return false;
    }
    u8::from_str_radix(first, 16).map(|b| b & 0x02 != 0).unwrap_or(false)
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
    if let Some(e) = CACHE.get(&key) {
        if e.1 > now {
            return Ok(e.0.clone());
        }
    }
    let addrs = lookup(host.to_string()).await?;
    if !addrs.is_empty() {
        CACHE.insert(key, (addrs.clone(), now + TTL));
    }
    Ok(addrs)
}

/// Bounded concurrency for outbound resolutions.
pub static ICON_FETCH_GATE: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(8));
pub static PTR_LOOKUP_GATE: LazyLock<tokio::sync::Semaphore> = LazyLock::new(|| tokio::sync::Semaphore::new(4));

#[cfg(test)]
mod tests {
    use super::*;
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
        ];
        for (mac, expected) in cases {
            assert_eq!(is_locally_administered_mac(mac), expected, "{mac}");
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
}
