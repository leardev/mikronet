//! /api/v1/maintenance: planned work that keeps device alerts quiet.

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::{Body, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::Ts;
use crate::services::maintenance::MaintenanceWindow;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/maintenance", get(list).post(create))
        .route("/api/v1/maintenance/{id}", put(update).delete(delete))
        .route("/api/v1/maintenance/{id}/end", post(end_now))
}

const MAX_DAYS: i64 = 30;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDto {
    #[serde(default)]
    name: String,
    starts_at: Ts,
    ends_at: Ts,
    #[serde(default)]
    all_devices: bool,
    #[serde(default)]
    device_ids: Vec<Uuid>,
}

fn err(msg: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "error": msg }))
}

/// The trimmed name of a window that can be saved.
pub(super) fn checked_name(name: &str, starts_at: Ts, ends_at: Ts) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(err("Enter a name of up to 200 characters"));
    }
    if ends_at <= starts_at {
        return Err(err("The end must be after the start"));
    }
    if ends_at <= Utc::now() {
        return Err(err("The end must be in the future"));
    }
    // A forgotten window would silence alerts indefinitely
    if ends_at - starts_at > Duration::days(MAX_DAYS) {
        return Err(err("A maintenance window can last at most 30 days"));
    }
    Ok(name.to_string())
}

async fn validate(ctx: &AppCtx, mut d: SaveDto) -> ApiResult<SaveDto> {
    d.name = checked_name(&d.name, d.starts_at, d.ends_at)?;
    if d.all_devices {
        d.device_ids.clear();
        return Ok(d);
    }
    d.device_ids.sort();
    d.device_ids.dedup();
    let known: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Devices" WHERE "Id" = ANY($1)"#).bind(&d.device_ids).fetch_one(&ctx.db).await?;
    if d.device_ids.is_empty() || known != d.device_ids.len() as i64 {
        return Err(err("Choose at least one existing device, or the whole network"));
    }
    Ok(d)
}

async fn list(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let rows: Vec<MaintenanceWindow> = sqlx::query_as(r#"SELECT * FROM "MaintenanceWindows" ORDER BY "StartsAt" DESC LIMIT 200"#).fetch_all(&ctx.db).await?;
    ok(rows)
}

async fn create(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    let d = validate(&ctx, d).await?;
    let w: MaintenanceWindow = sqlx::query_as(
        r#"INSERT INTO "MaintenanceWindows" ("Id","Name","StartsAt","EndsAt","AllDevices","DeviceIds","CreatedBy","CreatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,now()) RETURNING *"#,
    )
    .bind(Uuid::new_v4())
    .bind(&d.name)
    .bind(d.starts_at)
    .bind(d.ends_at)
    .bind(d.all_devices)
    .bind(&d.device_ids)
    .bind(user.name.as_deref().map(|n| crate::polling::service::truncate(n, 100)))
    .fetch_one(&ctx.db)
    .await?;
    audit(&ctx, &user, "Create", "MaintenanceWindow", Some(w.id.to_string()), Some(format!("Created maintenance window '{}'", w.name))).await?;
    created(w)
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    let d = validate(&ctx, d).await?;
    let w: MaintenanceWindow = sqlx::query_as(
        r#"UPDATE "MaintenanceWindows" SET "Name"=$2,"StartsAt"=$3,"EndsAt"=$4,"AllDevices"=$5,"DeviceIds"=$6 WHERE "Id"=$1 RETURNING *"#,
    )
    .bind(id)
    .bind(&d.name)
    .bind(d.starts_at)
    .bind(d.ends_at)
    .bind(d.all_devices)
    .bind(&d.device_ids)
    .fetch_optional(&ctx.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit(&ctx, &user, "Update", "MaintenanceWindow", Some(id.to_string()), Some(format!("Updated maintenance window '{}'", w.name))).await?;
    ok(w)
}

async fn end_now(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let now = Utc::now();
    let w: MaintenanceWindow = sqlx::query_as(r#"UPDATE "MaintenanceWindows" SET "EndsAt"=$2 WHERE "Id"=$1 AND "StartsAt" < $2 AND "EndsAt" > $2 RETURNING *"#)
        .bind(id)
        .bind(now)
        .fetch_optional(&ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    audit(&ctx, &user, "End", "MaintenanceWindow", Some(id.to_string()), Some(format!("Ended maintenance window '{}'", w.name))).await?;
    ok(w)
}

async fn delete(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let name: String = sqlx::query_scalar(r#"DELETE FROM "MaintenanceWindows" WHERE "Id" = $1 RETURNING "Name""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    audit(&ctx, &user, "Delete", "MaintenanceWindow", Some(id.to_string()), Some(format!("Deleted maintenance window '{name}'"))).await?;
    no_content()
}
