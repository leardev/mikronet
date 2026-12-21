//! /api/v1/dashboard and /api/v1/dashboard/layout

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::Body;
use crate::api::dto::{DeviceDto, WanInfoDto};
use crate::models::DeviceType;
use crate::auth::{Principal, Viewer};
use crate::error::{ApiResult, no_content, ok};
use crate::models::{DEVICE_COLUMNS, Device, UnifiDevice, WanInfo, map_unifi_state};
use crate::services::geoip::GeoIpService;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/dashboard", get(get_dashboard))
        .route("/api/v1/dashboard/layout", get(get_layout).put(save_layout).delete(reset_layout))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct DashboardLatencyDto {
    id: Uuid,
    label: String,
    host: String,
    latency_ms: Option<f64>,
    #[sqlx(default)]
    as_name: Option<String>,
    #[sqlx(default)]
    as_domain: Option<String>,
}

pub fn unifi_device_dto(d: &UnifiDevice) -> DeviceDto {
    DeviceDto {
        id: Uuid::nil(),
        name: d.name.clone().unwrap_or_else(|| "Unknown".into()),
        host: d.ip.clone().unwrap_or_else(|| "—".into()),
        port: 0,
        username: String::new(),
        device_type: match &d.device_type {
            Some(t) => format!("UniFi {t}"),
            None => "UniFi".into(),
        },
        status: map_unifi_state(&d.status),
        model: d.model.clone(),
        firmware_version: d.firmware_version.clone(),
        mac_address: Some(d.mac.clone()),
        serial_number: None,
        cpu_usage: None,
        memory_used: None,
        memory_total: None,
        uptime_seconds: d.uptime_seconds,
        created_at: d.last_seen_at,
        last_seen_at: Some(d.last_seen_at),
        lan_interface_list: None,
        wan_interface_list: None,
        polling_interval_seconds: 0,
        source: "UniFi".into(),
        use_tls: false,
        tls_verify_mode: String::new(),
        tls_fingerprint: None,
        tls_pinned_at: None,
        tls_presented_fingerprint: None,
        tls_ca_certificate: None,
        tls_pinned_by: None,
        tls_version: None,
        tls_certificate: None,
        last_error: None,
        last_error_kind: None,
        issues: Default::default(),
        insights_state: "unsupported".into(),
        areas: crate::api::dto::default_areas(None),
        area_counts: Default::default(),
        area_updated_at: Default::default(),
    }
}

/// Country of the first WAN address GeoIP knows: IPv4 before IPv6, and in each family the public address
/// before the interface's own, which is private behind another router or CGNAT (the lookup skips those).
fn wan_country(geo: &GeoIpService, w: &WanInfoDto) -> Option<String> {
    [&w.public_ipv4, &w.ip_address, &w.public_ipv6, &w.ipv6_address]
        .into_iter()
        .flatten()
        .find_map(|ip| geo.lookup(ip))
        .map(|g| g.country_code.clone())
}

async fn get_dashboard(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices""#))).fetch_all(&ctx.db).await?;
    let (total_tx, total_rx, client_count): (i64, i64, i64) = sqlx::query_as(
        r#"SELECT COALESCE(SUM("TxRate"),0)::bigint, COALESCE(SUM("RxRate"),0)::bigint, COUNT(*)::bigint FROM "Clients""#,
    )
    .fetch_one(&ctx.db)
    .await?;
    let alert_count = devices.iter().filter(|d| d.status == "Error" || d.status == "Offline").count();
    let mut wan_info = None;
    if let Some(router) = devices.iter().find(|d| d.device_type == DeviceType::RouterOsRouter) {
        wan_info = sqlx::query_as::<_, WanInfo>(r#"SELECT * FROM "WanInfos" WHERE "DeviceId" = $1 LIMIT 1"#)
            .bind(router.id)
            .fetch_optional(&ctx.db)
            .await?
            .map(|w| {
                let mut dto = WanInfoDto::from(w);
                dto.country_code = wan_country(&ctx.geo, &dto);
                dto
            });
    }
    let mut sorted: Vec<&Device> = devices.iter().collect();
    sorted.sort_by(|a, b| a.device_type.sort_rank().cmp(&b.device_type.sort_rank()).then(a.name.cmp(&b.name)));
    let mut all: Vec<DeviceDto> = sorted.into_iter().map(DeviceDto::from).collect();

    let unifi = sqlx::query_as::<_, UnifiDevice>(r#"SELECT * FROM "UnifiDevices""#).fetch_all(&ctx.db).await?;
    let mut unifi_dtos: Vec<DeviceDto> = unifi.iter().map(unifi_device_dto).collect();
    unifi_dtos.sort_by(|a, b| a.name.cmp(&b.name));
    all.extend(unifi_dtos);

    let online = devices.iter().filter(|d| d.status == "Online").count()
        + unifi.iter().filter(|d| d.status.eq_ignore_ascii_case("Online")).count();

    let mut latency = sqlx::query_as::<_, DashboardLatencyDto>(
        r#"SELECT h."Id" AS id, h."Label" AS label, h."Host" AS host,
                  (SELECT m."LatencyMs" FROM "LatencyMeasurements" m WHERE m."MonitoredHostId" = h."Id"
                   ORDER BY m."Timestamp" DESC LIMIT 1) AS latency_ms
           FROM "MonitoredHosts" h WHERE h."Enabled" ORDER BY h."SortOrder""#,
    )
    .fetch_all(&ctx.db)
    .await?;
    for l in &mut latency {
        (l.as_name, l.as_domain) = ctx.geo.as_org(&l.host);
    }

    ok(json!({
        "totalDevices": all.len(),
        "onlineDevices": online,
        "totalClients": client_count,
        "totalThroughputTx": total_tx,
        "totalThroughputRx": total_rx,
        "alertCount": alert_count,
        "wanInfo": wan_info,
        "devices": all,
        "latency": latency,
    }))
}

const DEFAULT_LAYOUT: &str = r#"[
  {"id":"stats","type":"stats","x":0,"y":0,"w":12,"h":1},
  {"id":"wan","type":"wan","x":0,"y":1,"w":12,"h":1},
  {"id":"latency","type":"latency","x":0,"y":2,"w":12,"h":2},
  {"id":"devices","type":"devices","x":0,"y":4,"w":12,"h":3}
]"#;

fn layout_user(p: &Principal) -> String {
    p.name.clone().unwrap_or_else(|| "default".into())
}

async fn get_layout(State(ctx): State<AppCtx>, Viewer(user): Viewer) -> ApiResult<Response> {
    let name = layout_user(&user);
    let layout: Option<String> = sqlx::query_scalar(
        r#"SELECT "LayoutJson" FROM "DashboardLayouts" WHERE "Username" = $1 OR "Username" = 'default'
           ORDER BY ("Username" = $1) DESC LIMIT 1"#,
    )
    .bind(&name)
    .fetch_optional(&ctx.db)
    .await?;
    ok(json!({ "layoutJson": layout.unwrap_or_else(|| DEFAULT_LAYOUT.into()) }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LayoutSave {
    #[serde(default)]
    layout_json: String,
}

async fn save_layout(State(ctx): State<AppCtx>, Viewer(user): Viewer, Body(d): Body<LayoutSave>) -> ApiResult<Response> {
    sqlx::query(
        r#"INSERT INTO "DashboardLayouts" ("Username","LayoutJson","UpdatedAt") VALUES ($1,$2,$3)
           ON CONFLICT ("Username") DO UPDATE SET "LayoutJson" = EXCLUDED."LayoutJson", "UpdatedAt" = EXCLUDED."UpdatedAt""#,
    )
    .bind(layout_user(&user))
    .bind(&d.layout_json)
    .bind(Utc::now())
    .execute(&ctx.db)
    .await?;
    ok(json!({ "layoutJson": d.layout_json }))
}

async fn reset_layout(State(ctx): State<AppCtx>, Viewer(user): Viewer) -> ApiResult<Response> {
    sqlx::query(r#"DELETE FROM "DashboardLayouts" WHERE "Username" = $1"#).bind(layout_user(&user)).execute(&ctx.db).await?;
    no_content()
}
