//! DNS / ping change tracking (WatchdogService, WatchdogDnsResolver, WatchdogValueDiff).

use std::net::{IpAddr, SocketAddr};
use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};
use hickory_proto::op::{Message, MessageType, OpCode, Query, ResponseCode};
use hickory_proto::rr::{DNSClass, Name, RData, RecordType};
use uuid::Uuid;

use crate::models::{Ts, WatchdogTarget};
use crate::polling::service::truncate;
use crate::state::AppCtx;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DnsRecord {
    pub family: String,
    pub address: String,
}

pub fn parse_dns(value: Option<&str>) -> Vec<DnsRecord> {
    let mut out = vec![];
    let Some(v) = value.filter(|v| !v.trim().is_empty()) else { return out };
    for part in v.split('|').map(str::trim).filter(|p| !p.is_empty()) {
        match part.find(": ") {
            None => out.push(DnsRecord { family: String::new(), address: part.to_string() }),
            Some(i) => {
                let fam = part[..i].trim().to_string();
                for a in part[i + 2..].split(',').map(str::trim).filter(|a| !a.is_empty()) {
                    out.push(DnsRecord { family: fam.clone(), address: a.to_string() });
                }
            }
        }
    }
    out
}

fn distinct(v: Vec<DnsRecord>) -> Vec<DnsRecord> {
    let mut out: Vec<DnsRecord> = vec![];
    for r in v {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

pub fn render_diff(check_type: &str, prev: Option<&str>, cur: Option<&str>) -> String {
    let plain = || {
        let mut l = vec![];
        if let Some(p) = prev.filter(|p| !p.trim().is_empty()) {
            l.push(format!("- {p}"));
        }
        if let Some(c) = cur.filter(|c| !c.trim().is_empty()) {
            l.push(format!("+ {c}"));
        }
        l.join("\n")
    };
    if check_type != "Dns" {
        return plain();
    }
    let before = parse_dns(prev);
    let after = parse_dns(cur);
    if before.is_empty() && after.is_empty() {
        return plain();
    }
    let removed = distinct(before.iter().filter(|r| !after.contains(r)).cloned().collect());
    let added = distinct(after.iter().filter(|r| !before.contains(r)).cloned().collect());
    let unchanged = distinct(after.iter().filter(|r| before.contains(r)).cloned().collect());
    let width = before.iter().chain(after.iter()).map(|r| r.family.chars().count()).max().unwrap_or(0);
    let mut s = String::new();
    for (m, list) in [('-', &removed), ('+', &added), (' ', &unchanged)] {
        for r in list {
            s.push_str(&format!("{m} {:<width$}  {}\n", r.family, r.address));
        }
    }
    s.trim_end_matches('\n').to_string()
}

#[derive(Debug, Clone)]
pub struct FamilyResult {
    pub addresses: Vec<String>,
    pub conclusive: bool,
    pub error: Option<String>,
}

pub fn merge(prev: Option<&str>, v4: &FamilyResult, v6: &FamilyResult) -> (bool, Option<String>, Option<String>) {
    if !v4.conclusive && !v6.conclusive {
        return (false, None, Some(v4.error.clone().or(v6.error.clone()).unwrap_or_else(|| "No addresses returned".into())));
    }
    let previous = parse_dns(prev);
    let pick = |fam: &str| previous.iter().filter(|r| r.family == fam).map(|r| r.address.clone()).collect::<Vec<_>>();
    let a = if v4.conclusive { v4.addresses.clone() } else { pick("A") };
    let aaaa = if v6.conclusive { v6.addresses.clone() } else { pick("AAAA") };
    if a.is_empty() && aaaa.is_empty() {
        let err = if v4.conclusive && v6.conclusive {
            "No A or AAAA records".to_string()
        } else {
            v4.error.clone().or(v6.error.clone()).unwrap_or_else(|| "No addresses returned".into())
        };
        return (false, None, Some(err));
    }
    let mut parts = vec![];
    if !a.is_empty() {
        parts.push(format!("A: {}", a.join(", ")));
    }
    if !aaaa.is_empty() {
        parts.push(format!("AAAA: {}", aaaa.join(", ")));
    }
    (true, Some(parts.join(" | ")), None)
}

fn system_nameservers() -> Vec<SocketAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .filter_map(|s| s.trim().split('%').next()?.parse::<IpAddr>().ok())
        .map(|ip| SocketAddr::new(ip, 53))
        .collect()
}

pub fn parse_server(v: &str) -> Option<SocketAddr> {
    let v = v.trim();
    if let Ok(ip) = v.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, 53));
    }
    v.parse::<SocketAddr>().ok()
}

async fn query_once(server: SocketAddr, name: &Name, rt: RecordType) -> anyhow::Result<Message> {
    let mut m = Message::new();
    m.set_id(rand::random());
    m.set_message_type(MessageType::Query);
    m.set_op_code(OpCode::Query);
    m.set_recursion_desired(true);
    m.add_query(Query::query(name.clone(), rt).set_query_class(DNSClass::IN).clone());
    let bytes = m.to_vec()?;
    let bind: SocketAddr = if server.is_ipv6() { "[::]:0".parse()? } else { "0.0.0.0:0".parse()? };
    let sock = tokio::net::UdpSocket::bind(bind).await?;
    sock.send_to(&bytes, server).await?;
    let mut buf = vec![0u8; 4096];
    let n = tokio::time::timeout(StdDuration::from_secs(4), async {
        loop {
            let (n, from) = sock.recv_from(&mut buf).await?;
            if from == server {
                return anyhow::Ok(n);
            }
        }
    })
    .await
    .map_err(|_| anyhow::anyhow!("Query timed out"))??;
    Ok(Message::from_vec(&buf[..n])?)
}

pub async fn query_family(host: &str, rt: RecordType, server: Option<&str>) -> FamilyResult {
    let servers = match server.filter(|s| !s.trim().is_empty()) {
        Some(s) => match parse_server(s) {
            Some(a) => vec![a],
            None => {
                return FamilyResult { addresses: vec![], conclusive: false, error: Some(format!("DNS server '{s}' unusable: invalid address")) };
            }
        },
        None => system_nameservers(),
    };
    if servers.is_empty() {
        return FamilyResult { addresses: vec![], conclusive: false, error: Some("No system DNS servers configured".into()) };
    }
    let fqdn = if host.ends_with('.') { host.to_string() } else { format!("{host}.") };
    let Ok(name) = Name::from_ascii(&fqdn) else {
        return FamilyResult { addresses: vec![], conclusive: false, error: Some(format!("Invalid hostname '{host}'")) };
    };
    let mut last_err = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(StdDuration::from_millis(400)).await;
        }
        for s in &servers {
            match query_once(*s, &name, rt).await {
                Ok(resp) => {
                    if matches!(resp.response_code(), ResponseCode::NoError | ResponseCode::NXDomain) {
                        let mut addrs: Vec<String> = resp
                            .answers()
                            .iter()
                            .filter_map(|r| match r.data() {
                                Some(RData::A(a)) => Some(a.0.to_string()),
                                Some(RData::AAAA(a)) => Some(a.0.to_string()),
                                _ => None,
                            })
                            .collect();
                        addrs.sort();
                        return FamilyResult { addresses: addrs, conclusive: true, error: None };
                    }
                    last_err = Some(format!("{rt} query returned {}", resp.response_code()));
                }
                Err(e) => last_err = Some(e.to_string()),
            }
        }
    }
    FamilyResult { addresses: vec![], conclusive: false, error: Some(last_err.unwrap_or_else(|| format!("{rt} lookup failed"))) }
}

struct Probe {
    success: bool,
    value: Option<String>,
    latency: Option<f64>,
    error: Option<String>,
}

async fn probe(t: &WatchdogTarget) -> Probe {
    match t.check_type.as_str() {
        "Dns" => {
            let v4 = query_family(&t.hostname, RecordType::A, t.dns_server.as_deref()).await;
            let v6 = query_family(&t.hostname, RecordType::AAAA, t.dns_server.as_deref()).await;
            let (ok, value, err) = merge(t.last_value.as_deref(), &v4, &v6);
            Probe { success: ok, value, latency: None, error: err }
        }
        "Ping" => {
            let addr = match t.hostname.parse::<IpAddr>() {
                Ok(a) => Some(a),
                Err(_) => tokio::net::lookup_host((t.hostname.as_str(), 0)).await.ok().and_then(|mut i| i.next()).map(|s| s.ip()),
            };
            let Some(addr) = addr else {
                return Probe { success: false, value: None, latency: None, error: Some("No such host is known.".into()) };
            };
            let mut replies = vec![];
            let mut last = None;
            for _ in 0..3 {
                match crate::services::ping::ping(addr, StdDuration::from_secs(3)).await {
                    Ok(ms) => replies.push(ms),
                    Err(e) => last = Some(e),
                }
            }
            if replies.is_empty() {
                return Probe { success: false, value: None, latency: None, error: Some(last.unwrap_or_else(|| "No reply".into())) };
            }
            let avg = replies.iter().sum::<f64>() / replies.len() as f64;
            Probe { success: true, value: Some(format!("{avg:.1} ms")), latency: Some(avg), error: None }
        }
        _ => Probe { success: false, value: None, latency: None, error: Some("Unsupported check type".into()) },
    }
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(10)).await;
    loop {
        if ctx.modules.get().await.watchdog() {
            if let Err(e) = run_due(&ctx).await {
                tracing::error!("Watchdog cycle failed: {e:#}");
            }
        }
        tokio::time::sleep(StdDuration::from_secs(5)).await;
    }
}

async fn run_due(ctx: &AppCtx) -> anyhow::Result<()> {
    let now = Utc::now();
    let targets = sqlx::query_as::<_, WatchdogTarget>(r#"SELECT * FROM "WatchdogTargets" WHERE "Enabled""#).fetch_all(&ctx.db).await?;
    for mut t in targets {
        let due = t.last_checked_at.is_none_or(|l| now - l >= Duration::seconds(t.check_interval_seconds.max(10) as i64));
        if due {
            check_target(ctx, &mut t).await?;
        }
    }
    Ok(())
}

pub async fn run_single(ctx: &AppCtx, id: Uuid) -> anyhow::Result<bool> {
    let Some(mut t) = sqlx::query_as::<_, WatchdogTarget>(r#"SELECT * FROM "WatchdogTargets" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?
    else {
        return Ok(false);
    };
    check_target(ctx, &mut t).await?;
    Ok(true)
}

async fn check_target(ctx: &AppCtx, t: &mut WatchdogTarget) -> anyhow::Result<()> {
    let mut p = probe(t).await;
    let needs_confirm = t.last_checked_at.is_some()
        && (p.success != t.last_success || (t.check_type == "Dns" && p.success && p.value != t.last_value));
    if needs_confirm {
        tokio::time::sleep(StdDuration::from_secs(3)).await;
        p = probe(t).await;
    }
    let now = Utc::now();
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"INSERT INTO "WatchdogChecks" ("WatchdogTargetId","Timestamp","Success","LatencyMs","Value","Error") VALUES ($1,$2,$3,$4,$5,$6)"#)
        .bind(t.id)
        .bind(now)
        .bind(p.success)
        .bind(p.latency)
        .bind(p.value.as_deref().map(|v| truncate(v, 2000)))
        .bind(p.error.as_deref().map(|v| truncate(v, 500)))
        .execute(&mut *tx)
        .await?;
    let first = t.last_checked_at.is_none();
    let prev_value = t.last_value.clone();
    let prev_up = t.last_success;
    t.last_checked_at = Some(now);
    t.last_success = p.success;
    t.last_error = p.error.as_deref().map(|v| truncate(v, 500));
    if p.latency.is_some() {
        t.last_latency_ms = p.latency;
    }
    if p.success {
        t.last_value = p.value.as_deref().map(|v| truncate(v, 2000));
    }
    let mut events: Vec<(&str, Option<String>, Option<String>, String, Option<&'static str>)> = vec![];
    if !p.success {
        if prev_up || first {
            events.push((
                "Unreachable",
                prev_value.clone(),
                None,
                format!("{} ({}) check failed: {}", t.label, t.hostname, p.error.clone().unwrap_or_else(|| "unknown error".into())),
                Some("WatchdogUnreachable"),
            ));
        }
    } else {
        if !prev_up && !first {
            events.push(("Recovered", None, p.value.clone(), format!("{} ({}) recovered", t.label, t.hostname), Some("WatchdogRecovered")));
        }
        if first || prev_value.is_none() {
            events.push(("Baseline", None, p.value.clone(), format!("{} ({}) baseline recorded", t.label, t.hostname), None));
        } else if t.check_type == "Dns" && p.value != prev_value {
            events.push((
                "DnsChanged",
                prev_value.clone(),
                p.value.clone(),
                format!("{} ({}) DNS records changed", t.label, t.hostname),
                Some("WatchdogDnsChanged"),
            ));
        } else if t.check_type == "Ping" {
            // Latency windows: the current check is already in the transaction
            let window = Duration::minutes(t.latency_window_minutes.max(1) as i64);
            let recent_event = t.last_changed_at.is_some_and(|c| now - c < window);
            if !recent_event {
                let samples: Vec<(Ts, f64)> = sqlx::query_as(
                    r#"SELECT "Timestamp","LatencyMs" FROM "WatchdogChecks" WHERE "WatchdogTargetId" = $1 AND "Timestamp" >= $2 AND "Success" AND "LatencyMs" IS NOT NULL"#,
                )
                .bind(t.id)
                .bind(now - window - window)
                .fetch_all(&mut *tx)
                .await?;
                let boundary = now - window;
                let cur: Vec<f64> = samples.iter().filter(|s| s.0 >= boundary).map(|s| s.1).collect();
                let prev: Vec<f64> = samples.iter().filter(|s| s.0 < boundary).map(|s| s.1).collect();
                if cur.len() >= 3 && prev.len() >= 3 {
                    let ca = cur.iter().sum::<f64>() / cur.len() as f64;
                    let pa = prev.iter().sum::<f64>() / prev.len() as f64;
                    if pa > 0.0 {
                        let change = (ca - pa).abs() / pa * 100.0;
                        if change >= t.latency_change_percent {
                            let dir = if ca > pa { "increased" } else { "dropped" };
                            events.push((
                                "LatencyChanged",
                                Some(format!("{pa:.1} ms")),
                                Some(format!("{ca:.1} ms")),
                                format!(
                                    "Latency to {} {dir} {change:.0}% over {}m ({pa:.1} ms → {ca:.1} ms)",
                                    t.hostname, t.latency_window_minutes
                                ),
                                Some("WatchdogLatencyChanged"),
                            ));
                        }
                    }
                }
            }
        }
    }
    for (kind, prev, cur, msg, alert) in &events {
        sqlx::query(
            r#"INSERT INTO "WatchdogEvents" ("WatchdogTargetId","Timestamp","CheckType","Kind","PreviousValue","CurrentValue","Message") VALUES ($1,$2,$3,$4,$5,$6,$7)"#,
        )
        .bind(t.id)
        .bind(now)
        .bind(&t.check_type)
        .bind(kind)
        .bind(prev.as_deref().map(|v| truncate(v, 2000)))
        .bind(cur.as_deref().map(|v| truncate(v, 2000)))
        .bind(truncate(msg, 500))
        .execute(&mut *tx)
        .await?;
        t.last_changed_at = Some(now);
        if let Some(a) = alert {
            ctx.alerts.enqueue(a, msg.clone(), Some(t.id.to_string()), Some(render_diff(&t.check_type, prev.as_deref(), cur.as_deref())), None, None);
        }
        tracing::info!("Watchdog {kind} for {}: {msg}", t.hostname);
    }
    sqlx::query(
        r#"UPDATE "WatchdogTargets" SET "LastCheckedAt"=$2,"LastSuccess"=$3,"LastError"=$4,"LastLatencyMs"=$5,"LastValue"=$6,"LastChangedAt"=$7 WHERE "Id"=$1"#,
    )
    .bind(t.id)
    .bind(t.last_checked_at)
    .bind(t.last_success)
    .bind(&t.last_error)
    .bind(t.last_latency_ms)
    .bind(&t.last_value)
    .bind(t.last_changed_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diff() {
        let d = render_diff("Dns", Some("A: 1.1.1.1, 2.2.2.2 | AAAA: ::1"), Some("A: 1.1.1.1, 3.3.3.3 | AAAA: ::1"));
        assert_eq!(d, "- A     2.2.2.2\n+ A     3.3.3.3\n  A     1.1.1.1\n  AAAA  ::1");
        let r = merge(Some("A: 1.1.1.1 | AAAA: ::1"), &FamilyResult { addresses: vec!["9.9.9.9".into()], conclusive: true, error: None },
            &FamilyResult { addresses: vec![], conclusive: false, error: Some("timeout".into()) });
        assert_eq!(r.1.as_deref(), Some("A: 9.9.9.9 | AAAA: ::1"));
    }

    fn rec(family: &str, address: &str) -> (String, String) {
        (family.to_string(), address.to_string())
    }

    fn records(v: Option<&str>) -> Vec<(String, String)> {
        parse_dns(v).into_iter().map(|r| (r.family, r.address)).collect()
    }

    #[test]
    fn parse_dns_splits_families_and_addresses() {
        assert_eq!(
            records(Some("A: 1.2.3.4, 5.6.7.8 | AAAA: 2a00:6020:4ea7:2900::1")),
            [rec("A", "1.2.3.4"), rec("A", "5.6.7.8"), rec("AAAA", "2a00:6020:4ea7:2900::1")]
        );
    }

    #[test]
    fn parse_dns_none_or_blank_returns_no_records() {
        assert!(parse_dns(None).is_empty());
        assert!(parse_dns(Some("  ")).is_empty());
    }

    #[test]
    fn render_marks_only_changed_records() {
        let diff = render_diff("Dns", Some("A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1"), Some("A: 94.31.109.130"));
        assert_eq!(diff, "- AAAA  2a00:6020:4ea7:2900::1\n  A     94.31.109.130");
    }

    #[test]
    fn render_added_record_is_prefixed_with_plus() {
        let diff = render_diff("Dns", Some("A: 1.2.3.4"), Some("A: 1.2.3.4, 5.6.7.8"));
        assert_eq!(diff, "+ A  5.6.7.8\n  A  1.2.3.4");
    }

    #[test]
    fn render_non_dns_values_fall_back_to_plain_before_after() {
        assert_eq!(render_diff("Ping", Some("12.3 ms"), Some("45.6 ms")), "- 12.3 ms\n+ 45.6 ms");
    }

    #[test]
    fn render_missing_previous_value_shows_only_current() {
        assert_eq!(render_diff("Dns", None, Some("A: 1.2.3.4")), "+ A  1.2.3.4");
    }

    fn answered(addresses: &[&str]) -> FamilyResult {
        FamilyResult { addresses: addresses.iter().map(|a| a.to_string()).collect(), conclusive: true, error: None }
    }

    fn lost(error: &str) -> FamilyResult {
        FamilyResult { addresses: vec![], conclusive: false, error: Some(error.into()) }
    }

    const BOTH: &str = "A: 94.31.109.130 | AAAA: 2a00:6020:4ea7:2900::1";

    #[test]
    fn merge_both_answered_renders_canonical_value() {
        let (ok, value, _) = merge(None, &answered(&["94.31.109.130"]), &answered(&["2a00:6020:4ea7:2900::1"]));
        assert!(ok);
        assert_eq!(value.as_deref(), Some(BOTH));
    }

    #[test]
    fn merge_lost_lookup_keeps_previous_records_of_that_family() {
        let (ok, value, _) = merge(Some(BOTH), &answered(&["94.31.109.130"]), &lost("timeout"));
        assert!(ok);
        assert_eq!(value.as_deref(), Some(BOTH));
        let (ok, value, _) = merge(Some(BOTH), &lost("timeout"), &answered(&["2a00:6020:4ea7:2900::1"]));
        assert!(ok);
        assert_eq!(value.as_deref(), Some(BOTH));
    }

    #[test]
    fn merge_aaaa_answered_empty_drops_the_record() {
        let (ok, value, _) = merge(Some(BOTH), &answered(&["94.31.109.130"]), &answered(&[]));
        assert!(ok);
        assert_eq!(value.as_deref(), Some("A: 94.31.109.130"));
    }

    #[test]
    fn merge_failures() {
        assert_eq!(merge(Some("A: 94.31.109.130"), &lost("SERVFAIL"), &lost("timeout")), (false, None, Some("SERVFAIL".into())));
        assert_eq!(merge(None, &answered(&[]), &answered(&[])), (false, None, Some("No A or AAAA records".into())));
        // A lost lookup without a baseline does not invent records
        assert_eq!(merge(None, &answered(&[]), &lost("timeout")), (false, None, Some("timeout".into())));
    }
}
