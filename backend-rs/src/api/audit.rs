//! /api/v1/audit

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};

use crate::api::Q;
use crate::auth::Admin;
use crate::error::{ApiResult, ok};
use crate::models::Ts;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/api/v1/audit", get(get_audit))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuditQuery {
    page: Option<i64>,
    page_size: Option<i64>,
    action: Option<String>,
    entity_type: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct AuditEntryDto {
    id: i64,
    username: Option<String>,
    action: String,
    entity_type: String,
    entity_id: Option<String>,
    details: Option<String>,
    ip_address: Option<String>,
    timestamp: Ts,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuditPageDto {
    entries: Vec<AuditEntryDto>,
    total: i64,
    page: i64,
    page_size: i64,
}

async fn get_audit(State(ctx): State<AppCtx>, _a: Admin, Q(q): Q<AuditQuery>) -> ApiResult<Response> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(50);
    let action = q.action.filter(|a| !a.is_empty());
    let entity = q.entity_type.filter(|a| !a.is_empty());
    let filter = r#" WHERE ($1::text IS NULL OR "Action" = $1) AND ($2::text IS NULL OR "EntityType" = $2)"#;
    let total: i64 = sqlx::query_scalar(&format!(r#"SELECT COUNT(*)::bigint FROM "AuditLogEntries"{filter}"#))
        .bind(&action)
        .bind(&entity)
        .fetch_one(&ctx.db)
        .await?;
    let entries = sqlx::query_as::<_, AuditEntryDto>(&format!(
        r#"SELECT "Id","Username","Action","EntityType","EntityId","Details","IpAddress","Timestamp" FROM "AuditLogEntries"{filter}
           ORDER BY "Timestamp" DESC OFFSET $3 LIMIT $4"#
    ))
    .bind(&action)
    .bind(&entity)
    .bind(((page - 1) * page_size).max(0))
    .bind(page_size.min(100).max(0))
    .fetch_all(&ctx.db)
    .await?;
    ok(AuditPageDto { entries, total, page, page_size })
}
