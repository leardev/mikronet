//! /api/v1/presence — "Who's home": the clients an admin marked for presence, grouped by person.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, put};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::services::{presence, settings};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/presence", get(get_presence))
        .route("/api/v1/presence/settings", put(update_settings))
}

#[derive(Deserialize)]
struct RangeQ {
    hours: Option<i64>,
}

/// Viewers see it like the client list and sessions it is built from; only admins choose who is on it.
/// Not the shared `query::Window`: presence always runs up to now and the page offers at most 7 days.
async fn get_presence(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<RangeQ>) -> ApiResult<Response> {
    let hours = q.hours.unwrap_or(24).clamp(1, 24 * 7);
    ok(presence::load(&ctx.db, hours, Utc::now()).await?)
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct PresenceSettingsDto {
    away_after_minutes: i64,
}

async fn update_settings(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<PresenceSettingsDto>) -> ApiResult<Response> {
    if !(1..=presence::MAX_AWAY_MINUTES).contains(&d.away_after_minutes) {
        return Err(ApiError::bad_request_json(
            json!({ "error": format!("Enter between 1 and {} minutes.", presence::MAX_AWAY_MINUTES) }),
        ));
    }
    settings::upsert(&ctx.db, presence::AWAY_MINUTES_KEY, &d.away_after_minutes.to_string()).await?;
    audit(&ctx, &user, "Update", "Settings", Some("presence".into()), Some(format!("Away after {} minutes", d.away_after_minutes))).await?;
    ok(d)
}
