//! /api/v1/ids — incidents, summary, live findings, rules, mutes, feeds, settings.

use std::collections::{HashMap, HashSet};

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use chrono::{Duration, SubsecRound, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::query::{Paging, Window};
use crate::api::{Body, Q, audit};
use crate::ids::ADDRESS_LISTS_SETTING;
use crate::services::settings::{self, TokenSource};
use crate::auth::{Admin, Principal, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::ids::models::*;
use crate::ids::threat_intel::{ABUSECH_AUTH_KEY_SETTING, FEEDS, setting_key};
use crate::ids::{IdsService, deserialize_evidence, services};
use crate::models::{IdsIncident, IdsSuppression};
use crate::services::client_directory::ClientDirectorySnapshot;
use crate::services::net::address_range;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/ids/incidents", get(incidents).delete(purge))
        .route("/api/v1/ids/incidents/acknowledge", post(acknowledge_matching).delete(unacknowledge_batch))
        .route("/api/v1/ids/incidents/{id}", get(incident))
        .route("/api/v1/ids/incidents/{id}/acknowledge", post(acknowledge).delete(unacknowledge))
        .route("/api/v1/ids/summary", get(summary))
        .route("/api/v1/ids/live", get(live))
        .route("/api/v1/ids/rules", get(rules))
        .route("/api/v1/ids/rules/status", get(rule_status))
        .route("/api/v1/ids/rules/effective", get(effective))
        .route("/api/v1/ids/rules/reload", post(reload))
        .route("/api/v1/ids/suppressions", get(suppressions).post(create_suppression))
        .route("/api/v1/ids/suppressions/{id}", put(update_suppression).delete(delete_suppression))
        .route("/api/v1/ids/services", get(published_services))
        .route("/api/v1/ids/services/name", put(set_service_name))
        .route("/api/v1/ids/services/public", put(set_public_service))
        .route("/api/v1/ids/services/visitors", get(service_visitors))
        .route("/api/v1/ids/feeds", get(feeds))
        .route("/api/v1/ids/feeds/abusech-key", put(set_auth_key))
        .route("/api/v1/ids/feeds/refresh", post(refresh_feeds))
        .route("/api/v1/ids/feeds/{id}", put(set_feed))
        .route("/api/v1/ids/settings", get(get_settings).put(update_settings))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct FilterQ {
    severity: Option<String>,
    rule: Option<String>,
    client: Option<String>,
    status: Option<String>,
    #[serde(default)]
    unacknowledged: bool,
    search: Option<String>,
    #[serde(default)]
    resolved_only: bool,
}

/// WHERE clause + binds ($1..$8) matching IdsController.Filter.
const FILTER: &str = r#""LastSeenAt" >= $1
    AND ($2::int IS NULL OR "Severity" >= $2)
    AND ($3::text[] IS NULL OR "RuleId" = ANY($3))
    AND ($4::text IS NULL OR "ClientKey" = $4 OR "ClientKey" = upper($4) OR "ClientIp" = $4 OR "ClientMac" = upper($4))
    AND ($5::text IS NULL OR ($5 = 'open' AND "ResolvedAt" IS NULL) OR ($5 = 'resolved' AND "ResolvedAt" IS NOT NULL) OR $5 NOT IN ('open','resolved'))
    AND (NOT $6 OR "AcknowledgedAt" IS NULL)
    AND ($7::text IS NULL OR strpos(lower("Title"), $7) > 0 OR strpos(lower("Detail"), $7) > 0 OR strpos("PeerIp", $7) > 0
         OR strpos("PeerDomain", $7) > 0 OR strpos("ClientIp", $7) > 0)"#;

struct Filter {
    since: chrono::DateTime<Utc>,
    severity: Option<i32>,
    rules: Option<Vec<String>>,
    client: Option<String>,
    status: String,
    unack: bool,
    search: Option<String>,
}

fn filter_of(w: &Window, q: &FilterQ, unack: bool) -> Filter {
    Filter {
        since: w.since,
        severity: q.severity.as_deref().and_then(parse_severity),
        rules: q
            .rule
            .as_ref()
            .filter(|r| !r.trim().is_empty())
            .map(|r| r.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()),
        client: q.client.as_ref().filter(|c| !c.trim().is_empty()).map(|c| c.trim().to_string()),
        status: q.status.clone().unwrap_or_else(|| "all".into()),
        unack,
        search: q.search.as_ref().filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_lowercase()),
    }
}

macro_rules! bind_filter {
    ($q:expr, $f:expr) => {
        $q.bind($f.since).bind($f.severity).bind(&$f.rules).bind(&$f.client).bind(&$f.status).bind($f.unack).bind(&$f.search)
    };
}

fn incident_dto(ctx: &AppCtx, i: &IdsIncident, names: &ClientDirectorySnapshot) -> Value {
    let set = ctx.ext.ids.rules.current();
    let rule = set.find(&i.rule_id);
    let client = names.resolve(i.client_mac.as_deref().or(i.client_key.as_deref()), i.client_ip.as_deref());
    json!({
        "id": i.id, "ruleId": i.rule_id, "ruleTitle": rule.map(|r| r.title.clone()).unwrap_or_else(|| i.rule_id.clone()),
        "source": rule.map(|r| r.source.clone()).unwrap_or_default(), "severity": severity_name(i.severity), "title": i.title, "detail": i.detail,
        "deviceId": i.device_id, "clientKey": i.client_key, "clientIp": i.client_ip, "clientMac": i.client_mac,
        "clientName": client.as_ref().map(|c| c.name.clone()), "clientId": client.as_ref().map(|c| c.id),
        "peerIp": i.peer_ip, "peerDomain": i.peer_domain, "port": i.port, "protocol": i.protocol, "inbound": i.inbound, "servicePublic": ctx.ext.ids.is_public_service(i),
        "firstSeenAt": i.first_seen_at,
        "lastSeenAt": i.last_seen_at, "resolvedAt": i.resolved_at, "isOpen": i.resolved_at.is_none(), "hitCount": i.hit_count,
        "peakMetric": i.peak_metric, "acknowledgedAt": i.acknowledged_at, "acknowledgedBy": i.acknowledged_by,
    })
}

async fn incidents(State(ctx): State<AppCtx>, _v: Viewer, w: Window, p: Paging<50>, Q(q): Q<FilterQ>) -> ApiResult<Response> {
    let f = filter_of(&w, &q, q.unacknowledged);
    let total: i64 =
        bind_filter!(sqlx::query_scalar(sqlx::AssertSqlSafe(format!(r#"SELECT COUNT(*)::bigint FROM "IdsIncidents" WHERE {FILTER}"#))), f).fetch_one(&ctx.db).await?;
    let rows = bind_filter!(
        sqlx::query_as::<_, IdsIncident>(sqlx::AssertSqlSafe(format!(r#"SELECT * FROM "IdsIncidents" WHERE {FILTER} ORDER BY "ResolvedAt" DESC NULLS FIRST, "FirstSeenAt" DESC, "Id" DESC OFFSET $8 LIMIT $9"#))),
        f
    )
    .bind(p.offset())
    .bind(p.size)
    .fetch_all(&ctx.db)
    .await?;
    let names = ctx.clients.get().await;
    ok(p.wrap(rows.iter().map(|r| incident_dto(&ctx, r, &names)).collect(), total))
}

async fn load(ctx: &AppCtx, id: i64) -> anyhow::Result<Option<IdsIncident>> {
    Ok(sqlx::query_as::<_, IdsIncident>(r#"SELECT * FROM "IdsIncidents" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?)
}

async fn incident(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>) -> ApiResult<Response> {
    let Some(r) = load(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let names = ctx.clients.get().await;
    let ev: Vec<Value> = deserialize_evidence(r.evidence_json.as_deref()).iter().map(|e| e.to_api()).collect();
    ok(json!({ "incident": incident_dto(&ctx, &r, &names), "evidence": ev }))
}

fn current_user(p: &Principal) -> Option<String> {
    p.name.clone()
}

async fn acknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let Some(mut r) = load(&ctx, id).await? else { return Err(ApiError::NotFound) };
    if r.acknowledged_at.is_none() {
        r.acknowledged_at = Some(Utc::now());
    }
    if r.acknowledged_by.is_none() {
        r.acknowledged_by = current_user(&user);
    }
    sqlx::query(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = $2, "AcknowledgedBy" = $3 WHERE "Id" = $1"#)
        .bind(id)
        .bind(r.acknowledged_at)
        .bind(&r.acknowledged_by)
        .execute(&ctx.db)
        .await?;
    audit(&ctx, &user, "Acknowledge", "IdsIncident", Some(id.to_string()), Some(r.title.clone())).await?;
    let names = ctx.clients.get().await;
    ok(incident_dto(&ctx, &r, &names))
}

async fn acknowledge_matching(State(ctx): State<AppCtx>, Admin(user): Admin, w: Window, Q(q): Q<FilterQ>) -> ApiResult<Response> {
    let f = filter_of(&w, &q, true);
    // Identifies this batch for undo, so it has to survive the database's microsecond precision
    let at = Utc::now().trunc_subsecs(6);
    let n = bind_filter!(
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = $8, "AcknowledgedBy" = $9 WHERE {FILTER}"#))),
        f
    )
    .bind(at)
    .bind(current_user(&user))
    .execute(&ctx.db)
    .await?
    .rows_affected();
    audit(&ctx, &user, "Acknowledge", "IdsIncident", None, Some(format!("Acknowledged {n} incidents"))).await?;
    ok(json!({ "count": n, "acknowledgedAt": at }))
}

/// Undoes one acknowledgement.
async fn unacknowledge(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>) -> ApiResult<Response> {
    let Some(title) = sqlx::query_scalar::<_, String>(
        r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = NULL, "AcknowledgedBy" = NULL WHERE "Id" = $1 RETURNING "Title""#,
    )
    .bind(id)
    .fetch_optional(&ctx.db)
    .await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Unacknowledge", "IdsIncident", Some(id.to_string()), Some(title)).await?;
    no_content()
}

#[derive(Deserialize)]
struct BatchQ {
    at: chrono::DateTime<Utc>,
}

/// Undoes a bulk acknowledgement: `at` is the `acknowledgedAt` it returned, which only its incidents carry.
async fn unacknowledge_batch(State(ctx): State<AppCtx>, Admin(user): Admin, Q(q): Q<BatchQ>) -> ApiResult<Response> {
    let n = sqlx::query(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = NULL, "AcknowledgedBy" = NULL WHERE "AcknowledgedAt" = $1"#)
        .bind(q.at)
        .execute(&ctx.db)
        .await?
        .rows_affected();
    audit(&ctx, &user, "Unacknowledge", "IdsIncident", None, Some(format!("Unacknowledged {n} incidents"))).await?;
    ok(n)
}

async fn purge(State(ctx): State<AppCtx>, Admin(user): Admin, Q(q): Q<FilterQ>) -> ApiResult<Response> {
    let n = ctx.ext.ids.purge(&ctx, q.resolved_only).await?;
    audit(&ctx, &user, "Purge", "IdsIncident", None, Some(format!("Purged {n} {}security incidents", if q.resolved_only { "resolved " } else { "" }))).await?;
    ok(n)
}

async fn summary(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let hours = w.hours;
    let now = Utc::now();
    let since = w.since;
    // What still needs a look: an acknowledged incident can stay open for hours, but someone has seen it
    let open: Vec<(i32, i64)> = sqlx::query_as(
        r#"SELECT "Severity", COUNT(*)::bigint FROM "IdsIncidents" WHERE "ResolvedAt" IS NULL AND "AcknowledgedAt" IS NULL GROUP BY "Severity""#,
    )
    .fetch_all(&ctx.db)
    .await?;
    let (count, unack): (i64, i64) = sqlx::query_as(
        r#"SELECT COUNT(*)::bigint, COUNT(*) FILTER (WHERE "AcknowledgedAt" IS NULL AND "Severity" >= 2)::bigint FROM "IdsIncidents" WHERE "LastSeenAt" >= $1"#,
    )
    .bind(since)
    .fetch_one(&ctx.db)
    .await?;
    let rules: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT "RuleId", COUNT(*)::bigint FROM "IdsIncidents" WHERE "LastSeenAt" >= $1 GROUP BY "RuleId" ORDER BY COUNT(*) DESC LIMIT 10"#,
    )
    .bind(since)
    .fetch_all(&ctx.db)
    .await?;
    let clients: Vec<(String, Option<String>, i64)> = sqlx::query_as(
        r#"SELECT "ClientKey", MAX("ClientIp"), COUNT(*)::bigint FROM "IdsIncidents" WHERE "LastSeenAt" >= $1 AND "ClientKey" IS NOT NULL
           GROUP BY "ClientKey" ORDER BY COUNT(*) DESC LIMIT 10"#,
    )
    .bind(since)
    .fetch_all(&ctx.db)
    .await?;
    let starts: Vec<(chrono::DateTime<Utc>, i32)> =
        sqlx::query_as(r#"SELECT "FirstSeenAt","Severity" FROM "IdsIncidents" WHERE "LastSeenAt" >= $1 AND "FirstSeenAt" >= $1"#)
            .bind(since)
            .fetch_all(&ctx.db)
            .await?;
    let bucket = if hours <= 48.0 { 3600 } else if hours <= 24.0 * 14.0 { 6 * 3600 } else { 86400 };
    let floor = |t: chrono::DateTime<Utc>| t.timestamp() - t.timestamp().rem_euclid(bucket);
    let mut buckets: HashMap<i64, (i64, i64, i64)> = HashMap::new();
    for (t, s) in starts {
        let b = buckets.entry(floor(t)).or_default();
        match s {
            3 => b.2 += 1,
            2 => b.1 += 1,
            _ => b.0 += 1,
        }
    }
    let mut timeline = vec![];
    let mut t = floor(since);
    while t <= now.timestamp() {
        let b = buckets.get(&t).copied().unwrap_or_default();
        timeline.push(json!({ "time": chrono::DateTime::from_timestamp(t, 0), "info": b.0, "warning": b.1, "critical": b.2 }));
        t += bucket;
    }
    let set = ctx.ext.ids.rules.current();
    let sum = |s: i32| open.iter().filter(|o| o.0 == s).map(|o| o.1).sum::<i64>();
    ok(json!({
        "openCritical": sum(3), "openWarning": sum(2), "openInfo": sum(1), "unacknowledged": unack, "inRange": count,
        "byRule": rules.iter().map(|(k, c)| json!({ "key": k, "label": set.find(k).map(|r| r.title.clone()).unwrap_or_else(|| k.clone()), "count": c })).collect::<Vec<_>>(),
        "byClient": clients.iter().map(|(k, ip, c)| json!({
            "key": k, "label": IdsService::client_name(&ctx, Some(k), ip.as_deref()).or(ip.clone()).unwrap_or_else(|| k.clone()), "count": c
        })).collect::<Vec<_>>(),
        "timeline": timeline,
    }))
}

fn severity_rank(s: &str) -> i32 {
    match s {
        "critical" => 3,
        "warning" => 2,
        _ => 1,
    }
}

async fn live(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let set = ctx.ext.ids.rules.current();
    let mut out: Vec<Value> = ctx
        .ext
        .ids
        .live_findings()
        .into_iter()
        .map(|l| {
            let f = l.finding;
            json!({
                "key": f.key, "ruleId": f.rule_id, "ruleTitle": set.find(&f.rule_id).map(|r| r.title.clone()).unwrap_or_else(|| f.rule_id.clone()),
                "why": f.why, "severity": severity_name(f.severity), "title": f.title, "detail": f.detail, "clientKey": f.client_key,
                "clientIp": f.client_ip, "clientName": IdsService::client_name(&ctx, f.client_mac.as_deref(), f.client_ip.as_deref()),
                "peerIp": f.peer_ip, "peerDomain": f.peer_domain, "port": f.port, "flowIds": f.flow_ids, "incidentId": l.incident_id, "persisted": f.persist,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        severity_rank(b["severity"].as_str().unwrap_or(""))
            .cmp(&severity_rank(a["severity"].as_str().unwrap_or("")))
            .then(a["title"].as_str().unwrap_or("").cmp(b["title"].as_str().unwrap_or("")))
    });
    ok(out)
}

async fn active_suppressions(ctx: &AppCtx) -> anyhow::Result<Vec<IdsSuppression>> {
    Ok(sqlx::query_as::<_, IdsSuppression>(r#"SELECT * FROM "IdsSuppressions" WHERE "Enabled" AND ("ExpiresAt" IS NULL OR "ExpiresAt" > $1)"#)
        .bind(Utc::now())
        .fetch_all(&ctx.db)
        .await?)
}

async fn rules(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let muted: HashSet<String> = active_suppressions(&ctx).await?.into_iter().filter(is_rule_only).flat_map(|s| s.rule_ids).collect();
    let customized = ctx.ext.ids.rules.status().customized_rules;
    let set = ctx.ext.ids.rules.current();
    ok(set
        .rules
        .iter()
        .map(|r| {
            json!({ "id": r.id, "title": r.title, "source": r.source, "defaultSeverity": severity_name(r.severity), "description": r.description,
                    "muted": muted.contains(&r.id), "enabled": r.enabled, "customized": customized.contains(&r.id) })
        })
        .collect::<Vec<_>>())
}

fn status_dto(s: crate::ids::rules::RuleFileStatus) -> Value {
    json!({ "path": s.path, "exists": s.exists, "loadedAt": s.loaded_at, "fileModifiedAt": s.file_modified_at, "error": s.error, "customizedRules": s.customized_rules })
}

async fn rule_status(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(status_dto(ctx.ext.ids.rules.status()))
}

async fn effective(State(ctx): State<AppCtx>, _v: Viewer) -> Response {
    let mut r = ctx.ext.ids.rules.effective_json().into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r
}

async fn reload(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ok(status_dto(ctx.ext.ids.rules.reload()))
}

fn suppression_dto(s: &IdsSuppression) -> Value {
    json!({
        "id": s.id, "name": s.name, "enabled": s.enabled, "ruleIds": s.rule_ids, "clients": s.clients, "peer": s.peer, "ports": s.ports,
        "sourcePorts": s.source_ports, "protocol": s.protocol, "direction": s.direction, "maxSeverity": s.max_severity.map(severity_name),
        "reason": s.reason, "createdBy": s.created_by, "createdAt": s.created_at, "expiresAt": s.expires_at,
    })
}

async fn suppressions(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, IdsSuppression>(r#"SELECT * FROM "IdsSuppressions" ORDER BY "CreatedAt" DESC"#).fetch_all(&ctx.db).await?;
    ok(rows.iter().map(suppression_dto).collect::<Vec<_>>())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDto {
    name: Option<String>,
    #[serde(default = "yes")]
    enabled: bool,
    rule_ids: Option<Vec<String>>,
    clients: Option<Vec<String>>,
    peer: Option<String>,
    ports: Option<String>,
    source_ports: Option<String>,
    protocol: Option<String>,
    direction: Option<String>,
    max_severity: Option<String>,
    reason: Option<String>,
    duration_hours: Option<i64>,
    #[serde(default)]
    keep_expiry: bool,
    #[serde(default = "yes")]
    acknowledge_open: bool,
}

fn yes() -> bool {
    true
}

fn blank(s: &Option<String>) -> Option<String> {
    s.as_ref().filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_string())
}

pub(super) fn is_mac(s: &str) -> bool {
    s.len() == 17 && s.split(':').count() == 6 && s.split(':').all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A mute from a settings backup, checked like one from the form. Rules this server doesn't know stay listed: they match
/// nothing here, while a mute without them could match everything.
pub(super) fn checked_mute(mut s: IdsSuppression) -> Result<IdsSuppression, String> {
    let d = SaveDto {
        name: s.name.take(),
        enabled: s.enabled,
        rule_ids: Some(std::mem::take(&mut s.rule_ids)),
        clients: Some(std::mem::take(&mut s.clients)),
        peer: s.peer.take(),
        ports: s.ports.take(),
        source_ports: s.source_ports.take(),
        protocol: s.protocol.take(),
        direction: s.direction.take(),
        max_severity: s.max_severity.map(|m| m.to_string()),
        reason: s.reason.take(),
        duration_hours: None,
        keep_expiry: true,
        acknowledge_open: false,
    };
    apply(&mut s, &d, Utc::now())?;
    s.created_by = s.created_by.map(|n| n.chars().take(100).collect());
    Ok(s)
}

fn check_rules_known(ctx: &AppCtx, s: &IdsSuppression) -> Result<(), String> {
    let set = ctx.ext.ids.rules.current();
    match s.rule_ids.iter().find(|r| set.find(r).is_none()) {
        Some(u) => Err(format!("Unknown rule '{u}'")),
        None => Ok(()),
    }
}

/// Per mute, of rules and of clients.
pub(super) const MAX_MUTE_ENTRIES: usize = 100;

/// Trimmed, without blanks and repeats. Stops at the limit: looking for repeats takes longer with every entry.
fn distinct_entries(values: Option<&Vec<String>>, same: fn(&str, &str) -> bool) -> Result<Vec<String>, String> {
    let mut distinct: Vec<String> = vec![];
    for v in values.into_iter().flatten().map(|v| v.trim()).filter(|v| !v.is_empty()) {
        if distinct.iter().any(|d| same(d, v)) {
            continue;
        }
        if distinct.len() == MAX_MUTE_ENTRIES {
            return Err(format!("At most {MAX_MUTE_ENTRIES} rules and {MAX_MUTE_ENTRIES} clients"));
        }
        distinct.push(v.to_string());
    }
    Ok(distinct)
}

fn apply(s: &mut IdsSuppression, d: &SaveDto, now: chrono::DateTime<Utc>) -> Result<(), String> {
    let rule_ids = distinct_entries(d.rule_ids.as_ref(), |a, b| a == b)?;
    let clients: Vec<String> = distinct_entries(d.clients.as_ref(), str::eq_ignore_ascii_case)?.into_iter().map(|c| if is_mac(&c) { c.to_uppercase() } else { c }).collect();
    let peer = blank(&d.peer).map(|p| p.to_lowercase());
    let name = blank(&d.name);
    let reason = blank(&d.reason);
    if peer.as_ref().is_some_and(|p| p.chars().count() > 255)
        || name.as_ref().is_some_and(|n| n.chars().count() > 100)
        || reason.as_ref().is_some_and(|r| r.chars().count() > 500)
    {
        return Err("Value too long".into());
    }
    if let Some(c) = clients.iter().find(|c| !is_mac(c) && address_range(c).is_none()) {
        let c: String = c.chars().take(100).collect();
        return Err(format!("Client addresses: '{c}' is not an address, a network like 10.0.0.0/24 or a range like 10.0.0.5-10.0.0.9"));
    }
    let ports = normalize_ports(d.ports.as_deref()).map_err(|e| format!("Destination port: {e}"))?;
    let sports = normalize_ports(d.source_ports.as_deref()).map_err(|e| format!("Source port: {e}"))?;
    if ports.as_ref().is_some_and(|p| p.len() > 200) || sports.as_ref().is_some_and(|p| p.len() > 200) {
        return Err("Port list too long".into());
    }
    let mut protocol = blank(&d.protocol).map(|p| p.to_uppercase());
    if protocol.as_deref() == Some("ANY") {
        protocol = None;
    }
    if let Some(p) = &protocol
        && !MUTE_PROTOCOLS.contains(&p.as_str())
    {
        return Err(format!("Protocol must be one of {}", MUTE_PROTOCOLS.join(", ")));
    }
    let mut direction = blank(&d.direction).map(|p| p.to_lowercase());
    if matches!(direction.as_deref(), Some("any") | Some("both")) {
        direction = None;
    }
    if !matches!(direction.as_deref(), None | Some("inbound") | Some("outbound")) {
        return Err("Direction must be inbound or outbound".into());
    }
    let mut max_sev = None;
    if let Some(t) = blank(&d.max_severity).filter(|t| !t.eq_ignore_ascii_case("any")) {
        match parse_severity(&t) {
            Some(v) => max_sev = Some(v),
            None => return Err("Severity must be info, warning or critical".into()),
        }
    }
    if !d.keep_expiry && d.duration_hours.is_some_and(|h| h <= 0 || h > 24 * 3650) {
        return Err("Duration out of range".into());
    }
    s.name = name;
    s.enabled = d.enabled;
    s.rule_ids = rule_ids;
    s.clients = clients;
    s.peer = peer;
    s.ports = ports;
    s.source_ports = sports;
    s.protocol = protocol;
    s.direction = direction;
    s.max_severity = max_sev;
    s.reason = reason;
    if !d.keep_expiry {
        s.expires_at = d.duration_hours.map(|h| now + Duration::hours(h));
    }
    if has_criteria(s) { Ok(()) } else { Err("A mute needs at least a rule, client, peer, port, protocol, direction or severity".into()) }
}

pub(super) fn describe(s: &IdsSuppression) -> String {
    let mut parts: Vec<String> = vec![];
    if let Some(n) = &s.name {
        parts.push(format!("\"{n}\""));
    }
    if !s.enabled {
        parts.push("disabled".into());
    }
    if !s.rule_ids.is_empty() {
        parts.push(format!("rules {}", s.rule_ids.join("/")));
    }
    if !s.clients.is_empty() {
        parts.push(format!("clients {}", s.clients.join("/")));
    }
    if let Some(p) = &s.peer {
        parts.push(format!("peer {p}"));
    }
    if let Some(p) = &s.ports {
        parts.push(format!("port {p}"));
    }
    if let Some(p) = &s.source_ports {
        parts.push(format!("source port {p}"));
    }
    if let Some(p) = &s.protocol {
        parts.push(format!("protocol {p}"));
    }
    if let Some(d) = &s.direction {
        parts.push(d.clone());
    }
    if let Some(m) = s.max_severity {
        parts.push(format!("up to {}", severity_name(m)));
    }
    parts.join(", ")
}

async fn acknowledge_matching_mute(ctx: &AppCtx, s: &IdsSuppression, user: Option<String>, now: chrono::DateTime<Utc>) -> anyhow::Result<()> {
    let mute = IdsMute::compile(s.clone());
    let open = sqlx::query_as::<_, IdsIncident>(r#"SELECT * FROM "IdsIncidents" WHERE "ResolvedAt" IS NULL AND "AcknowledgedAt" IS NULL"#).fetch_all(&ctx.db).await?;
    let ids: Vec<i64> = open.iter().filter(|i| mute.matches(&MuteTarget::of_incident(i), now)).map(|i| i.id).collect();
    if !ids.is_empty() {
        sqlx::query(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = $2, "AcknowledgedBy" = $3 WHERE "Id" = ANY($1)"#)
            .bind(&ids)
            .bind(now)
            .bind(user)
            .execute(&ctx.db)
            .await?;
    }
    Ok(())
}

/// Adds a mute, or replaces the one with its id.
pub(super) async fn save_suppression<'e, E: sqlx::PgExecutor<'e>>(db: E, s: &IdsSuppression) -> anyhow::Result<()> {
    sqlx::query(
        r#"INSERT INTO "IdsSuppressions" ("Id","Name","Enabled","RuleIds","Clients","Peer","Ports","SourcePorts","Protocol","Direction","MaxSeverity","Reason","CreatedBy","CreatedAt","ExpiresAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
           ON CONFLICT ("Id") DO UPDATE SET "Name"=EXCLUDED."Name","Enabled"=EXCLUDED."Enabled","RuleIds"=EXCLUDED."RuleIds","Clients"=EXCLUDED."Clients",
             "Peer"=EXCLUDED."Peer","Ports"=EXCLUDED."Ports","SourcePorts"=EXCLUDED."SourcePorts","Protocol"=EXCLUDED."Protocol","Direction"=EXCLUDED."Direction",
             "MaxSeverity"=EXCLUDED."MaxSeverity","Reason"=EXCLUDED."Reason","CreatedBy"=EXCLUDED."CreatedBy","CreatedAt"=EXCLUDED."CreatedAt","ExpiresAt"=EXCLUDED."ExpiresAt""#,
    )
        .bind(s.id)
        .bind(&s.name)
        .bind(s.enabled)
        .bind(&s.rule_ids)
        .bind(&s.clients)
        .bind(&s.peer)
        .bind(&s.ports)
        .bind(&s.source_ports)
        .bind(&s.protocol)
        .bind(&s.direction)
        .bind(s.max_severity)
        .bind(&s.reason)
        .bind(&s.created_by)
        .bind(s.created_at)
        .bind(s.expires_at)
        .execute(db)
        .await?;
    Ok(())
}

async fn create_suppression(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    let now = Utc::now();
    let mut s = IdsSuppression {
        id: Uuid::new_v4(),
        name: None,
        enabled: true,
        rule_ids: vec![],
        clients: vec![],
        peer: None,
        ports: None,
        source_ports: None,
        protocol: None,
        direction: None,
        max_severity: None,
        reason: None,
        created_by: current_user(&user),
        created_at: now,
        expires_at: None,
    };
    apply(&mut s, &d, now).and_then(|()| check_rules_known(&ctx, &s)).map_err(ApiError::problem)?;
    save_suppression(&ctx.db, &s).await?;
    if d.acknowledge_open {
        acknowledge_matching_mute(&ctx, &s, current_user(&user), now).await?;
    }
    audit(&ctx, &user, "Create", "IdsSuppression", Some(s.id.to_string()), Some(describe(&s))).await?;
    ctx.ext.ids.reload_suppressions(&ctx).await?;
    created(suppression_dto(&s))
}

async fn update_suppression(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    // Locked, so saving can't bring back a mute someone deletes meanwhile
    let mut tx = ctx.db.begin().await?;
    let Some(mut s) = sqlx::query_as::<_, IdsSuppression>(r#"SELECT * FROM "IdsSuppressions" WHERE "Id" = $1 FOR UPDATE"#).bind(id).fetch_optional(&mut *tx).await?
    else {
        return Err(ApiError::NotFound);
    };
    let now = Utc::now();
    apply(&mut s, &d, now).and_then(|()| check_rules_known(&ctx, &s)).map_err(ApiError::problem)?;
    save_suppression(&mut *tx, &s).await?;
    tx.commit().await?;
    if d.acknowledge_open {
        acknowledge_matching_mute(&ctx, &s, current_user(&user), now).await?;
    }
    audit(&ctx, &user, "Update", "IdsSuppression", Some(id.to_string()), Some(describe(&s))).await?;
    ctx.ext.ids.reload_suppressions(&ctx).await?;
    ok(suppression_dto(&s))
}

async fn delete_suppression(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(s) = sqlx::query_as::<_, IdsSuppression>(r#"DELETE FROM "IdsSuppressions" WHERE "Id" = $1 RETURNING *"#).bind(id).fetch_optional(&ctx.db).await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Delete", "IdsSuppression", Some(id.to_string()), Some(describe(&s))).await?;
    ctx.ext.ids.reload_suppressions(&ctx).await?;
    no_content()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServiceQ {
    client: String,
    protocol: String,
    port: i32,
}

impl ServiceQ {
    fn key(&self) -> Result<services::ServiceKey, ApiError> {
        services::parse_key(&self.client, &self.protocol, self.port)
            .ok_or_else(|| ApiError::problem("Name a service by the client's IP address, TCP or UDP, and a port from 1 to 65535"))
    }
}

async fn published_services(State(ctx): State<AppCtx>, _: Viewer, w: Window) -> ApiResult<Response> {
    ok(services::list(&ctx, w.since, w.until).await?)
}

async fn service_visitors(State(ctx): State<AppCtx>, _: Viewer, w: Window, Q(q): Q<ServiceQ>) -> ApiResult<Response> {
    ok(services::visitors(&ctx, &q.key()?, w.since, w.until).await?)
}

#[derive(Deserialize)]
struct ServiceNameDto {
    client: String,
    port: i32,
    name: String,
}

pub(super) fn checked_service_name(name: &str) -> Result<&str, ApiError> {
    let name = name.trim();
    if name.chars().count() > 100 || name.chars().any(char::is_control) {
        let message = "Enter a name of up to 100 characters.";
        return Err(ApiError::bad_request_json(json!({ "field": "name", "message": message, "error": message })));
    }
    Ok(name)
}

async fn set_service_name(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ServiceNameDto>) -> ApiResult<Response> {
    let key = services::parse_address(&d.client, d.port)
        .ok_or_else(|| ApiError::problem("Name a service by the client's IP address and a port from 1 to 65535"))?;
    let name = checked_service_name(&d.name)?;
    let changed = services::set_name(&ctx, &user, &key, name).await?;
    ok(json!({ "changed": changed }))
}

#[derive(Deserialize)]
struct PublicDto {
    #[serde(flatten)]
    service: ServiceQ,
    public: bool,
}

async fn set_public_service(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<PublicDto>) -> ApiResult<Response> {
    let changed = services::set_public(&ctx, &user, &d.service.key()?, d.public).await?;
    ok(json!({ "changed": changed }))
}

fn feed_dtos(ctx: &AppCtx) -> Vec<Value> {
    let has = ctx.ext.ids.intel.has_auth_key();
    let source = TokenSource::of(ctx.config.abusech_auth_key.as_deref(), has);
    ctx.ext
        .ids
        .intel
        .status()
        .into_iter()
        .map(|s| {
            json!({
                "id": s.feed.id, "name": s.feed.name, "description": s.feed.description,
                "kind": match s.feed.kind { crate::ids::threat_intel::Kind::Ip => "Ip", crate::ids::threat_intel::Kind::Domain => "Domain" },
                "severity": severity_name(s.feed.severity), "infoUrl": s.feed.info_url, "enabled": s.enabled, "entries": s.entries,
                "updatedAt": s.updated_at, "error": s.error, "requiresAuthKey": s.feed.requires_auth_key(), "hasAuthKey": has, "authKeySource": source,
            })
        })
        .collect()
}

async fn feeds(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(feed_dtos(&ctx))
}

#[derive(Deserialize)]
struct EnabledQ {
    #[serde(default)]
    enabled: bool,
}

async fn set_feed(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<String>, Q(q): Q<EnabledQ>) -> ApiResult<Response> {
    if !FEEDS.iter().any(|f| f.id == id) {
        return Err(ApiError::NotFound);
    }
    settings::upsert_bool(&ctx.db, &setting_key(&id), q.enabled).await?;
    audit(&ctx, &user, "Update", "ThreatIntelFeed", Some(id.clone()), Some(if q.enabled { "Enabled" } else { "Disabled" }.into())).await?;
    ctx.ext.ids.intel.set_enabled(&id, q.enabled);
    ctx.ext.ids.intel.request_refresh(false);
    ok(feed_dtos(&ctx))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthKeyDto {
    auth_key: Option<String>,
}

async fn set_auth_key(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<AuthKeyDto>) -> ApiResult<Response> {
    if ctx.config.abusech_auth_key.is_some() {
        let message = "The abuse.ch Auth-Key is set in the server environment (ABUSECH_AUTH_KEY). Change or remove it there.";
        return Err(ApiError::Conflict(json!({ "error": message })));
    }
    let v = d.auth_key.map(|k| k.trim().to_string()).unwrap_or_default();
    if !v.is_empty() && !settings::is_valid_token(&v) {
        return Err(ApiError::bad_request_json(json!({ "error": "An abuse.ch Auth-Key consists of letters and digits only" })));
    }
    settings::save_token(&ctx.db, &ctx.creds, ABUSECH_AUTH_KEY_SETTING, &v).await?;
    audit(&ctx, &user, "Update", "ThreatIntelFeed", Some("abuse.ch".into()), Some(if v.is_empty() { "Auth-Key removed" } else { "Auth-Key set" }.into())).await?;
    ctx.ext.ids.intel.set_auth_key(&v);
    ctx.ext.ids.intel.request_refresh(true);
    ok(feed_dtos(&ctx))
}

async fn refresh_feeds(State(ctx): State<AppCtx>, _a: Admin) -> Response {
    ctx.ext.ids.intel.request_refresh(true);
    StatusCode::ACCEPTED.into_response()
}

async fn get_settings(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let patterns = match settings::get_list(&ctx.db, ADDRESS_LISTS_SETTING).await? {
        Some(p) => p,
        None => ctx.ext.ids.rules.current().params(rule_ids::ADDRESS_LIST).strings("patterns").to_vec(),
    };
    ok(json!({ "addressListPatterns": patterns }))
}

pub(super) const MAX_ADDRESS_LISTS: usize = 500;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsDto {
    #[serde(default)]
    address_list_patterns: Vec<String>,
}

async fn update_settings(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<SettingsDto>) -> ApiResult<Response> {
    let mut patterns: Vec<String> = vec![];
    for p in d.address_list_patterns.iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty() && !p.contains(',')) {
        if !patterns.contains(&p) {
            patterns.push(p);
        }
    }
    let value = patterns.join(",");
    if value.chars().count() > MAX_ADDRESS_LISTS {
        return Err(ApiError::problem("Too many address-list patterns"));
    }
    settings::upsert(&ctx.db, ADDRESS_LISTS_SETTING, &value).await?;
    audit(&ctx, &user, "Update", "IdsSettings", None, Some(format!("Address lists: {value}"))).await?;
    let shown = if patterns.is_empty() { ctx.ext.ids.rules.current().params(rule_ids::ADDRESS_LIST).strings("patterns").to_vec() } else { patterns };
    ok(json!({ "addressListPatterns": shown }))
}
