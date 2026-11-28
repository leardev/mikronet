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
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![ip]);
    }
    let key = host.to_lowercase();
    if let Some(e) = CACHE.get(&key) {
        if e.1 > Instant::now() {
            return Ok(e.0.clone());
        }
    }
    let addrs: Vec<IpAddr> = tokio::net::lookup_host((host, 0)).await?.map(|s| s.ip()).collect();
    if !addrs.is_empty() {
        CACHE.insert(key, (addrs.clone(), Instant::now() + TTL));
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
}
