//! HTTP API: routing and shared request helpers.

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::auth::Principal;
use crate::error::ApiError;
use crate::state::AppCtx;

pub mod accounts;
pub mod alerts;
pub mod audit;
pub mod auth;
pub mod backup;
pub mod clients;
pub mod presence;
pub mod config_changes;
pub mod problems;
pub mod events;
pub mod maintenance;
pub mod dashboard;
pub mod devices;
pub mod dto;
pub mod openapi;
pub mod query;
pub mod settings;
pub mod shared_addresses;
pub mod traffic;
pub mod watchdog;
pub mod unifi;
pub mod topology;
pub mod reports;
pub mod misc;
pub mod icons;
pub mod ids;
pub mod insights;
pub mod metrics;
pub mod dns;

/// JSON body; malformed bodies become 400 validation problems like [ApiController] does.
pub struct Body<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Body<T> {
    type Rejection = ApiError;
    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let bytes = axum::body::Bytes::from_request(req, state)
            .await
            .map_err(|e| binding_error(&e.to_string()))?;
        let text = if bytes.is_empty() { "null".as_bytes() } else { &bytes[..] };
        serde_json::from_slice::<T>(text)
            .map(Body)
            .map_err(|e| binding_error(&e.to_string()))
    }
}

/// Model-binding failure as ASP.NET reports it: a missing non-nullable member becomes
/// `{"Name": ["The Name field is required."]}`, anything else lands under `$`.
pub fn binding_error(msg: &str) -> ApiError {
    if let Some(rest) = msg.strip_prefix("missing field `")
        && let Some(field) = rest.split('`').next()
    {
        let mut c = field.chars();
        let pascal: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
        return ApiError::required(&pascal);
    }
    ApiError::Validation(json!({ "$": [msg] }))
}

/// Query string; parse failures become 400 validation problems.
pub struct Q<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for Q<T> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let q = parts.uri.query().unwrap_or("");
        // Empty values bind as null in ASP.NET ("?limit=" means "not given")
        let cleaned: String = q
            .split('&')
            .filter(|kv| !kv.is_empty() && !kv.ends_with('='))
            .collect::<Vec<_>>()
            .join("&");
        serde_urlencoded_from_str::<T>(&cleaned).map(Q).map_err(|e| binding_error(&e))
    }
}

fn serde_urlencoded_from_str<T: DeserializeOwned>(q: &str) -> Result<T, String> {
    axum::extract::Query::<T>::try_from_uri(&format!("/?{q}").parse::<axum::http::Uri>().map_err(|e| e.to_string())?)
        .map(|v| v.0)
        .map_err(|e| e.body_text())
}

/// Writes an audit log row as part of a transaction; the caller broadcasts the AuditEvent after the commit.
pub async fn audit_in(
    conn: &mut sqlx::PgConnection,
    user: &Principal,
    action: &str,
    entity_type: &str,
    entity_id: Option<String>,
    details: Option<String>,
) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO "AuditLogEntries" ("Username","Action","EntityType","EntityId","Details","IpAddress","Timestamp")
           VALUES ($1,$2,$3,$4,$5,$6,$7)"#,
    )
    .bind(user.name.as_deref())
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(details)
    .bind(user.remote_ip.as_deref())
    .bind(chrono::Utc::now())
    .execute(conn)
    .await?;
    Ok(())
}

/// Writes an audit log row and broadcasts the AuditEvent.
pub async fn audit(
    ctx: &AppCtx,
    user: &Principal,
    action: &str,
    entity_type: &str,
    entity_id: Option<String>,
    details: Option<String>,
) -> anyhow::Result<()> {
    audit_in(&mut *ctx.db.acquire().await?, user, action, entity_type, entity_id, details).await?;
    ctx.hub.audit_event(action, entity_type, user.name.as_deref());
    Ok(())
}

pub fn router(ctx: AppCtx) -> axum::Router<AppCtx> {
    let _ = ctx;
    axum::Router::new()
        .merge(auth::routes())
        .merge(accounts::routes())
        .merge(alerts::routes())
        .merge(audit::routes())
        .merge(settings::routes())
        .merge(shared_addresses::routes())
        .merge(backup::routes())
        .merge(dashboard::routes())
        .merge(devices::routes())
        .merge(insights::routes())
        .merge(clients::routes())
        .merge(presence::routes())
        .merge(config_changes::routes())
        .merge(problems::routes())
        .merge(events::routes())
        .merge(maintenance::routes())
        .merge(traffic::routes())
        .merge(dns::routes())
        .merge(icons::routes())
        .merge(ids::routes())
        .merge(misc::routes())
        .merge(reports::routes())
        .merge(topology::routes())
        .merge(unifi::routes())
        .merge(watchdog::routes())
        .merge(openapi::routes())
        .merge(metrics::routes())
}
