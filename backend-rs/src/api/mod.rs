//! HTTP API: routing and shared request helpers.

use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::request::Parts;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::auth::Principal;
use crate::error::ApiError;
use crate::state::AppCtx;

pub mod alerts;
pub mod audit;
pub mod auth;
pub mod clients;
pub mod dashboard;
pub mod devices;
pub mod dto;
pub mod openapi;
pub mod settings;
pub mod traffic;
pub mod watchdog;
pub mod unifi;
pub mod topology;
pub mod reports;
pub mod misc;
pub mod icons;
pub mod ids;
pub mod dns;
pub mod cloudflare;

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
    if let Some(rest) = msg.strip_prefix("missing field `") {
        if let Some(field) = rest.split('`').next() {
            let mut c = field.chars();
            let pascal: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
            return ApiError::required(&pascal);
        }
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

/// Writes an audit log row and broadcasts the AuditEvent.
pub async fn audit(
    ctx: &AppCtx,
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
    .execute(&ctx.db)
    .await?;
    ctx.hub.audit_event(action, entity_type, user.name.as_deref());
    Ok(())
}

/// Upserts an AppSettings row.
pub async fn upsert_setting<'e, E: sqlx::PgExecutor<'e>>(db: E, key: &str, value: &str) -> anyhow::Result<()> {
    sqlx::query(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ($1,$2) ON CONFLICT ("Key") DO UPDATE SET "Value" = EXCLUDED."Value""#)
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn settings_with_prefix(db: &sqlx::PgPool, prefix: &str) -> anyhow::Result<std::collections::HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings" WHERE "Key" LIKE $1"#)
        .bind(format!("{prefix}%"))
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

pub async fn all_settings(db: &sqlx::PgPool) -> anyhow::Result<std::collections::HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings""#)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

pub fn router(ctx: AppCtx) -> axum::Router<AppCtx> {
    let _ = ctx;
    axum::Router::new()
        .merge(auth::routes())
        .merge(alerts::routes())
        .merge(audit::routes())
        .merge(settings::routes())
        .merge(dashboard::routes())
        .merge(devices::routes())
        .merge(clients::routes())
        .merge(traffic::routes())
        .merge(cloudflare::routes())
        .merge(dns::routes())
        .merge(icons::routes())
        .merge(ids::routes())
        .merge(misc::routes())
        .merge(reports::routes())
        .merge(topology::routes())
        .merge(unifi::routes())
        .merge(watchdog::routes())
        .merge(openapi::routes())
}
