//! /metrics: Prometheus metrics (text exposition format). Off unless METRICS_ENABLED=true, and then only
//! for a signed-in viewer or admin, usually an API key in `Authorization: Bearer`. Never for callers
//! that are admin only because sign-in is off: that would publish the network's state to anyone.

use axum::Router;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::auth::AnyUser;
use crate::error::{ApiError, ApiResult};
use crate::services::metrics;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/metrics", get(get_metrics))
}

async fn get_metrics(State(ctx): State<AppCtx>, AnyUser(user): AnyUser) -> ApiResult<Response> {
    // Switched off, the endpoint doesn't exist (whoever asks)
    if !ctx.config.metrics_enabled {
        return Err(ApiError::NotFound);
    }
    if !user.authenticated || user.bootstrap {
        return Err(ApiError::Unauthorized);
    }
    if !(user.is_viewer() || user.is_admin()) {
        return Err(ApiError::Forbidden);
    }
    let text = metrics::exposition(&ctx).await?;
    Ok(([(CONTENT_TYPE, metrics::CONTENT_TYPE)], text).into_response())
}
