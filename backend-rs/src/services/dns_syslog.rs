//! UDP listener for RouterOS DNS syslog lines ("query from <ip>: #<id> <domain>. <type>").

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::Utc;
use regex::Regex;
use socket2::{Domain, Socket, Type};
use sqlx::{Postgres, QueryBuilder};

use crate::state::AppCtx;

static QUERY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)query from ([\d.a-fA-F:]+):\s+#\d+\s+([\w._-]+?)\.?\s+(\w{1,10})\s*$").unwrap());

/// Parses one syslog payload into (client ip, domain, query type).
pub fn parse(message: &str) -> Option<(IpAddr, String, String)> {
    let c = QUERY_RE.captures(message)?;
    let domain = c[2].trim_end_matches('.').to_lowercase();
    let qtype = c[3].to_uppercase();
    let ip: IpAddr = crate::services::net::normalize_ip(&c[1])?.parse().ok()?;
    if domain.ends_with(".in-addr.arpa") || domain.ends_with(".ip6.arpa") {
        return None;
    }
    Some((ip, domain, qtype))
}

/// Listens on IPv6 and IPv4; only on IPv4 where the host has no IPv6.
fn listen(port: u16) -> std::io::Result<tokio::net::UdpSocket> {
    let bind = |domain, address: SocketAddr| -> std::io::Result<tokio::net::UdpSocket> {
        let s = Socket::new(domain, Type::DGRAM, None)?;
        if address.is_ipv6() {
            s.set_only_v6(false)?;
        }
        s.set_nonblocking(true)?;
        s.bind(&address.into())?;
        tokio::net::UdpSocket::from_std(s.into())
    };
    bind(Domain::IPV6, (Ipv6Addr::UNSPECIFIED, port).into()).or_else(|_| bind(Domain::IPV4, (Ipv4Addr::UNSPECIFIED, port).into()))
}

pub async fn run(ctx: AppCtx) {
    let port = ctx.config.dns_syslog_port;
    let sock = match listen(port) {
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
            if (state.dns() || state.security())
                && let Some((ip, domain, qtype)) = parse(&msg)
                && ctx.clients.get().await.is_local(&ip)
            {
                let ip = ip.to_string();
                if state.dns() {
                    batch.push((Utc::now(), ip.clone(), domain.clone(), qtype.clone()));
                }
                if state.security() {
                    ctx.ext.ids.observe_dns_query(&ctx, &ip, &domain, &qtype);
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
    #[tokio::test]
    async fn listens_on_both_families() {
        let sock = super::listen(0).unwrap();
        let port = sock.local_addr().unwrap().port();
        let mut buf = [0u8; 8];
        for (from, to) in [("127.0.0.1:0", "127.0.0.1"), ("[::1]:0", "::1")] {
            // Not every test machine has IPv6
            let Ok(client) = tokio::net::UdpSocket::bind(from).await else { continue };
            client.send_to(b"hi", (to, port)).await.unwrap();
            let (n, _) = tokio::time::timeout(std::time::Duration::from_secs(5), sock.recv_from(&mut buf)).await.expect(to).unwrap();
            assert_eq!(&buf[..n], b"hi");
        }
    }

    #[test]
    fn parses() {
        let r = super::parse("<14>Jan 15 14:23:45 router dns,info: query from 192.168.1.100: #12345 google.com. A").unwrap();
        assert_eq!(r, ("192.168.1.100".parse().unwrap(), "google.com".into(), "A".into()));
        let r = super::parse("dns,info: query from 2001:DB8:1:2::5: #7 example.org. AAAA").unwrap();
        assert_eq!(r, ("2001:db8:1:2::5".parse().unwrap(), "example.org".into(), "AAAA".into()));
        assert!(super::parse("query from 192.168.1.1: #1 1.1.168.192.in-addr.arpa. PTR").is_none());
    }
}
