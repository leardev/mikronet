//! /api/v1/cloudflare: admins manage the integration, viewers look domains up

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{delete, get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::CloudflareConfig;
use crate::services::cloudflare;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/cloudflare/config", get(get_config).put(upsert).delete(delete_config))
        .route("/api/v1/cloudflare/config/test", post(test))
        .route("/api/v1/cloudflare/domain", get(domain))
        .route("/api/v1/cloudflare/domains", post(domains))
        .route("/api/v1/cloudflare/cache", delete(clear_cache))
        .route("/api/v1/cloudflare/cache/stats", get(cache_stats))
}

async fn load(ctx: &AppCtx) -> anyhow::Result<Option<CloudflareConfig>> {
    Ok(sqlx::query_as::<_, CloudflareConfig>(r#"SELECT * FROM "CloudflareConfigs" LIMIT 1"#).fetch_optional(&ctx.db).await?)
}

async fn get_config(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    match load(&ctx).await? {
        None => ok(json!({ "configured": false })),
        Some(c) => {
            let pause = cloudflare::paused();
            ok(json!({
                "configured": true, "accountId": c.account_id, "enabled": c.enabled, "createdAt": c.created_at,
                "lookupsPausedUntil": pause.as_ref().map(|p| p.until), "lookupsPausedReason": pause.map(|p| p.reason),
            }))
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigDto {
    account_id: Option<String>,
    api_token: Option<String>,
    enabled: Option<bool>,
}

fn required() -> ApiError {
    ApiError::bad_request_json(json!({ "error": "AccountId and ApiToken are required" }))
}

async fn upsert(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ConfigDto>) -> ApiResult<Response> {
    let (Some(acc), Some(tok)) = (d.account_id.filter(|s| !s.trim().is_empty()), d.api_token.filter(|s| !s.trim().is_empty())) else {
        return Err(required());
    };
    let enc = ctx.creds.protect(tok.trim());
    let (acc, enabled) = match load(&ctx).await? {
        None => {
            let en = d.enabled.unwrap_or(true);
            sqlx::query(r#"INSERT INTO "CloudflareConfigs" ("Id","AccountId","EncryptedApiToken","Enabled","CreatedAt") VALUES ($1,$2,$3,$4,$5)"#)
                .bind(Uuid::new_v4())
                .bind(acc.trim())
                .bind(&enc)
                .bind(en)
                .bind(Utc::now())
                .execute(&ctx.db)
                .await?;
            (acc.trim().to_string(), en)
        }
        Some(c) => {
            let en = d.enabled.unwrap_or(c.enabled);
            sqlx::query(r#"UPDATE "CloudflareConfigs" SET "AccountId"=$2,"EncryptedApiToken"=$3,"Enabled"=$4 WHERE "Id"=$1"#)
                .bind(c.id)
                .bind(acc.trim())
                .bind(&enc)
                .bind(en)
                .execute(&ctx.db)
                .await?;
            (acc.trim().to_string(), en)
        }
    };
    // The new credentials get a fresh try
    cloudflare::clear_pause();
    audit(&ctx, &user, "Update", "CloudflareConfig", None, Some(format!("Saved the Cloudflare configuration for account {acc}"))).await?;
    ok(json!({ "configured": true, "accountId": acc, "enabled": enabled }))
}

async fn delete_config(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return Err(ApiError::NotFound) };
    sqlx::query(r#"DELETE FROM "CloudflareConfigs" WHERE "Id" = $1"#).bind(c.id).execute(&ctx.db).await?;
    sqlx::query(r#"DELETE FROM "DomainCategoryCache""#).execute(&ctx.db).await?;
    cloudflare::clear_pause();
    audit(&ctx, &user, "Delete", "CloudflareConfig", Some(c.id.to_string()), Some("Deleted the Cloudflare configuration".into())).await?;
    no_content()
}

async fn test(_a: Admin, Body(d): Body<ConfigDto>) -> ApiResult<Response> {
    let (Some(acc), Some(tok)) = (d.account_id.filter(|s| !s.trim().is_empty()), d.api_token.filter(|s| !s.trim().is_empty())) else {
        return Err(required());
    };
    match cloudflare::test_connection(acc.trim(), tok.trim()).await {
        Ok(()) => ok(json!({ "success": true })),
        Err(error) => ok(json!({ "success": false, "error": error })),
    }
}

#[derive(Deserialize)]
struct DomainQ {
    domain: Option<String>,
}

async fn domain(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<DomainQ>) -> ApiResult<Response> {
    let Some(d) = q.domain.filter(|d| !d.trim().is_empty()) else {
        return Err(ApiError::bad_request_json(json!({ "error": "domain query parameter is required" })));
    };
    let n = cloudflare::normalize(d.trim());
    let r = cloudflare::bulk(&ctx, std::slice::from_ref(&n), 1).await?;
    match r.into_iter().find(|(k, _)| *k == n) {
        Some((_, v)) => ok(v),
        None => ok(json!({ "domain": d.trim(), "categories": [] })),
    }
}

#[derive(Deserialize)]
struct BulkDto {
    domains: Option<Vec<String>>,
}

async fn domains(State(ctx): State<AppCtx>, _v: Viewer, Body(d): Body<BulkDto>) -> ApiResult<Response> {
    let Some(list) = d.domains.filter(|l| !l.is_empty()) else {
        return Err(ApiError::bad_request_json(json!({ "error": "domains array is required" })));
    };
    if list.len() > 100 {
        return Err(ApiError::bad_request_json(json!({ "error": "Maximum 100 domains per request" })));
    }
    let r = cloudflare::bulk(&ctx, &list, 20).await?;
    let m: serde_json::Map<String, serde_json::Value> = r.into_iter().map(|(k, v)| (k, serde_json::to_value(v).unwrap_or_default())).collect();
    ok(m)
}

async fn clear_cache(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let n = sqlx::query(r#"DELETE FROM "DomainCategoryCache""#).execute(&ctx.db).await?.rows_affected();
    ok(json!({ "deleted": n }))
}

async fn cache_stats(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let (total, expired): (i64, i64) = sqlx::query_as(
        r#"SELECT COUNT(*)::bigint, COUNT(*) FILTER (WHERE "ExpiresAt" < now())::bigint FROM "DomainCategoryCache""#,
    )
    .fetch_one(&ctx.db)
    .await?;
    ok(json!({ "total": total, "expired": expired, "valid": total - expired }))
}
