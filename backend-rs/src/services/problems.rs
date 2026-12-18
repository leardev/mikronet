//! Problems: one record per operational problem (device down, device issue, unreachable latency or
//! watchdog target, internet outage) from start to end.
//!
//! [`reconcile`] compares what is wrong right now with the open problems every few seconds. It only
//! reads stored state, so it survives restarts and needs no hooks in the pollers. Problems caused by
//! another one (a switch behind a switch that is down, a VPN peer during an internet outage) point to
//! their cause through `ParentId`. Security incidents live apart, in `IdsIncidents`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::models::{DeviceType, Ts};
use crate::services::alerts::default_threshold;
use crate::services::insights::{
    AREA_DHCP, AREA_HARDWARE, AREA_IP_CONFLICT, AREA_LINK_FLAP, AREA_LINK_SPEED, AREA_OPTICS, AREA_POE, AREA_PORT_ERRORS, AREA_ROUTING, AREA_VPN,
};
use crate::services::maintenance;
use crate::state::AppCtx;

pub const DEVICE_DOWN: &str = "device-down";
pub const DEVICE_ISSUE: &str = "device-issue";
pub const LATENCY: &str = "latency";
pub const WATCHDOG: &str = "watchdog";
pub const INTERNET: &str = "internet";

const INTERVAL: StdDuration = StdDuration::from_secs(10);
/// How often the uplinks used for grouping are refreshed from the topology.
const UPLINK_INTERVAL: StdDuration = StdDuration::from_secs(300);
/// Consecutive timeouts before a latency target counts as unreachable.
const TIMEOUTS_FOR_DOWN: usize = 3;

/// A problem that returns this soon continues its last record instead of opening a new one.
fn reopen_within() -> Duration {
    Duration::minutes(5)
}
/// A cause may be noticed this much later than its effects (devices are polled at different times),
/// and effects stay attached this long after their cause ended, while they recover.
fn cause_slack() -> Duration {
    Duration::minutes(5)
}

/// Something that is wrong right now.
#[derive(Debug, Clone)]
pub struct Condition {
    pub key: String,
    pub kind: &'static str,
    pub area: Option<String>,
    /// "warning" | "critical"
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub device_id: Option<Uuid>,
    pub since: Ts,
    /// Depends on the internet connection.
    pub external: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct OpenProblem {
    id: i64,
    key: String,
    #[sqlx(rename = "Type")]
    kind: String,
    severity: String,
    title: String,
    detail: String,
    device_id: Option<Uuid>,
    parent_id: Option<i64>,
    started_at: Ts,
    alert_held: bool,
}

const OPEN_COLUMNS: &str = r#""Id","Key","Type","Severity","Title","Detail","DeviceId","ParentId","StartedAt","AlertHeld""#;

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(15)).await;
    let mut uplinks_at: Option<std::time::Instant> = None;
    loop {
        if uplinks_at.is_none_or(|t| t.elapsed() >= UPLINK_INTERVAL) {
            uplinks_at = Some(std::time::Instant::now());
            if let Err(e) = refresh_uplinks(&ctx).await {
                tracing::warn!("Refreshing device uplinks failed: {e:#}");
            }
        }
        if let Err(e) = reconcile(&ctx, Utc::now()).await {
            tracing::warn!("Updating problems failed: {e:#}");
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

// ---------- Conditions ----------

/// What is wrong now, plus the keys whose state is unknown (no recent readings) and must not change.
#[derive(Default)]
struct Now {
    conditions: Vec<Condition>,
    unknown: HashSet<String>,
    /// Round-trip average per answering latency target: (host id, label, ms).
    latency: Vec<(Uuid, String, f64)>,
}

async fn collect(ctx: &AppCtx, now: Ts) -> anyhow::Result<Now> {
    let mut out = Now::default();

    let down: Vec<(Uuid, String, String, Option<String>, Option<Ts>)> = sqlx::query_as(
        r#"SELECT "Id","Name","Status","LastError","LastSeenAt" FROM "Devices" WHERE "Status" IN ('Offline','Error')"#,
    )
    .fetch_all(&ctx.db)
    .await?;
    for (id, name, status, error, seen) in down {
        out.conditions.push(Condition {
            key: format!("device:{id}"),
            kind: DEVICE_DOWN,
            area: None,
            severity: "critical".into(),
            title: if status == "Offline" { format!("{name} is offline") } else { format!("{name} cannot be read") },
            detail: error.unwrap_or_else(|| "The device does not answer.".into()),
            device_id: Some(id),
            since: seen.unwrap_or(now),
            external: false,
        });
    }

    let issues: Vec<(Uuid, String, String, String, String, String, Option<String>, Ts)> = sqlx::query_as(
        r#"SELECT s."DeviceId", d."Name", s."Area", s."Item", s."Label", s."State", s."Title", s."Since"
           FROM "DeviceItemStates" s JOIN "Devices" d ON d."Id" = s."DeviceId" WHERE s."State" IN ('warning','critical')"#,
    )
    .fetch_all(&ctx.db)
    .await?;
    for (id, name, area, item, label, state, title, since) in issues {
        let title = title.unwrap_or(label);
        out.conditions.push(Condition {
            key: format!("{id}:{area}:{item}"),
            kind: DEVICE_ISSUE,
            external: area == AREA_VPN,
            area: Some(area),
            severity: state,
            detail: format!("{name}: {title}"),
            title: format!("{name}: {title}"),
            device_id: Some(id),
            since,
        });
    }

    if ctx.modules.get().await.watchdog() {
        let failing: Vec<(Uuid, String, String, Option<String>, Option<Ts>)> = sqlx::query_as(
            r#"SELECT t."Id", t."Label", t."Hostname", t."LastError",
                      (SELECT max(e."Timestamp") FROM "WatchdogEvents" e WHERE e."WatchdogTargetId" = t."Id" AND e."Kind" = 'Unreachable')
               FROM "WatchdogTargets" t WHERE t."Enabled" AND t."LastCheckedAt" IS NOT NULL AND NOT t."LastSuccess""#,
        )
        .fetch_all(&ctx.db)
        .await?;
        for (id, label, host, error, since) in failing {
            out.conditions.push(Condition {
                key: format!("watchdog:{id}"),
                kind: WATCHDOG,
                area: None,
                severity: "warning".into(),
                title: format!("Watchdog check failing: {label}"),
                detail: format!("{host}: {}", error.unwrap_or_else(|| "check failed".into())),
                device_id: None,
                since: since.unwrap_or(now),
                external: is_external(&host),
            });
        }
    }

    latency(ctx, now, &mut out).await?;
    Ok(out)
}

/// Public addresses and host names; a private address does not need the internet connection.
fn is_external(host: &str) -> bool {
    host.parse::<IpAddr>().map(|ip| crate::services::net::is_public_ip(&ip)).unwrap_or(true)
}

async fn latency(ctx: &AppCtx, now: Ts, out: &mut Now) -> anyhow::Result<()> {
    let hosts: Vec<(Uuid, String, String)> = sqlx::query_as(r#"SELECT "Id","Label","Host" FROM "MonitoredHosts" WHERE "Enabled""#).fetch_all(&ctx.db).await?;
    let rows: Vec<(Uuid, Ts, Option<f64>)> = sqlx::query_as(
        r#"SELECT h."Id", m."Timestamp", m."LatencyMs" FROM "MonitoredHosts" h CROSS JOIN LATERAL (
             SELECT "Timestamp", CASE WHEN "IsTimeout" THEN NULL ELSE "LatencyMs" END AS "LatencyMs" FROM "LatencyMeasurements"
             WHERE "MonitoredHostId" = h."Id" AND "Timestamp" > $1 AND "Timestamp" <= $2 ORDER BY "Timestamp" DESC LIMIT 6) m
           WHERE h."Enabled" ORDER BY m."Timestamp" DESC"#,
    )
    .bind(now - Duration::minutes(5))
    .bind(now)
    .fetch_all(&ctx.db)
    .await?;
    let mut samples: HashMap<Uuid, Vec<(Ts, Option<f64>)>> = HashMap::new();
    for (id, at, ms) in rows {
        samples.entry(id).or_default().push((at, ms));
    }
    let (mut external, mut external_down, mut unknown) = (0, vec![], false);
    for (id, label, host) in &hosts {
        let key = format!("latency:{id}");
        let recent = samples.get(id).map(Vec::as_slice).unwrap_or_default();
        // Without enough readings (just started, or no permission to ping) nothing is known
        if recent.len() < TIMEOUTS_FOR_DOWN || crate::services::ping::unavailable() {
            out.unknown.insert(key);
            unknown |= is_external(host);
            continue;
        }
        external += is_external(host) as usize;
        if recent[..TIMEOUTS_FOR_DOWN].iter().all(|s| s.1.is_none()) {
            let since = recent.iter().take_while(|s| s.1.is_none()).last().map(|s| s.0).unwrap_or(now);
            if is_external(host) {
                external_down.push(since);
            }
            out.conditions.push(Condition {
                key,
                kind: LATENCY,
                area: None,
                severity: "warning".into(),
                title: format!("{label} does not answer"),
                detail: format!("{host}: the last {TIMEOUTS_FOR_DOWN} pings timed out"),
                device_id: None,
                since,
                external: is_external(host),
            });
            continue;
        }
        let answered: Vec<f64> = recent.iter().filter_map(|s| s.1).collect();
        // A full window, so a single slow reply is not "high latency"
        if recent.len() == 6 && answered.len() >= TIMEOUTS_FOR_DOWN {
            out.latency.push((*id, label.clone(), answered.iter().sum::<f64>() / answered.len() as f64));
        }
    }
    if unknown {
        out.unknown.insert(INTERNET.into());
    } else if external >= 2 && external_down.len() == external {
        // One silent host is that host's problem; all of them at once is the connection's
        out.conditions.push(Condition {
            key: INTERNET.into(),
            kind: INTERNET,
            area: None,
            severity: "critical".into(),
            title: "Internet connection down".into(),
            detail: format!("None of the {external} external latency targets answers"),
            device_id: None,
            since: external_down.into_iter().max().unwrap_or(now),
            external: false,
        });
    }
    Ok(())
}

// ---------- Reconcile ----------

pub async fn reconcile(ctx: &AppCtx, now: Ts) -> anyhow::Result<()> {
    let state = collect(ctx, now).await?;
    let maintenance = maintenance::active(&ctx.db, now).await?;
    let open: Vec<OpenProblem> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"SELECT {OPEN_COLUMNS} FROM "Incidents" WHERE "ResolvedAt" IS NULL"#))).fetch_all(&ctx.db).await?;
    let by_key: HashMap<&str, &OpenProblem> = open.iter().map(|i| (i.key.as_str(), i)).collect();
    let current: HashMap<&str, &Condition> = state.conditions.iter().map(|c| (c.key.as_str(), c)).collect();

    let mut alerts: Vec<Alert> = vec![];
    let mut changed = false;
    let mut tx = ctx.db.begin().await?;
    for c in current.values() {
        let covered = maintenance.covers(c.device_id);
        if let Some(i) = by_key.get(c.key.as_str()) {
            let worse = i.severity == "warning" && c.severity == "critical";
            if i.severity != c.severity || i.title != clip(&c.title, 300) || i.detail != clip(&c.detail, 1000) {
                changed = true;
                // Getting worse needs a fresh look, so it takes back the acknowledgement
                sqlx::query(
                    r#"UPDATE "Incidents" SET "Severity"=$2,"Title"=$3,"Detail"=$4,"InMaintenance"="InMaintenance" OR $5,"AlertHeld"="AlertHeld" OR $5,
                       "AcknowledgedAt"=CASE WHEN $6 THEN NULL ELSE "AcknowledgedAt" END,"AcknowledgedBy"=CASE WHEN $6 THEN NULL ELSE "AcknowledgedBy" END WHERE "Id"=$1"#,
                )
                .bind(i.id)
                .bind(&c.severity)
                .bind(clip(&c.title, 300))
                .bind(clip(&c.detail, 1000))
                .bind(covered && worse)
                .bind(worse)
                .execute(&mut *tx)
                .await?;
            }
            if i.alert_held && !covered {
                // The window is over and the problem is still there
                changed = true;
                sqlx::query(r#"UPDATE "Incidents" SET "AlertHeld" = FALSE WHERE "Id" = $1"#).bind(i.id).execute(&mut *tx).await?;
                alerts.extend(held_alert(ctx, c).await?);
            }
            continue;
        }
        changed = true;
        let reopened = sqlx::query(
            r#"UPDATE "Incidents" SET "ResolvedAt"=NULL,"Occurrences"="Occurrences"+1,"Severity"=$3,"Title"=$4,"Detail"=$5,
               "InMaintenance"="InMaintenance" OR $6,"AlertHeld"=$6
               WHERE "Id" = (SELECT "Id" FROM "Incidents" WHERE "Key"=$1 AND "ResolvedAt" > $2 ORDER BY "ResolvedAt" DESC LIMIT 1)"#,
        )
        .bind(clip(&c.key, 300))
        .bind(now - reopen_within())
        .bind(&c.severity)
        .bind(clip(&c.title, 300))
        .bind(clip(&c.detail, 1000))
        .bind(covered)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if !reopened {
            sqlx::query(
                r#"INSERT INTO "Incidents" ("Key","Type","Area","Severity","Title","Detail","DeviceId","StartedAt","InMaintenance","AlertHeld")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$9)"#,
            )
            .bind(clip(&c.key, 300))
            .bind(c.kind)
            .bind(&c.area)
            .bind(&c.severity)
            .bind(clip(&c.title, 300))
            .bind(clip(&c.detail, 1000))
            .bind(c.device_id)
            .bind(c.since.min(now))
            .bind(covered)
            .execute(&mut *tx)
            .await?;
        }
        alerts.extend(Alert::opened(c));
    }
    for i in open.iter().filter(|i| !current.contains_key(i.key.as_str()) && !state.unknown.contains(&i.key)) {
        changed = true;
        sqlx::query(r#"UPDATE "Incidents" SET "ResolvedAt"=$2,"AlertHeld"=FALSE WHERE "Id"=$1"#).bind(i.id).bind(now).execute(&mut *tx).await?;
        if i.kind == INTERNET {
            alerts.push(Alert {
                event_type: "InternetDown",
                title: Some("Internet connection restored".into()),
                message: format!(
                    "The internet connection was down from {} to {} ({} min)",
                    i.started_at.format("%Y-%m-%d %H:%MZ"),
                    now.format("%H:%MZ"),
                    (now - i.started_at).num_minutes().max(1)
                ),
                target: "internet:recovery".into(),
            });
        }
    }
    changed |= assign_parents(&mut tx, &current, now).await?;
    tx.commit().await?;

    for a in alerts {
        ctx.alerts.enqueue(a.event_type, a.message, Some(a.target), None, a.title, None);
    }
    if !state.latency.is_empty() {
        let min: Option<f64> = sqlx::query_scalar(r#"SELECT min(COALESCE("Threshold", $1)) FROM "AlertRules" WHERE "Enabled" AND "EventType" = 'HighLatency'"#)
            .bind(default_threshold("HighLatency").unwrap_or_default())
            .fetch_one(&ctx.db)
            .await?;
        for (id, label, ms) in state.latency.iter().filter(|l| min.is_some_and(|m| l.2 >= m)) {
            ctx.alerts.enqueue("HighLatency", format!("Latency to {label} is {ms:.0} ms"), Some(format!("latency:{id}")), None, None, Some(*ms));
        }
    }
    if changed {
        ctx.hub.send("ProblemsChanged", serde_json::json!({ "timestamp": now }));
    }
    Ok(())
}

fn clip(s: &str, max: usize) -> String {
    crate::polling::service::truncate(s, max)
}

struct Alert {
    event_type: &'static str,
    title: Option<String>,
    message: String,
    target: String,
}

impl Alert {
    /// Alerts only this module raises; devices, their issues and the watchdog alert where they are detected.
    fn opened(c: &Condition) -> Option<Alert> {
        let event_type = match c.kind {
            LATENCY => "LatencyTimeout",
            INTERNET => "InternetDown",
            _ => return None,
        };
        Some(Alert { event_type, title: Some(c.title.clone()), message: c.detail.clone(), target: c.key.clone() })
    }
}

/// The alert a maintenance window held back, for a problem that outlived the window.
async fn held_alert(ctx: &AppCtx, c: &Condition) -> anyhow::Result<Option<Alert>> {
    let event_type = match (c.kind, c.area.as_deref()) {
        // Offline devices keep raising their alert on every poll
        (DEVICE_DOWN, _) => return Ok(None),
        (WATCHDOG, _) => "WatchdogUnreachable",
        (DEVICE_ISSUE, Some(AREA_HARDWARE)) => "HardwareHealth",
        (DEVICE_ISSUE, Some(AREA_POE)) => "PoeFault",
        (DEVICE_ISSUE, Some(AREA_OPTICS)) => "OpticsOutOfRange",
        (DEVICE_ISSUE, Some(AREA_VPN)) => "VpnPeerDown",
        (DEVICE_ISSUE, Some(AREA_PORT_ERRORS)) => "InterfaceErrors",
        (DEVICE_ISSUE, Some(AREA_LINK_FLAP)) => "LinkFlap",
        (DEVICE_ISSUE, Some(AREA_LINK_SPEED)) => "LinkSpeedDrop",
        (DEVICE_ISSUE, Some(AREA_IP_CONFLICT)) => "DuplicateIp",
        (DEVICE_ISSUE, Some(AREA_DHCP)) => "RogueDhcp",
        (DEVICE_ISSUE, Some(AREA_ROUTING)) => {
            // As when detected: sessions that never came up do not alert
            let item = c.key.splitn(3, ':').nth(2).unwrap_or_default();
            let ever_up: Option<bool> = sqlx::query_scalar(r#"SELECT "EverUp" FROM "DeviceItemStates" WHERE "DeviceId"=$1 AND "Area"=$2 AND "Item"=$3"#)
                .bind(c.device_id)
                .bind(AREA_ROUTING)
                .bind(item)
                .fetch_optional(&ctx.db)
                .await?;
            if c.severity != "critical" || ever_up != Some(true) {
                return Ok(None);
            }
            "RoutingPeerDown"
        }
        (DEVICE_ISSUE, _) => return Ok(None),
        _ => return Ok(Alert::opened(c)),
    };
    Ok(Some(Alert {
        event_type,
        title: Some(format!("Still open after maintenance: {}", c.title)),
        message: c.detail.clone(),
        target: c.key.trim_start_matches("watchdog:").to_string(),
    }))
}

// ---------- Causes ----------

async fn assign_parents(tx: &mut sqlx::PgConnection, current: &HashMap<&str, &Condition>, now: Ts) -> anyhow::Result<bool> {
    // Causes that ended moments ago still explain what is recovering from them
    let rows: Vec<OpenProblem> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {OPEN_COLUMNS} FROM "Incidents" WHERE "ResolvedAt" IS NULL OR ("ResolvedAt" > $1 AND "Type" IN ('device-down','internet'))"#
    )))
    .bind(now - cause_slack())
    .fetch_all(&mut *tx)
    .await?;
    let uplinks: HashMap<Uuid, Uuid> =
        sqlx::query_as::<_, (Uuid, Uuid)>(r#"SELECT "DeviceId","UplinkDeviceId" FROM "DeviceUplinks""#).fetch_all(&mut *tx).await?.into_iter().collect();
    let wan: HashSet<Uuid> = sqlx::query_scalar(r#"SELECT "DeviceId" FROM "WanInfos""#).fetch_all(&mut *tx).await?.into_iter().collect();
    let external: HashSet<&str> = current.values().filter(|c| c.external).map(|c| c.key.as_str()).collect();
    let nodes: Vec<Node> = rows
        .iter()
        .map(|r| Node { id: r.id, kind: &r.kind, device: r.device_id, started: r.started_at, external: external.contains(r.key.as_str()) })
        .collect();
    let parents = find_parents(&nodes, &uplinks, &wan);
    let mut changed = false;
    for r in rows.iter().filter(|r| current.contains_key(r.key.as_str())) {
        let parent = parents.get(&r.id).copied();
        if parent != r.parent_id {
            changed = true;
            sqlx::query(r#"UPDATE "Incidents" SET "ParentId" = $2 WHERE "Id" = $1"#).bind(r.id).bind(parent).execute(&mut *tx).await?;
        }
    }
    Ok(changed)
}

pub struct Node<'a> {
    pub id: i64,
    pub kind: &'a str,
    pub device: Option<Uuid>,
    pub started: Ts,
    pub external: bool,
}

/// The root cause of every problem that has one. Results never point at a problem that itself has a
/// parent, so groups are one level deep.
pub fn find_parents(nodes: &[Node], uplinks: &HashMap<Uuid, Uuid>, wan: &HashSet<Uuid>) -> HashMap<i64, i64> {
    let explains = |cause: &Node, n: &Node| cause.id != n.id && cause.started <= n.started + cause_slack();
    let mut down: HashMap<Uuid, &Node> = HashMap::new();
    for n in nodes.iter().filter(|n| n.kind == DEVICE_DOWN) {
        if let Some(d) = n.device {
            down.insert(d, n);
        }
    }
    let internet = nodes.iter().filter(|n| n.kind == INTERNET).max_by_key(|n| n.started);
    let direct = |n: &Node| -> Option<i64> {
        match n.kind {
            DEVICE_DOWN => {
                let mut seen = HashSet::new();
                let mut at = n.device?;
                while seen.insert(at) {
                    at = *uplinks.get(&at)?;
                    if let Some(c) = down.get(&at).filter(|c| explains(c, n)) {
                        return Some(c.id);
                    }
                }
                None
            }
            INTERNET => wan.iter().filter_map(|d| down.get(d)).filter(|c| explains(c, n)).map(|c| c.id).min(),
            _ if n.external => internet.filter(|c| explains(c, n)).map(|c| c.id),
            _ => None,
        }
    };
    let direct: HashMap<i64, i64> = nodes.iter().filter_map(|n| Some((n.id, direct(n)?))).collect();
    direct
        .iter()
        .filter_map(|(id, first)| {
            let mut seen = HashSet::from([*id]);
            let mut root = *first;
            while seen.insert(root) {
                match direct.get(&root) {
                    Some(p) => root = *p,
                    None => return Some((*id, root)),
                }
            }
            // Two devices that each look like the other's uplink: no cause rather than a loop
            None
        })
        .collect()
}

/// For every managed device the next managed device on the way to a root (the routers with a WAN link).
pub fn uplinks_from(links: &[(Uuid, Uuid)], roots: &[Uuid], managed: &HashSet<Uuid>) -> HashMap<Uuid, Uuid> {
    let mut adjacent: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (a, b) in links {
        adjacent.entry(*a).or_default().push(*b);
        adjacent.entry(*b).or_default().push(*a);
    }
    let mut seen: HashSet<Uuid> = roots.iter().copied().collect();
    // (node, nearest managed device on the path up to and including it)
    let mut queue: VecDeque<(Uuid, Uuid)> = roots.iter().map(|r| (*r, *r)).collect();
    let mut out = HashMap::new();
    while let Some((node, via)) = queue.pop_front() {
        for next in adjacent.get(&node).into_iter().flatten() {
            if !seen.insert(*next) {
                continue;
            }
            if managed.contains(next) {
                out.insert(*next, via);
                queue.push_back((*next, *next));
            } else {
                queue.push_back((*next, via));
            }
        }
    }
    out
}

/// Remembers each online device's uplink. A device that is down loses its links in the live topology,
/// which is exactly when they are needed.
pub async fn refresh_uplinks(ctx: &AppCtx) -> anyhow::Result<()> {
    let devices: Vec<(Uuid, DeviceType, String, bool)> = sqlx::query_as(
        r#"SELECT d."Id", d."DeviceType", d."Status", EXISTS(SELECT 1 FROM "WanInfos" w WHERE w."DeviceId" = d."Id") FROM "Devices" d ORDER BY d."Name""#,
    )
    .fetch_all(&ctx.db)
    .await?;
    let mut roots: Vec<Uuid> = devices.iter().filter(|d| d.1 == DeviceType::RouterOsRouter && d.3).map(|d| d.0).collect();
    if roots.is_empty() {
        roots = devices.iter().filter(|d| d.1 == DeviceType::RouterOsRouter).map(|d| d.0).collect();
    }
    if roots.is_empty() || devices.len() < 2 {
        return Ok(());
    }
    let links = crate::api::topology::physical_links(ctx).await?;
    let uplinks = uplinks_from(&links, &roots, &devices.iter().map(|d| d.0).collect());
    for (id, _, _, _) in devices.iter().filter(|d| d.2 == "Online") {
        let Some(up) = uplinks.get(id) else { continue };
        sqlx::query(
            r#"INSERT INTO "DeviceUplinks" ("DeviceId","UplinkDeviceId","UpdatedAt") VALUES ($1,$2,now())
               ON CONFLICT ("DeviceId") DO UPDATE SET "UplinkDeviceId"=EXCLUDED."UplinkDeviceId","UpdatedAt"=EXCLUDED."UpdatedAt""#,
        )
        .bind(id)
        .bind(up)
        .execute(&ctx.db)
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn node(i: i64, kind: &'static str, device: Option<Uuid>, minute: i64, external: bool) -> Node<'static> {
        Node { id: i, kind, device, started: Ts::UNIX_EPOCH + Duration::minutes(minute), external }
    }

    #[test]
    fn devices_behind_a_down_device_share_its_root_cause() {
        // 1 (router) ← 2 ← 3 ← 4; 2, 3 and 4 are down, noticed in a different order
        let uplinks = HashMap::from([(id(2), id(1)), (id(3), id(2)), (id(4), id(3))]);
        let nodes = [node(20, DEVICE_DOWN, Some(id(2)), 2, false), node(30, DEVICE_DOWN, Some(id(3)), 1, false), node(40, DEVICE_DOWN, Some(id(4)), 3, false)];
        let p = find_parents(&nodes, &uplinks, &HashSet::new());
        assert_eq!(p, HashMap::from([(30, 20), (40, 20)]));
    }

    #[test]
    fn an_older_outage_is_not_blamed_on_a_newer_one() {
        let uplinks = HashMap::from([(id(3), id(2))]);
        let nodes = [node(20, DEVICE_DOWN, Some(id(2)), 600, false), node(30, DEVICE_DOWN, Some(id(3)), 0, false)];
        assert!(find_parents(&nodes, &uplinks, &HashSet::new()).is_empty());
    }

    #[test]
    fn internet_outage_explains_external_targets_and_the_wan_router_explains_the_outage() {
        let nodes = [node(1, INTERNET, None, 0, false), node(2, LATENCY, None, 0, true), node(3, WATCHDOG, None, 1, false), node(4, DEVICE_ISSUE, Some(id(9)), 2, true)];
        assert_eq!(find_parents(&nodes, &HashMap::new(), &HashSet::new()), HashMap::from([(2, 1), (4, 1)]));
        let mut nodes = Vec::from(nodes);
        nodes.push(node(5, DEVICE_DOWN, Some(id(1)), 0, false));
        assert_eq!(find_parents(&nodes, &HashMap::new(), &HashSet::from([id(1)])), HashMap::from([(1, 5), (2, 5), (4, 5)]));
    }

    #[test]
    fn mutual_uplinks_do_not_loop() {
        let uplinks = HashMap::from([(id(2), id(3)), (id(3), id(2))]);
        let nodes = [node(20, DEVICE_DOWN, Some(id(2)), 0, false), node(30, DEVICE_DOWN, Some(id(3)), 0, false)];
        assert!(find_parents(&nodes, &uplinks, &HashSet::new()).is_empty());
    }

    #[test]
    fn uplinks_skip_unmanaged_nodes() {
        // 1 (root) – 100 (unmanaged) – 2 – 3
        let links = [(id(1), id(100)), (id(2), id(100)), (id(2), id(3))];
        let up = uplinks_from(&links, &[id(1)], &HashSet::from([id(1), id(2), id(3)]));
        assert_eq!(up, HashMap::from([(id(2), id(1)), (id(3), id(2))]));
    }

    #[test]
    fn private_addresses_are_not_external() {
        assert!(!is_external("192.168.1.10"));
        assert!(is_external("1.1.1.1"));
        assert!(is_external("example.com"));
    }
}
