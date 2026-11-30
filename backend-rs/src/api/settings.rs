//! /api/v1/settings and /api/v1/modules

use std::collections::HashMap;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Body, all_settings, audit, upsert_setting};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::services::modules::{self, ModuleState};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/settings", get(get_settings).put(update_settings))
        .route("/api/v1/settings/branding", get(get_branding).put(update_branding))
        .route("/api/v1/settings/purge", post(purge_now))
        .route("/api/v1/settings/purge/all", post(purge_all))
        .route("/api/v1/modules", get(get_modules).put(update_modules))
}

pub fn parse_days(s: &HashMap<String, String>, key: &str, def: i32) -> i32 {
    s.get(key).and_then(|v| v.trim().parse().ok()).unwrap_or(def)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsDto {
    dns_enrichment: bool,
    retention_device_metrics_days: i32,
    retention_latency_days: i32,
    retention_traffic_days: i32,
    retention_geo_traffic_days: i32,
    retention_arp_entries_days: i32,
    retention_client_sessions_days: i32,
    retention_dns_queries_days: i32,
    retention_logs_days: i32,
    retention_icon_cache_days: i32,
    retention_ids_days: i32,
}

fn build_dto(s: &HashMap<String, String>) -> AppSettingsDto {
    AppSettingsDto {
        dns_enrichment: s.get("traffic.dnsEnrichment").map(String::as_str).unwrap_or("true") == "true",
        retention_device_metrics_days: parse_days(s, "retention.deviceMetrics.days", 30),
        retention_latency_days: parse_days(s, "retention.latency.days", 30),
        retention_traffic_days: parse_days(s, "retention.traffic.days", 30),
        retention_geo_traffic_days: parse_days(s, "retention.geoTraffic.days", 90),
        retention_arp_entries_days: parse_days(s, "retention.arpEntries.days", 7),
        retention_client_sessions_days: parse_days(s, "retention.clientSessions.days", 30),
        retention_dns_queries_days: parse_days(s, "retention.dnsQueries.days", 30),
        retention_logs_days: parse_days(s, "retention.logs.days", 30),
        retention_icon_cache_days: parse_days(s, "retention.iconCache.days", 30),
        retention_ids_days: parse_days(s, "retention.ids.days", 90),
    }
}

async fn get_settings(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ok(build_dto(&all_settings(&ctx.db).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsUpdateDto {
    dns_enrichment: Option<bool>,
    retention_device_metrics_days: Option<i32>,
    retention_latency_days: Option<i32>,
    retention_traffic_days: Option<i32>,
    retention_geo_traffic_days: Option<i32>,
    retention_arp_entries_days: Option<i32>,
    retention_client_sessions_days: Option<i32>,
    retention_dns_queries_days: Option<i32>,
    retention_logs_days: Option<i32>,
    retention_icon_cache_days: Option<i32>,
    retention_ids_days: Option<i32>,
}

async fn update_settings(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<AppSettingsUpdateDto>) -> ApiResult<Response> {
    let mut tx = ctx.db.begin().await?;
    if let Some(v) = d.dns_enrichment {
        upsert_setting(&mut *tx, "traffic.dnsEnrichment", if v { "true" } else { "false" }).await?;
    }
    for (k, v) in [
        ("retention.deviceMetrics.days", d.retention_device_metrics_days),
        ("retention.latency.days", d.retention_latency_days),
        ("retention.traffic.days", d.retention_traffic_days),
        ("retention.geoTraffic.days", d.retention_geo_traffic_days),
        ("retention.arpEntries.days", d.retention_arp_entries_days),
        ("retention.clientSessions.days", d.retention_client_sessions_days),
        ("retention.dnsQueries.days", d.retention_dns_queries_days),
        ("retention.logs.days", d.retention_logs_days),
        ("retention.iconCache.days", d.retention_icon_cache_days),
        ("retention.ids.days", d.retention_ids_days),
    ] {
        if let Some(v) = v {
            upsert_setting(&mut *tx, k, &v.clamp(1, 3650).to_string()).await?;
        }
    }
    tx.commit().await?;
    audit(&ctx, &user, "Update", "Settings", None, Some("Updated application settings".into())).await?;
    ok(build_dto(&all_settings(&ctx.db).await?))
}

pub const INSTANCE_NAME_KEY: &str = "app.instanceName";
pub const DEFAULT_INSTANCE_NAME: &str = "MikroNet";

async fn get_branding(State(ctx): State<AppCtx>) -> ApiResult<Response> {
    let name: Option<String> = sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = $1"#)
        .bind(INSTANCE_NAME_KEY)
        .fetch_optional(&ctx.db)
        .await?;
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| DEFAULT_INSTANCE_NAME.into());
    ok(json!({ "instanceName": name }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrandingDto {
    instance_name: Option<String>,
}

async fn update_branding(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<BrandingDto>) -> ApiResult<Response> {
    let name = d.instance_name.map(|n| n.trim().to_string()).unwrap_or_default();
    if name.chars().count() > 60 {
        return Err(ApiError::bad_request_json(json!({ "error": "The name can be at most 60 characters" })));
    }
    if name.chars().any(char::is_control) {
        return Err(ApiError::bad_request_json(json!({ "error": "The name cannot contain control characters" })));
    }
    if name.is_empty() || name == DEFAULT_INSTANCE_NAME {
        sqlx::query(r#"DELETE FROM "AppSettings" WHERE "Key" = $1"#).bind(INSTANCE_NAME_KEY).execute(&ctx.db).await?;
    } else {
        upsert_setting(&ctx.db, INSTANCE_NAME_KEY, &name).await?;
    }
    let shown = if name.is_empty() { DEFAULT_INSTANCE_NAME.to_string() } else { name };
    audit(&ctx, &user, "Update", "Settings", None, Some(format!("Renamed instance to '{shown}'"))).await?;
    ok(json!({ "instanceName": shown }))
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DataPurgeResultDto {
    pub device_metrics_deleted: u64,
    pub latency_deleted: u64,
    pub traffic_deleted: u64,
    pub geo_traffic_deleted: u64,
    pub arp_entries_deleted: u64,
    pub client_sessions_deleted: u64,
    pub dns_queries_deleted: u64,
    pub ids_incidents_deleted: u64,
}

async fn del(db: &sqlx::PgPool, sql: &str, cutoff: Option<chrono::DateTime<Utc>>) -> anyhow::Result<u64> {
    let q = sqlx::query(sql);
    let q = match cutoff {
        Some(c) => q.bind(c),
        None => q,
    };
    Ok(q.execute(db).await?.rows_affected())
}

async fn purge_now(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let s = all_settings(&ctx.db).await?;
    let now = Utc::now();
    let c = |k: &str, d: i32| Some(now - Duration::days(parse_days(&s, k, d) as i64));
    let r = DataPurgeResultDto {
        device_metrics_deleted: del(&ctx.db, r#"DELETE FROM "DeviceMetrics" WHERE "Timestamp" < $1"#, c("retention.deviceMetrics.days", 30)).await?,
        latency_deleted: del(&ctx.db, r#"DELETE FROM "LatencyMeasurements" WHERE "Timestamp" < $1"#, c("retention.latency.days", 30)).await?,
        traffic_deleted: del(&ctx.db, r#"DELETE FROM "TrafficEntries" WHERE "Timestamp" < $1"#, c("retention.traffic.days", 30)).await?,
        geo_traffic_deleted: del(&ctx.db, r#"DELETE FROM "GeoTrafficSummaries" WHERE "BucketTime" < $1"#, c("retention.geoTraffic.days", 90)).await?,
        arp_entries_deleted: del(&ctx.db, r#"DELETE FROM "ArpEntries" WHERE "LastSeenAt" < $1"#, c("retention.arpEntries.days", 7)).await?,
        client_sessions_deleted: del(&ctx.db, r#"DELETE FROM "ClientSessions" WHERE "ConnectedAt" < $1"#, c("retention.clientSessions.days", 30)).await?,
        dns_queries_deleted: del(&ctx.db, r#"DELETE FROM "DnsQueries" WHERE "Timestamp" < $1"#, c("retention.dnsQueries.days", 30)).await?,
        ids_incidents_deleted: del(
            &ctx.db,
            r#"DELETE FROM "IdsIncidents" WHERE "LastSeenAt" < $1 AND "ResolvedAt" IS NOT NULL"#,
            c("retention.ids.days", 90),
        )
        .await?,
    };
    let total = r.device_metrics_deleted
        + r.latency_deleted
        + r.traffic_deleted
        + r.geo_traffic_deleted
        + r.arp_entries_deleted
        + r.client_sessions_deleted
        + r.dns_queries_deleted
        + r.ids_incidents_deleted;
    audit(&ctx, &user, "Purge", "Data", None, Some(format!("Purged expired data: {total} rows"))).await?;
    ok(r)
}

async fn purge_all(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let r = DataPurgeResultDto {
        device_metrics_deleted: del(&ctx.db, r#"DELETE FROM "DeviceMetrics""#, None).await?,
        latency_deleted: del(&ctx.db, r#"DELETE FROM "LatencyMeasurements""#, None).await?,
        traffic_deleted: del(&ctx.db, r#"DELETE FROM "TrafficEntries""#, None).await?,
        geo_traffic_deleted: del(&ctx.db, r#"DELETE FROM "GeoTrafficSummaries""#, None).await?,
        arp_entries_deleted: del(&ctx.db, r#"DELETE FROM "ArpEntries""#, None).await?,
        client_sessions_deleted: del(&ctx.db, r#"DELETE FROM "ClientSessions""#, None).await?,
        dns_queries_deleted: del(&ctx.db, r#"DELETE FROM "DnsQueries""#, None).await?,
        ids_incidents_deleted: 0,
    };
    let total = r.device_metrics_deleted
        + r.latency_deleted
        + r.traffic_deleted
        + r.geo_traffic_deleted
        + r.arp_entries_deleted
        + r.client_sessions_deleted
        + r.dns_queries_deleted;
    audit(&ctx, &user, "PurgeAll", "Data", None, Some(format!("Purged all data: {total} rows"))).await?;
    ok(r)
}

fn modules_dto(s: &ModuleState) -> serde_json::Value {
    serde_json::Value::Array(modules::ALL.iter().map(|m| json!({ "id": m, "enabled": s.is_enabled(m) })).collect())
}

async fn get_modules(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(modules_dto(&modules::load(&ctx.db).await?))
}

#[derive(Deserialize)]
struct ModulesUpdateDto {
    #[serde(default)]
    modules: serde_json::Map<String, serde_json::Value>,
}

async fn update_modules(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ModulesUpdateDto>) -> ApiResult<Response> {
    let unknown: Vec<&String> = d.modules.keys().filter(|k| !modules::ALL.contains(&k.as_str())).collect();
    if !unknown.is_empty() {
        return Err(ApiError::bad_request_json(json!({
            "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1",
            "title": "Unknown module",
            "status": 400,
            "detail": format!("Unknown module(s): {}", unknown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")),
        })));
    }
    let mut changes = vec![];
    let mut tx = ctx.db.begin().await?;
    for (m, v) in &d.modules {
        let enabled = v.as_bool().unwrap_or(false);
        upsert_setting(&mut *tx, &modules::setting_key(m), if enabled { "true" } else { "false" }).await?;
        changes.push(format!("{m}={}", if enabled { "on" } else { "off" }));
    }
    tx.commit().await?;
    audit(&ctx, &user, "Update", "Modules", None, Some(format!("Modules: {}", changes.join(", ")))).await?;
    let state = modules::load(&ctx.db).await?;
    ctx.modules.set(state.clone());
    ok(modules_dto(&state))
}
