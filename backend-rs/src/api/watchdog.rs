//! /api/v1/watchdog

use std::net::{IpAddr, SocketAddr};

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::query::Window;
use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{Ts, WatchdogTarget, parse_enum};
use crate::state::AppCtx;

const CHECK_TYPES: &[&str] = &["Dns", "Ping"];

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/watchdog", get(overview))
        .route("/api/v1/watchdog/targets", get(targets).post(create))
        .route("/api/v1/watchdog/targets/{id}", get(target).put(update).delete(delete))
        .route("/api/v1/watchdog/targets/{id}/checks", get(checks))
        .route("/api/v1/watchdog/targets/{id}/check", post(check_now))
        .route("/api/v1/watchdog/events", get(events))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetDto {
    id: Uuid,
    label: String,
    hostname: String,
    check_type: String,
    dns_server: Option<String>,
    check_interval_seconds: i32,
    enabled: bool,
    sort_order: i32,
    latency_window_minutes: i32,
    latency_change_percent: f64,
    last_value: Option<String>,
    last_latency_ms: Option<f64>,
    last_success: bool,
    last_error: Option<String>,
    last_checked_at: Option<Ts>,
    last_changed_at: Option<Ts>,
}

fn dto(t: WatchdogTarget) -> TargetDto {
    TargetDto {
        id: t.id,
        label: t.label,
        hostname: t.hostname,
        check_type: t.check_type,
        dns_server: t.dns_server,
        check_interval_seconds: t.check_interval_seconds,
        enabled: t.enabled,
        sort_order: t.sort_order,
        latency_window_minutes: t.latency_window_minutes,
        latency_change_percent: t.latency_change_percent,
        last_value: t.last_value,
        last_latency_ms: t.last_latency_ms,
        last_success: t.last_success,
        last_error: t.last_error,
        last_checked_at: t.last_checked_at,
        last_changed_at: t.last_changed_at,
    }
}

fn err(m: String) -> ApiError {
    ApiError::bad_request_json(json!({ "error": m }))
}

async fn all_targets(ctx: &AppCtx) -> anyhow::Result<Vec<WatchdogTarget>> {
    Ok(sqlx::query_as::<_, WatchdogTarget>(r#"SELECT * FROM "WatchdogTargets" ORDER BY "SortOrder", "Label""#).fetch_all(&ctx.db).await?)
}

async fn load(ctx: &AppCtx, id: Uuid) -> anyhow::Result<Option<WatchdogTarget>> {
    Ok(sqlx::query_as::<_, WatchdogTarget>(r#"SELECT * FROM "WatchdogTargets" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EventsQ {
    target_id: Option<Uuid>,
    limit: Option<i64>,
}

async fn query_events(ctx: &AppCtx, since: Ts, target: Option<Uuid>, limit: i64) -> anyhow::Result<Vec<serde_json::Value>> {
    let rows: Vec<(i64, Uuid, String, String, String, String, Option<String>, Option<String>, String, Ts)> = sqlx::query_as(
        r#"SELECT e."Id", e."WatchdogTargetId", t."Label", t."Hostname", e."CheckType", e."Kind", e."PreviousValue", e."CurrentValue", e."Message", e."Timestamp"
           FROM "WatchdogEvents" e JOIN "WatchdogTargets" t ON t."Id" = e."WatchdogTargetId"
           WHERE e."Timestamp" >= $1 AND ($2::uuid IS NULL OR e."WatchdogTargetId" = $2)
           ORDER BY e."Timestamp" DESC LIMIT $3"#,
    )
    .bind(since)
    .bind(target)
    .bind(limit.clamp(1, 500))
    .fetch_all(&ctx.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, tid, label, host, ct, kind, prev, cur, msg, ts)| {
            json!({ "id": id, "targetId": tid, "targetLabel": label, "hostname": host, "checkType": ct, "kind": kind,
                    "previousValue": prev, "currentValue": cur, "message": msg, "timestamp": ts })
        })
        .collect())
}

async fn overview(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<EventsQ>) -> ApiResult<Response> {
    let targets = all_targets(&ctx).await?;
    let events = query_events(&ctx, w.since, None, q.limit.unwrap_or(200)).await?;
    let summary = json!({
        "totalTargets": targets.len(),
        "enabledTargets": targets.iter().filter(|t| t.enabled).count(),
        "failingTargets": targets.iter().filter(|t| t.enabled && t.last_checked_at.is_some() && !t.last_success).count(),
        "changesInRange": events.iter().filter(|e| e["kind"] != "Baseline").count(),
    });
    ok(json!({ "summary": summary, "targets": targets.into_iter().map(dto).collect::<Vec<_>>(), "events": events }))
}

async fn targets(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(all_targets(&ctx).await?.into_iter().map(dto).collect::<Vec<_>>())
}

async fn target(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    match load(&ctx, id).await? {
        Some(t) => ok(dto(t)),
        None => Err(ApiError::NotFound),
    }
}

async fn checks(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>, w: Window) -> ApiResult<Response> {
    if load(&ctx, id).await?.is_none() {
        return Err(ApiError::NotFound);
    }
    let since = w.since;
    let rows: Vec<(Ts, bool, Option<f64>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT "Timestamp","Success","LatencyMs","Value","Error" FROM "WatchdogChecks" WHERE "WatchdogTargetId" = $1 AND "Timestamp" >= $2 ORDER BY "Timestamp""#,
    )
    .bind(id)
    .bind(since)
    .fetch_all(&ctx.db)
    .await?;
    ok(rows
        .into_iter()
        .map(|(t, s, l, v, e)| json!({ "timestamp": t, "success": s, "latencyMs": l, "value": v, "error": e }))
        .collect::<Vec<_>>())
}

async fn events(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<EventsQ>) -> ApiResult<Response> {
    ok(query_events(&ctx, w.since, q.target_id, q.limit.unwrap_or(200)).await?)
}

fn normalize_dns_server(v: Option<&str>) -> Result<Option<String>, ()> {
    let Some(v) = v.filter(|v| !v.trim().is_empty()) else { return Ok(None) };
    let t = v.trim();
    if t.parse::<IpAddr>().is_err() && t.parse::<SocketAddr>().is_err() {
        return Err(());
    }
    Ok(Some(t.to_string()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateDto {
    pub label: Option<String>,
    pub hostname: Option<String>,
    #[serde(default)]
    pub check_type: String,
    pub check_interval_seconds: Option<i32>,
    pub sort_order: Option<i32>,
    pub latency_window_minutes: Option<i32>,
    pub latency_change_percent: Option<f64>,
    pub dns_server: Option<String>,
}

fn check_lengths(label: &str, hostname: &str) -> Result<(), ApiError> {
    if label.chars().count() > 200 || hostname.chars().count() > 253 {
        return Err(err("Use at most 200 characters for the label and 253 for the hostname".into()));
    }
    Ok(())
}

/// A new target that hasn't been checked yet.
pub(super) fn checked(d: CreateDto) -> Result<WatchdogTarget, ApiError> {
    let Some(label) = d.label.filter(|l| !l.trim().is_empty()) else { return Err(err("Label is required".into())) };
    let Some(host) = d.hostname.filter(|l| !l.trim().is_empty()) else { return Err(err("Hostname is required".into())) };
    let Some(ct) = parse_enum(CHECK_TYPES, &d.check_type) else { return Err(err(format!("Invalid check type: {}", d.check_type))) };
    check_lengths(label.trim(), host.trim())?;
    let Ok(dns) = normalize_dns_server(d.dns_server.as_deref()) else {
        return Err(err(format!("Invalid DNS server: {}", d.dns_server.unwrap_or_default())));
    };
    Ok(WatchdogTarget {
        id: Uuid::new_v4(),
        label: label.trim().to_string(),
        hostname: host.trim().to_string(),
        check_type: ct.into(),
        dns_server: dns,
        check_interval_seconds: d.check_interval_seconds.unwrap_or(180).max(10),
        enabled: true,
        sort_order: d.sort_order.unwrap_or(0),
        latency_window_minutes: d.latency_window_minutes.unwrap_or(15).max(1),
        latency_change_percent: d.latency_change_percent.unwrap_or(50.0).max(1.0),
        last_value: None,
        last_latency_ms: None,
        last_success: true,
        last_error: None,
        last_checked_at: None,
        last_changed_at: None,
    })
}

async fn create(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<CreateDto>) -> ApiResult<Response> {
    let t = checked(d)?;
    let exists: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "WatchdogTargets" WHERE "Hostname" = $1 AND "CheckType" = $2)"#)
        .bind(&t.hostname)
        .bind(&t.check_type)
        .fetch_one(&ctx.db)
        .await?;
    if exists {
        return Err(ApiError::Conflict(json!({ "error": format!("A {} check for '{}' already exists", t.check_type, t.hostname) })));
    }
    sqlx::query(
        r#"INSERT INTO "WatchdogTargets" ("Id","Label","Hostname","CheckType","DnsServer","CheckIntervalSeconds","Enabled","SortOrder","LatencyWindowMinutes","LatencyChangePercent","LastSuccess")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)"#,
    )
    .bind(t.id)
    .bind(&t.label)
    .bind(&t.hostname)
    .bind(&t.check_type)
    .bind(&t.dns_server)
    .bind(t.check_interval_seconds)
    .bind(t.enabled)
    .bind(t.sort_order)
    .bind(t.latency_window_minutes)
    .bind(t.latency_change_percent)
    .bind(t.last_success)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Create", "WatchdogTarget", Some(t.id.to_string()), Some(format!("Created {} watchdog for '{}'", t.check_type, t.hostname))).await?;
    created(dto(t))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateDto {
    label: Option<String>,
    hostname: Option<String>,
    check_type: Option<String>,
    check_interval_seconds: Option<i32>,
    sort_order: Option<i32>,
    latency_window_minutes: Option<i32>,
    latency_change_percent: Option<f64>,
    enabled: Option<bool>,
    dns_server: Option<String>,
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(d): Body<UpdateDto>) -> ApiResult<Response> {
    let Some(mut t) = load(&ctx, id).await? else { return Err(ApiError::NotFound) };
    if let Some(c) = &d.check_type {
        let Some(ct) = parse_enum(CHECK_TYPES, c) else { return Err(err(format!("Invalid check type: {c}"))) };
        t.check_type = ct.into();
    }
    if let Some(l) = d.label.filter(|l| !l.trim().is_empty()) {
        t.label = l.trim().to_string();
    }
    if let Some(h) = d.hostname.filter(|h| !h.trim().is_empty())
        && h.trim() != t.hostname
    {
        t.hostname = h.trim().to_string();
        t.last_value = None;
        t.last_checked_at = None;
    }
    check_lengths(&t.label, &t.hostname)?;
    if let Some(s) = &d.dns_server {
        let Ok(dns) = normalize_dns_server(Some(s)) else { return Err(err(format!("Invalid DNS server: {s}"))) };
        if dns != t.dns_server {
            t.dns_server = dns;
            t.last_value = None;
            t.last_checked_at = None;
        }
    }
    if let Some(v) = d.check_interval_seconds {
        t.check_interval_seconds = v.max(10);
    }
    if let Some(v) = d.sort_order {
        t.sort_order = v;
    }
    if let Some(v) = d.latency_window_minutes {
        t.latency_window_minutes = v.max(1);
    }
    if let Some(v) = d.latency_change_percent {
        t.latency_change_percent = v.max(1.0);
    }
    if let Some(v) = d.enabled {
        t.enabled = v;
    }
    sqlx::query(
        r#"UPDATE "WatchdogTargets" SET "Label"=$2,"Hostname"=$3,"CheckType"=$4,"DnsServer"=$5,"CheckIntervalSeconds"=$6,"Enabled"=$7,"SortOrder"=$8,
           "LatencyWindowMinutes"=$9,"LatencyChangePercent"=$10,"LastValue"=$11,"LastCheckedAt"=$12 WHERE "Id"=$1"#,
    )
    .bind(t.id)
    .bind(&t.label)
    .bind(&t.hostname)
    .bind(&t.check_type)
    .bind(&t.dns_server)
    .bind(t.check_interval_seconds)
    .bind(t.enabled)
    .bind(t.sort_order)
    .bind(t.latency_window_minutes)
    .bind(t.latency_change_percent)
    .bind(&t.last_value)
    .bind(t.last_checked_at)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Update", "WatchdogTarget", Some(t.id.to_string()), Some(format!("Updated watchdog '{}'", t.label))).await?;
    ok(dto(t))
}

async fn delete(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(label) = sqlx::query_scalar::<_, String>(r#"DELETE FROM "WatchdogTargets" WHERE "Id" = $1 RETURNING "Label""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Delete", "WatchdogTarget", Some(id.to_string()), Some(format!("Deleted watchdog '{label}'"))).await?;
    no_content()
}

async fn check_now(State(ctx): State<AppCtx>, _a: Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    if !crate::services::watchdog::run_single(&ctx, id).await? {
        return Err(ApiError::NotFound);
    }
    match load(&ctx, id).await? {
        Some(t) => ok(dto(t)),
        None => Err(ApiError::NotFound),
    }
}
