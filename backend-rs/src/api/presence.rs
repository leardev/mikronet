//! /api/v1/presence — "Who's home": the clients an admin marked for presence, grouped by person.

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, put};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::query::{Paging, Window};
use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::services::{presence, settings};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/presence", get(get_presence))
        .route("/api/v1/presence/stays", get(get_stays))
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

#[derive(Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
enum StayScope {
    #[default]
    Tracked,
    All,
}

#[derive(Deserialize)]
struct StaysQ {
    #[serde(default)]
    scope: StayScope,
    search: Option<String>,
}

/// The presence history. `scope=all` covers every known client: viewers can already read each one's sessions.
async fn get_stays(State(ctx): State<AppCtx>, _v: Viewer, w: Window<168>, p: Paging<25>, Q(q): Q<StaysQ>) -> ApiResult<Response> {
    let now = Utc::now();
    let filter = presence::StayFilter {
        tracked_only: q.scope == StayScope::Tracked,
        search: q.search.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()),
        since: w.since,
        until: w.until.unwrap_or(now),
    };
    let (items, total) = presence::stays(&ctx.db, &filter, p.size, p.offset(), now).await?;
    ok(p.wrap(items, total))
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
