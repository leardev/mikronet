//! /api/v1/audit

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};

use crate::api::Q;
use crate::api::query::Paging;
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

async fn get_audit(State(ctx): State<AppCtx>, _a: Admin, p: Paging<50>, Q(q): Q<AuditQuery>) -> ApiResult<Response> {
    let action = q.action.filter(|a| !a.is_empty());
    let entity = q.entity_type.filter(|a| !a.is_empty());
    let filter = r#" WHERE ($1::text IS NULL OR "Action" = $1) AND ($2::text IS NULL OR "EntityType" = $2)"#;
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(r#"SELECT COUNT(*)::bigint FROM "AuditLogEntries"{filter}"#)))
        .bind(&action)
        .bind(&entity)
        .fetch_one(&ctx.db)
        .await?;
    let entries = sqlx::query_as::<_, AuditEntryDto>(sqlx::AssertSqlSafe(format!(
        r#"SELECT "Id","Username","Action","EntityType","EntityId","Details","IpAddress","Timestamp" FROM "AuditLogEntries"{filter}
           ORDER BY "Timestamp" DESC OFFSET $3 LIMIT $4"#
    )))
    .bind(&action)
    .bind(&entity)
    .bind(p.offset())
    .bind(p.size)
    .fetch_all(&ctx.db)
    .await?;
    ok(p.wrap(entries, total))
}
