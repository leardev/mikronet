//! /api/v1/dns

use std::collections::{HashMap, HashSet};
use std::time::Duration as StdDuration;

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Body, Q};
use crate::api::query::{Paging, Window};
use crate::auth::Viewer;
use crate::error::{ApiError, ApiResult, no_content, ok};
use crate::models::{DEVICE_COLUMNS, Device, Ts};
use crate::polling::routeros_client::{Row, RouterOsClient};
use crate::polling::routeros_tls::TlsSettings;
use crate::services::net::normalize_ip;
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
        .route("/api/v1/dns/categories", post(categories))
}

#[derive(Deserialize)]
struct CategoriesDto {
    domains: Vec<String>,
}

/// Most domains one categories request may name (the DNS page asks for one page of names at a time).
const MAX_CATEGORY_DOMAINS: usize = 500;

/// The application and content category of each domain the traffic signatures know, by the name as given.
/// Works offline: nothing is looked up outside MikroNet.
async fn categories(_v: Viewer, Body(d): Body<CategoriesDto>) -> ApiResult<Response> {
    if d.domains.len() > MAX_CATEGORY_DOMAINS {
        return Err(ApiError::bad_request(format!("Ask for at most {MAX_CATEGORY_DOMAINS} domains at a time.")));
    }
    let c = crate::services::classifier::global();
    let mut out = serde_json::Map::new();
    for domain in d.domains {
        let name = domain.trim().trim_end_matches('.').to_lowercase();
        if name.is_empty() || name.len() > 253 {
            continue;
        }
        if let Some((app, category)) = c.categorize_domain(&name) {
            out.insert(domain, json!({ "application": app, "category": category }));
        }
    }
    ok(serde_json::Value::Object(out))
}

/// Which names a DNS view covers: names on the internet, names of the local network, or both.
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
enum Scope {
    #[default]
    All,
    Internet,
    Local,
}

#[derive(Deserialize)]
struct ScopeQ {
    scope: Option<Scope>,
}

/// Names that never leave the network: single labels and private-use suffixes.
const LOCAL_NAME_RE: &str = r"^[^.]+$|\.(local|lan|loc|home|internal|intranet|corp|localdomain|arpa)$";

/// SQL condition on "Domain" for a scope; `$param` binds the local-name pattern from `local_pattern`.
/// Callers apply it to a grouped CTE marked MATERIALIZED, so the regex runs once per name (or name and
/// client). Without that keyword Postgres moves the condition below the GROUP BY and runs it per lookup.
fn scope_sql(scope: Scope, param: usize) -> String {
    match scope {
        // Still names the parameter, or Postgres can't infer its type
        Scope::All => format!("(${param}::text IS NULL OR TRUE)"),
        Scope::Internet => format!(r#"NOT ("Domain" ~* ${param})"#),
        Scope::Local => format!(r#"("Domain" ~* ${param})"#),
    }
}

/// One regex for local names: the private suffixes plus the admin's own domains and their subdomains
/// (Settings → Traffic). Entries were validated on save; anything else is skipped, never interpolated.
fn local_pattern(domains: &[String]) -> String {
    let own: Vec<String> = domains
        .iter()
        .filter(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.'))
        .map(|d| d.replace('.', r"\."))
        .collect();
    if own.is_empty() { LOCAL_NAME_RE.to_string() } else { format!("{LOCAL_NAME_RE}|(^|\\.)({})$", own.join("|")) }
}

/// CTE `lookups` ("Domain", "ClientIp", "QueryType", cnt, last_seen) for the window from `$1`: whole
/// 5-minute buckets from the "DnsQueries5Min" rollup, raw rows for the partial first bucket and for
/// the newest hour, which the rollup's policy may not have reached yet. Totals match the raw table.
/// Filters on these columns in the outer query reach every branch (the CTE is used once, so inlined).
const LOOKUPS: &str = r#"lookups AS (
                SELECT "Domain", "ClientIp", "QueryType", "Queries" AS cnt, "LastSeen" AS last_seen FROM "DnsQueries5Min"
                WHERE "Bucket" >= time_bucket(INTERVAL '5 minutes', $1 + INTERVAL '5 minutes' - INTERVAL '1 microsecond')
                  AND "Bucket" < time_bucket(INTERVAL '5 minutes', now() - INTERVAL '1 hour')
                UNION ALL
                SELECT "Domain", "ClientIp", "QueryType", 1::bigint, "Timestamp" FROM "DnsQueries"
                WHERE "Timestamp" >= $1
                  AND "Timestamp" < LEAST(time_bucket(INTERVAL '5 minutes', $1 + INTERVAL '5 minutes' - INTERVAL '1 microsecond'),
                                          time_bucket(INTERVAL '5 minutes', now() - INTERVAL '1 hour'))
                UNION ALL
                SELECT "Domain", "ClientIp", "QueryType", 1::bigint, "Timestamp" FROM "DnsQueries"
                WHERE "Timestamp" >= GREATEST($1, time_bucket(INTERVAL '5 minutes', now() - INTERVAL '1 hour'))
            )"#;

/// A transaction for one query over `LOOKUPS`, with JIT off: the planner overestimates the raw rows of
/// the newest hour by orders of magnitude, and compiling the query then takes longer than running it.
async fn lookups_tx(ctx: &AppCtx) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = ctx.db.begin().await?;
    sqlx::query("SET LOCAL jit = off").execute(&mut *tx).await?;
    Ok(tx)
}

async fn local_name_pattern(ctx: &AppCtx) -> anyhow::Result<String> {
    let list = crate::services::settings::get_list(&ctx.db, crate::api::settings::DNS_LOCAL_DOMAINS_KEY).await?.unwrap_or_default();
    Ok(local_pattern(&list))
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct DnsStatsDto {
    total_queries: i64,
    unique_clients: i32,
    unique_domains: i32,
    queries_per_minute: f64,
}

/// The pattern is part of the key, so saving new local domains shows at once.
fn stats_key(hours: f64, scope: Scope, local: &str) -> String {
    format!("dns:stats:{hours}h:{scope:?}:{local}")
}

async fn stats(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(sq): Q<ScopeQ>) -> ApiResult<Response> {
    let scope = sq.scope.unwrap_or_default();
    let local = local_name_pattern(&ctx).await?;
    let key = stats_key(w.hours, scope, &local);
    if let Some(c) = ctx.ext.cache.get::<DnsStatsDto>(&key) {
        return ok(c);
    }
    let f = scope_sql(scope, 2);
    let (total, clients, domains): (i64, i32, i32) = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS},
            pairs AS MATERIALIZED (SELECT "Domain", "ClientIp", SUM(cnt) AS cnt FROM lookups GROUP BY "Domain", "ClientIp"),
            q AS (SELECT * FROM pairs WHERE {f})
           SELECT COALESCE(SUM(cnt), 0)::bigint, COUNT(DISTINCT "ClientIp")::int, COUNT(DISTINCT "Domain")::int FROM q"#
    )))
    .bind(w.since)
    .bind(&local)
    .fetch_one(&mut *lookups_tx(&ctx).await?)
    .await?;
    let minutes = (w.hours * 60.0).max(1.0);
    let r = DnsStatsDto { total_queries: total, unique_clients: clients, unique_domains: domains, queries_per_minute: total as f64 / minutes };
    ctx.ext.cache.set(key, r.clone(), StdDuration::from_secs(30));
    ok(r)
}

#[derive(Deserialize)]
struct TopDomainsQ {
    /// Part of the domain name
    search: Option<String>,
}

async fn top_domains(
    State(ctx): State<AppCtx>,
    _v: Viewer,
    w: Window,
    p: Paging<50>,
    Q(q): Q<TopDomainsQ>,
    Q(sq): Q<ScopeQ>,
) -> ApiResult<Response> {
    let search = q.search.map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty());
    let f = scope_sql(sq.scope.unwrap_or_default(), 5);
    let rows: Vec<(String, i64, i32, Ts, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS},
            pairs AS MATERIALIZED (
                SELECT "Domain", "ClientIp", SUM(cnt) AS cnt, MAX(last_seen) AS last_seen
                FROM lookups WHERE ($4::text IS NULL OR strpos(lower("Domain"), $4) > 0)
                GROUP BY "Domain", "ClientIp"
            ),
            per_domain AS (
                SELECT "Domain", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", CAST(COUNT(*) AS INTEGER) AS "ClientCount", MAX(last_seen) AS "LastSeen"
                FROM pairs WHERE {f} GROUP BY "Domain"
            )
            SELECT "Domain", "QueryCount", "ClientCount", "LastSeen", CAST(COUNT(*) OVER () AS BIGINT) AS "TotalCount"
            FROM per_domain ORDER BY "QueryCount" DESC, "Domain" LIMIT $2 OFFSET $3"#
    )))
    .bind(w.since)
    .bind(p.size)
    .bind(p.offset())
    .bind(search)
    .bind(local_name_pattern(&ctx).await?)
    .fetch_all(&mut *lookups_tx(&ctx).await?)
    .await?;
    let total = rows.first().map(|r| r.4).unwrap_or(0);
    let items: Vec<_> = rows
        .into_iter()
        .map(|(d, c, cc, l, _)| json!({ "domain": d, "queryCount": c, "clientCount": cc, "lastSeen": l }))
        .collect();
    ok(p.wrap(items, total))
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
        let ipv4 = ip4.as_deref().and_then(normalize_ip);
        let d = std::sync::Arc::new(DeviceAddresses { key: mac.to_uppercase(), ipv4: ipv4.clone() });
        if let Some(v) = ipv4 {
            map.entry(v).or_insert_with(|| d.clone());
        }
        if let Some(v) = ll.as_deref().and_then(normalize_ip) {
            map.entry(v).or_insert_with(|| d.clone());
        }
        if let Some(v6) = ip6 {
            for a in v6.split(',').filter(|x| !x.is_empty()) {
                if let Some(v) = normalize_ip(a) {
                    map.entry(v).or_insert_with(|| d.clone());
                }
            }
        }
    }
    Ok(map)
}

async fn top_clients(State(ctx): State<AppCtx>, _v: Viewer, w: Window, p: Paging<20>, Q(sq): Q<ScopeQ>) -> ApiResult<Response> {
    let s = w.since;
    let scope = sq.scope.unwrap_or_default();
    let local = local_name_pattern(&ctx).await?;
    let per_ip: Vec<(String, i64, i32, Ts)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS},
            pairs AS MATERIALIZED (
                SELECT "ClientIp", "Domain", SUM(cnt) AS cnt, MAX(last_seen) AS last_seen
                FROM lookups GROUP BY "ClientIp", "Domain"
            )
            SELECT "ClientIp", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", CAST(COUNT(*) AS INTEGER) AS "DomainCount", MAX(last_seen) AS "LastSeen"
            FROM pairs WHERE {} GROUP BY "ClientIp""#,
        scope_sql(scope, 2)
    )))
    .bind(s)
    .bind(&local)
    .fetch_all(&mut *lookups_tx(&ctx).await?)
    .await?;
    let device_of = ip_to_device(&ctx).await?;
    let mut groups: Vec<(String, Vec<&(String, i64, i32, Ts)>)> = vec![];
    for r in &per_ip {
        let key = normalize_ip(&r.0).and_then(|ip| device_of.get(&ip).map(|d| d.key.clone())).unwrap_or_else(|| r.0.clone());
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => v.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let merged_ips: Vec<String> = groups.iter().filter(|(_, g)| g.len() > 1).flat_map(|(_, g)| g.iter().map(|r| r.0.clone())).collect();
    let mut domains_by_ip: HashMap<String, Vec<String>> = HashMap::new();
    if !merged_ips.is_empty() {
        let rows: Vec<(String, String)> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                r#"WITH {LOOKUPS},
                    pairs AS MATERIALIZED (SELECT DISTINCT "ClientIp", "Domain" FROM lookups WHERE "ClientIp" = ANY($2))
                   SELECT * FROM pairs WHERE {}"#,
                scope_sql(scope, 3)
            )))
                .bind(s)
                .bind(&merged_ips)
                .bind(&local)
                .fetch_all(&mut *lookups_tx(&ctx).await?)
                .await?;
        for (ip, d) in rows {
            domains_by_ip.entry(ip).or_default().push(d);
        }
    }
    let mut merged: Vec<(String, i64, i64, Ts, Vec<String>)> = groups
        .iter()
        .map(|(_, rows)| {
            let device = normalize_ip(&rows[0].0).and_then(|ip| device_of.get(&ip).cloned());
            let mut sorted = rows.clone();
            sorted.sort_by(|a, b| {
                let ia = device.as_ref().is_some_and(|d| normalize_ip(&a.0).is_some_and(|ip| Some(ip) == d.ipv4));
                let ib = device.as_ref().is_some_and(|d| normalize_ip(&b.0).is_some_and(|ip| Some(ip) == d.ipv4));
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
    let rows: Vec<_> = merged
        .into_iter()
        .map(|(ip, c, d, l, a)| json!({ "clientIp": ip, "queryCount": c, "domainCount": d, "lastSeen": l, "addresses": a }))
        .collect();
    ok(p.slice(rows))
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

async fn queries(State(ctx): State<AppCtx>, _v: Viewer, w: Window, p: Paging<50>, Q(q): Q<QueriesQ>, Q(sq): Q<ScopeQ>) -> ApiResult<Response> {
    let clients: Option<Vec<String>> = q.client.filter(|c| !c.trim().is_empty()).map(|c| parse_client_list(&c));
    let domain = q.domain.filter(|d| !d.trim().is_empty()).map(|d| format!("%{d}%"));
    let qtype = q.type_.filter(|t| !t.trim().is_empty()).map(|t| t.to_uppercase());
    let local = local_name_pattern(&ctx).await?;
    let scope = sq.scope.unwrap_or_default();
    let columns = r#"($2::text[] IS NULL OR "ClientIp" = ANY($2)) AND ($3::text IS NULL OR "Domain" ILIKE $3)
        AND ($4::text IS NULL OR "QueryType" = $4)"#;
    let filter = format!(r#""Timestamp" >= $1 AND {columns}"#);
    // Counting covers the whole window, so it comes from the rollup and is cached while the page
    // polls; the scope regex runs once per name, not per lookup. Unfiltered, it is the stats total.
    let stats_key = stats_key(w.hours, scope, &local);
    // Keyed by the window start in 30-second steps, so a pinned `from` gets its own entry
    let key = format!("dns:queries:count:{}:{scope:?}:{clients:?}:{domain:?}:{qtype:?}:{local}", w.since.timestamp() / 30);
    let unfiltered = clients.is_none() && domain.is_none() && qtype.is_none();
    let cached = ctx.ext.cache.get::<i64>(&key).or_else(|| unfiltered.then(|| ctx.ext.cache.get::<DnsStatsDto>(&stats_key).map(|s| s.total_queries)).flatten());
    let total = match cached {
        Some(t) => t,
        None => {
            let t: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                r#"WITH {LOOKUPS},
                    names AS MATERIALIZED (SELECT "Domain", SUM(cnt) AS n FROM lookups WHERE {columns} GROUP BY "Domain")
                   SELECT COALESCE(SUM(n), 0)::bigint FROM names WHERE {}"#,
                scope_sql(scope, 5)
            )))
                .bind(w.since)
                .bind(&clients)
                .bind(&domain)
                .bind(&qtype)
                .bind(&local)
                .fetch_one(&mut *lookups_tx(&ctx).await?)
                .await?;
            ctx.ext.cache.set(key, t, StdDuration::from_secs(30));
            t
        }
    };
    // The page walks the timestamp index from the newest lookup and stops after one page,
    // so the regex here runs only on the rows it passes
    let items = sqlx::query_as::<_, DnsQueryDto>(sqlx::AssertSqlSafe(format!(
        r#"SELECT "Id","Timestamp","ClientIp","Domain","QueryType" FROM "DnsQueries" WHERE {filter} AND {}
           ORDER BY "Timestamp" DESC OFFSET $6 LIMIT $7"#,
        scope_sql(scope, 5)
    )))
    .bind(w.since)
    .bind(&clients)
    .bind(&domain)
    .bind(&qtype)
    .bind(&local)
    .bind(p.offset())
    .bind(p.size)
    .fetch_all(&ctx.db)
    .await?;
    ok(p.wrap(items, total))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DomainQ {
    domain: Option<String>,
    client: Option<String>,
}

async fn domain_clients(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(q): Q<DomainQ>) -> ApiResult<Response> {
    let rows: Vec<(String, i64, Ts)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS}
           SELECT "ClientIp", SUM(cnt)::bigint, MAX(last_seen) FROM lookups WHERE "Domain" = $2
           GROUP BY "ClientIp" ORDER BY SUM(cnt) DESC"#
    )))
    .bind(w.since)
    .bind(q.domain.unwrap_or_default())
    .fetch_all(&mut *lookups_tx(&ctx).await?)
    .await?;
    ok(rows.into_iter().map(|(ip, c, l)| json!({ "clientIp": ip, "queryCount": c, "lastSeen": l })).collect::<Vec<_>>())
}

async fn client_domains(
    State(ctx): State<AppCtx>,
    _v: Viewer,
    w: Window,
    p: Paging<50>,
    Q(q): Q<DomainQ>,
    Q(sq): Q<ScopeQ>,
) -> ApiResult<Response> {
    let ips = parse_client_list(&q.client.unwrap_or_default());
    if ips.is_empty() {
        return ok(Vec::<()>::new());
    }
    let rows: Vec<(String, i64, String, Ts)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS},
            grouped AS MATERIALIZED (
                SELECT "Domain", "QueryType", SUM(cnt) AS cnt, MAX(last_seen) AS last_seen
                FROM lookups WHERE "ClientIp" = ANY($3)
                GROUP BY "Domain", "QueryType"
            ),
            pairs AS (SELECT * FROM grouped WHERE {}),
            ranked AS (SELECT *, ROW_NUMBER() OVER (PARTITION BY "Domain" ORDER BY cnt DESC, "QueryType") AS "Rank" FROM pairs),
            domain_totals AS (SELECT "Domain", CAST(SUM(cnt) AS BIGINT) AS "QueryCount", MAX(last_seen) AS "LastSeen" FROM pairs GROUP BY "Domain")
            SELECT d."Domain", d."QueryCount", r."QueryType" AS "TopQueryType", d."LastSeen"
            FROM domain_totals d JOIN ranked r ON r."Domain" = d."Domain" AND r."Rank" = 1
            ORDER BY d."QueryCount" DESC LIMIT $2"#,
        scope_sql(sq.scope.unwrap_or_default(), 4)
    )))
    .bind(w.since)
    .bind(p.size)
    .bind(&ips)
    .bind(local_name_pattern(&ctx).await?)
    .fetch_all(&mut *lookups_tx(&ctx).await?)
    .await?;
    ok(rows
        .into_iter()
        .map(|(d, c, t, l)| json!({ "domain": d, "queryCount": c, "topQueryType": t, "lastSeen": l }))
        .collect::<Vec<_>>())
}

async fn query_types(State(ctx): State<AppCtx>, _v: Viewer, w: Window) -> ApiResult<Response> {
    let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS} SELECT "QueryType", SUM(cnt)::bigint FROM lookups GROUP BY "QueryType" ORDER BY SUM(cnt) DESC"#
    )))
    .bind(w.since)
    .fetch_all(&mut *lookups_tx(&ctx).await?)
    .await?;
    ok(rows.into_iter().map(|(t, c)| json!({ "type": t, "count": c })).collect::<Vec<_>>())
}

const LIVE_NEIGHBOR_KEY: &str = "dns:client-names:live-neighbors";

async fn client_names(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let dir = ctx.clients.get().await;
    let mut order: Vec<String> = vec![];
    let mut map: HashMap<String, String> = HashMap::new();
    let add = |k: String, v: String, order: &mut Vec<String>, map: &mut HashMap<String, String>| {
        if let std::collections::hash_map::Entry::Vacant(e) = map.entry(k) {
            order.push(e.key().clone());
            e.insert(v);
        }
    };
    for (addr, c) in dir.addresses() {
        if c.has_name
            && let Some(ip) = normalize_ip(addr)
        {
            add(ip, c.name.clone(), &mut order, &mut map);
        }
    }
    let neighbors: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT "RemoteIp","RemoteIdentity" FROM "TopologyLinks" WHERE "RemoteIp" IS NOT NULL AND "RemoteIdentity" IS NOT NULL"#,
    )
    .fetch_all(&ctx.db)
    .await?;
    for (ip, id) in neighbors {
        let (Some(ip), Some(id)) = (ip.as_deref().and_then(normalize_ip), id.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())) else {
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
    let devices: Vec<Device> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')"#
    )))
    .fetch_all(&ctx.db)
    .await
    .unwrap_or_default();
    for d in devices {
        let pw = ctx.creds.unprotect(&d.encrypted_password);
        if pw.trim().is_empty() {
            continue;
        }
        let r: anyhow::Result<()> = async {
            let tls = TlsSettings::for_device_pinned_only(&d)?;
            let mut c = RouterOsClient::connect(&d.host, d.port as u16, StdDuration::from_secs(5), &tls).await?;
            c.login(&d.username, &pw).await?;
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
                if let Some(k) = ip.as_deref().and_then(normalize_ip) {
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
                    let Some(k) = ip.as_deref().and_then(normalize_ip) else { continue };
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
            tracing::debug!("DNS client-name live neighbor lookup failed for {}:{}: {e}", d.host, d.port);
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

#[cfg(test)]
mod tests {
    #[test]
    fn local_pattern_escapes_dots_and_skips_invalid_entries() {
        assert_eq!(super::local_pattern(&[]), super::LOCAL_NAME_RE);
        let p = super::local_pattern(&["example.org".into(), "a'b".into(), "lab.example.net".into()]);
        assert!(p.ends_with(r"|(^|\.)(example\.org|lab\.example\.net)$"), "{p}");
        assert!(!p.contains('\''));
    }
}
