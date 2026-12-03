//! /api/v1/config-changes and /api/v1/devices/{id}/config: what changed in the routers' configuration.

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::devices::load_device;
use crate::api::{Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::models::Ts;
use crate::services::config_history::{self, INTERVAL_SECS};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/config-changes", get(list))
        .route("/api/v1/devices/{id}/config", get(device_config))
        .route("/api/v1/devices/{id}/config/check", post(check))
}

/// The changes found by one check; they were made between `after` and `detected_at`.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
pub struct ChangeSet {
    id: i64,
    device_id: Uuid,
    device_name: String,
    after: Ts,
    detected_at: Ts,
    changes: Value,
    change_count: i32,
}

/// Change sets whose interval overlaps `from`..`to`, newest first.
pub async fn between(ctx: &AppCtx, device: Option<Uuid>, from: Ts, to: Ts) -> anyhow::Result<Vec<ChangeSet>> {
    Ok(sqlx::query_as(
        r#"SELECT c."Id",c."DeviceId",d."Name" AS "DeviceName",c."After",c."DetectedAt",c."Changes",c."ChangeCount"
           FROM "DeviceConfigChanges" c JOIN "Devices" d ON d."Id" = c."DeviceId"
           WHERE c."DetectedAt" >= $1 AND c."After" <= $2 AND ($3::uuid IS NULL OR c."DeviceId" = $3) ORDER BY c."DetectedAt" DESC LIMIT 200"#,
    )
    .bind(from)
    .bind(to)
    .bind(device)
    .fetch_all(&ctx.db)
    .await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangesQuery {
    hours: Option<i64>,
    device_id: Option<Uuid>,
}

async fn list(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ChangesQuery>) -> ApiResult<Response> {
    let now = Utc::now();
    ok(between(&ctx, q.device_id, now - Duration::hours(q.hours.unwrap_or(24).clamp(1, 24 * 365)), now).await?)
}

async fn device_config(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let device = load_device(&ctx, id).await?.ok_or(ApiError::NotFound)?;
    let row: Option<(Vec<String>, Ts, Ts)> =
        sqlx::query_as(r#"SELECT "Unreadable","FirstReadAt","CheckedAt" FROM "DeviceConfigs" WHERE "DeviceId" = $1"#).bind(id).fetch_optional(&ctx.db).await?;
    let now = Utc::now();
    ok(json!({
        "supported": crate::polling::routeros::can_poll(&device.device_type),
        "intervalSeconds": INTERVAL_SECS,
        "firstReadAt": row.as_ref().map(|r| r.1),
        "checkedAt": row.as_ref().map(|r| r.2),
        "unreadable": row.map(|r| r.0).unwrap_or_default(),
        "changeSets": between(&ctx, Some(id), now - Duration::days(365), now).await?,
    }))
}

/// Reads the configuration now instead of waiting for the next check.
async fn check(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let device = load_device(&ctx, id).await?.ok_or(ApiError::NotFound)?;
    if !crate::polling::routeros::can_poll(&device.device_type) {
        return Err(ApiError::bad_request_json(json!({ "error": "Configuration history is available for RouterOS devices only" })));
    }
    let found = config_history::check(&ctx, &device)
        .await
        .map_err(|e| ApiError::bad_request_json(json!({ "error": format!("Could not read the configuration: {e}") })))?;
    audit(&ctx, &user, "Check", "DeviceConfig", Some(id.to_string()), Some(format!("Checked the configuration of '{}'", device.name))).await?;
    ok(json!({ "changes": found }))
}
