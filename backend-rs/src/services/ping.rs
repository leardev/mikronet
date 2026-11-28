//! Shared ICMP echo helper (System.Net.NetworkInformation.Ping equivalent).

use std::net::IpAddr;
use std::sync::LazyLock;
use std::time::Duration;

use parking_lot::Mutex;

static CLIENTS: LazyLock<Mutex<Option<(Option<surge_ping::Client>, Option<surge_ping::Client>)>>> = LazyLock::new(|| Mutex::new(None));

fn client(v6: bool) -> Option<surge_ping::Client> {
    let mut g = CLIENTS.lock();
    if g.is_none() {
        let v4 = surge_ping::Client::new(&surge_ping::Config::default()).ok();
        let v6c = surge_ping::Client::new(&surge_ping::Config::builder().kind(surge_ping::ICMP::V6).build()).ok();
        if v4.is_none() {
            tracing::warn!("ICMP sockets unavailable — pings will fail");
        }
        *g = Some((v4, v6c));
    }
    let (a, b) = g.as_ref().unwrap();
    if v6 { b.clone() } else { a.clone() }
}

/// One echo request; Ok(round trip in whole milliseconds) or Err(status text).
pub async fn ping(addr: IpAddr, timeout: Duration) -> Result<f64, String> {
    let c = client(addr.is_ipv6()).ok_or_else(|| "ICMP not permitted".to_string())?;
    let mut p = c.pinger(addr, surge_ping::PingIdentifier(rand::random())).await;
    p.timeout(timeout);
    match p.ping(surge_ping::PingSequence(rand::random()), &[0u8; 32]).await {
        Ok((_, rtt)) => Ok(rtt.as_millis() as f64),
        Err(surge_ping::SurgeError::Timeout { .. }) => Err("TimedOut".into()),
        Err(e) => Err(e.to_string()),
    }
}
