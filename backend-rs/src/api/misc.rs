//! /api/v1/latency, /api/v1/firmware, /api/v1/logs, /api/v1/connections

use std::cmp::Ordering;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderName;
use axum::response::Response;
use axum::routing::{delete, get};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::query::Window;
use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{MonitoredHost, Ts};
use crate::services::client_directory::ClientIdentity;
use crate::services::routeros_version;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/latency/hosts", get(hosts).post(create_host))
        .route("/api/v1/latency/hosts/{id}", get(host_detail).merge(delete(delete_host)))
        .route("/api/v1/firmware", get(firmware))
        .route("/api/v1/logs", get(logs))
        .route("/api/v1/connections/active", get(active_connections))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MonitoredHostDto {
    id: Uuid,
    label: String,
    host: String,
    enabled: bool,
    sort_order: i32,
    latest_latency_ms: Option<f64>,
    as_name: Option<String>,
    as_domain: Option<String>,
}

impl MonitoredHostDto {
    fn new(ctx: &AppCtx, h: MonitoredHost, latest_latency_ms: Option<f64>) -> Self {
        let (as_name, as_domain) = ctx.geo.as_org(&h.host);
        MonitoredHostDto { id: h.id, label: h.label, host: h.host, enabled: h.enabled, sort_order: h.sort_order, latest_latency_ms, as_name, as_domain }
    }
}

async fn hosts(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let hosts = sqlx::query_as::<_, MonitoredHost>(r#"SELECT * FROM "MonitoredHosts" ORDER BY "SortOrder""#).fetch_all(&ctx.db).await?;
    let mut out = vec![];
    for h in hosts {
        let latest: Option<Option<f64>> = sqlx::query_scalar(
            r#"SELECT "LatencyMs" FROM "LatencyMeasurements" WHERE "MonitoredHostId" = $1 ORDER BY "Timestamp" DESC LIMIT 1"#,
        )
        .bind(h.id)
        .fetch_optional(&ctx.db)
        .await?;
        out.push(MonitoredHostDto::new(&ctx, h, latest.flatten()));
    }
    ok(out)
}

async fn host_detail(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, w: Window) -> ApiResult<Response> {
    let Some(h) = sqlx::query_as::<_, MonitoredHost>(r#"SELECT * FROM "MonitoredHosts" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?
    else {
        return Err(ApiError::NotFound);
    };
    // About 200 time slots per range: each point is a slot's average with its highest ping beside it,
    // so a long range shows the typical latency instead of a wall of spikes
    const POINTS: f64 = 200.0;
    let until = w.until.unwrap_or_else(chrono::Utc::now);
    let slot_secs = ((until - w.since).num_seconds() as f64 / POINTS).max(1.0);
    let m: Vec<(Ts, Option<f64>, Option<f64>, bool)> = sqlx::query_as(
        r#"SELECT max("Timestamp"),
                  avg("LatencyMs") FILTER (WHERE NOT "IsTimeout"),
                  max("LatencyMs") FILTER (WHERE NOT "IsTimeout"),
                  bool_or("IsTimeout")
           FROM "LatencyMeasurements" WHERE "MonitoredHostId" = $1 AND "Timestamp" >= $2 AND "Timestamp" <= $4
           GROUP BY time_bucket(make_interval(secs => $3), "Timestamp") ORDER BY 1"#,
    )
    .bind(id)
    .bind(w.since)
    .bind(slot_secs)
    .bind(until)
    .fetch_all(&ctx.db)
    .await?;
    // Median and p95 from every answered ping in the range, not from the slots
    let (median, p95, answered, latest): (Option<f64>, Option<f64>, i64, Option<f64>) = sqlx::query_as(
        r#"SELECT percentile_disc(0.5) WITHIN GROUP (ORDER BY "LatencyMs"),
                  percentile_disc(0.95) WITHIN GROUP (ORDER BY "LatencyMs"),
                  count(*),
                  (SELECT "LatencyMs" FROM "LatencyMeasurements"
                   WHERE "MonitoredHostId" = $1 AND "Timestamp" >= $2 AND "Timestamp" <= $3
                   ORDER BY "Timestamp" DESC LIMIT 1)
           FROM "LatencyMeasurements"
           WHERE "MonitoredHostId" = $1 AND "Timestamp" >= $2 AND "Timestamp" <= $3
             AND NOT "IsTimeout" AND "LatencyMs" IS NOT NULL"#,
    )
    .bind(id)
    .bind(w.since)
    .bind(until)
    .fetch_one(&ctx.db)
    .await?;
    let spread = answered >= 3;
    ok(json!({
        "host": MonitoredHostDto::new(&ctx, h, latest),
        "medianMs": median.filter(|_| spread),
        "p95Ms": p95.filter(|_| spread),
        "measurements": m.iter().map(|(t, avg, max, to)| json!({ "timestamp": t, "latencyMs": avg, "maxLatencyMs": max, "isTimeout": to })).collect::<Vec<_>>(),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostCreate {
    #[serde(default)]
    label: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    sort_order: i32,
}

/// The host and label of a latency target as they are stored.
pub(super) fn checked_target(host: &str, label: &str) -> Result<(String, String), ApiError> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if !is_ping_target(&host) {
        return Err(field_error("host", "Enter an IPv4 or IPv6 address or a host name, like 9.9.9.9 or dns.quad9.net."));
    }
    let label = match label.trim() {
        "" => host.clone(),
        l if l.chars().count() > 200 => return Err(field_error("label", "Use at most 200 characters.")),
        l => l.to_string(),
    };
    Ok((host, label))
}

async fn create_host(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<HostCreate>) -> ApiResult<Response> {
    let (host, label) = checked_target(&d.host, &d.label)?;
    let id = Uuid::new_v4();
    // New targets go last unless the caller picked a place
    let inserted = sqlx::query_scalar::<_, i32>(
        r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder")
           SELECT $1, $2, $3, true, CASE WHEN $4 > 0 THEN $4 ELSE COALESCE(MAX("SortOrder"), 0) + 1 END FROM "MonitoredHosts"
           ON CONFLICT ("Host") DO NOTHING RETURNING "SortOrder""#,
    )
    .bind(id)
    .bind(&label)
    .bind(&host)
    .bind(d.sort_order)
    .fetch_optional(&ctx.db)
    .await?;
    let Some(sort_order) = inserted else { return Err(field_error("host", "This target is already monitored.")) };
    audit(&ctx, &user, "Create", "MonitoredHost", Some(id.to_string()), Some(format!("Created latency target '{host}'"))).await?;
    created(MonitoredHostDto::new(&ctx, MonitoredHost { id, label, host, enabled: true, sort_order }, None))
}

fn field_error(field: &str, message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message }))
}

/// An IP address, or a DNS name of letters, digits and hyphens (what the pinger can resolve).
fn is_ping_target(host: &str) -> bool {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return true;
    }
    host.len() <= 253
        && host.split('.').all(|l| {
            !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

async fn delete_host(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let n = sqlx::query(r#"DELETE FROM "MonitoredHosts" WHERE "Id" = $1"#).bind(id).execute(&ctx.db).await?.rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    audit(&ctx, &user, "Delete", "MonitoredHost", Some(id.to_string()), Some("Deleted latency target".into())).await?;
    no_content()
}

async fn firmware(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let all: Vec<(String, String, Option<String>, Ts)> =
        sqlx::query_as(r#"SELECT "Channel","Version","ChangelogUrl","CheckedAt" FROM "FirmwareReleases""#).fetch_all(&ctx.db).await?;
    let mut releases = all.clone();
    releases.sort_by(|a, b| match routeros_version::compare(&b.1, &a.1) {
        Ordering::Equal => a.0.cmp(&b.0),
        o => o,
    });
    releases.truncate(20);
    let devices: Vec<(Uuid, String, String, Option<String>)> = sqlx::query_as(
        r#"SELECT "Id","Name","FirmwareVersion","Model" FROM "Devices" WHERE "FirmwareVersion" IS NOT NULL AND "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')
           ORDER BY CASE WHEN "DeviceType" = 'RouterOsRouter' THEN 0 ELSE 1 END, "Name""#,
    )
    .fetch_all(&ctx.db)
    .await?;
    let stable = routeros_version::latest(all.iter().filter(|r| r.0 == "stable").map(|r| r.1.as_str())).map(str::to_string);
    let lts = routeros_version::latest(all.iter().filter(|r| r.0 == "long-term").map(|r| r.1.as_str())).map(str::to_string);
    let outdated: Vec<_> = devices
        .iter()
        .filter(|d| routeros_version::is_outdated(d.2.split(' ').next().unwrap_or(""), stable.as_deref(), lts.as_deref()))
        .map(|(id, n, v, m)| json!({ "deviceId": id, "name": n, "currentVersion": v, "model": m }))
        .collect();
    ok(json!({
        "latestStable": stable,
        "latestLts": lts,
        "releases": releases.iter().map(|(c, v, u, t)| json!({ "channel": c, "version": v, "changelogUrl": u, "checkedAt": t })).collect::<Vec<_>>(),
        "outdatedDevices": outdated,
    }))
}

async fn logs(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let entries = ctx.ext.router_logs.recent(&ctx).await;
    ok(json!({ "entries": entries, "connected": ctx.ext.router_logs.is_connected() }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveQ {
    protocol: Option<String>,
    port: Option<i32>,
    asn: Option<String>,
    client: Option<String>,
    max_closed_seconds: Option<f64>,
    #[serde(default)]
    active_only: bool,
    limit: Option<i64>,
}

/// How many open flows of the chosen clients the answer leaves out, because there are too many.
pub const UNLISTED_HEADER: HeaderName = HeaderName::from_static("x-unlisted-connections");

async fn active_connections(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ActiveQ>) -> ApiResult<Response> {
    let conns = ctx.ext.polling.active_connections();
    let tokens: Vec<String> = q.client.map(|c| c.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()).unwrap_or_default();
    let max_closed = q.max_closed_seconds.unwrap_or(30.0);
    let dir = ctx.clients.get().await;
    let is_chosen = |mac: Option<&str>, ip: &str, client: Option<&ClientIdentity>| {
        let name = client.map(|x| x.name.to_lowercase());
        tokens.is_empty()
            || tokens.iter().any(|t| {
                mac.is_some_and(|mac| mac.eq_ignore_ascii_case(t)) || ip.eq_ignore_ascii_case(t) || name.as_ref().is_some_and(|n| n.contains(&t.to_lowercase()))
            })
    };
    let mut unlisted = 0;
    for (ip, mac, n) in ctx.ext.polling.unlisted_connections() {
        if is_chosen(mac.as_deref(), &ip, dir.resolve(mac.as_deref(), Some(&ip)).as_deref()) {
            unlisted += n;
        }
    }
    let mut result = Vec::with_capacity(conns.len());
    for mut c in conns {
        if !c.is_open && (max_closed <= 0.0 || c.closed_seconds.is_none_or(|s| s > max_closed)) {
            continue;
        }
        if q.active_only && !c.is_active {
            continue;
        }
        if q.protocol.as_ref().is_some_and(|p| !c.protocol.eq_ignore_ascii_case(p)) {
            continue;
        }
        if q.port.is_some() && c.port != q.port {
            continue;
        }
        if let Some(a) = &q.asn
            && c.as_name.as_ref().is_none_or(|n| !n.to_lowercase().contains(&a.to_lowercase()))
        {
            continue;
        }
        let m = dir.resolve(c.client_mac.as_deref(), Some(&c.client_ip));
        if !is_chosen(c.client_mac.as_deref(), &c.client_ip, m.as_deref()) {
            continue;
        }
        if let Some(m) = m {
            c.client_name = Some(m.name.clone());
            c.client_icon = Some(m.icon.clone());
            c.client_id = Some(m.id);
        }
        result.push(c);
    }
    let cap = q.limit.unwrap_or(500).clamp(1, 2000) as usize;
    let flagged = ctx.ext.ids.get_live_flow_ids();
    let rate_cmp = |a: &crate::polling::dto::ActiveConnectionDto, b: &crate::polling::dto::ActiveConnectionDto| {
        (b.tx_rate + b.rx_rate).cmp(&(a.tx_rate + a.rx_rate)).then(b.is_open.cmp(&a.is_open)).then(b.total_bytes.cmp(&a.total_bytes))
    };
    result.sort_by(rate_cmp);
    if result.len() > cap {
        // Flows with a detection first, but every visitor of a service that isn't marked as public has one
        let mut places = cap / 4;
        let (mut listed, rest): (Vec<_>, Vec<_>) = result.into_iter().partition(|c| {
            let first = places > 0 && c.is_open && flagged.contains(&c.id);
            places -= first as usize;
            first
        });
        let free = cap - listed.len();
        unlisted += rest.iter().skip(free).filter(|c| c.is_open).count();
        listed.extend(rest.into_iter().take(free));
        listed.sort_by(rate_cmp);
        result = listed;
    }
    let mut response = ok(result)?;
    response.headers_mut().insert(UNLISTED_HEADER, unlisted.into());
    Ok(response)
}
