//! /api/v1/reports and /api/v1/export

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::SecondsFormat;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::query::Window;
use crate::api::{Body, Q, audit};
use crate::services::geoip::UNKNOWN_COUNTRY;
use crate::services::{local_auth::field_error, settings};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::{AuditLogEntry, Client, NetworkReport, Ts};
use crate::services::reports::{ReportData, camelize, generate_now};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/reports", get(list))
        .route("/api/v1/reports/latest", get(latest))
        .route("/api/v1/reports/generate", post(generate))
        .route("/api/v1/reports/settings", get(get_settings).put(update_settings))
        .route("/api/v1/reports/{id}", get(get_one).delete(delete_one))
        .route("/api/v1/export/clients/csv", get(clients_csv))
        .route("/api/v1/export/clients/json", get(clients_json))
        .route("/api/v1/export/traffic/csv", get(traffic_csv))
        .route("/api/v1/export/traffic/json", get(traffic_json))
        .route("/api/v1/export/latency/csv", get(latency_csv))
        .route("/api/v1/export/audit/csv", get(audit_csv))
}

async fn device_name(ctx: &AppCtx, id: Option<Uuid>) -> anyhow::Result<Option<String>> {
    let Some(id) = id else { return Ok(None) };
    Ok(sqlx::query_scalar(r#"SELECT "Name" FROM "Devices" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?)
}

fn data_of(r: &NetworkReport) -> ReportData {
    serde_json::from_str(&r.data_json).unwrap_or_default()
}

async fn summary(ctx: &AppCtx, r: &NetworkReport) -> anyhow::Result<serde_json::Value> {
    let d = data_of(r);
    Ok(json!({
        "id": r.id, "deviceId": r.device_id, "deviceName": device_name(ctx, r.device_id).await?,
        "periodStart": r.period_start, "periodEnd": r.period_end, "generatedAt": r.generated_at, "emailed": r.emailed,
        "totalTxBytes": d.total_tx_bytes, "totalRxBytes": d.total_rx_bytes, "uptimePercent": d.uptime_percent, "isManual": r.is_manual,
    }))
}

async fn detail(ctx: &AppCtx, r: &NetworkReport) -> anyhow::Result<serde_json::Value> {
    Ok(json!({
        "id": r.id, "deviceId": r.device_id, "deviceName": device_name(ctx, r.device_id).await?,
        "periodStart": r.period_start, "periodEnd": r.period_end, "generatedAt": r.generated_at, "emailed": r.emailed,
        "data": camelize(serde_json::to_value(data_of(r))?),
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListQ {
    device_id: Option<Uuid>,
    limit: Option<i64>,
}

async fn list(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ListQ>) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, NetworkReport>(
        r#"SELECT * FROM "NetworkReports" WHERE "DeviceId" IS NOT DISTINCT FROM $1 ORDER BY "PeriodEnd" DESC LIMIT $2"#,
    )
    .bind(q.device_id)
    .bind(q.limit.unwrap_or(20).clamp(1, 100))
    .fetch_all(&ctx.db)
    .await?;
    let mut out = vec![];
    for r in &rows {
        out.push(summary(&ctx, r).await?);
    }
    ok(out)
}

async fn get_one(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    match sqlx::query_as::<_, NetworkReport>(r#"SELECT * FROM "NetworkReports" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await? {
        Some(r) => ok(detail(&ctx, &r).await?),
        None => Err(ApiError::NotFound),
    }
}

async fn latest(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ListQ>) -> ApiResult<Response> {
    match sqlx::query_as::<_, NetworkReport>(
        r#"SELECT * FROM "NetworkReports" WHERE "DeviceId" IS NOT DISTINCT FROM $1 ORDER BY "PeriodEnd" DESC LIMIT 1"#,
    )
    .bind(q.device_id)
    .fetch_optional(&ctx.db)
    .await?
    {
        Some(r) => ok(detail(&ctx, &r).await?),
        None => Err(ApiError::NotFound),
    }
}

async fn generate(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let id = generate_now(&ctx).await?;
    match sqlx::query_as::<_, NetworkReport>(r#"SELECT * FROM "NetworkReports" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await? {
        Some(r) => ok(detail(&ctx, &r).await?),
        None => Err(ApiError::NotFound),
    }
}

async fn delete_one(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(r) = sqlx::query_as::<_, NetworkReport>(r#"SELECT * FROM "NetworkReports" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?
    else {
        return Err(ApiError::NotFound);
    };
    let n = if r.device_id.is_none() {
        sqlx::query(r#"DELETE FROM "NetworkReports" WHERE "PeriodStart" = $1 AND "PeriodEnd" = $2"#)
            .bind(r.period_start)
            .bind(r.period_end)
            .execute(&ctx.db)
            .await?
            .rows_affected()
    } else {
        sqlx::query(r#"DELETE FROM "NetworkReports" WHERE "Id" = $1"#).bind(id).execute(&ctx.db).await?.rows_affected()
    };
    audit(
        &ctx,
        &user,
        "Delete",
        "NetworkReport",
        Some(id.to_string()),
        Some(format!(
            "Deleted report {} – {} ({n} incl. per-device)",
            r.period_start.format("%Y-%m-%d %H:%M"),
            r.period_end.format("%Y-%m-%d %H:%M")
        )),
    )
    .await?;
    no_content()
}

async fn settings_dto(ctx: &AppCtx) -> anyhow::Result<serde_json::Value> {
    let s = settings::with_prefix(&ctx.db, "reports.").await?;
    Ok(json!({ "enabled": s.get("reports.enabled").map(String::as_str) == Some("true"), "emailTo": s.get("reports.email.to") }))
}

async fn get_settings(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ok(settings_dto(&ctx).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsUpdate {
    enabled: Option<bool>,
    email_to: Option<String>,
}

async fn update_settings(State(ctx): State<AppCtx>, _a: Admin, Body(d): Body<SettingsUpdate>) -> ApiResult<Response> {
    if d.email_to.as_ref().is_some_and(|t| t.chars().count() > settings::MAX_VALUE || t.chars().any(char::is_control)) {
        return Err(field_error("emailTo", &format!("Enter email addresses on one line, up to {} characters.", settings::MAX_VALUE)));
    }
    if let Some(e) = d.enabled {
        settings::upsert_bool(&ctx.db, "reports.enabled", e).await?;
    }
    if let Some(t) = d.email_to {
        settings::upsert(&ctx.db, "reports.email.to", &t).await?;
    }
    ok(settings_dto(&ctx).await?)
}

// ---------------------------------------------------------------- export

/// A text field. Host names and domains are chosen by devices on the network, so a value a spreadsheet
/// would run as a formula gets a leading apostrophe.
fn csv(v: Option<&str>) -> String {
    let Some(s) = v.filter(|s| !s.is_empty()) else { return String::new() };
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() };
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

/// DateTime.ToString("o") for UTC values: 7 fractional digits and a Z.
fn iso_o(t: Ts) -> String {
    format!("{}0Z", t.to_rfc3339_opts(SecondsFormat::Micros, true).trim_end_matches('Z'))
}

fn dotnet_bool(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

fn file(body: String, name: &str) -> ApiResult<Response> {
    let mut r = body.into_response();
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/csv"));
    r.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename={name}; filename*=UTF-8''{name}")).unwrap(),
    );
    Ok(r)
}

async fn clients_csv(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" ORDER BY "MacAddress""#).fetch_all(&ctx.db).await?;
    let mut s = String::from(
        "MacAddress,IpAddress,Ipv6Address,Hostname,DisplayName,Icon,MacVendor,Source,Interface,IsWired,IsConnected,TxRate,RxRate,TxBytes,RxBytes,FirstSeenAt,LastSeenAt\n",
    );
    for c in rows {
        s.push_str(
            &[
                csv(Some(&c.mac_address)),
                csv(c.ip_address.as_deref()),
                csv(c.ipv6_address.as_deref()),
                csv(c.hostname.as_deref()),
                csv(c.display_name.as_deref()),
                csv(Some(&crate::services::device_types::effective_for_client(&c).0)),
                csv(c.mac_vendor.as_deref()),
                csv(Some(&c.source)),
                csv(c.interface.as_deref()),
                c.is_wired.map(|b| dotnet_bool(b).to_string()).unwrap_or_default(),
                dotnet_bool(c.is_connected).into(),
                c.tx_rate.to_string(),
                c.rx_rate.to_string(),
                c.tx_bytes.to_string(),
                c.rx_bytes.to_string(),
                iso_o(c.first_seen_at),
                iso_o(c.last_seen_at),
            ]
            .join(","),
        );
        s.push('\n');
    }
    file(s, "clients.csv")
}

async fn clients_json(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" ORDER BY "MacAddress""#).fetch_all(&ctx.db).await?;
    ok(rows
        .into_iter()
        .map(|c| {
            json!({
                "macAddress": c.mac_address, "ipAddress": c.ip_address, "ipv6Address": c.ipv6_address, "hostname": c.hostname,
                "displayName": c.display_name, "icon": crate::services::device_types::effective_for_client(&c).0, "macVendor": c.mac_vendor, "source": c.source, "interface": c.interface,
                "isWired": c.is_wired, "isConnected": c.is_connected, "txRate": c.tx_rate, "rxRate": c.rx_rate, "txBytes": c.tx_bytes,
                "rxBytes": c.rx_bytes, "firstSeenAt": c.first_seen_at, "lastSeenAt": c.last_seen_at,
            })
        })
        .collect::<Vec<_>>())
}

#[derive(Deserialize)]
struct DaysQ {
    days: Option<f64>,
}

type TrafficRow = (Ts, String, String, Option<i32>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, i64, i64, Option<bool>);

async fn traffic_rows(ctx: &AppCtx, since: Ts) -> anyhow::Result<Vec<TrafficRow>> {
    let mut rows: Vec<TrafficRow> = sqlx::query_as(
        r#"SELECT "Timestamp","Application","Protocol","Port","SourceIp","DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","TxBytes","RxBytes","IsInbound"
           FROM "TrafficEntries" WHERE "Timestamp" >= $1 ORDER BY "Timestamp" DESC LIMIT 100000"#,
    )
    .bind(since)
    .fetch_all(&ctx.db)
    .await?;
    // Local traffic has no country at all
    for country in rows.iter_mut().filter_map(|r| r.8.as_mut()).filter(|c| *c == UNKNOWN_COUNTRY) {
        *country = "unknown".into();
    }
    Ok(rows)
}

/// Unknown for traffic stored before the direction was.
fn direction(inbound: Option<bool>) -> Option<&'static str> {
    inbound.map(|i| if i { "inbound" } else { "outbound" })
}

async fn traffic_csv(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let rows = traffic_rows(&ctx, w.since).await?;
    let mut s = String::from("Timestamp,Application,Protocol,Port,SourceIp,DestinationIp,DestinationDomain,DestinationAsn,DestinationCountry,TxBytes,RxBytes,Direction\n");
    for (t, app, proto, port, src, dst, dom, asn, cc, tx, rx, inbound) in rows {
        s.push_str(
            &[
                iso_o(t),
                csv(Some(&app)),
                csv(Some(&proto)),
                port.map(|p| p.to_string()).unwrap_or_default(),
                csv(src.as_deref()),
                csv(dst.as_deref()),
                csv(dom.as_deref()),
                csv(asn.as_deref()),
                csv(cc.as_deref()),
                tx.to_string(),
                rx.to_string(),
                direction(inbound).unwrap_or_default().to_string(),
            ]
            .join(","),
        );
        s.push('\n');
    }
    file(s, "traffic.csv")
}

async fn traffic_json(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let rows = traffic_rows(&ctx, w.since).await?;
    ok(rows
        .into_iter()
        .map(|(t, app, proto, port, src, dst, dom, asn, cc, tx, rx, inbound)| {
            json!({
                "timestamp": t, "application": app, "protocol": proto, "port": port, "sourceIp": src, "destinationIp": dst,
                "destinationDomain": dom, "destinationAsn": asn, "destinationCountry": cc, "txBytes": tx, "rxBytes": rx,
                "direction": direction(inbound),
            })
        })
        .collect::<Vec<_>>())
}

async fn latency_csv(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let rows: Vec<(Ts, String, String, Option<f64>, bool)> = sqlx::query_as(
        r#"SELECT l."Timestamp", h."Host", h."Label", l."LatencyMs", l."IsTimeout" FROM "LatencyMeasurements" l
           JOIN "MonitoredHosts" h ON h."Id" = l."MonitoredHostId" WHERE l."Timestamp" >= $1 ORDER BY l."Timestamp" DESC LIMIT 100000"#,
    )
    .bind(w.since)
    .fetch_all(&ctx.db)
    .await?;
    let mut s = String::from("Timestamp,Host,Label,LatencyMs,IsTimeout\n");
    for (t, h, l, ms, to) in rows {
        s.push_str(&format!("{},{},{},{},{}\n", iso_o(t), csv(Some(&h)), csv(Some(&l)), ms.map(|m| m.to_string()).unwrap_or_default(), dotnet_bool(to)));
    }
    file(s, "latency.csv")
}

async fn audit_csv(State(ctx): State<AppCtx>, _a: Admin, Q(q): Q<DaysQ>) -> ApiResult<Response> {
    let rows = sqlx::query_as::<_, AuditLogEntry>(r#"SELECT * FROM "AuditLogEntries" WHERE "Timestamp" >= $1 ORDER BY "Timestamp" DESC LIMIT 10000"#)
        .bind(Window::<24>::last(q.days.unwrap_or(30.0) * 24.0).since)
        .fetch_all(&ctx.db)
        .await?;
    let mut s = String::from("Timestamp,Username,Action,EntityType,EntityId,IpAddress,Details\n");
    for a in rows {
        s.push_str(
            &[
                iso_o(a.timestamp),
                csv(a.username.as_deref()),
                csv(Some(&a.action)),
                csv(Some(&a.entity_type)),
                csv(a.entity_id.as_deref()),
                csv(a.ip_address.as_deref()),
                csv(a.details.as_deref()),
            ]
            .join(","),
        );
        s.push('\n');
    }
    file(s, "audit.csv")
}
