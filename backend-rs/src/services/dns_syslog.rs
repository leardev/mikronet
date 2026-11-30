//! UDP listener for RouterOS DNS syslog lines ("query from <ip>: #<id> <domain>. <type>").

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::Utc;
use regex::Regex;
use sqlx::{Postgres, QueryBuilder};

use crate::state::AppCtx;

static QUERY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)query from ([\d.a-fA-F:]+):\s+#\d+\s+([\w._-]+?)\.?\s+(\w{1,10})\s*$").unwrap());

pub fn is_private_ip(ip: &IpAddr) -> bool {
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

/// Parses one syslog payload into (client ip, domain, query type).
pub fn parse(message: &str) -> Option<(String, String, String)> {
    let c = QUERY_RE.captures(message)?;
    let ip = c[1].to_string();
    let domain = c[2].trim_end_matches('.').to_lowercase();
    let qtype = c[3].to_uppercase();
    let parsed: IpAddr = ip.parse().ok()?;
    if !is_private_ip(&parsed) {
        return None;
    }
    if domain.ends_with(".in-addr.arpa") || domain.ends_with(".ip6.arpa") {
        return None;
    }
    Some((ip, domain, qtype))
}

pub async fn run(ctx: AppCtx) {
    let port = ctx.config.dns_syslog_port;
    let sock = match tokio::net::UdpSocket::bind(("0.0.0.0", port)).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!("DNS syslog listener could not bind UDP :{port}: {e}");
            return;
        }
    };
    tracing::info!("DNS syslog listener started on UDP :{port}");
    let mut batch: Vec<(chrono::DateTime<Utc>, String, String, String)> = Vec::with_capacity(200);
    let mut last_flush = Instant::now();
    let mut buf = vec![0u8; 65536];
    loop {
        let recv = tokio::time::timeout(Duration::from_secs(2), sock.recv_from(&mut buf)).await;
        if let Ok(Ok((n, _))) = recv {
            let msg = String::from_utf8_lossy(&buf[..n]);
            let state = ctx.modules.current();
            if state.dns() || state.security() {
                if let Some((ip, domain, qtype)) = parse(&msg) {
                    if state.dns() {
                        batch.push((Utc::now(), ip.clone(), domain.clone(), qtype.clone()));
                    }
                    if state.security() {
                        ctx.ext.ids.observe_dns_query(&ctx, &ip, &domain, &qtype);
                    }
                }
            }
        }
        if !batch.is_empty() && (batch.len() >= 100 || last_flush.elapsed() > Duration::from_secs(2)) {
            let rows = std::mem::take(&mut batch);
            last_flush = Instant::now();
            let mut qb: QueryBuilder<Postgres> =
                QueryBuilder::new(r#"INSERT INTO "DnsQueries" ("Timestamp","ClientIp","Domain","QueryType") "#);
            qb.push_values(&rows, |mut b, (t, ip, d, q)| {
                b.push_bind(t).push_bind(ip).push_bind(crate::polling::service::truncate(d, 255)).push_bind(q);
            });
            if let Err(e) = qb.build().execute(&ctx.db).await {
                tracing::warn!("Failed to flush DNS query batch ({} entries): {e}", rows.len());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        let r = super::parse("<14>Jan 15 14:23:45 router dns,info: query from 192.168.1.100: #12345 google.com. A").unwrap();
        assert_eq!(r, ("192.168.1.100".into(), "google.com".into(), "A".into()));
        assert!(super::parse("query from 8.8.8.8: #1 x.com. A").is_none());
        assert!(super::parse("query from 192.168.1.1: #1 1.1.168.192.in-addr.arpa. PTR").is_none());
    }
}
