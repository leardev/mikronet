//! /api/v1/dns

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::time::Duration as StdDuration;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::get;
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::Q;
use crate::auth::Viewer;
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::Ts;
use crate::polling::routeros_client::{Row, RouterOsClient};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/dns/stats", get(stats))
        .route("/api/v1/dns/top-domains", get(top_domains))
        .route("/api/v1/dns/top-clients", get(top_clients))
        .route("/api/v1/dns/queries", get(queries))
        .route("/api/v1/dns/domain-clients", get(domain_clients))
        .route("/api/v1/dns/client-domains", get(client_domains))
        .route("/api/v1/dns/query-types", get(query_types))
        .route("/api/v1/dns/client-names", get(client_names))
        .route("/api/v1/dns/domain-info", get(domain_info))
}

fn since(hours: f64) -> Ts {
    Utc::now() - Duration::milliseconds((hours * 3_600_000.0) as i64)
}

fn d24() -> f64 {
    24.0
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageQ {
    #[serde(default = "d24")]
    hours: f64,
    page: Option<i64>,
    page_size: Option<i64>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DnsStatsDto {
    total_queries: i64,
    unique_clients: i32,
    unique_domains: i32,
    queries_per_minute: f64,
}

async fn stats(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<PageQ>) -> ApiResult<Response> {
    let key = format!("dns:stats:{}h", q.hours as i64);
    if let Some(c) = ctx.ext.cache.get::<DnsStatsDto>(&key) {
        return ok(c);
    }
    let s = since(q.hours);
    let (total, clients, domains): (i64, i32, i32) = sqlx::query_as(
        r#"SELECT
            (SELECT COUNT(*) FROM "DnsQueries" WHERE "Timestamp" >= $1)::bigint AS "Total",
            (SELECT COUNT(*) FROM (SELECT "ClientIp" FROM "DnsQueries" WHERE "Timestamp" >= $1 GROUP BY "ClientIp") x)::int AS "Clients",
            (SELECT COUNT(*) FROM (SELECT "Domain" FROM "DnsQueries" WHERE "Timestamp" >= $1 GROUP BY "Domain") y)::int AS "Domains""#,
    )
    .bind(s)
    .fetch_one(&ctx.db)
    .await?;
    let minutes = (q.hours * 60.0).max(1.0);
    let r = DnsStatsDto { total_queries: total, unique_clients: clients, unique_domains: domains, queries_per_minute: total as f64 / minutes };
    ctx.ext.cache.set(key, r.clone(), StdDuration::from_secs(30));
    ok(r)
}

async fn top_domains(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<PageQ>) -> ApiResult<Response> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(50);
    let rows: Vec<(String, i64, i32, Ts, i64)> = sqlx::query_as(
        r#"WITH pairs AS (
                SELECT "Domain", "ClientIp", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                FROM "DnsQueries" WHERE "Timestamp" >= $1 GROUP BY "Domain", "ClientIp"
            ),
            per_domain AS (
                SELECT "Domain", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", CAST(COUNT(*) AS INTEGER) AS "ClientCount", MAX(last_seen) AS "LastSeen"
                FROM pairs GROUP BY "Domain"
            )
            SELECT "Domain", "QueryCount", "ClientCount", "LastSeen", CAST(COUNT(*) OVER () AS BIGINT) AS "TotalCount"
            FROM per_domain ORDER BY "QueryCount" DESC LIMIT $2 OFFSET $3"#,
    )
    .bind(since(q.hours))
    .bind(page_size)
    .bind((page - 1) * page_size)
    .fetch_all(&ctx.db)
    .await?;
    let total = rows.first().map(|r| r.4).unwrap_or(0);
    let items: Vec<_> = rows
        .into_iter()
        .map(|(d, c, cc, l, _)| json!({ "domain": d, "queryCount": c, "clientCount": cc, "lastSeen": l }))
        .collect();
    ok(json!({ "items": items, "totalCount": total, "page": page, "pageSize": page_size }))
}

pub fn normalize_ip_key(raw: Option<&str>) -> Option<String> {
    let mut t = raw?.trim();
    if t.is_empty() {
        return None;
    }
    if let Some(i) = t.find('/') {
        if i > 0 {
            t = &t[..i];
        }
    }
    if let Some(i) = t.find('%') {
        if i > 0 {
            t = &t[..i];
        }
    }
    if t.starts_with('[') && t.ends_with(']') && t.len() > 2 {
        t = &t[1..t.len() - 1];
    }
    let ip: IpAddr = t.parse().ok()?;
    Some(ip.to_string().to_lowercase())
}

struct DeviceAddresses {
    key: String,
    ipv4: Option<String>,
}

async fn ip_to_device(ctx: &AppCtx) -> anyhow::Result<HashMap<String, std::sync::Arc<DeviceAddresses>>> {
    let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(r#"SELECT "MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6" FROM "Clients""#).fetch_all(&ctx.db).await?;
    let mut map = HashMap::new();
    for (mac, ip4, ip6, ll) in rows {
        let ipv4 = normalize_ip_key(ip4.as_deref());
        let d = std::sync::Arc::new(DeviceAddresses { key: mac.to_uppercase(), ipv4: ipv4.clone() });
        if let Some(v) = ipv4 {
            map.entry(v).or_insert_with(|| d.clone());
        }
        if let Some(v) = normalize_ip_key(ll.as_deref()) {
            map.entry(v).or_insert_with(|| d.clone());
        }
        if let Some(v6) = ip6 {
            for a in v6.split(',').filter(|x| !x.is_empty()) {
                if let Some(v) = normalize_ip_key(Some(a)) {
                    map.entry(v).or_insert_with(|| d.clone());
                }
            }
        }
    }
    Ok(map)
}

async fn top_clients(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<PageQ>) -> ApiResult<Response> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(20);
    let s = since(q.hours);
    let per_ip: Vec<(String, i64, i32, Ts)> = sqlx::query_as(
        r#"WITH pairs AS (
                SELECT "ClientIp", "Domain", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                FROM "DnsQueries" WHERE "Timestamp" >= $1 GROUP BY "ClientIp", "Domain"
            )
            SELECT "ClientIp", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", CAST(COUNT(*) AS INTEGER) AS "DomainCount", MAX(last_seen) AS "LastSeen"
            FROM pairs GROUP BY "ClientIp""#,
    )
    .bind(s)
    .fetch_all(&ctx.db)
    .await?;
    let device_of = ip_to_device(&ctx).await?;
    let mut groups: Vec<(String, Vec<&(String, i64, i32, Ts)>)> = vec![];
    for r in &per_ip {
        let key = normalize_ip_key(Some(&r.0)).and_then(|ip| device_of.get(&ip).map(|d| d.key.clone())).unwrap_or_else(|| r.0.clone());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let merged_ips: Vec<String> = groups.iter().filter(|(_, g)| g.len() > 1).flat_map(|(_, g)| g.iter().map(|r| r.0.clone())).collect();
    let mut domains_by_ip: HashMap<String, Vec<String>> = HashMap::new();
    if !merged_ips.is_empty() {
        let rows: Vec<(String, String)> =
            sqlx::query_as(r#"SELECT DISTINCT "ClientIp", "Domain" FROM "DnsQueries" WHERE "Timestamp" >= $1 AND "ClientIp" = ANY($2)"#)
                .bind(s)
                .bind(&merged_ips)
                .fetch_all(&ctx.db)
                .await?;
        for (ip, d) in rows {
            domains_by_ip.entry(ip).or_default().push(d);
        }
    }
    let mut merged: Vec<(String, i64, i64, Ts, Vec<String>)> = groups
        .iter()
        .map(|(_, rows)| {
            let device = normalize_ip_key(Some(&rows[0].0)).and_then(|ip| device_of.get(&ip).cloned());
            let mut sorted = rows.clone();
            sorted.sort_by(|a, b| {
                let ia = device.as_ref().is_some_and(|d| normalize_ip_key(Some(&a.0)).is_some_and(|ip| Some(ip) == d.ipv4));
                let ib = device.as_ref().is_some_and(|d| normalize_ip_key(Some(&b.0)).is_some_and(|ip| Some(ip) == d.ipv4));
                ib.cmp(&ia).then(b.1.cmp(&a.1))
            });
            let addresses: Vec<String> = sorted.iter().map(|r| r.0.clone()).collect();
            let domain_count = if rows.len() == 1 {
                rows[0].2 as i64
            } else {
                rows.iter().flat_map(|r| domains_by_ip.get(&r.0).cloned().unwrap_or_default()).collect::<HashSet<_>>().len() as i64
            };
            (addresses[0].clone(), rows.iter().map(|r| r.1).sum(), domain_count, rows.iter().map(|r| r.3).max().unwrap(), addresses)
        })
        .collect();
    merged.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let total = merged.len();
    let items: Vec<_> = merged
        .into_iter()
        .skip(((page.max(1) - 1) * page_size).max(0) as usize)
        .take(page_size.max(0) as usize)
        .map(|(ip, c, d, l, a)| json!({ "clientIp": ip, "queryCount": c, "domainCount": d, "lastSeen": l, "addresses": a }))
        .collect();
    ok(json!({ "items": items, "totalCount": total, "page": page, "pageSize": page_size }))
}

fn parse_client_list(client: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    client
        .split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .filter(|x| seen.insert(x.to_lowercase()))
        .take(64)
        .map(str::to_string)
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueriesQ {
    #[serde(default = "d24")]
    hours: f64,
    page: Option<i64>,
    page_size: Option<i64>,
    client: Option<String>,
    domain: Option<String>,
    #[serde(rename = "type")]
    type_: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct DnsQueryDto {
    id: i64,
    timestamp: Ts,
    client_ip: String,
    domain: String,
    query_type: String,
}

async fn queries(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<QueriesQ>) -> ApiResult<Response> {
    let page = q.page.unwrap_or(1);
    let page_size = q.page_size.unwrap_or(50);
    let clients: Option<Vec<String>> = q.client.filter(|c| !c.trim().is_empty()).map(|c| parse_client_list(&c));
    let domain = q.domain.filter(|d| !d.trim().is_empty()).map(|d| format!("%{d}%"));
    let qtype = q.type_.filter(|t| !t.trim().is_empty()).map(|t| t.to_uppercase());
    let filter = r#""Timestamp" >= $1 AND ($2::text[] IS NULL OR "ClientIp" = ANY($2)) AND ($3::text IS NULL OR "Domain" ILIKE $3)
        AND ($4::text IS NULL OR "QueryType" = $4)"#;
    let total: i64 = sqlx::query_scalar(&format!(r#"SELECT COUNT(*)::bigint FROM "DnsQueries" WHERE {filter}"#))
        .bind(since(q.hours))
        .bind(&clients)
        .bind(&domain)
        .bind(&qtype)
        .fetch_one(&ctx.db)
        .await?;
    let items = sqlx::query_as::<_, DnsQueryDto>(&format!(
        r#"SELECT "Id","Timestamp","ClientIp","Domain","QueryType" FROM "DnsQueries" WHERE {filter} ORDER BY "Timestamp" DESC OFFSET $5 LIMIT $6"#
    ))
    .bind(since(q.hours))
    .bind(&clients)
    .bind(&domain)
    .bind(&qtype)
    .bind(((page - 1) * page_size).max(0))
    .bind(page_size.max(0))
    .fetch_all(&ctx.db)
    .await?;
    ok(json!({ "items": items, "totalCount": total, "page": page, "pageSize": page_size }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomainQ {
    domain: Option<String>,
    client: Option<String>,
    #[serde(default = "d24")]
    hours: f64,
    page_size: Option<i64>,
}

async fn domain_clients(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<DomainQ>) -> ApiResult<Response> {
    let rows: Vec<(String, i64, Ts)> = sqlx::query_as(
        r#"SELECT "ClientIp", COUNT(*)::bigint, MAX("Timestamp") FROM "DnsQueries" WHERE "Timestamp" >= $1 AND "Domain" = $2
           GROUP BY "ClientIp" ORDER BY COUNT(*) DESC"#,
    )
    .bind(since(q.hours))
    .bind(q.domain.unwrap_or_default())
    .fetch_all(&ctx.db)
    .await?;
    ok(rows.into_iter().map(|(ip, c, l)| json!({ "clientIp": ip, "queryCount": c, "lastSeen": l })).collect::<Vec<_>>())
}

async fn client_domains(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<DomainQ>) -> ApiResult<Response> {
    let ips = parse_client_list(&q.client.unwrap_or_default());
    if ips.is_empty() {
        return ok(Vec::<()>::new());
    }
    let rows: Vec<(String, i64, String, Ts)> = sqlx::query_as(
        r#"WITH pairs AS (
                SELECT "Domain", "QueryType", COUNT(*) AS cnt, MAX("Timestamp") AS last_seen
                FROM "DnsQueries" WHERE "Timestamp" >= $1 AND "ClientIp" = ANY($3)
                GROUP BY "Domain", "QueryType"
            ),
            ranked AS (SELECT *, ROW_NUMBER() OVER (PARTITION BY "Domain" ORDER BY cnt DESC, "QueryType") AS "Rank" FROM pairs),
            domain_totals AS (SELECT "Domain", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", MAX(last_seen) AS "LastSeen" FROM pairs GROUP BY "Domain")
            SELECT d."Domain", d."QueryCount", r."QueryType" AS "TopQueryType", d."LastSeen"
            FROM domain_totals d JOIN ranked r ON r."Domain" = d."Domain" AND r."Rank" = 1
            ORDER BY d."QueryCount" DESC LIMIT $2"#,
    )
    .bind(since(q.hours))
    .bind(q.page_size.unwrap_or(50))
    .bind(&ips)
    .fetch_all(&ctx.db)
    .await?;
    ok(rows
        .into_iter()
        .map(|(d, c, t, l)| json!({ "domain": d, "queryCount": c, "topQueryType": t, "lastSeen": l }))
        .collect::<Vec<_>>())
}

#[derive(Deserialize)]
struct HoursQ {
    #[serde(default = "d24")]
    hours: f64,
}

async fn query_types(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<HoursQ>) -> ApiResult<Response> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT "QueryType", COUNT(*)::bigint FROM "DnsQueries" WHERE "Timestamp" >= $1 GROUP BY "QueryType" ORDER BY COUNT(*) DESC"#,
    )
    .bind(since(q.hours))
    .fetch_all(&ctx.db)
    .await?;
    ok(rows.into_iter().map(|(t, c)| json!({ "type": t, "count": c })).collect::<Vec<_>>())
}

const LIVE_NEIGHBOR_KEY: &str = "dns:client-names:live-neighbors";

async fn client_names(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let dir = ctx.clients.get().await;
    let mut order: Vec<String> = vec![];
    let mut map: HashMap<String, String> = HashMap::new();
    let add = |k: String, v: String, order: &mut Vec<String>, map: &mut HashMap<String, String>| {
        if !map.contains_key(&k) {
            order.push(k.clone());
            map.insert(k, v);
        }
    };
    for (addr, c) in dir.addresses() {
        if c.has_name {
            if let Some(ip) = normalize_ip_key(Some(addr)) {
                add(ip, c.name.clone(), &mut order, &mut map);
            }
        }
    }
    let neighbors: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT "RemoteIp","RemoteIdentity" FROM "TopologyLinks" WHERE "RemoteIp" IS NOT NULL AND "RemoteIdentity" IS NOT NULL"#,
    )
    .fetch_all(&ctx.db)
    .await?;
    for (ip, id) in neighbors {
        let (Some(ip), Some(id)) = (normalize_ip_key(ip.as_deref()), id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())) else {
            continue;
        };
        add(ip, id, &mut order, &mut map);
    }
    let live: Vec<(String, String)> = match ctx.ext.cache.get::<Vec<(String, String)>>(LIVE_NEIGHBOR_KEY) {
        Some(v) => v,
        None => {
            let v = live_neighbor_names(&ctx).await;
            ctx.ext.cache.set(LIVE_NEIGHBOR_KEY, v.clone(), StdDuration::from_secs(30));
            v
        }
    };
    for (k, v) in live {
        add(k, v, &mut order, &mut map);
    }
    let obj: serde_json::Map<String, serde_json::Value> =
        order.into_iter().map(|k| { let v = map.remove(&k).unwrap(); (k, json!(v)) }).collect();
    ok(obj)
}

fn row_value(row: &Row, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(v) = row.get(*k).filter(|v| !v.trim().is_empty()) {
            return Some(v.clone());
        }
    }
    for (rk, v) in row {
        if keys.iter().any(|k| k.eq_ignore_ascii_case(rk)) && !v.trim().is_empty() {
            return Some(v.clone());
        }
    }
    None
}

async fn live_neighbor_names(ctx: &AppCtx) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |k: String, v: String, out: &mut Vec<(String, String)>| {
        if seen.insert(k.clone()) {
            out.push((k, v));
        }
    };
    let mut known: HashMap<String, String> = HashMap::new();
    if let Ok(rows) = sqlx::query_as::<_, (String, String)>(
        r#"SELECT "MacAddress", COALESCE("DisplayName","Hostname") FROM "Clients" WHERE "DisplayName" IS NOT NULL OR "Hostname" IS NOT NULL"#,
    )
    .fetch_all(&ctx.db)
    .await
    {
        for (m, n) in rows {
            if !m.trim().is_empty() && !n.trim().is_empty() {
                known.entry(m.trim().to_uppercase()).or_insert(n);
            }
        }
    }
    if let Ok(rows) =
        sqlx::query_as::<_, (String, String)>(r#"SELECT "MacAddress","Hostname" FROM "ArpEntries" WHERE "Hostname" IS NOT NULL"#).fetch_all(&ctx.db).await
    {
        for (m, n) in rows {
            if !m.trim().is_empty() && !n.trim().is_empty() {
                known.entry(m.trim().to_uppercase()).or_insert(n);
            }
        }
    }
    let devices: Vec<(String, i32, String, String)> = sqlx::query_as(
        r#"SELECT "Host","Port","Username","EncryptedPassword" FROM "Devices" WHERE "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')"#,
    )
    .fetch_all(&ctx.db)
    .await
    .unwrap_or_default();
    for (host, port, user, enc) in devices {
        let pw = ctx.creds.unprotect(&enc);
        if pw.trim().is_empty() {
            continue;
        }
        let r: anyhow::Result<()> = async {
            let mut c = RouterOsClient::connect(&host, port as u16, StdDuration::from_secs(5)).await?;
            c.login(&user, &pw).await?;
            let neighbors = c.execute("/ip/neighbor/print", &[]).await?;
            let mut mac_to_name: HashMap<String, String> = HashMap::new();
            for n in &neighbors {
                let ip = row_value(n, &["address", "address6", "ip-address", "remote-address"]);
                let mac = row_value(n, &["mac-address", "mac", "remote-mac"]);
                let identity = row_value(n, &["identity", "host-name", "name"]);
                let platform = row_value(n, &["platform", "system-description"]);
                let name = identity
                    .map(|s| s.trim().to_string())
                    .or_else(|| platform.map(|s| s.trim().to_string()))
                    .or_else(|| mac.as_ref().and_then(|m| known.get(&m.trim().to_uppercase()).cloned()));
                let Some(name) = name.filter(|n| !n.trim().is_empty()) else { continue };
                if let Some(k) = normalize_ip_key(ip.as_deref()) {
                    push(k, name.clone(), &mut out);
                }
                if let Some(m) = mac.filter(|m| !m.trim().is_empty()) {
                    mac_to_name.entry(m.trim().to_uppercase()).or_insert(name);
                }
            }
            if let Ok(nd) = c.execute("/ipv6/neighbor/print", &[]).await {
                for row in &nd {
                    let ip = row_value(row, &["address", "address6", "ip-address", "dst-address"]);
                    let mac = row_value(row, &["mac-address", "mac", "lladdr"]);
                    let host = row_value(row, &["host-name", "host", "dns-name", "identity", "name"]);
                    let identity = row_value(row, &["identity", "name"]);
                    let status = row_value(row, &["status", "state"]);
                    if matches!(status.as_deref(), Some("failed") | Some("noarp")) {
                        continue;
                    }
                    let Some(k) = normalize_ip_key(ip.as_deref()) else { continue };
                    let mut name = host.map(|s| s.trim().to_string()).or_else(|| identity.map(|s| s.trim().to_string()));
                    if name.as_ref().is_none_or(|n| n.is_empty()) {
                        let Some(m) = mac.filter(|m| !m.trim().is_empty()) else { continue };
                        let m = m.trim().to_uppercase();
                        name = mac_to_name.get(&m).cloned().or_else(|| known.get(&m).cloned());
                    }
                    if let Some(n) = name {
                        push(k, n, &mut out);
                    }
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = r {
            tracing::debug!("DNS client-name live neighbor lookup failed for {host}:{port}: {e}");
        }
    }
    out
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DomainInfoDto {
    country_code: String,
    country_name: String,
    as_name: String,
    as_domain: String,
}

async fn domain_info(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<DomainQ>) -> ApiResult<Response> {
    let Some(domain) = q.domain.filter(|d| !d.trim().is_empty()) else {
        return Err(ApiError::BadRequest(serde_json::Value::Null));
    };
    let key = format!("dns-domain-info:{}", domain.to_lowercase());
    if let Some(c) = ctx.ext.cache.get::<Option<DomainInfoDto>>(&key) {
        return match c {
            Some(v) => ok(v),
            None => no_content(),
        };
    }
    let mut result = None;
    if let Ok(addrs) = tokio::net::lookup_host((domain.as_str(), 0)).await {
        for a in addrs {
            if let Some(g) = ctx.geo.lookup(&a.ip().to_string()) {
                result = Some(DomainInfoDto {
                    country_code: g.country_code.clone(),
                    country_name: g.country_name.clone().unwrap_or_default(),
                    as_name: g.as_name.clone().unwrap_or_default(),
                    as_domain: g.as_domain.clone().unwrap_or_default(),
                });
                break;
            }
        }
    }
    ctx.ext.cache.set(key, result.clone(), StdDuration::from_secs(3600));
    match result {
        Some(v) => ok(v),
        None => no_content(),
    }
}
