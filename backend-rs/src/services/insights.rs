//! Device insights: monitoring thresholds, the item-state engine (debounce, device events, alerts,
//! issues) and persistence of everything the RouterOS poller reads beyond the basics.
//!
//! Every evaluated thing (a sensor, a PoE port, an optic, a VPN peer, a BGP session…) is an *item*
//! with a level. [`apply`] turns the latest findings into `DeviceItemStates` rows: a level change
//! needs two consecutive readings unless the finding is immediate, every change that touches
//! warning/critical is written to `DeviceEvents`, and escalations/recoveries raise alerts.
//! Items at warning or critical are the device's *issues*.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::models::{Device, Ts};
use crate::polling::health::HealthSensor;
use crate::polling::insights::{Area, BgpSession, Insights, IpsecPeer, OspfNeighbor, PoePort, Port, WireGuardPeer};
use crate::services::settings;
use crate::state::AppCtx;

// ---------- Thresholds ----------

pub const THRESHOLDS_KEY: &str = "monitoring.thresholds";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Pair {
    pub warn: f64,
    pub crit: f64,
}

/// Monitoring thresholds for all RouterOS devices (Settings → Alerts → Monitoring Thresholds).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Thresholds {
    /// °C
    pub cpu_temp: Pair,
    /// Board, switch chip, PHY and the generic `temperature` sensor (°C).
    pub board_temp: Pair,
    /// SFP module temperature (°C), from `/system/health` and the module's DDM.
    pub sfp_temp: Pair,
    /// Optical RX power is low below these values (dBm, so `crit` < `warn`).
    pub rx_power_dbm: Pair,
    /// RX + TX + FCS errors per port in the last hour.
    pub errors_per_hour: Pair,
    /// Link downs per port in the last hour.
    pub flaps_per_hour: Pair,
    /// A WireGuard peer with an endpoint is down after this long without a handshake.
    pub wireguard_down_after_seconds: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            cpu_temp: Pair { warn: 70.0, crit: 85.0 },
            board_temp: Pair { warn: 65.0, crit: 80.0 },
            sfp_temp: Pair { warn: 70.0, crit: 80.0 },
            rx_power_dbm: Pair { warn: -20.0, crit: -25.0 },
            errors_per_hour: Pair { warn: 10.0, crit: 1000.0 },
            flaps_per_hour: Pair { warn: 3.0, crit: 10.0 },
            wireguard_down_after_seconds: 180.0,
        }
    }
}

impl Thresholds {
    /// `(field, message)` of the first invalid value.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        let higher = [("cpuTemp", self.cpu_temp), ("boardTemp", self.board_temp), ("sfpTemp", self.sfp_temp), ("errorsPerHour", self.errors_per_hour), ("flapsPerHour", self.flaps_per_hour)];
        for (field, p) in higher {
            if !p.warn.is_finite() || !p.crit.is_finite() || p.warn < 0.0 {
                return Err((field, "Enter a number."));
            }
            if p.crit <= p.warn {
                return Err((field, "Critical must be higher than warning."));
            }
        }
        let rx = self.rx_power_dbm;
        if !rx.warn.is_finite() || !rx.crit.is_finite() {
            return Err(("rxPowerDbm", "Enter a number."));
        }
        if rx.crit >= rx.warn {
            return Err(("rxPowerDbm", "Critical must be lower than warning."));
        }
        if !(120.0..=3600.0).contains(&self.wireguard_down_after_seconds) {
            return Err(("wireguardDownAfterSeconds", "Enter between 120 and 3600 seconds."));
        }
        Ok(())
    }
}

pub async fn thresholds(db: &sqlx::PgPool) -> Thresholds {
    settings::get(db, THRESHOLDS_KEY).await.ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

// ---------- Levels and findings ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    /// Not evaluated as good or bad (idle peers, passive IPsec, disabled items, ignored sensors).
    Info,
    Normal,
    Warning,
    Critical,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Normal => "normal",
            Level::Warning => "warning",
            Level::Critical => "critical",
        }
    }

    pub fn parse(s: &str) -> Level {
        match s {
            "info" => Level::Info,
            "warning" => Level::Warning,
            "critical" => Level::Critical,
            _ => Level::Normal,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Level::Info | Level::Normal => 0,
            Level::Warning => 1,
            Level::Critical => 2,
        }
    }

    pub fn is_issue(self) -> bool {
        self.rank() > 0
    }

    /// Alert rule threshold level: warning = 1, critical = 2.
    pub fn alert_level(self) -> Option<f64> {
        match self {
            Level::Warning => Some(1.0),
            Level::Critical => Some(2.0),
            _ => None,
        }
    }
}

pub const AREA_HARDWARE: &str = "hardware";
pub const AREA_POE: &str = "poe";
pub const AREA_OPTICS: &str = "optics";
pub const AREA_PORT_ERRORS: &str = "port_errors";
pub const AREA_LINK_FLAP: &str = "link_flap";
pub const AREA_VPN: &str = "vpn";
pub const AREA_ROUTING: &str = "routing";
/// Network alerts on the router that saw them (see [`crate::services::network_alerts`]).
pub const AREA_IP_CONFLICT: &str = "ip_conflict";
pub const AREA_DHCP: &str = "dhcp";
pub const AREA_LINK_SPEED: &str = "link_speed";

/// The device page tab and deep-link parameter of an item.
pub fn tab_for(area: &str, item: &str) -> (&'static str, Option<String>) {
    match area {
        AREA_HARDWARE => ("health", None),
        AREA_POE | AREA_OPTICS | AREA_PORT_ERRORS | AREA_LINK_FLAP | AREA_LINK_SPEED => ("ports", Some(format!("port={}", urlencoding::encode(item)))),
        AREA_VPN => ("vpn", Some(format!("peer={}", urlencoding::encode(item)))),
        AREA_IP_CONFLICT | AREA_DHCP => ("overview", None),
        _ => ("routing", None),
    }
}

/// Raise an alert of `event_type` when the item escalates (and on recovery, same type).
#[derive(Debug, Clone)]
pub struct AlertSpec {
    pub event_type: &'static str,
    /// False suppresses alerts (e.g. a BGP session that never came up) but keeps the issue.
    pub allowed: bool,
}

/// One evaluated item from the latest reading.
#[derive(Debug, Clone)]
pub struct Finding {
    pub area: &'static str,
    pub item: String,
    pub label: String,
    pub level: Level,
    /// Issue title shown while warning/critical ("PSU 2 failed").
    pub title: String,
    /// Event/alert text for this level ("CPU temperature back to normal (66 °C)" when normal).
    pub message: String,
    pub value: Option<f64>,
    pub unit: Option<String>,
    /// Skip the two-reading debounce (PSU failure, PoE short circuit, a lost OSPF neighbor).
    pub immediate: bool,
    /// The item is up/established now (remembered as "ever up").
    pub up: bool,
    pub alert: Option<AlertSpec>,
}

impl Finding {
    pub fn new(area: &'static str, item: impl Into<String>, label: impl Into<String>, level: Level) -> Finding {
        let label = label.into();
        Finding {
            area,
            item: item.into(),
            title: label.clone(),
            message: label.clone(),
            label,
            level,
            value: None,
            unit: None,
            immediate: false,
            up: false,
            alert: None,
        }
    }

    pub fn text(mut self, title: impl Into<String>, message: impl Into<String>) -> Self {
        self.title = title.into();
        self.message = message.into();
        self
    }

    pub fn value(mut self, v: Option<f64>, unit: &str) -> Self {
        self.value = v;
        self.unit = (!unit.is_empty()).then(|| unit.to_string());
        self
    }

    pub fn immediate(mut self, yes: bool) -> Self {
        self.immediate = yes;
        self
    }

    pub fn up(mut self, yes: bool) -> Self {
        self.up = yes;
        self
    }

    pub fn alert(mut self, event_type: &'static str, allowed: bool) -> Self {
        self.alert = Some(AlertSpec { event_type, allowed });
        self
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct ItemState {
    pub area: String,
    pub item: String,
    pub label: String,
    pub state: String,
    pub since: Ts,
    pub pending_state: Option<String>,
    pub pending_count: i32,
    pub title: Option<String>,
    pub ever_up: bool,
    pub last_seen_at: Ts,
}

impl ItemState {
    pub fn level(&self) -> Level {
        Level::parse(&self.state)
    }
}

pub async fn load_states(db: &sqlx::PgPool, device: Uuid, areas: &[&str]) -> anyhow::Result<Vec<ItemState>> {
    let areas: Vec<String> = areas.iter().map(|a| a.to_string()).collect();
    Ok(sqlx::query_as::<_, ItemState>(
        r#"SELECT "Area","Item","Label","State","Since","PendingState","PendingCount","Title","EverUp","LastSeenAt"
           FROM "DeviceItemStates" WHERE "DeviceId" = $1 AND "Area" = ANY($2)"#,
    )
    .bind(device)
    .bind(areas)
    .fetch_all(db)
    .await?)
}

pub async fn ignored_items(db: &sqlx::PgPool, device: Uuid) -> anyhow::Result<HashSet<(String, String)>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Area","Item" FROM "DeviceIgnoredItems" WHERE "DeviceId" = $1"#)
        .bind(device)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

/// What one finding does to its stored state.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub state: Level,
    pub pending: Option<Level>,
    pub pending_count: i32,
    /// The state changed this reading.
    pub changed: bool,
    /// The change crosses warning/critical, so it is an event.
    pub event: bool,
    pub escalation: bool,
    pub recovery: bool,
}

/// The debounce rule, kept pure for testing: `prev` is (state, pending, pending count) or `None`
/// for a new item.
pub fn step(prev: Option<(Level, Option<Level>, i32)>, level: Level, immediate: bool) -> Step {
    let (cur, pend, count) = prev.unwrap_or((Level::Normal, None, 0));
    let same = Step { state: cur, pending: None, pending_count: 0, changed: false, event: false, escalation: false, recovery: false };
    if level == cur {
        return same;
    }
    // Between normal and info nothing is at stake: switch at once, no event
    let quiet = !cur.is_issue() && !level.is_issue();
    let confirmed = pend == Some(level) && count + 1 >= 2;
    if quiet || immediate || confirmed {
        return Step {
            state: level,
            pending: None,
            pending_count: 0,
            changed: true,
            event: !quiet,
            escalation: level.rank() > cur.rank(),
            recovery: cur.is_issue() && !level.is_issue(),
        };
    }
    Step { pending: Some(level), pending_count: if pend == Some(level) { count + 1 } else { 1 }, ..same }
}

/// Applies the findings of `areas` (all findings must belong to them). Items of those areas
/// without a finding are dropped, so call this only for areas that were read successfully.
pub async fn apply(ctx: &AppCtx, device: &Device, areas: &[&str], findings: Vec<Finding>, now: Ts) -> anyhow::Result<()> {
    let prev: HashMap<(String, String), ItemState> =
        load_states(&ctx.db, device.id, areas).await?.into_iter().map(|s| ((s.area.clone(), s.item.clone()), s)).collect();
    let ignored = ignored_items(&ctx.db, device.id).await?;
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut alerts = vec![];
    let mut tx = ctx.db.begin().await?;
    for f in findings {
        let key = (f.area.to_string(), f.item.clone());
        if !seen.insert(key.clone()) {
            continue;
        }
        let level = if ignored.contains(&key) { Level::Info } else { f.level };
        let p = prev.get(&key);
        let s = step(p.map(|p| (p.level(), p.pending_state.as_deref().map(Level::parse), p.pending_count)), level, f.immediate);
        let from = p.map(|p| p.level()).unwrap_or(Level::Normal);
        let since = match p {
            Some(p) if !s.changed => p.since,
            _ => now,
        };
        let ever_up = p.is_some_and(|p| p.ever_up) || f.up;
        if s.event {
            sqlx::query(
                r#"INSERT INTO "DeviceEvents" ("DeviceId","At","Area","Item","Label","FromState","ToState","Value","Unit","Message")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
            )
            .bind(device.id)
            .bind(now)
            .bind(f.area)
            .bind(trunc(&f.item, 128))
            .bind(trunc(&f.label, 200))
            .bind(from.as_str())
            .bind(s.state.as_str())
            .bind(f.value)
            .bind(&f.unit)
            .bind(trunc(&f.message, 500))
            .execute(&mut *tx)
            .await?;
            if let Some(a) = f.alert.as_ref().filter(|a| a.allowed) {
                if s.escalation && s.state.is_issue() {
                    alerts.push((a.event_type, f.clone(), s.state, false));
                } else if s.recovery {
                    alerts.push((a.event_type, f.clone(), s.state, true));
                }
            }
        }
        sqlx::query(
            r#"INSERT INTO "DeviceItemStates" ("DeviceId","Area","Item","Label","State","Since","PendingState","PendingCount","Title","EverUp","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
               ON CONFLICT ("DeviceId","Area","Item") DO UPDATE SET "Label"=EXCLUDED."Label","State"=EXCLUDED."State","Since"=EXCLUDED."Since",
               "PendingState"=EXCLUDED."PendingState","PendingCount"=EXCLUDED."PendingCount","Title"=EXCLUDED."Title",
               "EverUp"=EXCLUDED."EverUp","LastSeenAt"=EXCLUDED."LastSeenAt""#,
        )
        .bind(device.id)
        .bind(f.area)
        .bind(trunc(&f.item, 128))
        .bind(trunc(&f.label, 200))
        .bind(s.state.as_str())
        .bind(since)
        .bind(s.pending.map(Level::as_str))
        .bind(s.pending_count)
        .bind(trunc(&f.title, 300))
        .bind(ever_up)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    for key in prev.keys().filter(|k| !seen.contains(*k)) {
        sqlx::query(r#"DELETE FROM "DeviceItemStates" WHERE "DeviceId"=$1 AND "Area"=$2 AND "Item"=$3"#)
            .bind(device.id)
            .bind(&key.0)
            .bind(&key.1)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;

    for (event_type, f, level, recovery) in alerts {
        // Recoveries get their own cooldown key, so a quick recovery is not swallowed by the alert's cooldown. The item
        // is cut like the stored one, so the target stays the problem's key that the alert's link looks up.
        let target = format!("{}:{}:{}{}", device.id, f.area, trunc(&f.item, 128), if recovery { ":recovery" } else { "" });
        let title = if recovery { format!("Recovered: {}", device.name) } else { format!("{}: {}", alert_title(event_type), device.name) };
        ctx.alerts.enqueue(event_type, format!("{}: {}", device.name, f.message), Some(target), None, Some(title), level.alert_level());
    }
    Ok(())
}

fn alert_title(event_type: &str) -> &'static str {
    match event_type {
        "HardwareHealth" => "Hardware health",
        "PoeFault" => "PoE fault",
        "OpticsOutOfRange" => "Optics out of range",
        "VpnPeerDown" => "VPN peer down",
        "RoutingPeerDown" => "Routing peer down",
        "InterfaceErrors" => "Interface errors",
        "LinkFlap" => "Unstable link",
        "LinkSpeedDrop" => "Slower link",
        "DuplicateIp" => "Duplicate IP address",
        "RogueDhcp" => "Unknown DHCP server",
        _ => "Device issue",
    }
}

fn trunc(s: &str, max: usize) -> String {
    crate::polling::service::truncate(s, max)
}

// ---------- Area snapshots ----------

/// Read interval per area, for freshness ("Updated 40 s ago", stale after 2.5 intervals).
pub fn interval_secs(area: &str) -> u64 {
    use crate::polling::insights::{FAST_INTERVAL_SECS, SLOW_INTERVAL_SECS};
    match area {
        "wireguard" | "ipsec" | "ppp" | "bgp" | "ospf" | "queues" => FAST_INTERVAL_SECS,
        _ => SLOW_INTERVAL_SECS,
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct AreaRow {
    pub area: String,
    pub status: String,
    pub reason: Option<String>,
    pub data: Option<Value>,
    pub item_count: i32,
    pub first_read_at: Ts,
    pub updated_at: Ts,
    pub last_error_at: Option<Ts>,
    pub last_error_message: Option<String>,
}

pub async fn area_rows(db: &sqlx::PgPool, device: Uuid) -> anyhow::Result<HashMap<String, AreaRow>> {
    Ok(sqlx::query_as::<_, AreaRow>(
        r#"SELECT "Area","Status","Reason","Data","ItemCount","FirstReadAt","UpdatedAt","LastErrorAt","LastErrorMessage"
           FROM "DeviceInsightAreas" WHERE "DeviceId" = $1"#,
    )
    .bind(device)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|r| (r.area.clone(), r))
    .collect())
}

/// Stores one area's reading. A failed read after a successful one keeps the last data and records
/// the error (shown as "Couldn't refresh"); a failed first read marks the area unavailable.
async fn save_area(ctx: &AppCtx, device: Uuid, area: &str, result: Result<(Value, usize), &str>, prev: Option<&AreaRow>, now: Ts) -> anyhow::Result<()> {
    match result {
        Ok((data, count)) => {
            sqlx::query(
                r#"INSERT INTO "DeviceInsightAreas" ("DeviceId","Area","Status","Reason","Data","ItemCount","FirstReadAt","UpdatedAt","LastErrorAt","LastErrorMessage")
                   VALUES ($1,$2,'ok',NULL,$3,$4,$5,$5,NULL,NULL)
                   ON CONFLICT ("DeviceId","Area") DO UPDATE SET "Status"='ok',"Reason"=NULL,"Data"=EXCLUDED."Data","ItemCount"=EXCLUDED."ItemCount",
                   "UpdatedAt"=EXCLUDED."UpdatedAt","LastErrorAt"=NULL,"LastErrorMessage"=NULL"#,
            )
            .bind(device)
            .bind(area)
            .bind(data)
            .bind(count as i32)
            .bind(now)
            .execute(&ctx.db)
            .await?;
        }
        Err(reason) if prev.is_some_and(|p| p.status == "ok") => {
            sqlx::query(r#"UPDATE "DeviceInsightAreas" SET "LastErrorAt"=$3,"LastErrorMessage"=$4 WHERE "DeviceId"=$1 AND "Area"=$2"#)
                .bind(device)
                .bind(area)
                .bind(now)
                .bind(trunc(reason, 500))
                .execute(&ctx.db)
                .await?;
        }
        Err(reason) => {
            sqlx::query(
                r#"INSERT INTO "DeviceInsightAreas" ("DeviceId","Area","Status","Reason","Data","ItemCount","FirstReadAt","UpdatedAt")
                   VALUES ($1,$2,'unavailable',$3,NULL,0,$4,$4)
                   ON CONFLICT ("DeviceId","Area") DO UPDATE SET "Status"='unavailable',"Reason"=EXCLUDED."Reason","Data"=NULL,"ItemCount"=0,
                   "UpdatedAt"=EXCLUDED."UpdatedAt""#,
            )
            .bind(device)
            .bind(area)
            .bind(trunc(reason, 500))
            .bind(now)
            .execute(&ctx.db)
            .await?;
        }
    }
    Ok(())
}

fn to_result<T: Serialize>(a: &Area<Vec<T>>) -> Result<(Value, usize), &str> {
    match a {
        Area::Ok(rows) => Ok((serde_json::to_value(rows).unwrap_or(Value::Null), rows.len())),
        Area::Unavailable(r) => Err(r.as_str()),
    }
}

// ---------- Persisting a poll ----------

/// Saves everything read this poll and evaluates it. Failures are logged, never fatal to the poll.
pub async fn persist(ctx: &AppCtx, device: &Device, health: Option<&Area<Vec<HealthSensor>>>, insights: &Insights) {
    if health.is_none() && insights.is_empty() {
        return;
    }
    if let Err(e) = persist_inner(ctx, device, health, insights).await {
        tracing::warn!("Saving insights of {} failed: {e:#}", device.name);
    }
}

async fn persist_inner(ctx: &AppCtx, device: &Device, health: Option<&Area<Vec<HealthSensor>>>, ins: &Insights) -> anyhow::Result<()> {
    let now = Utc::now();
    let t = thresholds(&ctx.db).await;
    let areas = area_rows(&ctx.db, device.id).await?;

    if let Some(h) = health {
        match h {
            Area::Ok(sensors) => {
                crate::services::health::save_sensors(ctx, device.id, sensors, now).await?;
                save_area(ctx, device.id, "health", Ok((Value::Null, sensors.len())), areas.get("health"), now).await?;
                let prev: HashMap<String, Level> =
                    load_states(&ctx.db, device.id, &[AREA_HARDWARE]).await?.into_iter().map(|s| (s.item.clone(), s.level())).collect();
                apply(ctx, device, &[AREA_HARDWARE], crate::services::health::findings(sensors, &prev, &t), now).await?;
            }
            Area::Unavailable(r) => save_area(ctx, device.id, "health", Err(r), areas.get("health"), now).await?,
        }
    }

    if let Some(p) = &ins.poe {
        save_area(ctx, device.id, "poe", to_result(p), areas.get("poe"), now).await?;
        if let Area::Ok(ports) = p {
            apply(ctx, device, &[AREA_POE], poe_findings(ports), now).await?;
        }
    }
    if let Some(p) = &ins.ports {
        match p {
            Area::Ok(ports) => {
                let data = ports_data(ports, areas.get("ports"), now);
                save_area(ctx, device.id, "ports", Ok((data, ports.len())), areas.get("ports"), now).await?;
                save_port_samples(ctx, device.id, ports, now).await?;
                let hour = port_deltas(&ctx.db, device.id, now - chrono::Duration::hours(1), now).await?;
                let prev_optics: HashMap<String, Level> =
                    load_states(&ctx.db, device.id, &[AREA_OPTICS]).await?.into_iter().map(|s| (s.item.clone(), s.level())).collect();
                apply(ctx, device, &[AREA_OPTICS], optics_findings(ports, &prev_optics, &t), now).await?;
                let (errors, flaps) = port_error_findings(ports, &hour, &t);
                apply(ctx, device, &[AREA_PORT_ERRORS], errors, now).await?;
                apply(ctx, device, &[AREA_LINK_FLAP], flaps, now).await?;
                let usual = ctx.ext.polling.network_alerts.usual_speeds.get(&ctx.db, device.id, now).await;
                apply_link_speed(ctx, device, ports, usual, now).await?;
            }
            Area::Unavailable(r) => save_area(ctx, device.id, "ports", Err(r), areas.get("ports"), now).await?,
        }
    }
    if let Some(Area::Ok(alerts)) = &ins.dhcp_alerts {
        let prev = load_states(&ctx.db, device.id, &[AREA_DHCP]).await?;
        let unknown = alerts.iter().any(|a| !a.unknown_servers.is_empty());
        // Nearly always nothing to report: no client names needed, nothing to write
        if unknown || !prev.is_empty() {
            let clients = if unknown { ctx.clients.get().await } else { Default::default() };
            let f = crate::services::network_alerts::rogue_dhcp::findings(alerts, &prev, &|m| mac_label(ctx, &clients, m));
            apply(ctx, device, &[AREA_DHCP], f, now).await?;
        }
    }
    if let Some(f) = &ins.firewall {
        save_area(ctx, device.id, "firewall", to_result(f), areas.get("firewall"), now).await?;
        if let Area::Ok(rules) = f {
            let rows: Vec<(String, [Option<i64>; 4])> = rules.iter().map(|r| (r.id.clone(), [r.packets, r.bytes, None, None])).collect();
            save_counter_samples(ctx, device.id, "firewall", &rows, now).await?;
        }
    }
    if let Some(q) = &ins.queues {
        save_area(ctx, device.id, "queues", to_result(q), areas.get("queues"), now).await?;
        if let Area::Ok(queues) = q {
            let rows: Vec<(String, [Option<i64>; 4])> =
                queues.iter().map(|q| (q.id.clone(), [q.bytes_up, q.bytes_down, q.dropped_up, q.dropped_down])).collect();
            save_counter_samples(ctx, device.id, "queue", &rows, now).await?;
        }
    }

    for (name, a) in [("wireguard", ins.wireguard.as_ref().map(to_result)), ("ipsec", ins.ipsec.as_ref().map(to_result)), ("ppp", ins.ppp.as_ref().map(to_result))] {
        if let Some(r) = a {
            save_area(ctx, device.id, name, r, areas.get(name), now).await?;
        }
    }
    let wg = ins.wireguard.as_ref().and_then(|a| a.ok());
    let ipsec = ins.ipsec.as_ref().and_then(|a| a.ok());
    if wg.is_some() || ipsec.is_some() {
        let mut f = vec![];
        let prev = load_states(&ctx.db, device.id, &[AREA_VPN]).await?;
        if let Some(peers) = wg {
            f.extend(wireguard_findings(peers, &t));
        } else {
            // Not read this time: keep the WireGuard items as they are
            f.extend(keep(&prev, "wg:"));
        }
        if let Some(peers) = ipsec {
            f.extend(ipsec_findings(peers));
        } else {
            f.extend(keep(&prev, "ipsec:"));
        }
        apply(ctx, device, &[AREA_VPN], f, now).await?;
    }

    for (name, a) in [("bgp", ins.bgp.as_ref().map(to_result)), ("ospf", ins.ospf.as_ref().map(to_result))] {
        if let Some(r) = a {
            save_area(ctx, device.id, name, r, areas.get(name), now).await?;
        }
    }
    let bgp = ins.bgp.as_ref().and_then(|a| a.ok());
    let ospf = ins.ospf.as_ref().and_then(|a| a.ok());
    if bgp.is_some() || ospf.is_some() {
        let prev = load_states(&ctx.db, device.id, &[AREA_ROUTING]).await?;
        let mut f = vec![];
        match bgp {
            Some(s) => f.extend(bgp_findings(s, &prev)),
            None => f.extend(keep(&prev, "bgp:")),
        }
        match ospf {
            Some(n) => f.extend(ospf_findings(n, &prev, now)),
            None => f.extend(keep(&prev, "ospf:")),
        }
        apply(ctx, device, &[AREA_ROUTING], f, now).await?;
    }
    ctx.hub.metrics_updated(device.id);
    Ok(())
}

/// Link speed drops for one reading of the ports, given the ports' usual speeds. When reading those
/// failed, the speed check is skipped for this reading: the open issues and the hold timers stay as they
/// are (judging against no usual speeds would settle every open issue and restart every hold).
pub async fn apply_link_speed(ctx: &AppCtx, device: &Device, ports: &[Port], usual: anyhow::Result<HashMap<String, i32>>, now: Ts) -> anyhow::Result<()> {
    let usual = match usual {
        Ok(u) => u,
        Err(e) => {
            tracing::warn!("Reading the usual port speeds of {} failed, speeds not checked: {e:#}", device.name);
            return Ok(());
        }
    };
    let prev = load_states(&ctx.db, device.id, &[AREA_LINK_SPEED]).await?;
    let f = ctx.ext.polling.network_alerts.usual_speeds.findings(device.id, ports, &usual, &prev, now);
    apply(ctx, device, &[AREA_LINK_SPEED], f, now).await
}

/// "AA:BB:CC:DD:EE:FF (NAS)" for a known client, "AA:… (TP-Link)" by vendor, else the MAC. The MAC
/// comes first: a name can come from the device itself (DHCP host name), so it can't pose as another one.
pub fn mac_label(ctx: &AppCtx, clients: &crate::services::client_directory::ClientDirectorySnapshot, mac: &str) -> String {
    match clients.find_mac(Some(mac)) {
        Some(c) => format!("{mac} ({})", c.name),
        None => match ctx.mac_vendor.lookup(Some(mac)) {
            Some(v) => format!("{mac} ({v})"),
            None => mac.to_string(),
        },
    }
}

/// Re-states items of a sub-area that was not read, so [`apply`] keeps them unchanged.
fn keep(prev: &[ItemState], prefix: &str) -> Vec<Finding> {
    prev.iter()
        .filter(|s| s.item.starts_with(prefix))
        .map(|s| {
            let area = if s.area == AREA_VPN { AREA_VPN } else { AREA_ROUTING };
            let title = s.title.clone().unwrap_or_else(|| s.label.clone());
            Finding::new(area, s.item.clone(), s.label.clone(), s.level()).text(title.clone(), title).immediate(true).up(s.ever_up)
        })
        .collect()
}

// ---------- Ports ----------

/// Port list plus per-port rates (from the previous reading) and "errors rising" flags.
fn ports_data(ports: &[Port], prev: Option<&AreaRow>, now: Ts) -> Value {
    let mut rates = serde_json::Map::new();
    let mut rising = vec![];
    if let Some(prev) = prev.filter(|p| p.status == "ok")
        && let Some(old) = prev.data.as_ref().and_then(|d| d.get("ports")).and_then(|p| serde_json::from_value::<Vec<Port>>(p.clone()).ok())
    {
        let secs = (now - prev.updated_at).num_milliseconds() as f64 / 1000.0;
        for p in ports {
            let Some(o) = old.iter().find(|o| o.name == p.name) else { continue };
            if secs > 0.0 {
                let rate = |cur: Option<i64>, before: Option<i64>| match (cur, before) {
                    (Some(c), Some(b)) if c >= b => Some(((c - b) as f64 * 8.0 / secs).round() as i64),
                    _ => None,
                };
                rates.insert(p.name.clone(), json!({ "rxBps": rate(p.rx_bytes, o.rx_bytes), "txBps": rate(p.tx_bytes, o.tx_bytes) }));
            }
            let errs = |x: &Port| x.rx_errors.unwrap_or(0) + x.tx_errors.unwrap_or(0) + x.fcs_errors.unwrap_or(0);
            if errs(p) > errs(o) {
                rising.push(p.name.clone());
            }
        }
    }
    json!({ "ports": ports, "rates": rates, "rising": rising })
}

async fn save_port_samples(ctx: &AppCtx, device: Uuid, ports: &[Port], now: Ts) -> anyhow::Result<()> {
    if ports.is_empty() {
        return Ok(());
    }
    let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(
        r#"INSERT INTO "DevicePortSamples" ("DeviceId","Port","Timestamp","RxBytes","TxBytes","RxErrors","TxErrors","FcsErrors","RxDrops","TxDrops","LinkDowns","RxPowerDbm","TxPowerDbm","LinkMbps") "#,
    );
    qb.push_values(ports, |mut b, p| {
        b.push_bind(device)
            .push_bind(trunc(&p.name, 64))
            .push_bind(now)
            .push_bind(p.rx_bytes)
            .push_bind(p.tx_bytes)
            .push_bind(p.rx_errors)
            .push_bind(p.tx_errors)
            .push_bind(p.fcs_errors)
            .push_bind(p.rx_drops)
            .push_bind(p.tx_drops)
            .push_bind(p.link_downs)
            .push_bind(p.sfp.as_ref().and_then(|s| s.rx_power_dbm))
            .push_bind(p.sfp.as_ref().and_then(|s| s.tx_power_dbm))
            .push_bind(crate::services::network_alerts::link_speed::sample_mbps(p));
    });
    qb.push(" ON CONFLICT DO NOTHING");
    qb.build().execute(&ctx.db).await?;
    Ok(())
}

async fn save_counter_samples(ctx: &AppCtx, device: Uuid, area: &str, rows: &[(String, [Option<i64>; 4])], now: Ts) -> anyhow::Result<()> {
    for chunk in rows.chunks(1000) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(r#"INSERT INTO "DeviceCounterSamples" ("DeviceId","Area","Item","Timestamp","A","B","C","D") "#);
        qb.push_values(chunk, |mut b, (item, v)| {
            b.push_bind(device).push_bind(area).push_bind(trunc(item, 64)).push_bind(now).push_bind(v[0]).push_bind(v[1]).push_bind(v[2]).push_bind(v[3]);
        });
        qb.push(" ON CONFLICT DO NOTHING");
        qb.build().execute(&ctx.db).await?;
    }
    Ok(())
}

/// Increases of each port counter between `since` and `until`. A counter that went down (reboot,
/// reset) counts its new value as the increase, and the time of the latest reset is reported.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortDeltas {
    pub rx_errors: i64,
    pub tx_errors: i64,
    pub fcs_errors: i64,
    pub rx_drops: i64,
    pub tx_drops: i64,
    pub link_downs: i64,
    pub reset_at: Option<Ts>,
}

impl PortDeltas {
    pub fn errors(&self) -> i64 {
        self.rx_errors + self.tx_errors + self.fcs_errors
    }
}

pub async fn port_deltas(db: &sqlx::PgPool, device: Uuid, since: Ts, until: Ts) -> anyhow::Result<HashMap<String, PortDeltas>> {
    // The sample before `since` is the baseline for the first increase in the window
    let rows: Vec<(String, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<Ts>)> = sqlx::query_as(
        r#"WITH s AS (
             SELECT "Port","Timestamp",
               "RxErrors" - lag("RxErrors") OVER w AS rx, "RxErrors" AS rx0,
               "TxErrors" - lag("TxErrors") OVER w AS tx, "TxErrors" AS tx0,
               "FcsErrors" - lag("FcsErrors") OVER w AS fcs, "FcsErrors" AS fcs0,
               "RxDrops" - lag("RxDrops") OVER w AS rxd, "RxDrops" AS rxd0,
               "TxDrops" - lag("TxDrops") OVER w AS txd, "TxDrops" AS txd0,
               "LinkDowns" - lag("LinkDowns") OVER w AS ld, "LinkDowns" AS ld0,
               lag("Timestamp") OVER w AS prev_ts
             FROM "DevicePortSamples"
             WHERE "DeviceId" = $1 AND "Timestamp" > $2 - interval '10 minutes' AND "Timestamp" <= $3
             WINDOW w AS (PARTITION BY "Port" ORDER BY "Timestamp"))
           SELECT "Port",
             SUM(CASE WHEN rx < 0 THEN rx0 ELSE rx END)::bigint,
             SUM(CASE WHEN tx < 0 THEN tx0 ELSE tx END)::bigint,
             SUM(CASE WHEN fcs < 0 THEN fcs0 ELSE fcs END)::bigint,
             SUM(CASE WHEN rxd < 0 THEN rxd0 ELSE rxd END)::bigint,
             SUM(CASE WHEN txd < 0 THEN txd0 ELSE txd END)::bigint,
             SUM(CASE WHEN ld < 0 THEN ld0 ELSE ld END)::bigint,
             MAX(CASE WHEN rx < 0 OR tx < 0 OR fcs < 0 OR ld < 0 THEN "Timestamp" END)
           FROM s WHERE "Timestamp" > $2 AND prev_ts IS NOT NULL
           GROUP BY "Port""#,
    )
    .bind(device)
    .bind(since)
    .bind(until)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(port, rx, tx, fcs, rxd, txd, ld, reset)| {
            (
                port,
                PortDeltas {
                    rx_errors: rx.unwrap_or(0),
                    tx_errors: tx.unwrap_or(0),
                    fcs_errors: fcs.unwrap_or(0),
                    rx_drops: rxd.unwrap_or(0),
                    tx_drops: txd.unwrap_or(0),
                    link_downs: ld.unwrap_or(0),
                    reset_at: reset,
                },
            )
        })
        .collect())
}

/// Increases of counter A and B (and C, D) per item between `since` and `until`, with the latest reset.
pub async fn counter_deltas(db: &sqlx::PgPool, device: Uuid, area: &str, since: Ts, until: Ts) -> anyhow::Result<HashMap<String, ([i64; 4], Option<Ts>)>> {
    let rows: Vec<(String, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<Ts>)> = sqlx::query_as(
        r#"WITH s AS (
             SELECT "Item","Timestamp",
               "A" - lag("A") OVER w AS a, "A" AS a0, "B" - lag("B") OVER w AS b, "B" AS b0,
               "C" - lag("C") OVER w AS c, "C" AS c0, "D" - lag("D") OVER w AS d, "D" AS d0,
               lag("Timestamp") OVER w AS prev_ts
             FROM "DeviceCounterSamples"
             WHERE "DeviceId" = $1 AND "Area" = $2 AND "Timestamp" > $3 - interval '10 minutes' AND "Timestamp" <= $4
             WINDOW w AS (PARTITION BY "Item" ORDER BY "Timestamp"))
           SELECT "Item",
             SUM(CASE WHEN a < 0 THEN a0 ELSE a END)::bigint, SUM(CASE WHEN b < 0 THEN b0 ELSE b END)::bigint,
             SUM(CASE WHEN c < 0 THEN c0 ELSE c END)::bigint, SUM(CASE WHEN d < 0 THEN d0 ELSE d END)::bigint,
             MAX(CASE WHEN a < 0 OR b < 0 THEN "Timestamp" END)
           FROM s WHERE "Timestamp" > $3 AND prev_ts IS NOT NULL
           GROUP BY "Item""#,
    )
    .bind(device)
    .bind(area)
    .bind(since)
    .bind(until)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(i, a, b, c, d, r)| (i, ([a.unwrap_or(0), b.unwrap_or(0), c.unwrap_or(0), d.unwrap_or(0)], r))).collect())
}

pub fn is_physical(p: &Port) -> bool {
    matches!(p.kind.as_str(), "ether" | "wlan" | "wifi")
}

pub fn poe_label(status: Option<&str>) -> &'static str {
    match status {
        Some("powered-on") => "Powering",
        Some("waiting-for-load") => "No device",
        Some("short-circuit") => "Short circuit",
        Some("overload") => "Overload",
        Some("voltage-too-low") => "Voltage too low",
        Some("current-too-low") => "Draw too low",
        _ => "Off",
    }
}

pub fn poe_level(p: &PoePort) -> Level {
    match p.status.as_deref() {
        Some("short-circuit" | "overload") => Level::Critical,
        Some("voltage-too-low" | "current-too-low") => Level::Warning,
        Some("powered-on") => Level::Normal,
        _ => Level::Info,
    }
}

pub fn poe_findings(ports: &[PoePort]) -> Vec<Finding> {
    ports
        .iter()
        .map(|p| {
            let level = poe_level(p);
            let what = poe_label(p.status.as_deref()).to_ascii_lowercase();
            let title = format!("{} PoE {what}", p.interface);
            let message = if level.is_issue() { title.clone() } else { format!("{} PoE OK again ({what})", p.interface) };
            Finding::new(AREA_POE, p.interface.clone(), p.interface.clone(), level)
                .text(title, message)
                .value(p.power_w, "W")
                .immediate(level == Level::Critical)
                .alert("PoeFault", true)
        })
        .collect()
}

/// Supply voltage range of SFF-8472 modules (3.3 V ± 5 %).
pub const SFP_VOLTAGE_RANGE: (f64, f64) = (3.13, 3.47);

/// Level of each optic measurement, with 1 dB (RX) / 3 °C (temperature) hysteresis against `prev`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpticsStates {
    pub rx: Level,
    pub temp: Level,
    pub voltage: Level,
}

impl Serialize for Level {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

pub fn optics_states(sfp: &crate::polling::insights::SfpModule, prev: Level, t: &Thresholds) -> OpticsStates {
    let rx = match sfp.rx_power_dbm {
        Some(v) => {
            let (w, c) = (t.rx_power_dbm.warn, t.rx_power_dbm.crit);
            // Recover only 1 dB above the line that was crossed
            if v < c || (prev == Level::Critical && v < c + 1.0) {
                Level::Critical
            } else if v < w || (prev.is_issue() && v < w + 1.0) {
                Level::Warning
            } else {
                Level::Normal
            }
        }
        None => Level::Info,
    };
    let temp = match sfp.temperature_c {
        Some(v) => temp_level(v, t.sfp_temp, prev),
        None => Level::Info,
    };
    let voltage = match sfp.supply_voltage {
        Some(v) if v < SFP_VOLTAGE_RANGE.0 || v > SFP_VOLTAGE_RANGE.1 => Level::Warning,
        Some(_) => Level::Normal,
        None => Level::Info,
    };
    OpticsStates { rx, temp, voltage }
}

/// A temperature level with 3 °C hysteresis against the previous level.
pub fn temp_level(v: f64, p: Pair, prev: Level) -> Level {
    if v >= p.crit || (prev == Level::Critical && v >= p.crit - 3.0) {
        Level::Critical
    } else if v >= p.warn || (prev.is_issue() && v >= p.warn - 3.0) {
        Level::Warning
    } else {
        Level::Normal
    }
}

fn worst(levels: &[Level]) -> Level {
    levels.iter().copied().max_by_key(|l| (l.rank(), matches!(l, Level::Normal) as u8)).unwrap_or(Level::Info)
}

pub fn optics_findings(ports: &[Port], prev: &HashMap<String, Level>, t: &Thresholds) -> Vec<Finding> {
    let mut out = vec![];
    for p in ports {
        let Some(sfp) = &p.sfp else { continue };
        // Optical levels mean nothing while the link is down
        if !p.running || p.disabled {
            continue;
        }
        let s = optics_states(sfp, prev.get(&p.name).copied().unwrap_or(Level::Normal), t);
        let level = worst(&[s.rx, s.temp, s.voltage]);
        let (title, value, unit) = if s.rx.is_issue() && s.rx.rank() >= s.temp.rank() {
            (format!("{} RX {:.1} dBm", p.name, sfp.rx_power_dbm.unwrap_or_default()), sfp.rx_power_dbm, "dBm")
        } else if s.temp.is_issue() {
            (format!("{} module {:.0} °C", p.name, sfp.temperature_c.unwrap_or_default()), sfp.temperature_c, "C")
        } else if s.voltage.is_issue() {
            (format!("{} module supply {:.2} V", p.name, sfp.supply_voltage.unwrap_or_default()), sfp.supply_voltage, "V")
        } else {
            (format!("{} optics OK", p.name), sfp.rx_power_dbm, "dBm")
        };
        let message = if level.is_issue() {
            title.clone()
        } else {
            format!("{} optics back to normal (RX {:.1} dBm)", p.name, sfp.rx_power_dbm.unwrap_or_default())
        };
        out.push(Finding::new(AREA_OPTICS, p.name.clone(), p.name.clone(), level).text(title, message).value(value, unit).alert("OpticsOutOfRange", true));
    }
    out
}

pub fn count_level(v: f64, p: Pair) -> Level {
    if v >= p.crit {
        Level::Critical
    } else if v >= p.warn {
        Level::Warning
    } else {
        Level::Normal
    }
}

/// Error and flap findings for physical ports; they alert as `InterfaceErrors` and `LinkFlap`.
pub fn port_error_findings(ports: &[Port], hour: &HashMap<String, PortDeltas>, t: &Thresholds) -> (Vec<Finding>, Vec<Finding>) {
    let (mut errors, mut flaps) = (vec![], vec![]);
    for p in ports.iter().filter(|p| is_physical(p) && !p.disabled) {
        let d = hour.get(&p.name).cloned().unwrap_or_default();
        let e = d.errors();
        let level = count_level(e as f64, t.errors_per_hour);
        let title = format!("{} {e} errors in the last hour", p.name);
        let msg = if level.is_issue() { title.clone() } else { format!("{} errors back to normal", p.name) };
        errors.push(Finding::new(AREA_PORT_ERRORS, p.name.clone(), p.name.clone(), level).text(title, msg).value(Some(e as f64), "").alert("InterfaceErrors", true));
        let f = d.link_downs;
        let level = count_level(f as f64, t.flaps_per_hour);
        let title = format!("{} link went down {f}× in the last hour", p.name);
        let msg = if level.is_issue() { title.clone() } else { format!("{} link stable again", p.name) };
        flaps.push(Finding::new(AREA_LINK_FLAP, p.name.clone(), p.name.clone(), level).text(title, msg).value(Some(f as f64), "").alert("LinkFlap", true));
    }
    (errors, flaps)
}

// ---------- VPN ----------

/// "Branch Berlin", else the public key shortened to "AbC4…9xY=".
pub fn wireguard_label(p: &WireGuardPeer) -> String {
    if let Some(n) = &p.name {
        return n.clone();
    }
    match &p.public_key {
        Some(k) if k.len() > 10 => format!("{}…{}", &k[..4], &k[k.len() - 4..]),
        Some(k) => k.clone(),
        None => p.id.clone(),
    }
}

/// "up" | "down" | "idle" | "never" | "disabled"
pub fn wireguard_state(p: &WireGuardPeer, t: &Thresholds) -> &'static str {
    if p.disabled {
        "disabled"
    } else if p.is_up_within(t.wireguard_down_after_seconds) {
        "up"
    } else if p.endpoint_configured {
        "down"
    } else if p.last_handshake_secs.is_some() {
        "idle"
    } else {
        "never"
    }
}

fn age(secs: f64) -> String {
    let s = secs as i64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min", s / 60)
    } else if s < 86400 {
        format!("{} h", s / 3600)
    } else {
        format!("{} d", s / 86400)
    }
}

pub fn wireguard_findings(peers: &[WireGuardPeer], t: &Thresholds) -> Vec<Finding> {
    peers
        .iter()
        .map(|p| {
            let label = wireguard_label(p);
            let state = wireguard_state(p, t);
            let level = match state {
                "up" => Level::Normal,
                "down" => Level::Critical,
                _ => Level::Info,
            };
            let title = format!("WireGuard \"{label}\" down");
            let message = match state {
                "down" => format!(
                    "WireGuard peer \"{label}\" ({}) has had no handshake for {}",
                    p.endpoint.as_deref().unwrap_or("no endpoint"),
                    p.last_handshake_secs.map(age).unwrap_or_else(|| "ever".into())
                ),
                _ => format!("WireGuard peer \"{label}\" is up again"),
            };
            Finding::new(AREA_VPN, format!("wg:{}", p.id), format!("WireGuard \"{label}\""), level)
                .text(title, message)
                .up(state == "up")
                .alert("VpnPeerDown", true)
        })
        .collect()
}

/// "established" | "not_connected" | "waiting" | "other"
pub fn ipsec_state(p: &IpsecPeer) -> &'static str {
    match p.state.as_deref() {
        Some("established") => "established",
        None if p.passive => "waiting",
        None => "not_connected",
        Some(_) => "other",
    }
}

pub fn ipsec_findings(peers: &[IpsecPeer]) -> Vec<Finding> {
    peers
        .iter()
        .map(|p| {
            let state = ipsec_state(p);
            let level = match state {
                "established" => Level::Normal,
                "not_connected" => Level::Critical,
                "other" => Level::Warning,
                _ => Level::Info,
            };
            let title = match state {
                "other" => format!("IPsec \"{}\" {}", p.name, p.state.as_deref().unwrap_or_default()),
                _ => format!("IPsec \"{}\" not connected", p.name),
            };
            let message = if level.is_issue() { title.clone() } else { format!("IPsec peer \"{}\" is established again", p.name) };
            Finding::new(AREA_VPN, format!("ipsec:{}", p.name), format!("IPsec \"{}\"", p.name), level)
                .text(title, message)
                .up(state == "established")
                .alert("VpnPeerDown", true)
        })
        .collect()
}

// ---------- Routing ----------

pub fn bgp_findings(sessions: &[BgpSession], prev: &[ItemState]) -> Vec<Finding> {
    sessions
        .iter()
        .map(|s| {
            let item = format!("bgp:{}", s.name);
            let ever_up = s.is_up() || prev.iter().any(|p| p.item == item && p.ever_up);
            let level = if s.disabled {
                Level::Info
            } else if s.is_up() {
                Level::Normal
            } else {
                Level::Critical
            };
            let title = format!("BGP \"{}\" not established", s.name);
            let message = if level.is_issue() {
                format!("BGP session \"{}\" ({}) is {}", s.name, s.remote_address.as_deref().unwrap_or("?"), s.state)
            } else {
                format!("BGP session \"{}\" is established again", s.name)
            };
            // A session that never came up shows as down but does not page anyone
            Finding::new(AREA_ROUTING, item, format!("BGP \"{}\"", s.name), level).text(title, message).up(s.is_up()).alert("RoutingPeerDown", ever_up)
        })
        .collect()
}

/// How long a lost OSPF neighbor stays listed.
pub const OSPF_LOST_KEEP_HOURS: i64 = 24;

pub fn ospf_findings(neighbors: &[OspfNeighbor], prev: &[ItemState], now: Ts) -> Vec<Finding> {
    let mut out: Vec<Finding> = neighbors
        .iter()
        .map(|n| {
            let normal = n.is_up() || n.state.eq_ignore_ascii_case("2-way");
            let level = if normal { Level::Normal } else { Level::Warning };
            let title = format!("OSPF neighbor {} forming ({})", n.router_id, n.state);
            let message = if normal { format!("OSPF neighbor {} is {}", n.router_id, n.state) } else { title.clone() };
            Finding::new(AREA_ROUTING, format!("ospf:{}", n.router_id), format!("OSPF {}", n.router_id), level).text(title, message).up(n.is_up()).alert("RoutingPeerDown", false)
        })
        .collect();
    // Neighbors that were Full and disappeared: "Lost" for a day
    for p in prev.iter().filter(|p| p.item.starts_with("ospf:") && p.ever_up) {
        if out.iter().any(|f| f.item == p.item) {
            continue;
        }
        let rid = p.item.trim_start_matches("ospf:");
        let already_lost = p.level() == Level::Critical;
        if already_lost && now - p.since > chrono::Duration::hours(OSPF_LOST_KEEP_HOURS) {
            continue;
        }
        let title = format!("OSPF neighbor {rid} lost");
        out.push(Finding::new(AREA_ROUTING, p.item.clone(), p.label.clone(), Level::Critical).text(title.clone(), title).immediate(true).up(true).alert("RoutingPeerDown", true));
    }
    out
}

// ---------- Issues ----------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub id: String,
    pub device_id: Uuid,
    pub area: String,
    pub severity: String,
    pub title: String,
    pub item: String,
    pub label: String,
    pub since: Ts,
    pub tab: String,
    pub item_param: Option<String>,
}

/// Issues (warning/critical items) of one device or of all devices, worst and newest first.
pub async fn issues(db: &sqlx::PgPool, device: Option<Uuid>) -> anyhow::Result<Vec<Issue>> {
    let rows: Vec<(Uuid, String, String, String, String, Option<String>, Ts)> = sqlx::query_as(
        r#"SELECT "DeviceId","Area","Item","Label","State","Title","Since" FROM "DeviceItemStates"
           WHERE "State" IN ('warning','critical') AND ($1::uuid IS NULL OR "DeviceId" = $1)
           ORDER BY CASE "State" WHEN 'critical' THEN 0 ELSE 1 END, "Since" DESC"#,
    )
    .bind(device)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(device_id, area, item, label, state, title, since)| {
            let (tab, item_param) = tab_for(&area, &item);
            Issue {
                id: format!("{device_id}:{area}:{item}"),
                device_id,
                tab: tab.into(),
                item_param,
                title: title.unwrap_or_else(|| label.clone()),
                severity: state,
                area,
                item,
                label,
                since,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_thresholds_are_valid_and_validation_catches_order() {
        assert!(Thresholds::default().validate().is_ok());
        let t = Thresholds { cpu_temp: Pair { warn: 80.0, crit: 70.0 }, ..Default::default() };
        assert_eq!(t.validate(), Err(("cpuTemp", "Critical must be higher than warning.")));
        let t = Thresholds { rx_power_dbm: Pair { warn: -25.0, crit: -20.0 }, ..Default::default() };
        assert_eq!(t.validate(), Err(("rxPowerDbm", "Critical must be lower than warning.")));
        let t = Thresholds { wireguard_down_after_seconds: 60.0, ..Default::default() };
        assert!(t.validate().is_err());
        // Partial JSON keeps the other defaults
        let t: Thresholds = serde_json::from_str(r#"{"cpuTemp":{"warn":60,"crit":75}}"#).unwrap();
        assert_eq!(t.cpu_temp, Pair { warn: 60.0, crit: 75.0 });
        assert_eq!(t.board_temp, Thresholds::default().board_temp);
    }

    #[test]
    fn debounce_needs_two_readings_unless_immediate() {
        let first = step(None, Level::Warning, false);
        assert_eq!((first.state, first.pending, first.pending_count, first.changed), (Level::Normal, Some(Level::Warning), 1, false));
        let second = step(Some((Level::Normal, Some(Level::Warning), 1)), Level::Warning, false);
        assert!(second.changed && second.event && second.escalation);
        assert_eq!(second.state, Level::Warning);
        let now = step(None, Level::Critical, true);
        assert!(now.changed && now.escalation);
        // Back to normal is debounced too, and is a recovery
        let r1 = step(Some((Level::Critical, None, 0)), Level::Normal, false);
        assert!(!r1.changed);
        let r2 = step(Some((Level::Critical, Some(Level::Normal), 1)), Level::Normal, false);
        assert!(r2.changed && r2.recovery && !r2.escalation);
        // A flicker resets the pending count
        let flick = step(Some((Level::Normal, Some(Level::Warning), 1)), Level::Critical, false);
        assert_eq!((flick.pending, flick.pending_count), (Some(Level::Critical), 1));
        // normal ↔ info is silent and immediate
        let q = step(Some((Level::Normal, None, 0)), Level::Info, false);
        assert!(q.changed && !q.event);
    }

    #[test]
    fn temperature_hysteresis() {
        let p = Pair { warn: 70.0, crit: 85.0 };
        assert_eq!(temp_level(71.0, p, Level::Normal), Level::Warning);
        assert_eq!(temp_level(68.0, p, Level::Warning), Level::Warning, "within 3 °C of the line");
        assert_eq!(temp_level(66.9, p, Level::Warning), Level::Normal);
        assert_eq!(temp_level(83.0, p, Level::Critical), Level::Critical);
        assert_eq!(temp_level(81.0, p, Level::Critical), Level::Warning);
    }

    fn port(name: &str, kind: &str) -> Port {
        Port { name: name.into(), kind: kind.into(), running: true, ..Default::default() }
    }

    #[test]
    fn optics_only_while_link_up_with_rx_hysteresis() {
        use crate::polling::insights::SfpModule;
        let t = Thresholds::default();
        let mut p = port("sfp1", "ether");
        p.sfp = Some(SfpModule { rx_power_dbm: Some(-21.4), temperature_c: Some(41.0), supply_voltage: Some(3.3), ..Default::default() });
        let f = optics_findings(std::slice::from_ref(&p), &HashMap::new(), &t);
        assert_eq!(f[0].level, Level::Warning);
        assert_eq!(f[0].title, "sfp1 RX -21.4 dBm");
        // -19.5 is above -20 but within 1 dB: stays warning
        p.sfp.as_mut().unwrap().rx_power_dbm = Some(-19.5);
        let f = optics_findings(std::slice::from_ref(&p), &[("sfp1".to_string(), Level::Warning)].into(), &t);
        assert_eq!(f[0].level, Level::Warning);
        p.sfp.as_mut().unwrap().rx_power_dbm = Some(-18.0);
        let f = optics_findings(std::slice::from_ref(&p), &[("sfp1".to_string(), Level::Warning)].into(), &t);
        assert_eq!(f[0].level, Level::Normal);
        p.running = false;
        assert!(optics_findings(&[p], &HashMap::new(), &t).is_empty());
    }

    #[test]
    fn poe_levels() {
        let p = |s: &str| PoePort { interface: "ether5".into(), mode: Some("auto-on".into()), status: Some(s.into()), voltage: None, current_ma: None, power_w: None };
        let f = poe_findings(&[p("short-circuit"), p("current-too-low"), p("powered-on"), p("waiting-for-load")]);
        assert_eq!(f.iter().map(|f| f.level).collect::<Vec<_>>(), vec![Level::Critical, Level::Warning, Level::Normal, Level::Info]);
        assert!(f[0].immediate && !f[1].immediate);
        assert_eq!(f[0].title, "ether5 PoE short circuit");
    }

    #[test]
    fn port_errors_and_flaps_from_hourly_deltas() {
        let t = Thresholds::default();
        let ports = vec![port("ether7", "ether"), port("ether1", "ether"), port("bridge", "bridge")];
        let hour: HashMap<String, PortDeltas> = [("ether7".to_string(), PortDeltas { rx_errors: 300, fcs_errors: 12, link_downs: 4, ..Default::default() })].into();
        let (e, f) = port_error_findings(&ports, &hour, &t);
        assert_eq!(e.len(), 2, "only physical ports");
        assert_eq!(e[0].level, Level::Warning);
        assert_eq!(e[0].title, "ether7 312 errors in the last hour");
        assert_eq!(f[0].level, Level::Warning);
        assert_eq!(e[1].level, Level::Normal);
    }

    #[test]
    fn wireguard_down_only_with_configured_endpoint() {
        let t = Thresholds::default();
        let peer = |hs: Option<f64>, ep: bool| WireGuardPeer {
            id: "*1".into(),
            interface: Some("wg0".into()),
            name: Some("Berlin".into()),
            public_key: None,
            endpoint: ep.then(|| "203.0.113.7:13231".into()),
            endpoint_configured: ep,
            allowed_address: None,
            last_handshake_secs: hs,
            rx_bytes: None,
            tx_bytes: None,
            disabled: false,
        };
        assert_eq!(wireguard_state(&peer(Some(41.0), true), &t), "up");
        assert_eq!(wireguard_state(&peer(Some(720.0), true), &t), "down");
        assert_eq!(wireguard_state(&peer(None, true), &t), "down");
        assert_eq!(wireguard_state(&peer(Some(720.0), false), &t), "idle");
        assert_eq!(wireguard_state(&peer(None, false), &t), "never");
        let f = wireguard_findings(&[peer(Some(720.0), true)], &t);
        assert_eq!(f[0].level, Level::Critical);
        assert_eq!(f[0].item, "wg:*1");
        assert!(f[0].message.contains("no handshake for 12 min"), "{}", f[0].message);
        let pk = WireGuardPeer { name: None, public_key: Some("AbC4defghijklmnop9xY=".into()), ..peer(None, false) };
        assert_eq!(wireguard_label(&pk), "AbC4…9xY=");
    }

    #[test]
    fn bgp_never_up_does_not_alert_and_ospf_lost_is_kept() {
        let s = BgpSession { name: "upstream-b".into(), remote_address: None, remote_as: None, state: "active".into(), uptime_secs: None, prefixes_received: None, prefixes_sent: None, disabled: false };
        let f = bgp_findings(std::slice::from_ref(&s), &[]);
        assert_eq!(f[0].level, Level::Critical);
        assert!(!f[0].alert.as_ref().unwrap().allowed);
        let now = Utc::now();
        let prev = ItemState {
            area: AREA_ROUTING.into(),
            item: "bgp:upstream-b".into(),
            label: String::new(),
            state: "normal".into(),
            since: now,
            pending_state: None,
            pending_count: 0,
            title: None,
            ever_up: true,
            last_seen_at: now,
        };
        assert!(bgp_findings(&[s], std::slice::from_ref(&prev)).first().unwrap().alert.as_ref().unwrap().allowed);

        let ospf_prev = ItemState { item: "ospf:10.0.0.2".into(), label: "OSPF 10.0.0.2".into(), ..prev.clone() };
        let two_way = OspfNeighbor { router_id: "10.0.0.3".into(), address: None, interface: None, state: "2-Way".into(), adjacency_secs: None, state_changes: None };
        let f = ospf_findings(std::slice::from_ref(&two_way), std::slice::from_ref(&ospf_prev), now);
        assert_eq!(f[0].level, Level::Normal, "2-Way is normal");
        assert_eq!(f[1].title, "OSPF neighbor 10.0.0.2 lost");
        assert!(f[1].immediate);
        let old_lost = ItemState { state: "critical".into(), since: now - chrono::Duration::hours(25), ..ospf_prev };
        assert_eq!(ospf_findings(&[two_way], &[old_lost], now).len(), 1, "dropped after a day");
    }
}
