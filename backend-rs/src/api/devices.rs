//! /api/v1/devices

use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::dashboard::unifi_device_dto;
use crate::api::dto::DeviceDto;
use crate::api::{Body, audit};
use crate::auth::Viewer;
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{DEVICE_COLUMNS, Device, UnifiDevice, parse_device_type};
use crate::polling::routeros_client::RouterOsClient;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/devices", get(get_all).post(create))
        .route("/api/v1/devices/refresh-config", post(refresh_config))
        .route("/api/v1/devices/probe-interface-lists", post(probe_interface_lists))
        .route("/api/v1/devices/{id}", get(get_by_id).put(update).delete(delete))
        .route("/api/v1/devices/{id}/interface-lists", get(interface_lists))
        .route("/api/v1/devices/{id}/reset-clients", post(reset_clients))
}

pub async fn load_device(ctx: &AppCtx, id: Uuid) -> anyhow::Result<Option<Device>> {
    Ok(sqlx::query_as::<_, Device>(&format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "Id" = $1"#))
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?)
}

fn unifi_guid(id: i64) -> Uuid {
    let mut b = [0u8; 16];
    b[0] = 0xAA;
    b[8..16].copy_from_slice(&id.to_le_bytes());
    Uuid::from_bytes_le(b)
}

async fn get_all(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let devices = sqlx::query_as::<_, Device>(&format!(
        r#"SELECT {DEVICE_COLUMNS} FROM "Devices" ORDER BY CASE "DeviceType" WHEN 'RouterOsRouter' THEN 0 WHEN 'RouterOsSwitch' THEN 1
           WHEN 'SwitchOsSwitch' THEN 2 ELSE 3 END, "Name""#
    ))
    .fetch_all(&ctx.db)
    .await?;
    let mut all: Vec<DeviceDto> = devices.iter().map(DeviceDto::from).collect();
    let unifi = sqlx::query_as::<_, UnifiDevice>(r#"SELECT * FROM "UnifiDevices" ORDER BY "Name""#).fetch_all(&ctx.db).await?;
    for d in &unifi {
        let mut dto = unifi_device_dto(d);
        dto.id = unifi_guid(d.id);
        dto.name = d.name.clone().unwrap_or_else(|| d.mac.clone());
        dto.host = d.ip.clone().unwrap_or_default();
        all.push(dto);
    }
    ok(all)
}

async fn get_by_id(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    match load_device(&ctx, id).await? {
        Some(d) => ok(DeviceDto::from(&d)),
        None => Err(ApiError::NotFound),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceCreateDto {
    #[serde(default)]
    name: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: i32,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    device_type: String,
    polling_interval_seconds: Option<i32>,
}

async fn create(State(ctx): State<AppCtx>, Viewer(user): Viewer, Body(dto): Body<DeviceCreateDto>) -> ApiResult<Response> {
    let Some(dt) = parse_device_type(&dto.device_type) else {
        return Err(ApiError::bad_request_json(json!({ "error": format!("Invalid device type: {}", dto.device_type) })));
    };
    let d = Device {
        id: Uuid::new_v4(),
        name: dto.name,
        host: dto.host,
        port: dto.port,
        username: dto.username,
        encrypted_password: ctx.creds.protect(&dto.password),
        device_type: dt.into(),
        status: "Pending".into(),
        model: None,
        firmware_version: None,
        mac_address: None,
        serial_number: None,
        lan_interface_list: None,
        wan_interface_list: None,
        polling_interval_seconds: dto.polling_interval_seconds.filter(|p| *p > 0).unwrap_or(5),
        cpu_usage: None,
        memory_used: None,
        memory_total: None,
        uptime_seconds: None,
        created_at: Utc::now(),
        last_seen_at: None,
    };
    let res = sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","PollingIntervalSeconds","CreatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
    )
    .bind(d.id)
    .bind(&d.name)
    .bind(&d.host)
    .bind(d.port)
    .bind(&d.username)
    .bind(&d.encrypted_password)
    .bind(&d.device_type)
    .bind(&d.status)
    .bind(d.polling_interval_seconds)
    .bind(d.created_at)
    .execute(&ctx.db)
    .await;
    if let Err(e) = res {
        return Err(ApiError::Internal(e.into()));
    }
    audit(&ctx, &user, "Create", "Device", Some(d.id.to_string()), Some(format!("Created device '{}' ({})", d.name, d.device_type))).await?;
    created(DeviceDto::from(&d))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceUpdateDto {
    name: Option<String>,
    host: Option<String>,
    port: Option<i32>,
    username: Option<String>,
    password: Option<String>,
    lan_interface_list: Option<String>,
    wan_interface_list: Option<String>,
    polling_interval_seconds: Option<i32>,
}

async fn update(State(ctx): State<AppCtx>, Viewer(user): Viewer, Path(id): Path<Uuid>, Body(dto): Body<DeviceUpdateDto>) -> ApiResult<Response> {
    let Some(mut d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    if let Some(v) = dto.name {
        d.name = v;
    }
    if let Some(v) = dto.host {
        d.host = v;
    }
    if let Some(v) = dto.port {
        d.port = v;
    }
    if let Some(v) = dto.username {
        d.username = v;
    }
    if let Some(v) = dto.password {
        d.encrypted_password = ctx.creds.protect(&v);
    }
    d.lan_interface_list = dto.lan_interface_list.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string());
    d.wan_interface_list = dto.wan_interface_list.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string());
    if let Some(p) = dto.polling_interval_seconds.filter(|p| *p > 0) {
        d.polling_interval_seconds = p;
    }
    sqlx::query(
        r#"UPDATE "Devices" SET "Name"=$2,"Host"=$3,"Port"=$4,"Username"=$5,"EncryptedPassword"=$6,"LanInterfaceList"=$7,
           "WanInterfaceList"=$8,"PollingIntervalSeconds"=$9 WHERE "Id"=$1"#,
    )
    .bind(d.id)
    .bind(&d.name)
    .bind(&d.host)
    .bind(d.port)
    .bind(&d.username)
    .bind(&d.encrypted_password)
    .bind(&d.lan_interface_list)
    .bind(&d.wan_interface_list)
    .bind(d.polling_interval_seconds)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Update", "Device", Some(d.id.to_string()), Some(format!("Updated device '{}'", d.name))).await?;
    ctx.ext.invalidate_poll_cache(Some(d.id));
    ok(DeviceDto::from(&d))
}

async fn refresh_config(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ctx.ext.invalidate_poll_cache(None);
    no_content()
}

async fn list_interface_lists(host: &str, port: i32, user: &str, password: &str) -> anyhow::Result<Vec<String>> {
    let mut c = RouterOsClient::connect(host, port as u16, Duration::from_secs(5)).await?;
    c.login(user, password).await?;
    let rows = c.execute("/interface/list/print", &[]).await?;
    let mut names: Vec<String> =
        rows.into_iter().filter_map(|r| r.get("name").cloned()).filter(|n| !n.trim().is_empty()).collect();
    names.sort();
    Ok(names)
}

async fn interface_lists(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let pw = ctx.creds.unprotect(&d.encrypted_password);
    ok(list_interface_lists(&d.host, d.port, &d.username, &pw).await.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeDto {
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: i32,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
}

async fn probe_interface_lists(_v: Viewer, Body(d): Body<ProbeDto>) -> ApiResult<Response> {
    ok(list_interface_lists(&d.host, d.port, &d.username, &d.password).await.unwrap_or_default())
}

async fn reset_clients(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    if load_device(&ctx, id).await?.is_none() {
        return Err(ApiError::NotFound);
    }
    sqlx::query(r#"DELETE FROM "ArpEntries" WHERE "DeviceId" = $1"#).bind(id).execute(&ctx.db).await?;
    sqlx::query(r#"UPDATE "Clients" SET "IsConnected" = false, "TxRate" = 0, "RxRate" = 0 WHERE "Source" IN ('Mikrotik','Multiple')"#)
        .execute(&ctx.db)
        .await?;
    no_content()
}

async fn delete(State(ctx): State<AppCtx>, Viewer(user): Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(name) = sqlx::query_scalar::<_, String>(r#"DELETE FROM "Devices" WHERE "Id" = $1 RETURNING "Name""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Delete", "Device", Some(id.to_string()), Some(format!("Deleted device '{name}'"))).await?;
    no_content()
}
