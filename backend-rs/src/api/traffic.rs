//! /api/v1/traffic

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::LazyLock;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::Q;
use crate::api::query::Window;
use crate::api::dto::TrafficDestinationDto;
use crate::auth::Viewer;
use crate::error::{ApiError, ApiResult, ok};
use crate::models::{Client, Ts};
use crate::services::classifier;
use crate::services::geoip::UNKNOWN_COUNTRY;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/traffic/classify", get(classify))
        .route("/api/v1/traffic/applications", get(by_application))
        .route("/api/v1/traffic/search", get(search))
        .route("/api/v1/traffic/applications/destinations/{*app}", get(destinations_by_app))
        .route("/api/v1/traffic/applications/clients/{*app}", get(clients_by_app))
        .route("/api/v1/traffic/clients/{id}/applications", get(client_applications))
        .route("/api/v1/traffic/clients/{id}/timeseries", get(client_timeseries))
        .route("/api/v1/traffic/clients/{id}/activity", get(client_activity))
        .route("/api/v1/traffic/geo", get(geo))
        .route("/api/v1/traffic/geo/active", get(geo_active))
        .route("/api/v1/traffic/geo/{cc}", get(geo_country))
        .route("/api/v1/traffic/timeseries", get(timeline))
        .route("/api/v1/traffic/timeseries/talkers", get(talkers))
}

/// Math.Round(x, 1) (banker's rounding)
fn round1(x: f64) -> f64 {
    (x * 10.0).round_ties_even() / 10.0
}

fn pct(part: i64, total: i64) -> f64 {
    if total > 0 { round1(part as f64 / total as f64 * 100.0) } else { 0.0 }
}

pub fn merge_protocol_strings<'a>(protocols: impl IntoIterator<Item = Option<&'a str>>) -> String {
    let mut v: Vec<String> = protocols.into_iter().flatten().filter(|p| !p.is_empty()).map(|p| p.to_lowercase()).collect();
    v.sort();
    v.dedup();
    if v.is_empty() { "unknown".into() } else { v.join("/") }
}

// ---------------------------------------------------------------- classify

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClassifyQ {
    protocol: Option<String>,
    port: Option<i32>,
    src_port: Option<i32>,
    ip: Option<String>,
    hostname: Option<String>,
    cname_target: Option<String>,
    as_name: Option<String>,
    as_domain: Option<String>,
    #[serde(default)]
    hostname_from_reverse_dns: bool,
}

async fn classify(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ClassifyQ>) -> ApiResult<Response> {
    let protocol = q.protocol.unwrap_or_else(|| "TCP".into());
    if let Some(ip) = &q.ip
        && ip.parse::<std::net::IpAddr>().is_err()
    {
        return Err(ApiError::bad_request_json(json!({ "title": "Invalid IP address", "detail": ip })));
    }
    let (mut as_name, mut as_domain, mut hostname) = (q.as_name, q.as_domain, q.hostname);
    let mut from_ptr = q.hostname_from_reverse_dns;
    if let Some(ip) = &q.ip {
        if as_name.is_none() || as_domain.is_none() {
            let g = ctx.geo.lookup(ip);
            if as_name.is_none() {
                as_name = g.as_ref().and_then(|g| g.as_name.clone());
            }
            if as_domain.is_none() {
                as_domain = g.as_ref().and_then(|g| g.as_domain.clone());
            }
        }
        if hostname.is_none()
            && q.cname_target.as_deref().is_none_or(|t| t.trim().is_empty())
            && let Ok(addr) = ip.parse::<std::net::IpAddr>()
            && let Ok(Ok(names)) = tokio::time::timeout(std::time::Duration::from_secs(2), ctx.ext.resolver.reverse_lookup(addr)).await
            && let Some(n) = crate::services::net::first_ptr(&names)
        {
            hostname = Some(n.to_utf8().trim_end_matches('.').to_string());
            from_ptr = true;
        }
    }
    let cname_target = q.cname_target.filter(|t| !t.trim().is_empty());
    let (r, matched_name) = classifier::global().explain_named(
        &protocol,
        q.port,
        as_name.as_deref(),
        as_domain.as_deref(),
        hostname.as_deref(),
        cname_target.as_deref(),
        15,
        from_ptr,
        q.src_port,
    );
    ok(json!({
        "app": r.app,
        "source": r.source,
        "protocol": protocol.to_uppercase(),
        "port": q.port,
        "srcPort": q.src_port,
        "ip": q.ip,
        "hostname": hostname,
        "cnameTarget": cname_target,
        "matchedName": matched_name,
        "asName": as_name,
        "asDomain": as_domain,
        "candidates": r.candidates,
    }))
}

// ---------------------------------------------------------------- applications

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppQ {
    device_id: Option<Uuid>,
    #[serde(default)]
    external_only: bool,
}

#[derive(sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct CombinedRow {
    row_type: String,
    application: String,
    domain: Option<String>,
    ip: Option<String>,
    asn: Option<String>,
    port: Option<i32>,
    protocol: Option<String>,
    tx_bytes: i64,
    rx_bytes: i64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PortBreakdown {
    port: i32,
    tx_bytes: i64,
    rx_bytes: i64,
    total_bytes: i64,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TrafficByApplicationDto {
    application: String,
    tx_bytes: i64,
    rx_bytes: i64,
    total_bytes: i64,
    percentage: f64,
    top_destinations: Option<Vec<TrafficDestinationDto>>,
    port_breakdown: Option<Vec<PortBreakdown>>,
}

fn dest(domain: Option<String>, ip: Option<String>, asn: Option<String>, port: Option<i32>, protocol: String, tx: i64, rx: i64) -> TrafficDestinationDto {
    TrafficDestinationDto { domain, ip, asn, port, protocol: Some(protocol), tx_bytes: tx, rx_bytes: rx, total_bytes: tx + rx, country_code: None, is_inbound: None }
}

/// SQL for the rows of `grouped` (totals `tx` and `rx` per destination, and maybe more columns) that belong to
/// the `take` largest destinations of each `per` group, and as many visitors (`"Inbound"`). A published service can
/// have millions of those: too many to load and rank here.
fn top_destination_rows(grouped: &str, per: &str, destination: &str, take: usize) -> String {
    let per = if per.is_empty() { r#""Inbound""#.to_string() } else { format!(r#"{per}, "Inbound""#) };
    format!(
        r#"SELECT * FROM (
             SELECT *, DENSE_RANK() OVER (PARTITION BY {per} ORDER BY "DestinationTotal" DESC, {destination}) AS "Rank" FROM (
               SELECT *, SUM(tx + rx) OVER (PARTITION BY {per}, {destination}) AS "DestinationTotal" FROM ({grouped}) g
             ) t
           ) r WHERE "Rank" <= {take}"#
    )
}

/// The columns that make up one destination in the lists.
const DESTINATION: &str = r#""DestinationDomain", "DestinationIp", "DestinationAsn", "Port""#;

/// [`DESTINATION`] for lists that show the country. Connections the poller added up have neither name nor address:
/// those of each country are a destination of their own, as in [`merge_dests_with_country`].
static DESTINATION_WITH_COUNTRY: LazyLock<String> = LazyLock::new(|| {
    format!(
        r#"{DESTINATION}, (CASE WHEN "DestinationDomain" IS NULL AND "DestinationIp" IS NULL THEN NULLIF("DestinationCountry", '{UNKNOWN_COUNTRY}') END)"#
    )
});

/// What the client's lists call the applications beyond the largest.
const OTHER_APPLICATIONS: &str = "Other applications";
/// A port scan leaves one application per port, so only this many of a client are listed by name.
const CLIENT_APPLICATIONS_LISTED: usize = 50;

/// Groups rows by `key` in first-seen order.
fn group_dests<T, K: Eq + Hash + Clone>(rows: &[T], key: impl Fn(&T) -> K) -> Vec<(K, Vec<&T>)> {
    let mut out: Vec<(K, Vec<&T>)> = vec![];
    let mut idx: HashMap<K, usize> = HashMap::new();
    for r in rows {
        let i = *idx.entry(key(r)).or_insert_with_key(|k| {
            out.push((k.clone(), vec![]));
            out.len() - 1
        });
        out[i].1.push(r);
    }
    out
}

fn sort_take(mut v: Vec<TrafficDestinationDto>, n: usize) -> Vec<TrafficDestinationDto> {
    v.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
    v.truncate(n);
    v
}

/// The `n` largest destinations and the `n` largest visitors.
fn sort_take_each(mut v: Vec<TrafficDestinationDto>, n: usize) -> Vec<TrafficDestinationDto> {
    v.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
    let mut taken = [0; 2];
    v.retain(|d| {
        let taken = &mut taken[usize::from(d.is_inbound == Some(true))];
        *taken += 1;
        *taken <= n
    });
    v
}

/// CTE `traffic`: traffic to every destination from `$1`, with the raw table's columns. Whole hours come from
/// the "TrafficDestinations1Hour" rollup, raw rows cover the partial first hour and everything from the start
/// of the previous hour, which the rollup's policy may not have reached yet. Totals match the raw table;
/// deleting a device deletes its raw rows but not its buckets, so those are left out here.
/// Filters on these columns in the outer query reach every branch (the CTE is used once, so inlined).
const DESTINATION_TRAFFIC: &str = r#"traffic AS (
                SELECT "DeviceId", "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "DestinationCountry", "Port", "Protocol", "TxBytes", "RxBytes"
                FROM "TrafficDestinations1Hour"
                WHERE "Bucket" >= time_bucket(INTERVAL '1 hour', $1 + INTERVAL '1 hour' - INTERVAL '1 microsecond')
                  AND "Bucket" < time_bucket(INTERVAL '1 hour', now() - INTERVAL '1 hour')
                  AND "DeviceId" IN (SELECT "Id" FROM "Devices")
                UNION ALL
                SELECT "DeviceId", "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "DestinationCountry", "Port", "Protocol", "TxBytes", "RxBytes"
                FROM "TrafficEntries"
                WHERE NOT "IsRouterOriginated" AND "Timestamp" >= $1
                  AND "Timestamp" < LEAST(time_bucket(INTERVAL '1 hour', $1 + INTERVAL '1 hour' - INTERVAL '1 microsecond'),
                                          time_bucket(INTERVAL '1 hour', now() - INTERVAL '1 hour'))
                UNION ALL
                SELECT "DeviceId", "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "DestinationCountry", "Port", "Protocol", "TxBytes", "RxBytes"
                FROM "TrafficEntries"
                WHERE NOT "IsRouterOriginated" AND "Timestamp" >= GREATEST($1, time_bucket(INTERVAL '1 hour', now() - INTERVAL '1 hour'))
            )"#;

async fn by_application(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<AppQ>) -> ApiResult<Response> {
    let since = w.since;
    let mut tx = crate::db::begin_without_jit(&ctx.db).await?;
    let rows = sqlx::query_as::<_, CombinedRow>(sqlx::AssertSqlSafe(format!(
        r#"WITH {DESTINATION_TRAFFIC},
            agg AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM traffic
                WHERE ($2::uuid IS NULL OR "DeviceId" = $2)
                  AND ($3 = false OR "DestinationCountry" IS NOT NULL)
                GROUP BY "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol"
            ),
            app_totals AS (
                SELECT "Application", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM agg GROUP BY "Application"
            ),
            dest_totals AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM agg GROUP BY "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port"
            ),
            ranked AS (
                SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port",
                       ROW_NUMBER() OVER (PARTITION BY "Application" ORDER BY "TxBytes" + "RxBytes" DESC) AS "Rank"
                FROM dest_totals
            )
            SELECT 'app' AS "RowType", "Application", CAST(NULL AS text) AS "Domain", CAST(NULL AS text) AS "Ip",
                   CAST(NULL AS text) AS "Asn", CAST(NULL AS int) AS "Port", CAST(NULL AS text) AS "Protocol",
                   "TxBytes"::bigint AS "TxBytes", "RxBytes"::bigint AS "RxBytes"
            FROM app_totals
            UNION ALL
            SELECT 'dest', a."Application", a."DestinationDomain", a."DestinationIp", a."DestinationAsn", a."Port", a."Protocol",
                   a."TxBytes"::bigint, a."RxBytes"::bigint
            FROM agg a
            JOIN ranked r
              ON a."Application" = r."Application"
             AND (a."DestinationDomain" = r."DestinationDomain" OR (a."DestinationDomain" IS NULL AND r."DestinationDomain" IS NULL))
             AND (a."DestinationIp" = r."DestinationIp" OR (a."DestinationIp" IS NULL AND r."DestinationIp" IS NULL))
             AND (a."DestinationAsn" = r."DestinationAsn" OR (a."DestinationAsn" IS NULL AND r."DestinationAsn" IS NULL))
             AND (a."Port" = r."Port" OR (a."Port" IS NULL AND r."Port" IS NULL))
            WHERE r."Rank" <= 5"#
    )))
    .bind(since)
    .bind(q.device_id)
    .bind(q.external_only)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut grouped: Vec<&CombinedRow> = rows.iter().filter(|r| r.row_type == "app").collect();
    grouped.sort_by_key(|a| std::cmp::Reverse(a.tx_bytes + a.rx_bytes));
    let total_tx: i64 = grouped.iter().map(|g| g.tx_bytes).sum();
    let total_rx: i64 = grouped.iter().map(|g| g.rx_bytes).sum();
    let grand = total_tx + total_rx;

    // dest rows per app, then merged per (domain, ip, asn, port)
    let dest_rows: Vec<&CombinedRow> = rows.iter().filter(|r| r.row_type == "dest").collect();
    let mut by_app: Vec<(String, Vec<&CombinedRow>)> = vec![];
    let mut app_idx: HashMap<&str, usize> = HashMap::new();
    for d in &dest_rows {
        match app_idx.get(d.application.as_str()) {
            Some(&i) => by_app[i].1.push(d),
            None => {
                app_idx.insert(&d.application, by_app.len());
                by_app.push((d.application.clone(), vec![d]));
            }
        }
    }
    let mut dest_by_app: HashMap<String, Vec<TrafficDestinationDto>> = HashMap::new();
    for (app, list) in by_app {
        let groups = group_dests(&list, |d| (d.domain.clone(), d.ip.clone(), d.asn.clone(), d.port));
        let v = groups
            .into_iter()
            .map(|((domain, ip, asn, port), g)| {
                let tx: i64 = g.iter().map(|x| x.tx_bytes).sum();
                let rx: i64 = g.iter().map(|x| x.rx_bytes).sum();
                dest(domain, ip, asn, port, merge_protocol_strings(g.iter().map(|x| x.protocol.as_deref())), tx, rx)
            })
            .collect();
        dest_by_app.insert(app, sort_take(v, 5));
    }

    let apps: Vec<TrafficByApplicationDto> = grouped
        .iter()
        .map(|g| TrafficByApplicationDto {
            application: g.application.clone(),
            tx_bytes: g.tx_bytes,
            rx_bytes: g.rx_bytes,
            total_bytes: g.tx_bytes + g.rx_bytes,
            percentage: 0.0,
            top_destinations: dest_by_app.get(&g.application).cloned(),
            port_breakdown: None,
        })
        .collect();
    let mut merged = merge_unclassified(apps, &dest_by_app);
    for a in merged.iter_mut() {
        a.percentage = pct(a.total_bytes, grand);
    }
    merged.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
    ok(json!({ "totalTxBytes": total_tx, "totalRxBytes": total_rx, "applications": merged }))
}

fn merge_unclassified(apps: Vec<TrafficByApplicationDto>, dest_by_app: &HashMap<String, Vec<TrafficDestinationDto>>) -> Vec<TrafficByApplicationDto> {
    let mut result = vec![];
    let mut tcp: Vec<(i32, TrafficByApplicationDto)> = vec![];
    let mut udp: Vec<(i32, TrafficByApplicationDto)> = vec![];
    let mut ex_tcp = None;
    let mut ex_udp = None;
    for a in apps {
        if let Some(p) = a.application.strip_prefix("TCP/").and_then(|p| p.parse::<i32>().ok()) {
            tcp.push((p, a));
        } else if let Some(p) = a.application.strip_prefix("UDP/").and_then(|p| p.parse::<i32>().ok()) {
            udp.push((p, a));
        } else if a.application == "TCP" {
            ex_tcp = Some(a);
        } else if a.application == "UDP" {
            ex_udp = Some(a);
        } else {
            result.push(a);
        }
    }
    for (name, ports, existing) in [("TCP", tcp, ex_tcp), ("UDP", udp, ex_udp)] {
        if ports.is_empty() && existing.is_none() {
            continue;
        }
        let tx = ports.iter().map(|p| p.1.tx_bytes).sum::<i64>() + existing.as_ref().map(|e| e.tx_bytes).unwrap_or(0);
        let rx = ports.iter().map(|p| p.1.rx_bytes).sum::<i64>() + existing.as_ref().map(|e| e.rx_bytes).unwrap_or(0);
        let mut sorted: Vec<&(i32, TrafficByApplicationDto)> = ports.iter().collect();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.1.total_bytes));
        let breakdown: Vec<PortBreakdown> = sorted
            .iter()
            .map(|(p, a)| PortBreakdown { port: *p, tx_bytes: a.tx_bytes, rx_bytes: a.rx_bytes, total_bytes: a.total_bytes })
            .collect();
        let all: Vec<TrafficDestinationDto> = ports
            .iter()
            .flat_map(|p| dest_by_app.get(&p.1.application).cloned().unwrap_or_default())
            .chain(dest_by_app.get(name).cloned().unwrap_or_default())
            .collect();
        let groups = group_dests(&all, |d| (d.domain.clone(), d.ip.clone(), d.asn.clone()));
        let dests: Vec<TrafficDestinationDto> = groups
            .into_iter()
            .map(|((domain, ip, asn), g)| {
                let tx: i64 = g.iter().map(|x| x.tx_bytes).sum();
                let rx: i64 = g.iter().map(|x| x.rx_bytes).sum();
                let total: i64 = g.iter().map(|x| x.total_bytes).sum();
                let mut d = dest(domain, ip, asn, g[0].port, merge_protocol_strings(g.iter().map(|x| x.protocol.as_deref())), tx, rx);
                d.total_bytes = total;
                d
            })
            .collect();
        result.push(TrafficByApplicationDto {
            application: name.into(),
            tx_bytes: tx,
            rx_bytes: rx,
            total_bytes: tx + rx,
            percentage: 0.0,
            top_destinations: Some(sort_take(dests, 5)),
            port_breakdown: Some(breakdown),
        });
    }
    result
}

// ---------------------------------------------------------------- search

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchQ {
    q: Option<String>,
    #[serde(default)]
    external_only: bool,
}

/// Rows whose application, destination or client address contains `$2` (a `LIKE` pattern).
const SEARCH_FILTER: &str = r#""Timestamp" >= $1 AND NOT "IsRouterOriginated" AND (
    lower("Application") LIKE $2 OR lower("DestinationDomain") LIKE $2 OR lower("DestinationIp") LIKE $2 OR
    lower("DestinationAsn") LIKE $2 OR lower("SourceIp") LIKE $2)
    AND ($3 = false OR "DestinationCountry" IS NOT NULL)"#;

/// `LIKE` pattern for values that contain `term`, taken literally.
fn contains_pattern(term: &str) -> String {
    format!("%{}%", term.replace('\\', r"\\").replace('%', r"\%").replace('_', r"\_"))
}

/// Totals of the search's rows per application (`kind` 3), per client (1) or per destination (2).
#[derive(sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct SearchRow {
    kind: i32,
    application: String,
    source_ip: Option<String>,
    destination_domain: Option<String>,
    destination_ip: Option<String>,
    destination_asn: Option<String>,
    port: Option<i32>,
    protocol: Option<String>,
    destination_country: Option<String>,
    inbound: Option<bool>,
    #[sqlx(rename = "tx")]
    tx: i64,
    #[sqlx(rename = "rx")]
    rx: i64,
}

async fn search(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<SearchQ>) -> ApiResult<Response> {
    let Some(term) = q.q else { return Err(ApiError::required("q")) };
    let Some(term) = Some(term).filter(|s| !s.trim().is_empty() && s.chars().count() >= 2) else {
        return ok(json!({ "applications": [] }));
    };
    let term = term.trim().to_lowercase();
    // Before the transaction: it may need a connection itself, and waiting for one while holding one can
    // stall the whole pool
    let dir = ctx.clients.get().await;
    let mut tx = ctx.db.begin().await?;
    // TimescaleDB ignores how few rows the search leaves of a compressed chunk. Expecting millions, the planner
    // compiles the query and reads everything in one process, to save passing the rows on from parallel workers.
    sqlx::raw_sql("SET LOCAL jit = off; SET LOCAL parallel_tuple_cost = 0.01").execute(&mut *tx).await?;
    // Application and client totals have no destination: each counts as the one of its kind, so all are kept
    let top_rows = top_destination_rows(
        r#"SELECT GROUPING("SourceIp", "Protocol") AS "Kind", "Application", "SourceIp",
                  "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry", "Inbound",
                  SUM("TxBytes")::bigint AS tx, SUM("RxBytes")::bigint AS rx
           FROM hits WHERE "Application" IN (SELECT "Application" FROM top)
           GROUP BY GROUPING SETS (
               ("Application"),
               ("Application", "SourceIp"),
               ("Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry", "Inbound")
           )"#,
        r#""Kind", "Application""#,
        &DESTINATION_WITH_COUNTRY,
        5,
    );
    let rows: Vec<SearchRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH hits AS MATERIALIZED (
                SELECT "Application", "SourceIp", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry",
                       "IsInbound" IS TRUE AS "Inbound", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM "TrafficEntries" WHERE {SEARCH_FILTER}
                GROUP BY "Application", "SourceIp", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry", "Inbound"
            ),
            top AS (SELECT "Application" FROM hits GROUP BY "Application" ORDER BY SUM("TxBytes" + "RxBytes") DESC, "Application" LIMIT 20)
            {top_rows}"#
    )))
    .bind(w.since)
    .bind(contains_pattern(&term))
    .bind(q.external_only)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let name_of = |ip: &str| dir.find_ip(Some(ip)).filter(|c| c.has_name).map(|c| c.name.clone());
    let mut by_app: Vec<(String, i64, i64)> = vec![];
    let mut clients_by_app: HashMap<String, Vec<(String, i64, i64)>> = HashMap::new();
    let mut dests_by_app: HashMap<String, Vec<DestRow>> = HashMap::new();
    for r in rows {
        match (r.kind, r.source_ip) {
            (3, _) => by_app.push((r.application, r.tx, r.rx)),
            (1, Some(ip)) => clients_by_app.entry(r.application).or_default().push((ip, r.tx, r.rx)),
            (1, None) => {}
            _ => dests_by_app.entry(r.application).or_default().push(DestRow {
                domain: r.destination_domain,
                ip: r.destination_ip,
                asn: r.destination_asn,
                port: r.port,
                protocol: r.protocol,
                country: r.destination_country,
                inbound: r.inbound == Some(true),
                tx: r.tx,
                rx: r.rx,
            }),
        }
    }
    by_app.sort_by_key(|a| std::cmp::Reverse(a.1 + a.2));
    let grand: i64 = by_app.iter().map(|a| a.1 + a.2).sum();
    let results: Vec<serde_json::Value> = by_app
        .iter()
        .map(|(app, tx, rx)| {
            let mut cl = clients_by_app.get(app).cloned().unwrap_or_default();
            cl.sort_by_key(|a| std::cmp::Reverse(a.1 + a.2));
            cl.truncate(10);
            let clients: Vec<_> =
                cl.iter().map(|(ip, tx, rx)| json!({ "sourceIp": ip, "hostname": name_of(ip), "txBytes": tx, "rxBytes": rx })).collect();
            json!({
                "application": app,
                "txBytes": tx,
                "rxBytes": rx,
                "totalBytes": tx + rx,
                "percentage": pct(tx + rx, grand),
                "destinations": merge_dests_with_country(dests_by_app.get(app).map(Vec::as_slice).unwrap_or(&[]), 5),
                "clients": clients,
            })
        })
        .collect();
    ok(json!({ "applications": results }))
}

struct DestRow {
    domain: Option<String>,
    ip: Option<String>,
    asn: Option<String>,
    port: Option<i32>,
    protocol: Option<String>,
    country: Option<String>,
    inbound: bool,
    tx: i64,
    rx: i64,
}

fn merge_dests_with_country(rows: &[DestRow], take: usize) -> Vec<TrafficDestinationDto> {
    let known_country = |d: &DestRow| d.country.clone().filter(|c| c != UNKNOWN_COUNTRY);
    let groups = group_dests(rows, |d| {
        let summed = d.domain.is_none() && d.ip.is_none();
        (d.domain.clone(), d.ip.clone(), d.asn.clone(), d.port, d.inbound, known_country(d).filter(|_| summed))
    });
    let v = groups
        .into_iter()
        .map(|((domain, ip, asn, port, inbound, _), g)| {
            let tx: i64 = g.iter().map(|x| x.tx).sum();
            let rx: i64 = g.iter().map(|x| x.rx).sum();
            let mut countries: Vec<(String, i64)> = vec![];
            for x in g.iter() {
                let Some(c) = known_country(x) else { continue };
                match countries.iter_mut().find(|(k, _)| *k == c) {
                    Some((_, t)) => *t += x.tx + x.rx,
                    None => countries.push((c, x.tx + x.rx)),
                }
            }
            countries.sort_by_key(|a| std::cmp::Reverse(a.1));
            let mut d = dest(domain, ip, asn, port, merge_protocol_strings(g.iter().map(|x| x.protocol.as_deref())), tx, rx);
            d.country_code = countries.first().map(|c| c.0.clone());
            d.is_inbound = Some(inbound);
            d
        })
        .collect();
    sort_take_each(v, take)
}

fn merged_app_filter(app: &str) -> (&'static str, String) {
    if app == "TCP" || app == "UDP" {
        (r#"("Application" = $2 OR "Application" LIKE $2 || '/%')"#, app.to_string())
    } else {
        (r#""Application" = $2"#, app.to_string())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HoursExtQ {
    #[serde(default)]
    external_only: bool,
}

async fn destinations_by_app(State(ctx): State<AppCtx>, _v: Viewer, Path(app): Path<String>, w: Window, Q(q): Q<HoursExtQ>) -> ApiResult<Response> {
    let since = w.since;
    const LISTED: usize = 50;
    let (filter, bind) = merged_app_filter(&app);
    let grouped = format!(
        r#"SELECT "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry", "IsInbound" IS TRUE AS "Inbound",
              COALESCE(SUM("TxBytes"),0)::bigint AS tx, COALESCE(SUM("RxBytes"),0)::bigint AS rx FROM "TrafficEntries"
           WHERE "Timestamp" >= $1 AND NOT "IsRouterOriginated" AND {filter} AND ($3 = false OR "DestinationCountry" IS NOT NULL)
           GROUP BY "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "DestinationCountry", "Inbound""#
    );
    let rows: Vec<(Option<String>, Option<String>, Option<String>, Option<i32>, String, Option<String>, bool, i64, i64)> =
        sqlx::query_as(sqlx::AssertSqlSafe(top_destination_rows(&grouped, "", &DESTINATION_WITH_COUNTRY, LISTED)))
    .bind(since)
    .bind(bind)
    .bind(q.external_only)
    .fetch_all(&ctx.db)
    .await?;
    let rows: Vec<DestRow> = rows
        .into_iter()
        .map(|(domain, ip, asn, port, protocol, country, inbound, tx, rx)| DestRow { domain, ip, asn, port, protocol: Some(protocol), country, inbound, tx, rx })
        .collect();
    ok(merge_dests_with_country(&rows, LISTED))
}

async fn clients_by_app(State(ctx): State<AppCtx>, _v: Viewer, Path(app): Path<String>, w: Window, Q(q): Q<HoursExtQ>) -> ApiResult<Response> {
    let since = w.since;
    let (filter, bind) = merged_app_filter(&app);
    let rows: Vec<(String, Option<String>, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT COALESCE("SourceMac", "SourceIp") AS k, (array_agg("SourceIp" ORDER BY "Timestamp" DESC, "Id" DESC))[1],
              COALESCE(SUM("TxBytes"),0)::bigint AS tx, COALESCE(SUM("RxBytes"),0)::bigint AS rx FROM "TrafficEntries"
           WHERE "Timestamp" >= $1 AND NOT "IsRouterOriginated" AND ("SourceMac" IS NOT NULL OR "SourceIp" IS NOT NULL)
             AND {filter} AND ($3 = false OR "DestinationCountry" IS NOT NULL)
           GROUP BY COALESCE("SourceMac", "SourceIp") ORDER BY 3 + 4 DESC"#
    )))
    .bind(since)
    .bind(bind)
    .bind(q.external_only)
    .fetch_all(&ctx.db)
    .await?;
    let dir = ctx.clients.get().await;
    let mut sorted = rows;
    sorted.sort_by_key(|a| std::cmp::Reverse(a.2 + a.3));
    ok(sorted
        .into_iter()
        .map(|(k, ip, tx, rx)| {
            let name = dir.resolve(Some(&k), ip.as_deref()).filter(|c| c.has_name).map(|c| c.name.clone());
            json!({ "sourceIp": ip.unwrap_or(k), "hostname": name, "txBytes": tx, "rxBytes": rx })
        })
        .collect::<Vec<_>>())
}

// ---------------------------------------------------------------- per client

fn client_ips(c: &Client) -> Vec<String> {
    let mut v = vec![];
    if let Some(ip) = &c.ip_address {
        v.push(ip.clone());
    }
    if let Some(v6) = c.ipv6_address.as_ref().filter(|s| !s.is_empty()) {
        v.extend(v6.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string));
    }
    v
}

const CLIENT_MATCH: &str = r#"("SourceMac" = $2 OR ("SourceMac" IS NULL AND "SourceIp" IS NOT NULL AND "SourceIp" = ANY($3)))"#;

async fn load_client(ctx: &AppCtx, id: i64) -> anyhow::Result<Option<Client>> {
    Ok(sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientAppsQ {
    #[serde(default)]
    external_only: bool,
}

async fn client_applications(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>, w: Window, Q(q): Q<ClientAppsQ>) -> ApiResult<Response> {
    let Some(client) = load_client(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let since = w.since;
    let mac = client.mac_address.to_uppercase();
    let ips = client_ips(&client);
    let base = format!(
        r#""Timestamp" >= $1 AND ($4::timestamptz IS NULL OR "Timestamp" < $4) AND {CLIENT_MATCH} AND ($5 = false OR "DestinationCountry" IS NOT NULL)"#
    );
    // The row without a name is the rest
    let grouped: Vec<(Option<String>, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT CASE WHEN "Rank" <= {CLIENT_APPLICATIONS_LISTED} THEN "Application" END AS app, SUM(tx)::bigint, SUM(rx)::bigint FROM (
               SELECT *, ROW_NUMBER() OVER (ORDER BY tx + rx DESC, "Application") AS "Rank" FROM (
                   SELECT "Application", COALESCE(SUM("TxBytes"),0) AS tx, COALESCE(SUM("RxBytes"),0) AS rx FROM "TrafficEntries" WHERE {base}
                   GROUP BY "Application"
               ) a
           ) r GROUP BY app ORDER BY MIN("Rank")"#
    )))
    .bind(since)
    .bind(&mac)
    .bind(&ips)
    .bind(w.until)
    .bind(q.external_only)
    .fetch_all(&ctx.db)
    .await?;
    let total_tx: i64 = grouped.iter().map(|g| g.1).sum();
    let total_rx: i64 = grouped.iter().map(|g| g.2).sum();
    let grand = total_tx + total_rx;
    let app_names: Vec<String> = grouped.iter().filter_map(|g| g.0.clone()).collect();
    // The largest of each application, and the client's largest of all
    let by_app = top_destination_rows(r#"SELECT * FROM grouped WHERE "Application" = ANY($6)"#, r#""Application""#, DESTINATION, 5);
    let overall = top_destination_rows("SELECT * FROM grouped", "", r#""DestinationDomain", "DestinationIp""#, 15);
    type ClientDest = (String, Option<String>, Option<String>, Option<String>, Option<i32>, String, i64, i64, bool, bool);
    let dq: Vec<ClientDest> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH grouped AS MATERIALIZED (
              SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "IsInbound" IS TRUE AS "Inbound",
                  COALESCE(SUM("TxBytes"),0)::bigint AS tx, COALESCE(SUM("RxBytes"),0)::bigint AS rx FROM "TrafficEntries"
              WHERE {base}
              GROUP BY "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", "Inbound"
           ), ranked AS (SELECT *, false AS overall FROM ({by_app}) a UNION ALL SELECT *, true FROM ({overall}) o)
           SELECT "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "Port", "Protocol", tx, rx, "Inbound", overall FROM ranked"#
    )))
    .bind(since)
    .bind(&mac)
    .bind(&ips)
    .bind(w.until)
    .bind(q.external_only)
    .bind(&app_names)
    .fetch_all(&ctx.db)
    .await?;
    let mut dest_by_app: HashMap<String, Vec<DestRow>> = HashMap::new();
    let (overall, by_app): (Vec<ClientDest>, Vec<ClientDest>) = dq.into_iter().partition(|d| d.9);
    for (app, domain, ip, asn, port, protocol, tx, rx, inbound, _) in &by_app {
        dest_by_app.entry(app.clone()).or_default().push(DestRow {
            domain: domain.clone(),
            ip: ip.clone(),
            asn: asn.clone(),
            port: *port,
            protocol: Some(protocol.clone()),
            country: None,
            inbound: *inbound,
            tx: *tx,
            rx: *rx,
        });
    }
    let apps: Vec<serde_json::Value> = grouped
        .iter()
        .map(|(app, tx, rx)| {
            let dests = app.as_ref().and_then(|a| dest_by_app.get(a)).map(|d| {
                let mut v = merge_dests_with_country(d, 5);
                for x in v.iter_mut() {
                    x.country_code = None;
                }
                v
            });
            let app = app.as_deref().unwrap_or(OTHER_APPLICATIONS);
            json!({ "application": app, "txBytes": tx, "rxBytes": rx, "totalBytes": tx + rx, "percentage": pct(tx + rx, grand), "topDestinations": dests })
        })
        .collect();
    let groups = group_dests(&overall, |d| (d.1.clone(), d.2.clone(), d.8));
    let top: Vec<TrafficDestinationDto> = groups
        .into_iter()
        .map(|((domain, ip, inbound), g)| {
            let tx: i64 = g.iter().map(|x| x.6).sum();
            let rx: i64 = g.iter().map(|x| x.7).sum();
            let mut d = dest(domain, ip, g.first().and_then(|x| x.3.clone()), None, merge_protocol_strings(g.iter().map(|x| Some(x.5.as_str()))), tx, rx);
            d.is_inbound = Some(inbound);
            d
        })
        .collect();
    ok(json!({ "totalTxBytes": total_tx, "totalRxBytes": total_rx, "applications": apps, "topDestinations": sort_take_each(top, 15) }))
}

async fn client_timeseries(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>, w: Window<1>) -> ApiResult<Response> {
    let Some(client) = load_client(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let since = w.since;
    let bucket: i64 = match w.hours {
        h if h <= 0.25 => 5,
        h if h <= 1.0 => 10,
        h if h <= 6.0 => 60,
        h if h <= 24.0 => 300,
        _ => 900,
    };
    let buckets: Vec<(i64, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT floor(EXTRACT(EPOCH FROM "Timestamp"))::bigint / $4 * $4, SUM("TxBytes")::bigint, SUM("RxBytes")::bigint
           FROM "TrafficEntries" WHERE "Timestamp" >= $1 AND {CLIENT_MATCH} GROUP BY 1 ORDER BY 1"#
    )))
    .bind(since)
    .bind(client.mac_address.to_uppercase())
    .bind(client_ips(&client))
    .bind(bucket)
    .fetch_all(&ctx.db)
    .await?;
    ok(buckets
        .into_iter()
        .map(|(b, tx, rx)| {
            json!({ "timestamp": DateTime::from_timestamp(b, 0).unwrap(), "txBytesPerSec": tx / bucket, "rxBytesPerSec": rx / bucket })
        })
        .collect::<Vec<_>>())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActivityQ {
    /// Validated rather than clamped: this endpoint rejects out-of-range values.
    hours: Option<f64>,
    slots: Option<i64>,
    #[serde(default)]
    external_only: bool,
}

async fn client_activity(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>, Q(q): Q<ActivityQ>) -> ApiResult<Response> {
    let slots = q.slots.unwrap_or(60);
    let hours = q.hours.unwrap_or(24.0);
    if !(hours > 0.0 && hours <= 24.0 * 31.0) {
        return Err(ApiError::problem("'hours' must be between 0 and 744"));
    }
    if !(1..=500).contains(&slots) {
        return Err(ApiError::problem("'slots' must be between 1 and 500"));
    }
    let Some(client) = load_client(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let slot_ms = (hours * 3_600_000.0 / slots as f64).round_ties_even().max(1.0) as i64;
    let now_ms = Utc::now().timestamp_millis();
    let first = now_ms / slot_ms * slot_ms - (slots - 1) * slot_ms;
    let since = DateTime::from_timestamp_millis(first).unwrap();
    let rows: Vec<(i64, String, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH by_slot AS MATERIALIZED (
              SELECT (floor(EXTRACT(EPOCH FROM "Timestamp") * 1000)::bigint - $5) / $6 * $6 + $5 AS slot, "Application",
                  COALESCE(SUM("TxBytes"),0) AS tx, COALESCE(SUM("RxBytes"),0) AS rx FROM "TrafficEntries"
              WHERE "Timestamp" >= $1 AND {CLIENT_MATCH} AND ($4 = false OR "DestinationCountry" IS NOT NULL)
              GROUP BY 1, 2
           ), top AS (
              SELECT "Application" FROM by_slot GROUP BY "Application" ORDER BY SUM(tx + rx) DESC, "Application" LIMIT {CLIENT_APPLICATIONS_LISTED}
           )
           SELECT slot, COALESCE(top."Application", '{OTHER_APPLICATIONS}') AS app, SUM(tx)::bigint, SUM(rx)::bigint
           FROM by_slot LEFT JOIN top USING ("Application") GROUP BY slot, app ORDER BY slot"#
    )))
    .bind(since)
    .bind(client.mac_address.to_uppercase())
    .bind(client_ips(&client))
    .bind(q.external_only)
    .bind(first)
    .bind(slot_ms)
    .fetch_all(&ctx.db)
    .await?;
    let mut by_slot: Vec<(i64, Vec<(String, i64, i64)>)> = vec![];
    for (slot, app, tx, rx) in rows {
        match by_slot.last_mut().filter(|(s, _)| *s == slot) {
            Some((_, apps)) => apps.push((app, tx, rx)),
            None => by_slot.push((slot, vec![(app, tx, rx)])),
        }
    }
    let out: Vec<serde_json::Value> = by_slot
        .into_iter()
        .filter_map(|(k, mut apps)| {
            apps.retain(|a| a.1 + a.2 > 0);
            apps.sort_by_key(|a| std::cmp::Reverse(a.1 + a.2));
            if apps.is_empty() {
                return None;
            }
            Some(json!({
                "start": DateTime::from_timestamp_millis(k).unwrap(),
                "applications": apps.into_iter().map(|(n, tx, rx)| json!({ "name": n, "txBytes": tx, "rxBytes": rx })).collect::<Vec<_>>(),
            }))
        })
        .collect();
    ok(json!({ "slotMs": slot_ms, "slots": out }))
}

// ---------------------------------------------------------------- geo

#[derive(sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct GeoRow {
    row_type: String,
    application: Option<String>,
    domain: Option<String>,
    ip: Option<String>,
    asn: Option<String>,
    port: Option<i32>,
    protocol: Option<String>,
    tx_bytes: Option<i64>,
    rx_bytes: Option<i64>,
    cnt: Option<i64>,
    inbound: Option<bool>,
}

async fn geo_country(State(ctx): State<AppCtx>, _v: Viewer, Path(cc): Path<String>, w: Window) -> ApiResult<Response> {
    if cc.chars().count() != 2 {
        return Err(ApiError::NotFound);
    }
    let cc = cc.to_uppercase();
    let since = w.since;
    let name: Option<String> = sqlx::query_scalar(
        r#"SELECT "CountryName" FROM "GeoTrafficSummaries" WHERE "CountryCode" = $1 AND "CountryName" IS NOT NULL LIMIT 1"#,
    )
    .bind(&cc)
    .fetch_optional(&ctx.db)
    .await?;
    let mut tx = ctx.db.begin().await?;
    sqlx::query("SET LOCAL jit = off").execute(&mut *tx).await?;
    sqlx::query("SET LOCAL work_mem = '128MB'").execute(&mut *tx).await?;
    let rows = sqlx::query_as::<_, GeoRow>(
        r#"WITH filtered AS MATERIALIZED (
                SELECT "Application", "Protocol", "Port", "DestinationDomain", "DestinationIp", "DestinationAsn", "TxBytes", "RxBytes", "IsInbound" IS TRUE AS "Inbound"
                FROM "TrafficEntries"
                WHERE "Timestamp" >= $1 AND "IsRouterOriginated" = false AND "DestinationCountry" = $2
            ),
            summary AS (SELECT SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes", COUNT(*) AS "Cnt" FROM filtered),
            app_totals AS (
                SELECT "Application", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes" FROM filtered
                GROUP BY "Application" ORDER BY SUM("TxBytes" + "RxBytes") DESC LIMIT 10
            ),
            proto_totals AS (
                SELECT "Protocol", "Port", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes" FROM filtered
                GROUP BY "Protocol", "Port" ORDER BY SUM("TxBytes" + "RxBytes") DESC LIMIT 10
            ),
            dest_pairs AS (
                SELECT "DestinationDomain", "DestinationIp", "DestinationAsn", "Inbound", "Protocol", SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM filtered GROUP BY "DestinationDomain", "DestinationIp", "DestinationAsn", "Inbound", "Protocol"
            ),
            dest_totals AS (
                SELECT "DestinationDomain", "DestinationIp", "DestinationAsn", "Inbound",
                       ROW_NUMBER() OVER (PARTITION BY "Inbound" ORDER BY SUM("TxBytes" + "RxBytes") DESC) AS "Rank",
                       string_agg(DISTINCT lower("Protocol"), '/' ORDER BY lower("Protocol")) AS "Protocol",
                       SUM("TxBytes") AS "TxBytes", SUM("RxBytes") AS "RxBytes"
                FROM dest_pairs GROUP BY "DestinationDomain", "DestinationIp", "DestinationAsn", "Inbound"
            )
            SELECT 'summary' AS "RowType", CAST(NULL AS text) AS "Application", CAST(NULL AS text) AS "Domain",
                   CAST(NULL AS text) AS "Ip", CAST(NULL AS text) AS "Asn", CAST(NULL AS int) AS "Port",
                   CAST(NULL AS text) AS "Protocol", "TxBytes"::bigint AS "TxBytes", "RxBytes"::bigint AS "RxBytes", "Cnt", CAST(NULL AS boolean) AS "Inbound"
            FROM summary
            UNION ALL SELECT 'app', "Application", NULL, NULL, NULL, NULL, NULL, "TxBytes"::bigint, "RxBytes"::bigint, CAST(NULL AS bigint), NULL FROM app_totals
            UNION ALL SELECT 'proto', NULL, NULL, NULL, NULL, "Port", "Protocol", "TxBytes"::bigint, "RxBytes"::bigint, CAST(NULL AS bigint), NULL FROM proto_totals
            UNION ALL SELECT 'dest', NULL, "DestinationDomain", "DestinationIp", "DestinationAsn", NULL, "Protocol", "TxBytes"::bigint, "RxBytes"::bigint, CAST(NULL AS bigint), "Inbound" FROM dest_totals WHERE "Rank" <= 10"#,
    )
    .bind(since)
    .bind(&cc)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let summary = rows.iter().find(|r| r.row_type == "summary");
    let total_tx = summary.and_then(|s| s.tx_bytes).unwrap_or(0);
    let total_rx = summary.and_then(|s| s.rx_bytes).unwrap_or(0);
    let cnt = summary.and_then(|s| s.cnt).unwrap_or(0);
    let grand = total_tx + total_rx;
    let sorted = |t: &str| -> Vec<&GeoRow> {
        let mut v: Vec<&GeoRow> = rows.iter().filter(|r| r.row_type == t).collect();
        v.sort_by(|a, b| {
            (b.tx_bytes.unwrap_or(0) + b.rx_bytes.unwrap_or(0)).cmp(&(a.tx_bytes.unwrap_or(0) + a.rx_bytes.unwrap_or(0)))
        });
        v
    };
    let apps: Vec<_> = sorted("app")
        .into_iter()
        .map(|a| {
            let (t, r) = (a.tx_bytes.unwrap_or(0), a.rx_bytes.unwrap_or(0));
            json!({ "application": a.application, "txBytes": t, "rxBytes": r, "totalBytes": t + r, "percentage": pct(t + r, grand) })
        })
        .collect();
    let protos: Vec<_> = sorted("proto")
        .into_iter()
        .map(|p| {
            let (t, r) = (p.tx_bytes.unwrap_or(0), p.rx_bytes.unwrap_or(0));
            let proto = p.protocol.clone().unwrap_or_default();
            let name = match p.port.filter(|x| *x > 0) {
                Some(port) => classifier::global().classify_by_port(&proto, port).unwrap_or_else(|| format!("{proto}/{port}")),
                None => proto.clone(),
            };
            json!({ "protocol": proto, "port": p.port, "name": name, "txBytes": t, "rxBytes": r, "totalBytes": t + r })
        })
        .collect();
    let dests: Vec<_> = sorted("dest")
        .into_iter()
        .map(|d| {
            let (t, r) = (d.tx_bytes.unwrap_or(0), d.rx_bytes.unwrap_or(0));
            let mut dto = dest(d.domain.clone(), d.ip.clone(), d.asn.clone(), None, d.protocol.clone().unwrap_or_default(), t, r);
            dto.is_inbound = d.inbound;
            dto
        })
        .collect();
    ok(json!({
        "countryCode": cc,
        "countryName": name,
        "txBytes": total_tx,
        "rxBytes": total_rx,
        "connectionCount": cnt,
        "topApplications": apps,
        "topProtocols": protos,
        "topDestinations": dests,
    }))
}

async fn geo(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let since = w.since;
    let raw: Vec<(String, Option<String>, i64, i64, i64)> = sqlx::query_as(
        r#"SELECT "CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount" FROM "GeoTrafficSummaries" WHERE "BucketTime" >= $1"#,
    )
    .bind(since)
    .fetch_all(&ctx.db)
    .await?;
    let mut out: Vec<(String, Option<String>, i64, i64, i64)> = vec![];
    let mut idx: HashMap<String, usize> = HashMap::new();
    for (cc, name, tx, rx, c) in raw {
        match idx.get(&cc) {
            Some(&i) => {
                out[i].2 += tx;
                out[i].3 += rx;
                out[i].4 += c;
            }
            None => {
                idx.insert(cc.clone(), out.len());
                out.push((cc, name, tx, rx, c));
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.2 + a.3));
    ok(out
        .into_iter()
        .map(|(cc, n, tx, rx, c)| json!({ "countryCode": cc, "countryName": n, "txBytes": tx, "rxBytes": rx, "connectionCount": c }))
        .collect::<Vec<_>>())
}

async fn geo_active(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ok(ctx.ext.polling.active_geo_countries())
}

// ---------------------------------------------------------------- timelines

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TimelineQ {
    top_n: Option<i64>,
    device_id: Option<Uuid>,
    #[serde(default)]
    external_only: bool,
}

/// Bucket width in seconds of /traffic/timeseries and /timeseries/talkers (returned as `bucketSeconds`).
fn timeline_bucket(hours: f64) -> i64 {
    match hours {
        h if h <= 0.25 => 10,
        h if h <= 1.0 => 30,
        h if h <= 6.0 => 120,
        h if h <= 24.0 => 300,
        h if h <= 168.0 => 1800,
        _ => 3600,
    }
}

#[derive(sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct TimelineRow {
    row_type: String,
    bucket: Option<Ts>,
    application: String,
    tx_bytes: i64,
    rx_bytes: i64,
    rank: i32,
}

const TIMELINE_TAIL: &str = r#"
            app_totals AS (
                SELECT "Application", SUM(tx + rx) AS "Total", ROW_NUMBER() OVER (ORDER BY SUM(tx + rx) DESC) AS "Rank"
                FROM bucket_agg GROUP BY "Application" ORDER BY SUM(tx + rx) DESC LIMIT $5
            )
            SELECT 'app' AS "RowType", CAST(NULL AS timestamptz) AS "Bucket", at."Application",
                   at."Total"::bigint AS "TxBytes", 0::bigint AS "RxBytes", at."Rank"::int AS "Rank"
            FROM app_totals at
            UNION ALL
            SELECT 'bucket' AS "RowType", to_timestamp(ba.bucket_num * $1::bigint) AT TIME ZONE 'UTC' AS "Bucket",
                   CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END AS "Application",
                   SUM(ba.tx)::bigint / $1 AS "TxBytes", SUM(ba.rx)::bigint / $1 AS "RxBytes", 0 AS "Rank"
            FROM bucket_agg ba
            GROUP BY ba.bucket_num, CASE WHEN ba."Application" IN (SELECT "Application" FROM app_totals) THEN ba."Application" ELSE 'Other' END"#;

async fn timeline(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<TimelineQ>) -> ApiResult<Response> {
    let since = w.since;
    let bucket = timeline_bucket(w.hours);
    let top_n = q.top_n.unwrap_or(10).clamp(1, 50);
    let device_ids: Vec<Uuid> = q.device_id.into_iter().collect();
    let head = if bucket % 60 == 0 {
        r#"WITH bucket_agg AS MATERIALIZED (
                SELECT EXTRACT(EPOCH FROM "Bucket")::bigint / $1 AS bucket_num, "Application", SUM("TxBytes") AS tx, SUM("RxBytes") AS rx
                FROM "TrafficEntries1Min"
                WHERE "Bucket" >= $2 AND (NOT $3::boolean OR "DeviceId" = ANY($4)) AND (NOT $6::boolean OR "IsExternal" = true)
                GROUP BY bucket_num, "Application"
            ),"#
    } else {
        r#"WITH bucket_agg AS MATERIALIZED (
                SELECT EXTRACT(EPOCH FROM "Timestamp")::bigint / $1 AS bucket_num, "Application", SUM("TxBytes") AS tx, SUM("RxBytes") AS rx
                FROM "TrafficEntries"
                WHERE "Timestamp" >= $2 AND "IsRouterOriginated" = false AND (NOT $3::boolean OR "DeviceId" = ANY($4))
                  AND (NOT $6::boolean OR "DestinationCountry" IS NOT NULL)
                GROUP BY bucket_num, "Application"
            ),"#
    };
    let rows = sqlx::query_as::<_, TimelineRow>(sqlx::AssertSqlSafe(format!("{head}{TIMELINE_TAIL}")))
        .bind(bucket)
        .bind(since)
        .bind(q.device_id.is_some())
        .bind(&device_ids)
        .bind(top_n)
        .bind(q.external_only)
        .fetch_all(&ctx.db)
        .await?;
    let mut apps: Vec<&TimelineRow> = rows.iter().filter(|r| r.row_type == "app").collect();
    apps.sort_by_key(|r| r.rank);
    let mut series_names: Vec<String> = apps.iter().map(|r| r.application.clone()).collect();
    let buckets: Vec<&TimelineRow> = rows.iter().filter(|r| r.row_type == "bucket").collect();
    if buckets.iter().any(|b| b.application == "Other") {
        series_names.push("Other".into());
    }
    let mut points: Vec<(Ts, Vec<serde_json::Value>, i64)> = vec![];
    let mut idx: HashMap<Ts, usize> = HashMap::new();
    for b in buckets {
        let Some(t) = b.bucket else { continue };
        let i = *idx.entry(t).or_insert_with(|| {
            points.push((t, vec![], 0));
            points.len() - 1
        });
        points[i].1.push(json!({ "name": b.application, "txBytes": b.tx_bytes, "rxBytes": b.rx_bytes }));
        points[i].2 += b.tx_bytes + b.rx_bytes;
    }
    points.sort_by_key(|p| p.0);
    let (mut peak, mut peak_time) = (0i64, None);
    for p in &points {
        if p.2 > peak {
            peak = p.2;
            peak_time = Some(p.0);
        }
    }
    ok(json!({
        "points": points.into_iter().map(|(t, s, _)| json!({ "timestamp": t, "series": s })).collect::<Vec<_>>(),
        "seriesNames": series_names,
        "peakBytesPerSec": peak,
        "peakTime": peak_time,
        "bucketSeconds": bucket,
    }))
}

/// CTE `talk` (at, mac, ip, tx, rx, seen): traffic of every client from `$1`, optionally of one device
/// (`$2`) or to the internet only (`$3`). Chart buckets of whole 5 minutes read the "TrafficTalkers5Min"
/// rollup, with raw rows for the partial first bucket and for the newest hour, which the rollup's policy
/// may not have reached yet. Totals match the raw table; deleting a device deletes its raw rows but not its
/// buckets, so those are left out here.
fn talk_source(bucket: i64) -> String {
    let raw = |range: &str| {
        format!(
            r#"SELECT "Timestamp" AS at, "SourceMac" AS mac, "SourceIp" AS ip, "TxBytes" AS tx, "RxBytes" AS rx, "Timestamp" AS seen
               FROM "TrafficEntries" WHERE {range} AND NOT "IsRouterOriginated" AND ("SourceMac" IS NOT NULL OR "SourceIp" IS NOT NULL)
                 AND ($2::uuid IS NULL OR "DeviceId" = $2) AND ($3 = false OR "DestinationCountry" IS NOT NULL)"#
        )
    };
    if bucket % 300 != 0 {
        return format!("talk AS ({})", raw(r#""Timestamp" >= $1"#));
    }
    let first = "time_bucket(INTERVAL '5 minutes', $1 + INTERVAL '5 minutes' - INTERVAL '1 microsecond')";
    let newest = "time_bucket(INTERVAL '5 minutes', now() - INTERVAL '1 hour')";
    format!(
        r#"talk AS (
               SELECT "Bucket" AS at, "SourceMac" AS mac, "SourceIp" AS ip, "TxBytes" AS tx, "RxBytes" AS rx, "LastSeen" AS seen
               FROM "TrafficTalkers5Min" WHERE "Bucket" >= {first} AND "Bucket" < {newest} AND "DeviceId" IN (SELECT "Id" FROM "Devices")
                 AND ($2::uuid IS NULL OR "DeviceId" = $2) AND ($3 = false OR "IsExternal")
               UNION ALL {}
               UNION ALL {})"#,
        raw(&format!(r#""Timestamp" >= $1 AND "Timestamp" < LEAST({first}, {newest})"#)),
        raw(&format!(r#""Timestamp" >= GREATEST($1, {newest})"#)),
    )
}

async fn talkers(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<TimelineQ>) -> ApiResult<Response> {
    let since = w.since;
    let top_n = q.top_n.unwrap_or(10).clamp(1, 50);
    let bucket = timeline_bucket(w.hours);
    let source = talk_source(bucket);
    // Before the transaction: it may need a connection itself, and waiting for one while holding one can
    // stall the whole pool
    let dir = ctx.clients.get().await;
    let mut tx = crate::db::begin_without_jit(&ctx.db).await?;
    // Totals per address first, so only those few rows are sorted for each client's latest address
    let candidates: Vec<(String, Option<String>, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {source},
           per_ip AS (SELECT mac, ip, MAX(seen) AS seen, SUM(tx + rx) AS total FROM talk GROUP BY mac, ip)
           SELECT COALESCE(mac, ip), (array_agg(ip ORDER BY seen DESC, strpos(ip, ':') > 0, ip))[1], COALESCE(SUM(total),0)::bigint
           FROM per_ip GROUP BY COALESCE(mac, ip) ORDER BY 3 DESC LIMIT $4"#
    )))
    .bind(since)
    .bind(q.device_id)
    .bind(q.external_only)
    .bind(top_n * 3)
    .fetch_all(&mut *tx)
    .await?;
    let mut key_to_name: HashMap<String, String> = HashMap::new();
    let mut key_to_icon: HashMap<String, String> = HashMap::new();
    let lc = |s: &str| s.to_lowercase();
    let mut seen_keys: HashSet<String> = HashSet::new();
    for (k, _, _) in &candidates {
        if !seen_keys.insert(lc(k)) {
            continue;
        }
        let Some(c) = dir.resolve(Some(k), None) else { continue };
        key_to_icon.entry(lc(k)).or_insert_with(|| c.icon.clone());
        if !c.has_name {
            continue;
        }
        key_to_name.entry(lc(k)).or_insert_with(|| c.name.clone());
        key_to_icon.entry(lc(&c.name)).or_insert_with(|| c.icon.clone());
    }
    for (k, ip, _) in &candidates {
        key_to_name.entry(lc(k)).or_insert_with(|| ip.clone().unwrap_or_else(|| k.clone()));
    }
    struct Merged {
        key: String,
        ips: Vec<Option<String>>,
        total: i64,
        keys: HashSet<String>,
    }
    let mut merged: Vec<Merged> = vec![];
    for (k, ip, total) in &candidates {
        let name = key_to_name[&lc(k)].clone();
        match merged.iter_mut().find(|m| m.key.eq_ignore_ascii_case(&name)) {
            Some(m) => {
                m.ips.push(ip.clone());
                m.total += total;
                m.keys.insert(lc(k));
            }
            None => merged.push(Merged { key: name, ips: vec![ip.clone()], total: *total, keys: [lc(k)].into_iter().collect() }),
        }
    }
    merged.sort_by_key(|a| std::cmp::Reverse(a.total));
    merged.truncate(top_n as usize);
    let all_keys: HashSet<String> = merged.iter().flat_map(|m| m.keys.iter().cloned()).collect();

    // Everybody else in one row per bucket (no key), so the result stays small however much was stored
    let raw: Vec<(i64, Option<String>, i64, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {source}
           SELECT floor(EXTRACT(EPOCH FROM at))::bigint / $4 * $4,
                  CASE WHEN lower(COALESCE(mac, ip)) = ANY($5) THEN lower(COALESCE(mac, ip)) END,
                  SUM(tx)::bigint, SUM(rx)::bigint
           FROM talk GROUP BY 1, 2 ORDER BY 1, 2"#
    )))
    .bind(since)
    .bind(q.device_id)
    .bind(q.external_only)
    .bind(bucket)
    .bind(all_keys.iter().cloned().collect::<Vec<_>>())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut groups: Vec<((i64, String), i64, i64)> = vec![];
    let mut gidx: HashMap<(i64, String), usize> = HashMap::new();
    for (b, k, tx, rx) in raw {
        let key = k.map_or_else(|| "Other".into(), |k| key_to_name.get(&k).cloned().unwrap_or(k));
        let gk = (b, key);
        match gidx.get(&gk) {
            Some(&i) => {
                groups[i].1 += tx;
                groups[i].2 += rx;
            }
            None => {
                gidx.insert(gk.clone(), groups.len());
                groups.push((gk, tx, rx));
            }
        }
    }
    let mut points: Vec<(i64, Vec<serde_json::Value>, i64)> = vec![];
    let mut pidx: HashMap<i64, usize> = HashMap::new();
    for ((b, key), tx, rx) in groups {
        let i = *pidx.entry(b).or_insert_with(|| {
            points.push((b, vec![], 0));
            points.len() - 1
        });
        let (t, r) = (tx / bucket, rx / bucket);
        points[i].1.push(json!({ "name": key, "txBytes": t, "rxBytes": r }));
        points[i].2 += t + r;
    }
    points.sort_by_key(|p| p.0);
    let (mut peak, mut peak_time) = (0i64, None);
    for p in &points {
        if p.2 > peak {
            peak = p.2;
            peak_time = DateTime::from_timestamp(p.0, 0);
        }
    }
    let talkers: Vec<serde_json::Value> = merged
        .iter()
        .map(|m| {
            let primary = m.ips.iter().flatten().find(|ip| !ip.contains(':')).cloned().or_else(|| m.ips.first().cloned().flatten());
            let icon = key_to_icon
                .get(&lc(&m.key))
                .cloned()
                .or_else(|| key_to_icon.get(&lc(primary.as_deref().unwrap_or(""))).cloned())
                .unwrap_or_else(|| "unknown".into());
            json!({
                "ip": primary.clone().unwrap_or_else(|| m.key.clone()),
                "hostname": if Some(&m.key) == primary.as_ref() { None } else { Some(m.key.clone()) },
                "icon": icon,
                "totalBytes": m.total,
            })
        })
        .collect();
    ok(json!({
        "points": points.into_iter().map(|(b, s, _)| json!({ "timestamp": DateTime::from_timestamp(b, 0), "series": s })).collect::<Vec<_>>(),
        "talkers": talkers,
        "peakBytesPerSec": peak,
        "peakTime": peak_time,
        "bucketSeconds": bucket,
    }))
}
