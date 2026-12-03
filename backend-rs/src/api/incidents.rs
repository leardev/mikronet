//! /api/v1/incidents: operational and security incidents in one list, grouped by cause.

use std::collections::HashMap;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::config_changes::{self, ChangeSet};
use crate::api::{Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::Ts;
use crate::services::incidents::DEVICE_DOWN;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/incidents", get(list))
        .route("/api/v1/incidents/summary", get(summary))
        .route("/api/v1/incidents/{id}", get(detail))
        .route("/api/v1/incidents/{id}/acknowledge", post(acknowledge).delete(unacknowledge))
}

const MAX_ITEMS: i64 = 500;
/// Configuration changes this long before an incident are shown with it.
const CHANGES_BEFORE_MINUTES: i64 = 60;

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct IncidentDto {
    id: i64,
    /// "operations" (this API) or "security" (acknowledge through /api/v1/ids/incidents)
    source: String,
    #[serde(rename = "type")]
    #[sqlx(rename = "Type")]
    kind: String,
    area: Option<String>,
    /// "warning" | "critical"
    severity: String,
    title: String,
    detail: String,
    device_id: Option<Uuid>,
    device_name: Option<String>,
    parent_id: Option<i64>,
    started_at: Ts,
    resolved_at: Option<Ts>,
    occurrences: i32,
    in_maintenance: bool,
    acknowledged_at: Option<Ts>,
    acknowledged_by: Option<String>,
    /// Clients last seen behind this device that disconnected during the outage (device-down only).
    affected_clients: i64,
    #[sqlx(skip)]
    children: Vec<IncidentDto>,
}

const OPERATIONS: &str = r#"SELECT i."Id", 'operations' AS "Source", i."Type", i."Area", i."Severity", i."Title", i."Detail", i."DeviceId",
    d."Name" AS "DeviceName", i."ParentId", i."StartedAt", i."ResolvedAt", i."Occurrences", i."InMaintenance", i."AcknowledgedAt", i."AcknowledgedBy",
    CASE WHEN i."Type" = 'device-down' THEN (
        SELECT COUNT(DISTINCT c."Id") FROM "BridgeHostEntries" b
        JOIN "Clients" c ON upper(c."MacAddress") = upper(b."MacAddress")
        JOIN "ClientSessions" s ON s."ClientId" = c."Id"
        WHERE b."DeviceId" = i."DeviceId" AND s."DisconnectedAt" BETWEEN i."StartedAt" - interval '5 minutes' AND COALESCE(i."ResolvedAt", now())
    ) ELSE 0 END AS "AffectedClients"
    FROM "Incidents" i LEFT JOIN "Devices" d ON d."Id" = i."DeviceId""#;

/// Warning and critical IDS incidents (severity 2 and 3) in the same shape.
const SECURITY: &str = r#"SELECT i."Id", 'security' AS "Source", 'security' AS "Type", NULL::text AS "Area",
    CASE WHEN i."Severity" >= 3 THEN 'critical' ELSE 'warning' END AS "Severity", i."Title", i."Detail", i."DeviceId",
    d."Name" AS "DeviceName", NULL::bigint AS "ParentId", i."FirstSeenAt" AS "StartedAt", i."ResolvedAt", 1 AS "Occurrences", FALSE AS "InMaintenance",
    i."AcknowledgedAt", i."AcknowledgedBy", 0::bigint AS "AffectedClients"
    FROM "IdsIncidents" i LEFT JOIN "Devices" d ON d."Id" = i."DeviceId" WHERE i."Severity" >= 2"#;

#[derive(Deserialize)]
struct ListQuery {
    /// "open" (default), "resolved" or "all"
    status: Option<String>,
    /// Resolved incidents that ended within this many hours (default 24)
    hours: Option<i64>,
}

async fn list(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ListQuery>) -> ApiResult<Response> {
    let status = q.status.as_deref().unwrap_or("open");
    if !matches!(status, "open" | "resolved" | "all") {
        return Err(ApiError::bad_request_json(json!({ "error": "status must be open, resolved or all" })));
    }
    let since = Utc::now() - Duration::hours(q.hours.unwrap_or(24).clamp(1, 24 * 365));
    let (open, resolved) = (status != "resolved", status != "open");
    let filter = r#"((i."ResolvedAt" IS NULL AND $1) OR (i."ResolvedAt" >= $2 AND $3)) ORDER BY (i."ResolvedAt" IS NULL) DESC"#;
    let mut rows: Vec<IncidentDto> = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE {filter}, i."StartedAt" DESC LIMIT {}"#, MAX_ITEMS + 1)))
        .bind(open)
        .bind(since)
        .bind(resolved)
        .fetch_all(&ctx.db)
        .await?;
    let mut truncated = rows.len() as i64 > MAX_ITEMS;
    rows.truncate(MAX_ITEMS as usize);
    if ctx.modules.get().await.security() {
        let mut ids: Vec<IncidentDto> = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{SECURITY} AND {filter}, i."FirstSeenAt" DESC LIMIT {}"#, MAX_ITEMS + 1)))
            .bind(open)
            .bind(since)
            .bind(resolved)
            .fetch_all(&ctx.db)
            .await?;
        truncated |= ids.len() as i64 > MAX_ITEMS;
        ids.truncate(MAX_ITEMS as usize);
        rows.extend(ids);
    }
    ok(json!({ "items": group(rows), "truncated": truncated }))
}

/// Puts incidents below their cause when it is listed too; open ones first, then newest first.
fn group(rows: Vec<IncidentDto>) -> Vec<IncidentDto> {
    let listed: std::collections::HashSet<i64> = rows.iter().filter(|r| r.source == "operations").map(|r| r.id).collect();
    let (children, mut top): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.parent_id.is_some_and(|p| listed.contains(&p)));
    let mut by_parent: HashMap<i64, Vec<IncidentDto>> = HashMap::new();
    for c in children {
        by_parent.entry(c.parent_id.unwrap_or_default()).or_default().push(c);
    }
    for t in top.iter_mut().filter(|t| t.source == "operations") {
        t.children = by_parent.remove(&t.id).unwrap_or_default();
    }
    top.sort_by_key(|t| (t.resolved_at.is_some(), std::cmp::Reverse(t.started_at)));
    top
}

/// Open incidents nobody acknowledged, without those explained by another open incident.
async fn summary(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let security = ctx.modules.get().await.security();
    let (critical, warning): (i64, i64) = sqlx::query_as(
        r#"SELECT COUNT(*) FILTER (WHERE s = 'critical'), COUNT(*) FILTER (WHERE s = 'warning') FROM (
             SELECT i."Severity" AS s FROM "Incidents" i LEFT JOIN "Incidents" p ON p."Id" = i."ParentId"
               WHERE i."ResolvedAt" IS NULL AND i."AcknowledgedAt" IS NULL AND NOT i."AlertHeld" AND (p."Id" IS NULL OR p."ResolvedAt" IS NOT NULL)
             UNION ALL
             SELECT CASE WHEN "Severity" >= 3 THEN 'critical' ELSE 'warning' END FROM "IdsIncidents"
               WHERE $1 AND "Severity" >= 2 AND "ResolvedAt" IS NULL AND "AcknowledgedAt" IS NULL) x"#,
    )
    .bind(security)
    .fetch_one(&ctx.db)
    .await?;
    ok(json!({ "critical": critical, "warning": warning }))
}

async fn load(ctx: &AppCtx, id: i64) -> ApiResult<IncidentDto> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE i."Id" = $1"#)))
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
        .ok_or(ApiError::NotFound)
}

async fn detail(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>) -> ApiResult<Response> {
    let mut incident = load(&ctx, id).await?;
    incident.children = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE i."ParentId" = $1 ORDER BY i."StartedAt""#))).bind(id).fetch_all(&ctx.db).await?;
    let cause = match incident.parent_id {
        Some(p) => Some(load(&ctx, p).await?),
        None => None,
    };
    let clients: Vec<(i64, String)> = if incident.kind == DEVICE_DOWN {
        sqlx::query_as(
            r#"SELECT DISTINCT c."Id", COALESCE(c."DisplayName", c."Hostname", c."MacAddress") FROM "BridgeHostEntries" b
               JOIN "Clients" c ON upper(c."MacAddress") = upper(b."MacAddress") JOIN "ClientSessions" s ON s."ClientId" = c."Id"
               WHERE b."DeviceId" = $1 AND s."DisconnectedAt" BETWEEN $2 AND $3 ORDER BY 2 LIMIT 100"#,
        )
        .bind(incident.device_id)
        .bind(incident.started_at - Duration::minutes(5))
        .bind(incident.resolved_at.unwrap_or_else(Utc::now))
        .fetch_all(&ctx.db)
        .await?
    } else {
        vec![]
    };
    // A change is only known to have happened between two checks, so the interval has to overlap
    let changes: Vec<ChangeSet> =
        config_changes::between(&ctx, None, incident.started_at - Duration::minutes(CHANGES_BEFORE_MINUTES), incident.started_at).await?;
    ok(json!({
        "incident": incident,
        "cause": cause,
        "affectedClients": clients.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "configChanges": changes,
    }))
}

/// Acknowledges the incident and everything it caused.
async fn acknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let incident = load(&ctx, id).await?;
    sqlx::query(r#"UPDATE "Incidents" SET "AcknowledgedAt"=$2,"AcknowledgedBy"=$3 WHERE ("Id"=$1 OR "ParentId"=$1) AND "AcknowledgedAt" IS NULL"#)
        .bind(id)
        .bind(Utc::now())
        .bind(user.name.as_deref().map(|n| crate::polling::service::truncate(n, 100)))
        .execute(&ctx.db)
        .await?;
    audit(&ctx, &user, "Acknowledge", "Incident", Some(id.to_string()), Some(incident.title)).await?;
    no_content()
}

async fn unacknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let incident = load(&ctx, id).await?;
    sqlx::query(r#"UPDATE "Incidents" SET "AcknowledgedAt"=NULL,"AcknowledgedBy"=NULL WHERE "Id"=$1 OR "ParentId"=$1"#).bind(id).execute(&ctx.db).await?;
    audit(&ctx, &user, "Unacknowledge", "Incident", Some(id.to_string()), Some(incident.title)).await?;
    no_content()
}
