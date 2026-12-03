//! Shared ICMP echo helper (System.Net.NetworkInformation.Ping equivalent).

use std::net::IpAddr;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// One ICMP client per address family for the whole process. surge-ping 0.8's `Client::drop`
/// marks the shared reply map as destroyed whenever *any* clone is dropped, so clients must never
/// be cloned or dropped: pingers only borrow these. Created on first use inside the (single) tokio
/// runtime, because creating a client spawns its receive task.
///
/// Only a successfully opened socket is kept; a failure is retried (and logged) at most once a
/// minute, so a pod that gains the permission later recovers without a restart.
static V4: OnceLock<surge_ping::Client> = OnceLock::new();
static V6: OnceLock<surge_ping::Client> = OnceLock::new();
static LAST_FAILURE: Mutex<[Option<Instant>; 2]> = Mutex::new([None, None]);
static LAST_ERROR: Mutex<[String; 2]> = Mutex::new([String::new(), String::new()]);
const RETRY: Duration = Duration::from_secs(60);

fn client(v6: bool) -> Result<&'static surge_ping::Client, String> {
    let (cell, i, family) = if v6 { (&V6, 1, "ICMPv6") } else { (&V4, 0, "ICMPv4") };
    if let Some(c) = cell.get() {
        return Ok(c);
    }
    {
        let last = LAST_FAILURE.lock().unwrap();
        if last[i].is_some_and(|t| t.elapsed() < RETRY) {
            return Err(LAST_ERROR.lock().unwrap()[i].clone());
        }
    }
    let config = if v6 { surge_ping::Config::builder().kind(surge_ping::ICMP::V6).build() } else { surge_ping::Config::default() };
    match surge_ping::Client::new(&config) {
        Ok(c) => {
            let kind = if i32::from(c.get_socket().get_type()) == libc::SOCK_DGRAM { "an unprivileged datagram" } else { "a raw" };
            tracing::info!("{family} probes use {kind} socket");
            // A concurrent first call may have won the race; the loser's client is simply dropped
            // (it was never cloned, so nothing else shares its reply map).
            Ok(cell.get_or_init(|| c))
        }
        Err(e) => {
            // Same fallback order as .NET's Ping: unprivileged ICMP socket first (needs the GID in
            // net.ipv4.ping_group_range), then a raw socket (needs CAP_NET_RAW).
            let msg = format!(
                "ICMP not permitted ({e}): allow net.ipv4.ping_group_range for the container's group or grant CAP_NET_RAW"
            );
            if v6 {
                tracing::debug!("{family} socket unavailable: {msg}");
            } else {
                tracing::warn!("{family} socket unavailable, latency and watchdog pings will fail: {msg}");
            }
            LAST_FAILURE.lock().unwrap()[i] = Some(Instant::now());
            LAST_ERROR.lock().unwrap()[i] = msg.clone();
            Err(msg)
        }
    }
}

/// True while this process may not send IPv4 pings at all, so failed probes say nothing about the network.
pub fn unavailable() -> bool {
    V4.get().is_none() && LAST_FAILURE.lock().unwrap()[0].is_some()
}

/// One echo request; Ok(round trip in whole milliseconds) or Err(status text).
pub async fn ping(addr: IpAddr, timeout: Duration) -> Result<f64, String> {
    let c = client(addr.is_ipv6())?;
    let mut p = c.pinger(addr, surge_ping::PingIdentifier(rand::random())).await;
    p.timeout(timeout);
    match p.ping(surge_ping::PingSequence(rand::random()), &[0u8; 32]).await {
        Ok((_, rtt)) => Ok(rtt.as_millis() as f64),
        Err(surge_ping::SurgeError::Timeout { .. }) => Err("TimedOut".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Warns about a failed probe at most every five minutes per host, so a broken setup is visible in
/// the logs without one line per poll. Timeouts are normal for down hosts and stay silent.
pub fn report_failure(host: &str, target: IpAddr, err: &str) {
    static SEEN: LazyLock<dashmap::DashMap<String, Instant>> = LazyLock::new(Default::default);
    if err == "TimedOut" {
        return;
    }
    let now = Instant::now();
    let mut fresh = false;
    SEEN.entry(host.to_string())
        .and_modify(|t| {
            if t.elapsed() >= Duration::from_secs(300) {
                *t = now;
                fresh = true;
            }
        })
        .or_insert_with(|| {
            fresh = true;
            now
        });
    if fresh {
        tracing::warn!("Ping to {host} ({target}) failed: {err}");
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
