//! /api/v1/devices/{id}/… insight areas, issues and events, plus monitoring thresholds.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::devices::load_device;
use crate::api::dto::{DeviceDto, INSIGHT_TABS, IssueTop};
use crate::api::query::Window;
use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::{Device, DeviceType, Ts};
use crate::polling::insights::{BgpSession, FirewallRule, IpsecPeer, OspfNeighbor, PoePort, Port, PppSession, Queue, WireGuardPeer};
use crate::services::health;
use crate::services::insights::{self as ins, AreaRow, Level, THRESHOLDS_KEY, Thresholds};
use crate::services::settings;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/issues", get(all_issues))
        .route("/api/v1/devices/{id}/issues", get(device_issues))
        .route("/api/v1/devices/{id}/events", get(device_events))
        .route("/api/v1/devices/{id}/health", get(device_health))
        .route("/api/v1/devices/{id}/health/history", get(health_history))
        .route("/api/v1/devices/{id}/health/ignored", axum::routing::put(set_ignored))
        .route("/api/v1/devices/{id}/ports", get(device_ports))
        .route("/api/v1/devices/{id}/ports/{name}/history", get(port_history))
        .route("/api/v1/devices/{id}/vpn", get(device_vpn))
        .route("/api/v1/devices/{id}/routing", get(device_routing))
        .route("/api/v1/devices/{id}/queues", get(device_queues))
        .route("/api/v1/devices/{id}/firewall/filter", get(device_firewall))
        .route("/api/v1/settings/monitoring-thresholds", get(get_thresholds).put(put_thresholds))
}

async fn device_or_404(ctx: &AppCtx, id: Uuid) -> ApiResult<Device> {
    load_device(ctx, id).await?.ok_or(ApiError::NotFound)
}

fn is_routeros(d: &Device) -> bool {
    d.device_type.is_routeros()
}

/// Areas collected only for devices added as Router.
fn router_only(area: &str) -> bool {
    matches!(area, "wireguard" | "ipsec" | "ppp" | "bgp" | "ospf" | "queues" | "firewall")
}

/// The common area envelope: status, freshness and the last refresh error.
fn meta(d: &Device, area: &str, row: Option<&AreaRow>) -> Value {
    let interval = ins::interval_secs(area);
    let status = if !is_routeros(d) {
        "unsupported"
    } else if d.device_type == DeviceType::RouterOsSwitch && router_only(area) {
        "not_collected"
    } else {
        match row {
            None => "waiting",
            Some(r) if r.status != "ok" => "unavailable",
            Some(r) if r.item_count == 0 => "not_configured",
            Some(_) => "ok",
        }
    };
    json!({
        "status": status,
        "reason": row.and_then(|r| r.reason.clone()),
        "updatedAt": row.map(|r| r.updated_at),
        "intervalSeconds": interval,
        "lastError": row.and_then(|r| r.last_error_at.map(|at| json!({ "message": r.last_error_message, "at": at }))),
    })
}

/// One envelope for a tab made of several areas (VPN, Routing).
fn combined_meta(parts: &[Value]) -> Value {
    let st = |v: &Value| v["status"].as_str().unwrap_or("waiting").to_string();
    let statuses: Vec<String> = parts.iter().map(st).collect();
    let status = if statuses.iter().any(|s| s == "ok") {
        "ok"
    } else if let Some(s) = statuses.iter().find(|s| *s == "unsupported" || *s == "not_collected") {
        s.as_str()
    } else if statuses.iter().any(|s| s == "waiting") {
        "waiting"
    } else if statuses.iter().all(|s| s == "not_configured") {
        "not_configured"
    } else {
        "unavailable"
    };
    let updated = parts.iter().filter_map(|p| p["updatedAt"].as_str()).max();
    let reason = parts.iter().find_map(|p| p["reason"].as_str());
    json!({
        "status": status,
        "reason": reason,
        "updatedAt": updated,
        "intervalSeconds": parts.first().map(|p| p["intervalSeconds"].clone()).unwrap_or(json!(30)),
        "lastError": parts.iter().find(|p| !p["lastError"].is_null()).map(|p| p["lastError"].clone()),
    })
}

fn data<T: serde::de::DeserializeOwned>(row: Option<&AreaRow>) -> Vec<T> {
    row.and_then(|r| r.data.clone()).and_then(|d| serde_json::from_value(d).ok()).unwrap_or_default()
}

fn tab_status(m: &Value) -> &'static str {
    match m["status"].as_str() {
        Some("ok") => "available",
        Some("not_configured") => "not_configured",
        Some("not_collected") => "not_collected",
        Some("unsupported") => "unsupported",
        Some("unavailable") => "unavailable",
        _ => "waiting",
    }
}

/// Seconds after which a device's insights count as stale (2.5 slow intervals).
const STALE_AFTER_SECS: i64 = 150;

/// Fills issues, tab availability and the insights state of RouterOS devices.
pub async fn enrich_devices(ctx: &AppCtx, devices: &mut [DeviceDto]) -> anyhow::Result<()> {
    let ids: Vec<Uuid> = devices.iter().map(|d| d.id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let rows: Vec<(Uuid, AreaRowLite)> = sqlx::query_as::<_, (Uuid, String, String, i32, Ts)>(
        r#"SELECT "DeviceId","Area","Status","ItemCount","UpdatedAt" FROM "DeviceInsightAreas" WHERE "DeviceId" = ANY($1)"#,
    )
    .bind(&ids)
    .fetch_all(&ctx.db)
    .await?
    .into_iter()
    .map(|(id, area, status, count, updated)| (id, AreaRowLite { area, status, count, updated }))
    .collect();
    let mut by_device: HashMap<Uuid, Vec<AreaRowLite>> = HashMap::new();
    for (id, r) in rows {
        by_device.entry(id).or_default().push(r);
    }
    let issues = ins::issues(&ctx.db, None).await?;
    let now = Utc::now();
    for d in devices.iter_mut() {
        let Some(kind) = DeviceType::parse(&d.device_type).filter(|k| k.is_routeros()) else {
            continue;
        };
        let rows = by_device.remove(&d.id).unwrap_or_default();
        let fake = |area: &str| -> Option<AreaRow> {
            rows.iter().find(|r| r.area == area).map(|r| AreaRow {
                area: r.area.clone(),
                status: r.status.clone(),
                reason: None,
                data: None,
                item_count: r.count,
                first_read_at: r.updated,
                updated_at: r.updated,
                last_error_at: None,
                last_error_message: None,
            })
        };
        let dev = device_stub(d, kind);
        for tab in INSIGHT_TABS {
            let m = tab_meta(&dev, tab, &fake);
            d.areas.insert(tab.to_string(), tab_status(&m).to_string());
            let parts: Vec<&str> = match tab {
                "vpn" => vec!["wireguard", "ipsec", "ppp"],
                "routing" => vec!["bgp", "ospf"],
                other => vec![other],
            };
            let n: i64 = rows.iter().filter(|r| parts.contains(&r.area.as_str()) && r.status == "ok").map(|r| r.count as i64).sum();
            d.area_counts.insert(tab.to_string(), n);
            if let Some(t) = rows.iter().filter(|r| parts.contains(&r.area.as_str())).map(|r| r.updated).max() {
                d.area_updated_at.insert(tab.to_string(), t);
            }
        }
        let newest = rows.iter().map(|r| r.updated).max();
        d.insights_state = match newest {
            None => "waiting",
            Some(_) if d.status != "Online" => "stale",
            Some(t) if (now - t).num_seconds() > STALE_AFTER_SECS => "stale",
            Some(_) => "ok",
        }
        .into();
        let mine: Vec<&ins::Issue> = issues.iter().filter(|i| i.device_id == d.id).collect();
        d.issues.count = mine.len();
        d.issues.worst = mine.first().map(|i| i.severity.clone());
        d.issues.top = mine.first().map(|i| IssueTop { area: i.area.clone(), title: i.title.clone() });
    }
    Ok(())
}

struct AreaRowLite {
    area: String,
    status: String,
    count: i32,
    updated: Ts,
}

/// Enough of a [`Device`] for [`meta`].
fn device_stub(d: &DeviceDto, device_type: DeviceType) -> Device {
    Device {
        id: d.id,
        name: d.name.clone(),
        host: d.host.clone(),
        port: d.port,
        username: String::new(),
        encrypted_password: String::new(),
        device_type,
        status: d.status.clone(),
        model: None,
        firmware_version: None,
        mac_address: None,
        serial_number: None,
        lan_interface_list: None,
        wan_interface_list: None,
        polling_interval_seconds: 5,
        cpu_usage: None,
        memory_used: None,
        memory_total: None,
        uptime_seconds: None,
        created_at: d.created_at,
        last_seen_at: None,
        use_tls: false,
        tls_verify_mode: String::new(),
        tls_fingerprint: None,
        tls_pinned_at: None,
        tls_pinned_by: None,
        tls_certificate: None,
        tls_presented_fingerprint: None,
        tls_presented_certificate: None,
        tls_presented_at: None,
        tls_version: None,
        tls_ca_certificate: None,
        last_error: None,
        last_error_kind: None,
    }
}

/// The envelope of a device page tab.
fn tab_meta(d: &Device, tab: &str, row: &dyn Fn(&str) -> Option<AreaRow>) -> Value {
    match tab {
        "vpn" => combined_meta(&["wireguard", "ipsec", "ppp"].map(|a| meta(d, a, row(a).as_ref()))),
        "routing" => combined_meta(&["bgp", "ospf"].map(|a| meta(d, a, row(a).as_ref()))),
        other => meta(d, other, row(other).as_ref()),
    }
}

// ---------- Issues and events ----------

async fn device_issues(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    device_or_404(&ctx, id).await?;
    ok(ins::issues(&ctx.db, Some(id)).await?)
}

async fn all_issues(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let devices: Vec<(Uuid, String, String, String)> =
        sqlx::query_as(r#"SELECT "Id","Name","Status","DeviceType" FROM "Devices" WHERE "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')"#)
            .fetch_all(&ctx.db)
            .await?;
    let online: HashMap<Uuid, (String, String)> =
        devices.iter().filter(|d| d.2 == "Online").map(|d| (d.0, (d.1.clone(), d.3.clone()))).collect();
    let issues: Vec<Value> = ins::issues(&ctx.db, None)
        .await?
        .into_iter()
        .filter_map(|i| {
            let (name, kind) = online.get(&i.device_id)?;
            let mut v = serde_json::to_value(&i).ok()?;
            v["deviceName"] = json!(name);
            v["deviceType"] = json!(kind);
            Some(v)
        })
        .collect();
    ok(json!({
        "routerOsDevices": devices.len(),
        "offlineNotChecked": devices.len() - online.len(),
        "issues": issues,
    }))
}

#[derive(Deserialize)]
struct EventsQ {
    area: Option<String>,
    limit: Option<i64>,
}

async fn device_events(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, Q(q): Q<EventsQ>) -> ApiResult<Response> {
    device_or_404(&ctx, id).await?;
    let rows: Vec<(Ts, String, String, String, String, String, Option<f64>, Option<String>, String)> = sqlx::query_as(
        r#"SELECT "At","Area","Item","Label","FromState","ToState","Value","Unit","Message" FROM "DeviceEvents"
           WHERE "DeviceId" = $1 AND ($2::text IS NULL OR "Area" = $2) ORDER BY "At" DESC LIMIT $3"#,
    )
    .bind(id)
    .bind(q.area.filter(|a| !a.is_empty()))
    .bind(q.limit.unwrap_or(20).clamp(1, 200))
    .fetch_all(&ctx.db)
    .await?;
    ok(rows
        .into_iter()
        .map(|(at, area, item, label, from, to, value, unit, message)| {
            json!({ "at": at, "area": area, "item": item, "label": label, "from": from, "to": to, "value": value, "unit": unit, "message": message })
        })
        .collect::<Vec<_>>())
}

async fn states_by_item(ctx: &AppCtx, id: Uuid, areas: &[&str]) -> anyhow::Result<HashMap<(String, String), ins::ItemState>> {
    Ok(ins::load_states(&ctx.db, id, areas).await?.into_iter().map(|s| ((s.area.clone(), s.item.clone()), s)).collect())
}

// ---------- Health ----------

async fn device_health(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let m = meta(&d, "health", rows.get("health"));
    let t = ins::thresholds(&ctx.db).await;
    let sensors = health::load_sensors(&ctx.db, id).await?;
    let states: HashMap<String, Level> =
        ins::load_states(&ctx.db, id, &[ins::AREA_HARDWARE]).await?.into_iter().map(|s| (s.item.clone(), s.level())).collect();
    let ignored: HashSet<String> = ins::ignored_items(&ctx.db, id).await?.into_iter().filter(|(a, _)| a == ins::AREA_HARDWARE).map(|(_, i)| i).collect();
    let views = health::sensor_views(&sensors, &states, &ignored, &t);
    let worst = views.iter().map(|v| v.state).fold("normal", |acc, s| match (acc, s) {
        ("critical", _) | (_, "critical") => "critical",
        ("warning", _) | (_, "warning") => "warning",
        _ => "normal",
    });
    let fresh = m["updatedAt"].as_str().and_then(|s| s.parse::<Ts>().ok()).is_some_and(|t| (Utc::now() - t).num_seconds() <= STALE_AFTER_SECS);
    let state = if m["status"] != "ok" || d.status != "Online" || !fresh { "unknown" } else { worst };
    ok(json!({ "meta": m, "state": state, "deviceOnline": d.status == "Online", "sensors": views }))
}

/// Chart bucket size for a window: raw up to 6 h, then 5 min (1 d), 30 min (1 w), 2 h.
fn bucket_secs(hours: f64) -> i64 {
    if hours <= 6.0 {
        60
    } else if hours <= 24.0 {
        300
    } else if hours <= 168.0 {
        1800
    } else {
        7200
    }
}

async fn health_history(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, w: Window<6>) -> ApiResult<Response> {
    device_or_404(&ctx, id).await?;
    let bucket = bucket_secs(w.hours);
    let until = w.until.unwrap_or_else(Utc::now);
    let rows: Vec<(String, Ts, f64, f64)> = sqlx::query_as(
        r#"SELECT "Name", date_bin(make_interval(secs => $4), "Timestamp", TIMESTAMPTZ '2000-01-01') AS b, AVG("Value"), MAX("Value")
           FROM "DeviceHealthReadings" WHERE "DeviceId" = $1 AND "Timestamp" >= $2 AND "Timestamp" <= $3
           GROUP BY "Name", b ORDER BY "Name", b"#,
    )
    .bind(id)
    .bind(w.since)
    .bind(until)
    .bind(bucket as f64)
    .fetch_all(&ctx.db)
    .await?;
    let sensors = health::load_sensors(&ctx.db, id).await?;
    let mut series: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (name, t, avg, max) in rows {
        series.entry(name).or_default().push(json!([t.timestamp_millis(), avg, max]));
    }
    let out: Vec<Value> = series
        .into_iter()
        .map(|(name, points)| {
            let s = sensors.iter().find(|s| s.name == name);
            json!({
                "key": name,
                "label": health::sensor_label(&name),
                "group": s.map(health::sensor_group).unwrap_or("other"),
                "unit": s.map(|s| s.unit.clone()).unwrap_or_default(),
                "points": points,
            })
        })
        .collect();
    ok(json!({ "bucketSeconds": bucket, "series": out }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IgnoredDto {
    #[serde(default)]
    sensor_keys: Vec<String>,
}

pub(super) const MAX_IGNORED_SENSORS: usize = 1000;

pub(super) fn are_sensor_keys(keys: &[String]) -> bool {
    keys.len() <= MAX_IGNORED_SENSORS && keys.iter().all(|k| !k.is_empty() && k.chars().count() <= 128)
}

/// Ignores these sensors of a device, next to the ones it already ignores.
pub(super) async fn ignore_sensors(tx: &mut sqlx::PgConnection, device: Uuid, keys: &[String]) -> anyhow::Result<()> {
    sqlx::query(r#"INSERT INTO "DeviceIgnoredItems" ("DeviceId","Area","Item") SELECT $1, $2, unnest($3::text[]) ON CONFLICT DO NOTHING"#)
        .bind(device)
        .bind(ins::AREA_HARDWARE)
        .bind(keys)
        .execute(&mut *tx)
        .await?;
    // Ignored sensors stop counting at once; the next reading re-evaluates the rest
    sqlx::query(r#"UPDATE "DeviceItemStates" SET "State"='info',"PendingState"=NULL,"PendingCount"=0 WHERE "DeviceId"=$1 AND "Area"=$2 AND "Item" = ANY($3)"#)
        .bind(device)
        .bind(ins::AREA_HARDWARE)
        .bind(keys)
        .execute(&mut *tx)
        .await?;
    Ok(())
}

async fn set_ignored(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(dto): Body<IgnoredDto>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    if !are_sensor_keys(&dto.sensor_keys) {
        return Err(ApiError::problem(format!("Name up to {MAX_IGNORED_SENSORS} sensors, each by a key of up to 128 characters")));
    }
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"DELETE FROM "DeviceIgnoredItems" WHERE "DeviceId" = $1 AND "Area" = $2"#).bind(id).bind(ins::AREA_HARDWARE).execute(&mut *tx).await?;
    ignore_sensors(&mut tx, id, &dto.sensor_keys).await?;
    tx.commit().await?;
    ctx.ext.read_insights_next_poll(id);
    let list = if dto.sensor_keys.is_empty() { "none".to_string() } else { dto.sensor_keys.join(", ") };
    audit(&ctx, &user, "Update", "Device", Some(id.to_string()), Some(format!("Ignored sensors of '{}': {list}", d.name))).await?;
    no_content()
}

// ---------- Ports ----------

fn has_sfp_cage(p: &Port) -> bool {
    let n = p.name.to_ascii_lowercase();
    p.sfp.is_some() || n.starts_with("sfp") || n.starts_with("qsfp") || n.starts_with("combo")
}

fn worst_str(levels: impl Iterator<Item = Level>) -> Option<Level> {
    levels.max_by_key(|l| match l {
        Level::Critical => 3,
        Level::Warning => 2,
        Level::Normal => 1,
        Level::Info => 0,
    })
}

async fn device_ports(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let m = meta(&d, "ports", rows.get("ports"));
    let poe_meta = meta(&d, "poe", rows.get("poe"));
    let t = ins::thresholds(&ctx.db).await;
    let port_data = rows.get("ports").and_then(|r| r.data.clone()).unwrap_or(Value::Null);
    let ports: Vec<Port> = serde_json::from_value(port_data["ports"].clone()).unwrap_or_default();
    let rising: HashSet<String> = serde_json::from_value(port_data["rising"].clone()).unwrap_or_default();
    let poe: Vec<PoePort> = data(rows.get("poe"));
    let now = Utc::now();
    let hour = ins::port_deltas(&ctx.db, id, now - chrono::Duration::hours(1), now).await?;
    let day = ins::port_deltas(&ctx.db, id, now - chrono::Duration::hours(24), now).await?;
    let states = states_by_item(&ctx, id, &[ins::AREA_POE, ins::AREA_OPTICS, ins::AREA_PORT_ERRORS, ins::AREA_LINK_FLAP, ins::AREA_LINK_SPEED]).await?;
    let out: Vec<Value> = ports
        .iter()
        .map(|p| {
            let item_states: Vec<&ins::ItemState> = states.values().filter(|s| s.item == p.name).collect();
            let issue_titles: Vec<String> =
                item_states.iter().filter(|s| s.level().is_issue()).filter_map(|s| s.title.clone()).collect();
            let worst = worst_str(item_states.iter().map(|s| s.level()));
            let state = if p.disabled {
                "disabled"
            } else {
                match worst {
                    Some(Level::Critical) => "critical",
                    Some(Level::Warning) => "warning",
                    _ if !p.running => "no_link",
                    _ => "normal",
                }
            };
            let h = hour.get(&p.name).cloned().unwrap_or_default();
            let dd = day.get(&p.name).cloned().unwrap_or_default();
            let counter = |total: Option<i64>, last_hour: i64, last_day: i64| json!({ "total": total, "lastHour": last_hour, "last24h": last_day });
            let poe_port = poe.iter().find(|x| x.interface == p.name);
            let optics = if has_sfp_cage(p) {
                Some(match &p.sfp {
                    Some(s) => {
                        let prev = states.get(&(ins::AREA_OPTICS.to_string(), p.name.clone())).map(|s| s.level()).unwrap_or(Level::Normal);
                        let st = ins::optics_states(s, prev, &t);
                        let ddm = s.rx_power_dbm.is_some() || s.tx_power_dbm.is_some() || s.temperature_c.is_some();
                        json!({
                            "present": true, "ddm": ddm, "vendor": s.vendor, "partNumber": s.part_number, "serial": s.serial,
                            "moduleType": s.module_type, "wavelengthNm": s.wavelength_nm, "temperatureC": s.temperature_c,
                            "supplyVoltage": s.supply_voltage, "txBiasMa": s.tx_bias_ma, "txPowerDbm": s.tx_power_dbm, "rxPowerDbm": s.rx_power_dbm,
                            "thresholds": {
                                "rxWarn": t.rx_power_dbm.warn, "rxCrit": t.rx_power_dbm.crit, "tempWarn": t.sfp_temp.warn, "tempCrit": t.sfp_temp.crit,
                                "voltLow": ins::SFP_VOLTAGE_RANGE.0, "voltHigh": ins::SFP_VOLTAGE_RANGE.1, "source": "default",
                            },
                            "states": { "rx": st.rx, "tx": "info", "temp": st.temp, "voltage": st.voltage, "bias": "info" },
                            "evaluated": p.running && !p.disabled,
                        })
                    }
                    None => json!({ "present": false, "ddm": false }),
                })
            } else {
                None
            };
            let rates = &port_data["rates"][&p.name];
            json!({
                "name": p.name, "kind": p.kind, "comment": p.comment, "physical": ins::is_physical(p), "hasSfpCage": has_sfp_cage(p),
                "hasPoe": poe_port.is_some(), "running": p.running, "disabled": p.disabled, "rate": p.rate, "fullDuplex": p.full_duplex,
                "rxBps": rates["rxBps"], "txBps": rates["txBps"],
                "errors": {
                    "rxErrors": counter(p.rx_errors, h.rx_errors, dd.rx_errors),
                    "txErrors": counter(p.tx_errors, h.tx_errors, dd.tx_errors),
                    "fcsErrors": counter(p.fcs_errors, h.fcs_errors, dd.fcs_errors),
                    "rxDrops": counter(p.rx_drops, h.rx_drops, dd.rx_drops),
                    "txDrops": counter(p.tx_drops, h.tx_drops, dd.tx_drops),
                    "linkDowns": counter(p.link_downs, h.link_downs, dd.link_downs),
                },
                "errorsLastHour": h.errors(),
                "errorsRising": rising.contains(&p.name),
                "countersResetAt": dd.reset_at,
                "lastLinkDown": p.last_link_down,
                "poe": poe_port.map(|x| json!({
                    "mode": x.mode, "status": x.status, "label": ins::poe_label(x.status.as_deref()), "state": ins::poe_level(x).as_str(),
                    "voltage": x.voltage, "currentMa": x.current_ma, "powerW": x.power_w,
                })),
                "optics": optics,
                "state": state,
                "issueTitles": issue_titles,
            })
        })
        .collect();
    let total_w: Option<f64> = (!poe.is_empty()).then(|| poe.iter().filter_map(|p| p.power_w).sum());
    ok(json!({
        "meta": m,
        "poe": { "supported": !poe.is_empty(), "totalW": total_w, "budgetW": Value::Null, "meta": poe_meta },
        "ports": out,
    }))
}

async fn port_history(State(ctx): State<AppCtx>, _v: Viewer, Path((id, name)): Path<(Uuid, String)>, w: Window<24>) -> ApiResult<Response> {
    device_or_404(&ctx, id).await?;
    let until = w.until.unwrap_or_else(Utc::now);
    let bucket = bucket_secs(w.hours).max(300);
    let rows: Vec<(Ts, Option<i64>, Option<i64>, Option<i64>, Option<i64>, Option<f64>, Option<f64>)> = sqlx::query_as(
        r#"SELECT "Timestamp","RxErrors","TxErrors","FcsErrors","LinkDowns","RxPowerDbm","TxPowerDbm" FROM "DevicePortSamples"
           WHERE "DeviceId" = $1 AND "Port" = $2 AND "Timestamp" >= $3 - interval '10 minutes' AND "Timestamp" <= $4 ORDER BY "Timestamp""#,
    )
    .bind(id)
    .bind(&name)
    .bind(w.since)
    .bind(until)
    .fetch_all(&ctx.db)
    .await?;
    let inc = |cur: Option<i64>, prev: Option<i64>| match (cur, prev) {
        (Some(c), Some(p)) if c >= p => c - p,
        (Some(c), Some(_)) => c,
        _ => 0,
    };
    // Per-bucket sums of counter increases and averages of optical power
    let mut buckets: BTreeMap<i64, ([i64; 4], f64, f64, u32)> = BTreeMap::new();
    for pair in rows.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.0 < w.since {
            continue;
        }
        let key = b.0.timestamp() / bucket * bucket;
        let e = buckets.entry(key).or_insert(([0; 4], 0.0, 0.0, 0));
        e.0[0] += inc(b.1, a.1);
        e.0[1] += inc(b.2, a.2);
        e.0[2] += inc(b.3, a.3);
        e.0[3] += inc(b.4, a.4);
        if let (Some(rx), Some(tx)) = (b.5, b.6) {
            e.1 += rx;
            e.2 += tx;
            e.3 += 1;
        }
    }
    let has_optics = rows.iter().any(|r| r.5.is_some());
    let errors: Vec<Value> = buckets.iter().map(|(k, v)| json!([k * 1000, v.0[0], v.0[1], v.0[2]])).collect();
    let link_downs: Vec<Value> = buckets.iter().map(|(k, v)| json!([k * 1000, v.0[3]])).collect();
    let rx: Vec<Value> = buckets.iter().filter(|(_, v)| v.3 > 0).map(|(k, v)| json!([k * 1000, v.1 / v.3 as f64])).collect();
    let tx: Vec<Value> = buckets.iter().filter(|(_, v)| v.3 > 0).map(|(k, v)| json!([k * 1000, v.2 / v.3 as f64])).collect();
    ok(json!({
        "bucketSeconds": bucket,
        "rxPowerDbm": has_optics.then_some(rx),
        "txPowerDbm": has_optics.then_some(tx),
        "errors": errors,
        "linkDowns": link_downs,
    }))
}

// ---------- VPN ----------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct VpnQ {
    ppp_page: Option<usize>,
    ppp_size: Option<usize>,
    ppp_q: Option<String>,
}

fn down_since(states: &HashMap<(String, String), ins::ItemState>, area: &str, item: &str) -> Option<Ts> {
    states.get(&(area.to_string(), item.to_string())).filter(|s| s.level().is_issue()).map(|s| s.since)
}

async fn device_vpn(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, Q(q): Q<VpnQ>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let t = ins::thresholds(&ctx.db).await;
    let states = states_by_item(&ctx, id, &[ins::AREA_VPN]).await?;
    let (wm, im, pm) = (meta(&d, "wireguard", rows.get("wireguard")), meta(&d, "ipsec", rows.get("ipsec")), meta(&d, "ppp", rows.get("ppp")));
    let wg: Vec<WireGuardPeer> = data(rows.get("wireguard"));
    let ipsec: Vec<IpsecPeer> = data(rows.get("ipsec"));
    let ppp: Vec<PppSession> = data(rows.get("ppp"));
    let peers: Vec<Value> = wg
        .iter()
        .map(|p| {
            let item = format!("wg:{}", p.id);
            json!({
                "id": item, "interface": p.interface, "name": ins::wireguard_label(p),
                "publicKeyShort": p.public_key.as_deref().map(|k| if k.len() > 10 { format!("{}…{}", &k[..4], &k[k.len() - 4..]) } else { k.to_string() }),
                "endpoint": p.endpoint, "endpointConfigured": p.endpoint_configured,
                "allowedAddress": p.allowed_address.as_deref().map(|a| a.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect::<Vec<_>>()).unwrap_or_default(),
                "lastHandshakeSecs": p.last_handshake_secs, "rxBytes": p.rx_bytes, "txBytes": p.tx_bytes, "disabled": p.disabled,
                "state": ins::wireguard_state(p, &t), "downSince": down_since(&states, ins::AREA_VPN, &item),
            })
        })
        .collect();
    let ipsec_peers: Vec<Value> = ipsec
        .iter()
        .map(|p| {
            let item = format!("ipsec:{}", p.name);
            json!({
                "id": item, "name": p.name, "remoteAddress": p.remote_address, "localAddress": p.local_address, "state": p.state,
                "passive": p.passive, "uptimeSecs": p.uptime_secs, "rxBytes": p.rx_bytes, "txBytes": p.tx_bytes, "configured": p.configured,
                "uiState": ins::ipsec_state(p), "downSince": down_since(&states, ins::AREA_VPN, &item),
            })
        })
        .collect();
    let needle = q.ppp_q.as_deref().map(str::to_ascii_lowercase).filter(|s| !s.trim().is_empty());
    let filtered: Vec<&PppSession> = ppp
        .iter()
        .filter(|s| {
            needle.as_ref().is_none_or(|n| {
                [Some(&s.name), s.caller_id.as_ref(), s.address.as_ref(), s.service.as_ref()].iter().flatten().any(|v| v.to_ascii_lowercase().contains(n))
            })
        })
        .collect();
    let size = q.ppp_size.unwrap_or(25).clamp(1, 200);
    let page = q.ppp_page.unwrap_or(1).max(1);
    let sessions: Vec<&&PppSession> = filtered.iter().skip((page - 1) * size).take(size).collect();
    ok(json!({
        "meta": combined_meta(&[wm.clone(), im.clone(), pm.clone()]),
        "wireguard": { "meta": wm, "peers": peers },
        "ipsec": { "meta": im, "peers": ipsec_peers },
        "ppp": { "meta": pm, "total": filtered.len(), "page": page, "pageSize": size, "sessions": sessions },
    }))
}

// ---------- Routing ----------

async fn device_routing(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let states = states_by_item(&ctx, id, &[ins::AREA_ROUTING]).await?;
    let (bm, om) = (meta(&d, "bgp", rows.get("bgp")), meta(&d, "ospf", rows.get("ospf")));
    let bgp: Vec<BgpSession> = data(rows.get("bgp"));
    let ospf: Vec<OspfNeighbor> = data(rows.get("ospf"));
    let sessions: Vec<Value> = bgp
        .iter()
        .map(|s| {
            let item = format!("bgp:{}", s.name);
            let st = states.get(&(ins::AREA_ROUTING.to_string(), item.clone()));
            let ui = if s.disabled { "disabled" } else if s.is_up() { "established" } else { "down" };
            json!({
                "name": s.name, "remoteAddress": s.remote_address, "remoteAs": s.remote_as, "state": s.state, "uptimeSecs": s.uptime_secs,
                "prefixesReceived": s.prefixes_received, "prefixesSent": s.prefixes_sent, "disabled": s.disabled,
                "everEstablished": st.is_some_and(|x| x.ever_up) || s.is_up(), "downSince": down_since(&states, ins::AREA_ROUTING, &item), "uiState": ui,
            })
        })
        .collect();
    let mut neighbors: Vec<Value> = ospf
        .iter()
        .map(|n| {
            let ui = if n.is_up() {
                "full"
            } else if n.state.eq_ignore_ascii_case("2-way") {
                "two_way"
            } else {
                "forming"
            };
            json!({
                "routerId": n.router_id, "address": n.address, "interface": n.interface, "state": n.state,
                "adjacencySecs": n.adjacency_secs, "stateChanges": n.state_changes, "lostAt": Value::Null, "uiState": ui,
            })
        })
        .collect();
    for s in states.values().filter(|s| s.item.starts_with("ospf:") && s.level() == Level::Critical) {
        let rid = s.item.trim_start_matches("ospf:");
        if !ospf.iter().any(|n| n.router_id == rid) {
            neighbors.push(json!({ "routerId": rid, "address": null, "interface": null, "state": "Lost", "adjacencySecs": null, "stateChanges": null, "lostAt": s.since, "uiState": "lost" }));
        }
    }
    ok(json!({
        "meta": combined_meta(&[bm.clone(), om.clone()]),
        "bgp": { "meta": bm, "sessions": sessions },
        "ospf": { "meta": om, "neighbors": neighbors },
    }))
}

// ---------- Queues ----------

fn pct(rate: Option<i64>, limit: Option<i64>) -> Option<f64> {
    match (rate, limit) {
        (Some(r), Some(l)) if l > 0 => Some((r as f64 * 100.0 / l as f64 * 10.0).round() / 10.0),
        _ => None,
    }
}

async fn device_queues(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let m = meta(&d, "queues", rows.get("queues"));
    let queues: Vec<Queue> = data(rows.get("queues"));
    let now = Utc::now();
    let dropped = ins::counter_deltas(&ctx.db, id, "queue", now - chrono::Duration::hours(1), now).await?;
    let dropped_of = |q: &Queue| dropped.get(&q.id).map(|(v, _)| v[2] + v[3]);
    let simple: Vec<Value> = queues
        .iter()
        .filter(|q| q.kind == "simple")
        .map(|q| {
            let mut v = serde_json::to_value(q).unwrap_or(Value::Null);
            v["usageUpPct"] = json!(pct(q.rate_up, q.max_limit_up));
            v["usageDownPct"] = json!(pct(q.rate_down, q.max_limit_down));
            v["droppedLastHour"] = json!(dropped_of(q));
            v
        })
        .collect();
    let tree: Vec<&Queue> = queues.iter().filter(|q| q.kind == "tree").collect();
    let names: HashMap<&str, &Queue> = tree.iter().map(|q| (q.name.as_str(), *q)).collect();
    let depth = |q: &Queue| {
        let mut n = 0;
        let mut cur = q.target.as_deref();
        while let Some(p) = cur.and_then(|p| names.get(p)) {
            n += 1;
            if n > 16 {
                break;
            }
            cur = p.target.as_deref();
        }
        n
    };
    // Parent order: every queue right after its parent
    let mut ordered: Vec<&Queue> = vec![];
    fn visit<'a>(parent: Option<&str>, tree: &[&'a Queue], names: &HashMap<&str, &'a Queue>, out: &mut Vec<&'a Queue>, guard: usize) {
        if guard > 16 {
            return;
        }
        for q in tree.iter().filter(|q| match parent {
            Some(p) => q.target.as_deref() == Some(p),
            None => q.target.as_deref().is_none_or(|t| !names.contains_key(t)),
        }) {
            out.push(q);
            visit(Some(&q.name), tree, names, out, guard + 1);
        }
    }
    visit(None, &tree, &names, &mut ordered, 0);
    let tree_out: Vec<Value> = ordered
        .iter()
        .map(|q| {
            let mut v = serde_json::to_value(q).unwrap_or(Value::Null);
            v["parent"] = json!(q.target);
            v["depth"] = json!(depth(q));
            v["usagePct"] = json!(pct(q.rate_down, q.max_limit_down));
            v["droppedLastHour"] = json!(dropped_of(q));
            v
        })
        .collect();
    let count_meta = |n: usize| {
        let mut x = m.clone();
        if x["status"] == "ok" && n == 0 {
            x["status"] = json!("not_configured");
        }
        x
    };
    ok(json!({
        "meta": m,
        "simple": { "meta": count_meta(simple.len()), "items": simple },
        "tree": { "meta": count_meta(tree_out.len()), "items": tree_out },
    }))
}

// ---------- Firewall ----------

async fn device_firewall(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, w: Window<24>) -> ApiResult<Response> {
    let d = device_or_404(&ctx, id).await?;
    let rows = ins::area_rows(&ctx.db, id).await?;
    let row = rows.get("firewall");
    let m = meta(&d, "firewall", row);
    let rules: Vec<FirewallRule> = data(row);
    let until = w.until.unwrap_or_else(Utc::now);
    let deltas = ins::counter_deltas(&ctx.db, id, "firewall", w.since, until).await?;
    let reset_at = deltas.values().filter_map(|(_, r)| *r).max();
    let has_window = !deltas.is_empty();
    let out: Vec<Value> = rules
        .iter()
        .map(|r| {
            let dl = deltas.get(&r.id).map(|(v, _)| *v);
            let never = !r.disabled && !r.dynamic && r.packets == Some(0) && dl.is_none_or(|v| v[0] == 0);
            json!({
                "id": r.id, "position": r.position, "chain": r.chain, "action": r.action, "jumpTarget": r.jump_target, "comment": r.comment,
                "summary": r.summary, "packets": r.packets, "bytes": r.bytes,
                "packetsWindow": if has_window { dl.map(|v| v[0]).or(Some(0)) } else { None },
                "bytesWindow": if has_window { dl.map(|v| v[1]).or(Some(0)) } else { None },
                "disabled": r.disabled, "dynamic": r.dynamic, "neverHit": never,
            })
        })
        .collect();
    let total: i64 = deltas.values().map(|(v, _)| v[0]).sum();
    ok(json!({
        "meta": m,
        "watchingSince": row.map(|r| r.first_read_at),
        "countersResetAt": reset_at,
        "windowHours": w.hours,
        "totalHitsWindow": has_window.then_some(total),
        "rules": out,
    }))
}

// ---------- Thresholds ----------

async fn get_thresholds(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(ins::thresholds(&ctx.db).await)
}

async fn put_thresholds(State(ctx): State<AppCtx>, Admin(user): Admin, Body(t): Body<Thresholds>) -> ApiResult<Response> {
    if let Err((field, message)) = t.validate() {
        return Err(ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message })));
    }
    settings::upsert(&ctx.db, THRESHOLDS_KEY, &serde_json::to_string(&t).map_err(anyhow::Error::from)?).await?;
    audit(&ctx, &user, "Update", "Settings", None, Some("Updated monitoring thresholds".into())).await?;
    ok(t)
}
