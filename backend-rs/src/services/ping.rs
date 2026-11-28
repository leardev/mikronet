//! Shared ICMP echo helper (System.Net.NetworkInformation.Ping equivalent).

use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::Duration;

/// One ICMP client per address family for the whole process. surge-ping 0.8's `Client::drop`
/// marks the shared reply map as destroyed whenever *any* clone is dropped, so clients must never
/// be cloned or dropped: pingers only borrow these. Initialised on first use inside the (single)
/// tokio runtime, because creating a client spawns its receive task.
static CLIENTS: OnceLock<(Option<surge_ping::Client>, Option<surge_ping::Client>)> = OnceLock::new();

fn client(v6: bool) -> Option<&'static surge_ping::Client> {
    let (v4, v6c) = CLIENTS.get_or_init(|| {
        let v4 = surge_ping::Client::new(&surge_ping::Config::default())
            .map_err(|e| tracing::warn!("ICMPv4 socket unavailable, pings will fail: {e}"))
            .ok();
        let v6c = surge_ping::Client::new(&surge_ping::Config::builder().kind(surge_ping::ICMP::V6).build())
            .map_err(|e| tracing::debug!("ICMPv6 socket unavailable: {e}"))
            .ok();
        (v4, v6c)
    });
    if v6 { v6c.as_ref() } else { v4.as_ref() }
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

#[cfg(test)]
mod tests {
    /// Needs network access: `./build.sh cargo test --lib ping -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn pings_public_resolvers() {
        // Each host twice: surge-ping clients used to be destroyed after the first ping
        for host in ["1.1.1.1", "8.8.8.8", "1.1.1.1", "8.8.8.8"] {
            let r = super::ping(host.parse().unwrap(), std::time::Duration::from_secs(3)).await;
            println!("{host}: {r:?}");
            assert!(r.is_ok(), "{host}: {r:?}");
        }
    }
}
