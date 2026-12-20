//! Problems at /api/v1/incidents (the path predates the rename): operational problems (outages, device issues, latency, watchdog, internet) grouped by cause.
//! Security incidents (IDS) have their own API and page (/api/v1/ids/incidents).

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
use crate::services::problems::DEVICE_DOWN;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/incidents", get(list))
        .route("/api/v1/incidents/summary", get(summary))
        .route("/api/v1/incidents/lookup", get(lookup))
        .route("/api/v1/incidents/{id}", get(detail))
        .route("/api/v1/incidents/{id}/acknowledge", post(acknowledge).delete(unacknowledge))
}

const MAX_ITEMS: i64 = 500;
/// Configuration changes this long before a problem are shown with it.
const CHANGES_BEFORE_MINUTES: i64 = 60;
/// A problem recorded this long after an alert's time can still be the one it is about.
const LOOKUP_SLACK_MINUTES: i64 = 5;

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct ProblemDto {
    id: i64,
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
    #[serde(skip)]
    key: String,
    /// The device page tab and the parameter that selects the item there, e.g. "vpn" and "peer=wg1" (device issues only).
    #[sqlx(skip)]
    tab: Option<&'static str>,
    #[sqlx(skip)]
    item_param: Option<String>,
    #[sqlx(skip)]
    children: Vec<ProblemDto>,
}

impl ProblemDto {
    fn with_item_link(mut self) -> Self {
        // Device issue keys are "<device id>:<area>:<item>"
        if let (Some(area), Some(item)) = (self.area.as_deref(), self.key.splitn(3, ':').nth(2)) {
            let (tab, item_param) = crate::services::insights::tab_for(area, item);
            (self.tab, self.item_param) = (Some(tab), item_param);
        }
        self
    }
}

const OPERATIONS: &str = r#"SELECT i."Id", i."Key", i."Type", i."Area", i."Severity", i."Title", i."Detail", i."DeviceId",
    d."Name" AS "DeviceName", i."ParentId", i."StartedAt", i."ResolvedAt", i."Occurrences", i."InMaintenance", i."AcknowledgedAt", i."AcknowledgedBy",
    CASE WHEN i."Type" = 'device-down' THEN (
        SELECT COUNT(DISTINCT c."Id") FROM "BridgeHostEntries" b
        JOIN "Clients" c ON upper(c."MacAddress") = upper(b."MacAddress")
        JOIN "ClientSessions" s ON s."ClientId" = c."Id"
        WHERE b."DeviceId" = i."DeviceId" AND s."DisconnectedAt" BETWEEN i."StartedAt" - interval '5 minutes' AND COALESCE(i."ResolvedAt", now())
    ) ELSE 0 END AS "AffectedClients"
    FROM "Incidents" i LEFT JOIN "Devices" d ON d."Id" = i."DeviceId""#;

#[derive(Deserialize)]
struct ListQuery {
    /// "open" (default), "resolved" or "all"
    status: Option<String>,
    /// Resolved problems that ended within this many hours (default 24)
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
    let mut rows: Vec<ProblemDto> = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE {filter}, i."StartedAt" DESC LIMIT {}"#, MAX_ITEMS + 1)))
        .bind(open)
        .bind(since)
        .bind(resolved)
        .fetch_all(&ctx.db)
        .await?;
    let truncated = rows.len() as i64 > MAX_ITEMS;
    rows.truncate(MAX_ITEMS as usize);
    let rows = rows.into_iter().map(ProblemDto::with_item_link).collect();
    ok(json!({ "items": group(rows), "truncated": truncated }))
}

/// Puts problems below their cause when it is listed too; open ones first, then newest first.
fn group(rows: Vec<ProblemDto>) -> Vec<ProblemDto> {
    let listed: std::collections::HashSet<i64> = rows.iter().map(|r| r.id).collect();
    let (children, mut top): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.parent_id.is_some_and(|p| listed.contains(&p)));
    let mut by_parent: HashMap<i64, Vec<ProblemDto>> = HashMap::new();
    for c in children {
        by_parent.entry(c.parent_id.unwrap_or_default()).or_default().push(c);
    }
    for t in top.iter_mut() {
        t.children = by_parent.remove(&t.id).unwrap_or_default();
    }
    top.sort_by_key(|t| (t.resolved_at.is_some(), std::cmp::Reverse(t.started_at)));
    top
}

/// Open problems nobody acknowledged, without those explained by another open problem.
async fn summary(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let (critical, warning): (i64, i64) = sqlx::query_as(
        r#"SELECT COUNT(*) FILTER (WHERE i."Severity" = 'critical'), COUNT(*) FILTER (WHERE i."Severity" = 'warning')
             FROM "Incidents" i LEFT JOIN "Incidents" p ON p."Id" = i."ParentId"
             WHERE i."ResolvedAt" IS NULL AND i."AcknowledgedAt" IS NULL AND NOT i."AlertHeld" AND (p."Id" IS NULL OR p."ResolvedAt" IS NOT NULL)"#,
    )
    .fetch_one(&ctx.db)
    .await?;
    ok(json!({ "critical": critical, "warning": warning }))
}

async fn load(ctx: &AppCtx, id: i64) -> ApiResult<ProblemDto> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE i."Id" = $1"#)))
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
        .map(ProblemDto::with_item_link)
        .ok_or(ApiError::NotFound)
}

#[derive(Deserialize)]
struct LookupQuery {
    key: String,
    /// Unix time of the alert; without it, the newest problem with the key is returned
    at: Option<i64>,
}

/// The problem an alert is about: the newest with the alert's key that started by the alert's time. An alert can
/// be sent a little before its problem is recorded, hence the slack.
async fn lookup(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<LookupQuery>) -> ApiResult<Response> {
    // Out of range (for chrono or for PostgreSQL, which stops at 4713 BC) is the same as no time
    let before = q.at.filter(|t| *t >= 0).and_then(|t| chrono::DateTime::from_timestamp(t, 0)?.checked_add_signed(Duration::minutes(LOOKUP_SLACK_MINUTES)));
    let (id, resolved): (i64, bool) = sqlx::query_as(
        r#"SELECT "Id", "ResolvedAt" IS NOT NULL FROM "Incidents" WHERE "Key" = $1 AND ($2::timestamptz IS NULL OR "StartedAt" <= $2)
           ORDER BY "StartedAt" DESC LIMIT 1"#,
    )
    .bind(&q.key)
    .bind(before)
    .fetch_optional(&ctx.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    ok(json!({ "id": id, "resolved": resolved }))
}

async fn detail(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>) -> ApiResult<Response> {
    let mut problem = load(&ctx, id).await?;
    let children: Vec<ProblemDto> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{OPERATIONS} WHERE i."ParentId" = $1 ORDER BY i."StartedAt""#))).bind(id).fetch_all(&ctx.db).await?;
    problem.children = children.into_iter().map(ProblemDto::with_item_link).collect();
    let cause = match problem.parent_id {
        Some(p) => Some(load(&ctx, p).await?),
        None => None,
    };
    let clients: Vec<(i64, String)> = if problem.kind == DEVICE_DOWN {
        sqlx::query_as(
            r#"SELECT DISTINCT c."Id", COALESCE(c."DisplayName", c."Hostname", c."MacAddress") FROM "BridgeHostEntries" b
               JOIN "Clients" c ON upper(c."MacAddress") = upper(b."MacAddress") JOIN "ClientSessions" s ON s."ClientId" = c."Id"
               WHERE b."DeviceId" = $1 AND s."DisconnectedAt" BETWEEN $2 AND $3 ORDER BY 2 LIMIT 100"#,
        )
        .bind(problem.device_id)
        .bind(problem.started_at - Duration::minutes(5))
        .bind(problem.resolved_at.unwrap_or_else(Utc::now))
        .fetch_all(&ctx.db)
        .await?
    } else {
        vec![]
    };
    // A change is only known to have happened between two checks, so the interval has to overlap
    let changes: Vec<ChangeSet> =
        config_changes::between(&ctx, None, problem.started_at - Duration::minutes(CHANGES_BEFORE_MINUTES), problem.started_at).await?;
    ok(json!({
        "incident": problem,
        "cause": cause,
        "affectedClients": clients.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "configChanges": changes,
    }))
}

/// Acknowledges the problem and everything it caused.
async fn acknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let problem = load(&ctx, id).await?;
    sqlx::query(r#"UPDATE "Incidents" SET "AcknowledgedAt"=$2,"AcknowledgedBy"=$3 WHERE ("Id"=$1 OR "ParentId"=$1) AND "AcknowledgedAt" IS NULL"#)
        .bind(id)
        .bind(Utc::now())
        .bind(user.name.as_deref().map(|n| crate::polling::service::truncate(n, 100)))
        .execute(&ctx.db)
        .await?;
    audit(&ctx, &user, "Acknowledge", "Problem", Some(id.to_string()), Some(problem.title)).await?;
    no_content()
}

async fn unacknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let problem = load(&ctx, id).await?;
    sqlx::query(r#"UPDATE "Incidents" SET "AcknowledgedAt"=NULL,"AcknowledgedBy"=NULL WHERE "Id"=$1 OR "ParentId"=$1"#).bind(id).execute(&ctx.db).await?;
    audit(&ctx, &user, "Unacknowledge", "Problem", Some(id.to_string()), Some(problem.title)).await?;
    no_content()
}
