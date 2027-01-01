//! /api/v1/settings and /api/v1/modules

use std::collections::HashMap;

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Body, audit};
use crate::auth::{Admin, Principal, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::services::modules::{self, ModuleState};
use crate::services::retention::{self as ret, Retention};
use crate::services::geoip::TOKEN_SETTING as GEOIP_TOKEN_SETTING;
use crate::services::settings::{self, TokenSource};
use crate::services::updates;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/settings", get(get_settings).put(update_settings))
        .route("/api/v1/settings/branding", get(get_branding).put(update_branding))
        .route("/api/v1/settings/geoip", get(get_geoip).put(update_geoip_token))
        .route("/api/v1/settings/updates", get(get_updates).put(update_updates))
        .route("/api/v1/settings/updates/check", post(check_updates))
        .route("/api/v1/settings/setup", get(get_setup).put(update_setup))
        .route("/api/v1/settings/purge", post(purge_now))
        .route("/api/v1/settings/purge/all", post(purge_all))
        .route("/api/v1/modules", get(get_modules).put(update_modules))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsDto {
    dns_enrichment: bool,
    dns_local_domains: Vec<String>,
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
    retention_hardware_health_days: i32,
    retention_port_stats_days: i32,
    retention_counters_days: i32,
    retention_device_events_days: i32,
}

fn build_dto(s: &HashMap<String, String>) -> AppSettingsDto {
    AppSettingsDto {
        dns_enrichment: s.get(DNS_ENRICHMENT_KEY).map(String::as_str).unwrap_or("true") == "true",
        dns_local_domains: settings::parse_list(s.get(DNS_LOCAL_DOMAINS_KEY).map(String::as_str)).unwrap_or_default(),
        retention_device_metrics_days: ret::DEVICE_METRICS.days(s),
        retention_latency_days: ret::LATENCY.days(s),
        retention_traffic_days: ret::TRAFFIC.days(s),
        retention_geo_traffic_days: ret::GEO_TRAFFIC.days(s),
        retention_arp_entries_days: ret::ARP_ENTRIES.days(s),
        retention_client_sessions_days: ret::CLIENT_SESSIONS.days(s),
        retention_dns_queries_days: ret::DNS_QUERIES.days(s),
        retention_logs_days: ret::LOGS.days(s),
        retention_icon_cache_days: ret::ICON_CACHE.days(s),
        retention_ids_days: ret::IDS.days(s),
        retention_hardware_health_days: ret::DEVICE_HEALTH.days(s),
        retention_port_stats_days: ret::PORT_STATS.days(s),
        retention_counters_days: ret::COUNTERS.days(s),
        retention_device_events_days: ret::DEVICE_EVENTS.days(s),
    }
}

async fn get_settings(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ok(build_dto(&settings::all(&ctx.db).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppSettingsUpdateDto {
    dns_enrichment: Option<bool>,
    dns_local_domains: Option<Vec<String>>,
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
    retention_hardware_health_days: Option<i32>,
    retention_port_stats_days: Option<i32>,
    retention_counters_days: Option<i32>,
    retention_device_events_days: Option<i32>,
}

async fn update_settings(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<AppSettingsUpdateDto>) -> ApiResult<Response> {
    let local_domains = d.dns_local_domains.map(|l| parse_local_domains(&l)).transpose()?;
    let mut tx = ctx.db.begin().await?;
    if let Some(l) = local_domains {
        settings::upsert(&mut *tx, DNS_LOCAL_DOMAINS_KEY, &l.join(",")).await?;
    }
    if let Some(v) = d.dns_enrichment {
        settings::upsert_bool(&mut *tx, DNS_ENRICHMENT_KEY, v).await?;
    }
    let updates: [(&Retention, Option<i32>); 14] = [
        (&ret::DEVICE_METRICS, d.retention_device_metrics_days),
        (&ret::LATENCY, d.retention_latency_days),
        (&ret::TRAFFIC, d.retention_traffic_days),
        (&ret::GEO_TRAFFIC, d.retention_geo_traffic_days),
        (&ret::ARP_ENTRIES, d.retention_arp_entries_days),
        (&ret::CLIENT_SESSIONS, d.retention_client_sessions_days),
        (&ret::DNS_QUERIES, d.retention_dns_queries_days),
        (&ret::LOGS, d.retention_logs_days),
        (&ret::ICON_CACHE, d.retention_icon_cache_days),
        (&ret::IDS, d.retention_ids_days),
        (&ret::DEVICE_HEALTH, d.retention_hardware_health_days),
        (&ret::PORT_STATS, d.retention_port_stats_days),
        (&ret::COUNTERS, d.retention_counters_days),
        (&ret::DEVICE_EVENTS, d.retention_device_events_days),
    ];
    for (r, v) in updates {
        if let Some(v) = v {
            settings::upsert(&mut *tx, r.key, &v.clamp(1, 3650).to_string()).await?;
        }
    }
    tx.commit().await?;
    audit(&ctx, &user, "Update", "Settings", None, Some("Updated application settings".into())).await?;
    ok(build_dto(&settings::all(&ctx.db).await?))
}

pub const DNS_ENRICHMENT_KEY: &str = "traffic.dnsEnrichment";
/// The admin's own domains; the DNS page counts names under them as local.
pub const DNS_LOCAL_DOMAINS_KEY: &str = "dns.localDomains";
const MAX_LOCAL_DOMAINS: usize = 50;

/// Lower-cases, de-duplicates and checks the local domain list ("example.com", no wildcards).
pub(super) fn parse_local_domains(list: &[String]) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = vec![];
    for raw in list {
        let d = raw.trim().trim_start_matches("*.").trim_matches('.').to_lowercase();
        if d.is_empty() {
            continue;
        }
        let valid = d.len() <= 253
            && d.split('.').all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-')
                && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
        if !valid {
            return Err(ApiError::bad_request_json(json!({ "error": format!("\"{}\" isn't a domain name. Use a name like example.com.", raw.trim()) })));
        }
        if !out.contains(&d) {
            // Checked as the list grows, so a huge body stops early
            if out.len() == MAX_LOCAL_DOMAINS {
                return Err(ApiError::bad_request_json(json!({ "error": format!("Enter at most {MAX_LOCAL_DOMAINS} local domains.") })));
            }
            out.push(d);
        }
    }
    Ok(out)
}
pub const INSTANCE_NAME_KEY: &str = "app.instanceName";
pub const DEFAULT_INSTANCE_NAME: &str = "MikroNet";

async fn get_branding(State(ctx): State<AppCtx>) -> ApiResult<Response> {
    let name = settings::get(&ctx.db, INSTANCE_NAME_KEY)
        .await?.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| DEFAULT_INSTANCE_NAME.into());
    ok(json!({ "instanceName": name }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrandingDto {
    instance_name: Option<String>,
}

pub(super) fn checked_instance_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.chars().count() > 60 {
        return Err(ApiError::bad_request_json(json!({ "error": "The name can be at most 60 characters" })));
    }
    if name.chars().any(char::is_control) {
        return Err(ApiError::bad_request_json(json!({ "error": "The name cannot contain control characters" })));
    }
    Ok(name.to_string())
}

async fn update_branding(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<BrandingDto>) -> ApiResult<Response> {
    let name = checked_instance_name(d.instance_name.as_deref().unwrap_or_default())?;
    if name.is_empty() || name == DEFAULT_INSTANCE_NAME {
        settings::delete(&ctx.db, INSTANCE_NAME_KEY).await?;
    } else {
        settings::upsert(&ctx.db, INSTANCE_NAME_KEY, &name).await?;
    }
    let shown = if name.is_empty() { DEFAULT_INSTANCE_NAME.to_string() } else { name };
    audit(&ctx, &user, "Update", "Settings", None, Some(format!("Renamed instance to '{shown}'"))).await?;
    ok(json!({ "instanceName": shown }))
}

/// The IPinfo token is never returned, only where it comes from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeoIpStatusDto {
    token_source: TokenSource,
    database_loaded: bool,
    database_updated_at: Option<DateTime<Utc>>,
    download_error: Option<String>,
}

async fn geoip_status(ctx: &AppCtx) -> ApiResult<Response> {
    let saved = settings::get(&ctx.db, GEOIP_TOKEN_SETTING).await?.is_some();
    let updated = match ctx.geo.path() {
        Some(p) => tokio::fs::metadata(p).await.ok().and_then(|m| m.modified().ok()).map(DateTime::<Utc>::from),
        None => None,
    };
    ok(GeoIpStatusDto {
        token_source: TokenSource::of(ctx.config.geoip_token.as_deref(), saved),
        database_loaded: ctx.geo.is_available(),
        database_updated_at: updated,
        download_error: ctx.geo.download_error(),
    })
}

async fn get_geoip(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    geoip_status(&ctx).await
}

async fn get_updates(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ok(updates::status(&ctx).await?)
}

#[derive(Deserialize)]
struct UpdateChecksDto {
    enabled: bool,
}

async fn update_updates(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<UpdateChecksDto>) -> ApiResult<Response> {
    updates::set_enabled(&ctx, d.enabled).await?;
    let details = format!("Turned update checks {}", if d.enabled { "on" } else { "off" });
    audit(&ctx, &user, "Update", "Settings", None, Some(details)).await?;
    ok(updates::status(&ctx).await?)
}

/// Asks GitHub now. A failure is part of the returned status, next to the last known release.
async fn check_updates(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    if !updates::enabled(&ctx).await? {
        return Err(ApiError::conflict("Update checks are off. Turn them on first."));
    }
    updates::check(&ctx).await?;
    ok(updates::status(&ctx).await?)
}

#[derive(Deserialize)]
struct GeoIpTokenDto {
    token: Option<String>,
}

/// Saves (or, when empty, removes) the IPinfo token and starts a download with it.
async fn update_geoip_token(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<GeoIpTokenDto>) -> ApiResult<Response> {
    if ctx.config.geoip_token.is_some() {
        let message = "The IPinfo token is set in the server environment (IPINFO_TOKEN). Change or remove it there.";
        return Err(ApiError::Conflict(json!({ "error": message })));
    }
    let token = d.token.map(|t| t.trim().to_string()).unwrap_or_default();
    if !token.is_empty() && !settings::is_valid_token(&token) {
        return Err(ApiError::bad_request_json(json!({ "error": "An IPinfo token has only letters and digits. Copy it again from your IPinfo dashboard." })));
    }
    settings::save_token(&ctx.db, &ctx.creds, GEOIP_TOKEN_SETTING, &token).await?;
    audit(&ctx, &user, "Update", "Settings", Some("geoip".into()), Some(if token.is_empty() { "IPinfo token removed" } else { "IPinfo token set" }.into())).await?;
    ctx.geo.request_download();
    geoip_status(&ctx).await
}

/// Whether an admin finished or put off the guided first-run setup; unset means it is still pending.
const SETUP_STATE_KEY: &str = "app.setupState";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
enum SetupState {
    Pending,
    Completed,
    Dismissed,
}

impl SetupState {
    /// The stored value; pending is stored as no value at all.
    fn stored(self) -> Option<&'static str> {
        match self {
            Self::Pending => None,
            Self::Completed => Some("completed"),
            Self::Dismissed => Some("dismissed"),
        }
    }

    fn from_stored(value: Option<&str>) -> Self {
        [Self::Completed, Self::Dismissed].into_iter().find(|s| s.stored() == value).unwrap_or(Self::Pending)
    }
}

#[derive(Serialize, Deserialize)]
struct SetupStateDto {
    state: SetupState,
}

async fn get_setup(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let state = SetupState::from_stored(settings::get(&ctx.db, SETUP_STATE_KEY).await?.as_deref());
    ok(SetupStateDto { state })
}

async fn update_setup(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<SetupStateDto>) -> ApiResult<Response> {
    let detail = match d.state {
        SetupState::Pending => "Guided setup reset",
        SetupState::Completed => "Guided setup completed",
        SetupState::Dismissed => "Guided setup put off",
    };
    match d.state.stored() {
        Some(v) => settings::upsert(&ctx.db, SETUP_STATE_KEY, v).await?,
        None => settings::delete(&ctx.db, SETUP_STATE_KEY).await?,
    }
    audit(&ctx, &user, "Update", "Settings", Some("setup".into()), Some(detail.into())).await?;
    ok(SetupStateDto { state: d.state })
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

impl DataPurgeResultDto {
    fn total(&self) -> u64 {
        self.device_metrics_deleted
            + self.latency_deleted
            + self.traffic_deleted
            + self.geo_traffic_deleted
            + self.arp_entries_deleted
            + self.client_sessions_deleted
            + self.dns_queries_deleted
            + self.ids_incidents_deleted
    }
}

/// Deletes by each setting's window, or everything when `settings` is `None` (IDS incidents are kept then).
/// A table that fails doesn't keep the others from being purged; its name is returned with the counts.
async fn purge(db: &sqlx::PgPool, settings: Option<&HashMap<String, String>>) -> (DataPurgeResultDto, Vec<&'static str>) {
    let now = Utc::now();
    let failed = parking_lot::Mutex::new(vec![]);
    let failed_ref = &failed;
    let p = |r: &'static Retention| async move {
        let result = match settings {
            Some(s) => r.purge_expired(db, s, now).await,
            None => r.purge(db, None).await,
        };
        result.unwrap_or_else(|e| {
            let table = r.target.as_ref().map_or(r.key, |t| t.table);
            tracing::error!("Purging {table} failed: {e:#}");
            failed_ref.lock().push(table);
            0
        })
    };
    let counts = DataPurgeResultDto {
        // Insight history is counted with the device metrics
        device_metrics_deleted: p(&ret::DEVICE_METRICS).await
            + p(&ret::DEVICE_HEALTH).await
            + p(&ret::PORT_STATS).await
            + p(&ret::COUNTERS).await
            + if settings.is_some() { p(&ret::DEVICE_EVENTS).await + p(&ret::PROBLEMS).await + p(&ret::CONFIG_CHANGES).await } else { 0 },
        latency_deleted: p(&ret::LATENCY).await,
        traffic_deleted: p(&ret::TRAFFIC).await,
        geo_traffic_deleted: p(&ret::GEO_TRAFFIC).await,
        arp_entries_deleted: p(&ret::ARP_ENTRIES).await,
        client_sessions_deleted: p(&ret::CLIENT_SESSIONS).await,
        dns_queries_deleted: p(&ret::DNS_QUERIES).await,
        ids_incidents_deleted: if settings.is_some() { p(&ret::IDS).await } else { 0 },
    };
    // The hourly upload per client is derived from the traffic: it goes with it, but isn't counted as traffic rows
    let upload = match settings {
        Some(s) => crate::services::network_alerts::upload::prune(db, ret::TRAFFIC.days(s), now).await,
        None => crate::services::network_alerts::upload::clear(db).await,
    };
    if let Err(e) = upload {
        tracing::error!("Purging ClientUploadHours failed: {e:#}");
        failed.lock().push("ClientUploadHours");
    }
    (counts, failed.into_inner())
}

/// Audits a purge and answers with its counts, or with what is left to purge when tables failed.
async fn purged(ctx: &AppCtx, user: &Principal, action: &str, what: &str, (r, failed): (DataPurgeResultDto, Vec<&str>)) -> ApiResult<Response> {
    let mut details = format!("Purged {what} data: {} rows", r.total());
    if !failed.is_empty() {
        details += &format!("; failed: {}", failed.join(", "));
    }
    audit(ctx, user, action, "Data", None, Some(details)).await?;
    if !failed.is_empty() {
        let message = "Some data couldn't be deleted. Try again, and check the server log if it keeps failing.";
        return Err(ApiError::Status(StatusCode::INTERNAL_SERVER_ERROR, json!({ "message": message, "error": message })));
    }
    ok(r)
}

async fn purge_now(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let s = settings::all(&ctx.db).await?;
    let r = purge(&ctx.db, Some(&s)).await;
    purged(&ctx, &user, "Purge", "expired", r).await
}

async fn purge_all(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let r = purge(&ctx.db, None).await;
    purged(&ctx, &user, "PurgeAll", "all", r).await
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
        settings::upsert_bool(&mut *tx, &modules::setting_key(m), enabled).await?;
        changes.push(format!("{m}={}", if enabled { "on" } else { "off" }));
    }
    tx.commit().await?;
    audit(&ctx, &user, "Update", "Modules", None, Some(format!("Modules: {}", changes.join(", ")))).await?;
    ok(modules_dto(&apply_modules(&ctx).await?))
}

/// Puts the stored module switches into effect.
pub(super) async fn apply_modules(ctx: &AppCtx) -> anyhow::Result<modules::ModuleState> {
    let state = modules::load(&ctx.db).await?;
    ctx.modules.set(state.clone());
    // Without the traffic module there is no upload to compare with: its hourly baseline goes too
    if !state.traffic()
        && let Err(e) = crate::services::network_alerts::upload::clear(&ctx.db).await
    {
        tracing::error!("Clearing ClientUploadHours failed: {e:#}");
    }
    Ok(state)
}
