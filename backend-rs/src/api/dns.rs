//! /api/v1/dns

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use futures::StreamExt;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{OnceCell, Semaphore, SemaphorePermit};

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
        .route("/api/v1/dns/domain-info", get(domain_info).post(domain_infos))
        .route("/api/v1/dns/categories", post(categories))
}

#[derive(Deserialize)]
struct DomainsDto {
    domains: Vec<String>,
}

/// Most domains one categories request may name (the DNS page asks for one page of names at a time).
const MAX_CATEGORY_DOMAINS: usize = 500;

/// The application and content category of each domain the traffic signatures know, by the name as given.
/// Works offline: nothing is looked up outside MikroNet.
async fn categories(_v: Viewer, Body(d): Body<DomainsDto>) -> ApiResult<Response> {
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

async fn local_name_pattern(ctx: &AppCtx) -> anyhow::Result<String> {
    let list = crate::services::settings::get_list(&ctx.db, crate::api::settings::DNS_LOCAL_DOMAINS_KEY).await?.unwrap_or_default();
    Ok(local_pattern(&list))
}

/// The lookups of one name by one client in a window.
pub struct Pair {
    pub domain: String,
    pub client: String,
    pub count: i64,
    pub last_seen: Ts,
}

/// How long the grouped lookups of a window are shared. Shorter than the DNS page's polling (15 s), so every
/// refresh of the page shows new numbers.
const PAIRS_TTL: StdDuration = StdDuration::from_secs(10);
/// Most name/client pairs read for a window, the busiest first. Names come from the network, so a flood of
/// made-up ones must not fill the memory; a home network has some 5,000 pairs a day.
const MAX_PAIRS: i64 = 200_000;
/// Most windows kept at once, for the same reason.
const MAX_WINDOWS: usize = 3;
/// Most windows loaded at once.
static PAIR_LOADS: Semaphore = Semaphore::const_new(2);
/// Longest wait for another window to finish loading, as long as for a database connection.
const PAIR_LOAD_WAIT: StdDuration = StdDuration::from_secs(30);

type SharedPairs = Arc<OnceCell<Arc<Vec<Pair>>>>;

/// The grouped lookups of the windows asked for last.
#[derive(Default)]
pub struct RecentPairs(std::sync::Mutex<Vec<(String, Instant, SharedPairs)>>);

impl RecentPairs {
    /// The place for a window's pairs, the same one for everybody who asks within [`PAIRS_TTL`] or while they load.
    fn window(&self, key: String, now: Instant) -> SharedPairs {
        let mut windows = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        windows.retain(|(_, since, pairs)| now.duration_since(*since) < PAIRS_TTL || !pairs.initialized());
        if let Some((_, _, pairs)) = windows.iter().find(|(k, ..)| *k == key) {
            return pairs.clone();
        }
        if windows.len() == MAX_WINDOWS {
            windows.remove(0);
        }
        let pairs = SharedPairs::default();
        windows.push((key, now, pairs.clone()));
        pairs
    }
}

/// Every name and client of the window. The page asks for its totals, lists and category sample at once and
/// all of them are made from this, so requests for the same window share one query. It runs in a task of its
/// own: a request that goes away doesn't take it from the others.
async fn pairs<const D: u32>(ctx: &AppCtx, w: &Window<D>) -> anyhow::Result<Arc<Vec<Pair>>> {
    let (key, since) = if w.pinned {
        (w.since.to_rfc3339(), w.since)
    } else {
        // In whole minutes, so windows that are nearly the same count as one
        let minutes = (w.hours * 60.0).round() as i64;
        (format!("{minutes} min"), chrono::Utc::now() - chrono::Duration::minutes(minutes))
    };
    let shared = ctx.ext.dns_pairs.window(key, Instant::now());
    let db = ctx.db.clone();
    let load = async move || {
        let _permit = tokio::time::timeout(PAIR_LOAD_WAIT, PAIR_LOADS.acquire()).await??;
        let pairs = load_pairs(&db, since, MAX_PAIRS).await?;
        if pairs.len() as i64 == MAX_PAIRS {
            tracing::warn!("At least {MAX_PAIRS} DNS name and client pairs since {since}: the DNS page counts only the busiest");
        }
        anyhow::Ok(Arc::new(pairs))
    };
    tokio::spawn(async move { shared.get_or_try_init(load).await.cloned() }).await?
}

/// The `limit` busiest name/client pairs since `since`.
pub async fn load_pairs(db: &sqlx::PgPool, since: Ts, limit: i64) -> anyhow::Result<Vec<Pair>> {
    let rows: Vec<(String, String, i64, Ts)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {LOOKUPS} SELECT "Domain", "ClientIp", SUM(cnt)::bigint, MAX(last_seen) FROM lookups
           GROUP BY "Domain", "ClientIp" ORDER BY SUM(cnt) DESC LIMIT $2"#
    )))
    .bind(since)
    .bind(limit)
    .fetch_all(&mut *crate::db::begin_without_jit(db).await?)
    .await?;
    Ok(rows.into_iter().map(|(domain, client, count, last_seen)| Pair { domain, client, count, last_seen }).collect())
}

/// The pairs whose name is in `scope`; `local` is the pattern from `local_pattern`, matched like `scope_sql` does.
fn in_scope<'a>(pairs: &'a [Pair], scope: Scope, local: &str) -> anyhow::Result<Vec<&'a Pair>> {
    if scope == Scope::All {
        return Ok(pairs.iter().collect());
    }
    let local = RegexBuilder::new(local).case_insensitive(true).build()?;
    Ok(pairs.iter().filter(|p| local.is_match(&p.domain) == (scope == Scope::Local)).collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DnsStatsDto {
    total_queries: i64,
    unique_clients: usize,
    unique_domains: usize,
    queries_per_minute: f64,
}

async fn stats(State(ctx): State<AppCtx>, _v: Viewer, w: Window, Q(sq): Q<ScopeQ>) -> ApiResult<Response> {
    let all = pairs(&ctx, &w).await?;
    let found = in_scope(&all, sq.scope.unwrap_or_default(), &local_name_pattern(&ctx).await?)?;
    let total: i64 = found.iter().map(|p| p.count).sum();
    ok(DnsStatsDto {
        total_queries: total,
        unique_clients: found.iter().map(|p| &p.client).collect::<HashSet<_>>().len(),
        unique_domains: found.iter().map(|p| &p.domain).collect::<HashSet<_>>().len(),
        queries_per_minute: total as f64 / (w.hours * 60.0).max(1.0),
    })
}

#[derive(Deserialize)]
struct TopDomainsQ {
    /// Part of the domain name
    search: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TopDomainDto<'a> {
    domain: &'a str,
    query_count: i64,
    client_count: i32,
    last_seen: Ts,
}

async fn top_domains(
    State(ctx): State<AppCtx>,
    _v: Viewer,
    w: Window,
    p: Paging<50>,
    Q(q): Q<TopDomainsQ>,
    Q(sq): Q<ScopeQ>,
) -> ApiResult<Response> {
    let search = q.search.map(|s| s.trim().to_lowercase()).unwrap_or_default();
    let all = pairs(&ctx, &w).await?;
    let mut domains: HashMap<&str, TopDomainDto> = HashMap::new();
    for r in in_scope(&all, sq.scope.unwrap_or_default(), &local_name_pattern(&ctx).await?)? {
        if !search.is_empty() && !r.domain.to_lowercase().contains(&search) {
            continue;
        }
        let d = domains.entry(&r.domain).or_insert(TopDomainDto { domain: &r.domain, query_count: 0, client_count: 0, last_seen: r.last_seen });
        d.query_count += r.count;
        d.client_count += 1;
        d.last_seen = d.last_seen.max(r.last_seen);
    }
    let mut rows: Vec<_> = domains.into_values().collect();
    rows.sort_unstable_by(|a, b| b.query_count.cmp(&a.query_count).then(a.domain.cmp(b.domain)));
    ok(p.slice(rows))
}

struct DeviceAddresses {
    key: String,
    ipv4: Option<String>,
}

async fn ip_to_device(ctx: &AppCtx) -> anyhow::Result<HashMap<String, Arc<DeviceAddresses>>> {
    let rows: Vec<(String, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(r#"SELECT "MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6" FROM "Clients""#).fetch_all(&ctx.db).await?;
    let mut map = HashMap::new();
    for (mac, ip4, ip6, ll) in rows {
        let ipv4 = ip4.as_deref().and_then(normalize_ip);
        let d = Arc::new(DeviceAddresses { key: mac.to_uppercase(), ipv4: ipv4.clone() });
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

/// A row of the top clients: a device with all its addresses, or an address of no known device.
struct ClientLookups<'a> {
    ipv4: Option<&'a str>,
    /// Lookups per address
    addresses: HashMap<&'a str, i64>,
    domains: HashSet<&'a str>,
    last_seen: Ts,
}

async fn top_clients(State(ctx): State<AppCtx>, _v: Viewer, w: Window, p: Paging<20>, Q(sq): Q<ScopeQ>) -> ApiResult<Response> {
    let all = pairs(&ctx, &w).await?;
    let device_of = ip_to_device(&ctx).await?;
    let mut clients: HashMap<&str, ClientLookups> = HashMap::new();
    for r in in_scope(&all, sq.scope.unwrap_or_default(), &local_name_pattern(&ctx).await?)? {
        let device = normalize_ip(&r.client).and_then(|ip| device_of.get(&ip));
        let c = clients.entry(device.map_or(&r.client, |d| &d.key)).or_insert_with(|| ClientLookups {
            ipv4: device.and_then(|d| d.ipv4.as_deref()),
            addresses: HashMap::new(),
            domains: HashSet::new(),
            last_seen: r.last_seen,
        });
        *c.addresses.entry(&r.client).or_default() += r.count;
        c.domains.insert(&r.domain);
        c.last_seen = c.last_seen.max(r.last_seen);
    }
    let mut rows: Vec<(Vec<&str>, i64, ClientLookups)> = clients
        .into_values()
        .map(|c| {
            // The device's IPv4 address names it, then its busiest address
            let mut addresses: Vec<(&str, i64)> = c.addresses.iter().map(|(a, n)| (*a, *n)).collect();
            addresses.sort_by_key(|(a, n)| (c.ipv4.is_none() || normalize_ip(a).as_deref() != c.ipv4, -n, *a));
            (addresses.iter().map(|(a, _)| *a).collect(), addresses.iter().map(|(_, n)| n).sum(), c)
        })
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0[0].cmp(b.0[0])));
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(a, n, c)| json!({ "clientIp": a[0], "queryCount": n, "domainCount": c.domains.len(), "lastSeen": c.last_seen, "addresses": a }))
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
    // Counting covers the whole window. Unfiltered, it is the total of the shared lookups; filtered, it comes
    // from the rollup, with the scope regex run once per name, and is cached while the page polls
    let total = if clients.is_none() && domain.is_none() && qtype.is_none() {
        in_scope(&pairs(&ctx, &w).await?, scope, &local)?.iter().map(|p| p.count).sum()
    } else {
        // Keyed by the window start in 30-second steps, so a pinned `from` gets its own entry
        let key = format!("dns:queries:count:{}:{scope:?}:{clients:?}:{domain:?}:{qtype:?}:{local}", w.since.timestamp() / 30);
        match ctx.ext.cache.get::<i64>(&key) {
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
                .fetch_one(&mut *crate::db::begin_without_jit(&ctx.db).await?)
                .await?;
                ctx.ext.cache.set(key, t, StdDuration::from_secs(30));
                t
            }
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
    // The total may be a few seconds older than the page
    let total = if items.is_empty() { total } else { total.max(p.offset() + items.len() as i64) };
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
    .fetch_all(&mut *crate::db::begin_without_jit(&ctx.db).await?)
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
    .fetch_all(&mut *crate::db::begin_without_jit(&ctx.db).await?)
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
    .fetch_all(&mut *crate::db::begin_without_jit(&ctx.db).await?)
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
    match find_domain_info(&ctx, &domain).await {
        Some(v) => ok(v),
        None => no_content(),
    }
}

/// Most domains one domain-info request may name: each unknown one is a DNS lookup.
const MAX_INFO_DOMAINS: usize = 100;

/// Where the servers of each domain are, by the name as given; domains nothing is known about are left out.
async fn domain_infos(State(ctx): State<AppCtx>, _v: Viewer, Body(d): Body<DomainsDto>) -> ApiResult<Response> {
    if d.domains.len() > MAX_INFO_DOMAINS {
        return Err(ApiError::bad_request(format!("Ask for at most {MAX_INFO_DOMAINS} domains at a time.")));
    }
    let names = d.domains.into_iter().filter(|n| !n.trim().is_empty() && n.len() <= 253);
    let found: HashMap<String, DomainInfoDto> = futures::stream::iter(names)
        .map(|name| {
            let ctx = &ctx;
            async move { find_domain_info(ctx, &name).await.map(|info| (name, info)) }
        })
        .buffer_unordered(16)
        .filter_map(std::future::ready)
        .collect()
        .await;
    ok(found)
}

/// Longest wait for one name, so a name server that doesn't answer can't hold up the rest of the list.
const INFO_LOOKUP_TIMEOUT: StdDuration = StdDuration::from_secs(2);
/// Most lookups at once, for all requests together: each one takes a thread.
const MAX_INFO_LOOKUPS: usize = 32;
static INFO_LOOKUPS: Semaphore = Semaphore::const_new(MAX_INFO_LOOKUPS);

/// A place among the [`MAX_INFO_LOOKUPS`], or `None` when none gets free in time.
async fn lookup_place() -> Option<SemaphorePermit<'static>> {
    tokio::time::timeout(INFO_LOOKUP_TIMEOUT, INFO_LOOKUPS.acquire()).await.ok()?.ok()
}

/// The result of `lookup`, or `None` when it takes longer than [`INFO_LOOKUP_TIMEOUT`]. The system's resolver can't
/// be stopped: a lookup nobody waits for any more goes on, and keeps its `place` until it ends.
async fn answer_in_time<T: Send + 'static>(place: SemaphorePermit<'static>, lookup: impl Future<Output = T> + Send + 'static) -> Option<T> {
    let answer = tokio::spawn(async move {
        let _place = place;
        lookup.await
    });
    tokio::time::timeout(INFO_LOOKUP_TIMEOUT, answer).await.ok()?.ok()
}

/// Logged names are complete: the final dot keeps the resolver from trying them with every search domain first.
fn complete_name(domain: &str) -> String {
    let dot = if domain.ends_with('.') || domain.parse::<std::net::IpAddr>().is_ok() { "" } else { "." };
    format!("{domain}{dot}")
}

async fn find_domain_info(ctx: &AppCtx, domain: &str) -> Option<DomainInfoDto> {
    let key = format!("dns-domain-info:{}", domain.to_lowercase());
    if let Some(c) = ctx.ext.cache.get::<Option<DomainInfoDto>>(&key) {
        return c;
    }
    // Not looked up at all: nothing to remember
    let place = lookup_place().await?;
    let host = complete_name(domain);
    let addrs = answer_in_time(place, async move { tokio::net::lookup_host((host, 0)).await.map_or(vec![], Iterator::collect::<Vec<_>>) }).await;
    let result = addrs.iter().flatten().find_map(|a| ctx.geo.lookup(&a.ip().to_string())).map(|g| DomainInfoDto {
        country_code: g.country_code.clone(),
        country_name: g.country_name.clone().unwrap_or_default(),
        as_name: g.as_name.clone().unwrap_or_default(),
        as_domain: g.as_domain.clone().unwrap_or_default(),
    });
    // A name that timed out may answer next time
    let ttl = if addrs.is_some() { 3600 } else { 300 };
    ctx.ext.cache.set(key, result.clone(), StdDuration::from_secs(ttl));
    result
}

#[cfg(test)]
mod tests {
    use super::{INFO_LOOKUPS, MAX_INFO_LOOKUPS, MAX_WINDOWS, PAIRS_TTL, RecentPairs, answer_in_time, complete_name, lookup_place};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn requests_for_a_window_share_its_pairs_and_only_a_few_windows_are_kept() {
        let recent = RecentPairs::default();
        let now = Instant::now();
        let first = recent.window("0".into(), now);
        assert!(Arc::ptr_eq(&first, &recent.window("0".into(), now)));
        for i in 1..=MAX_WINDOWS {
            recent.window(i.to_string(), now);
        }
        assert_eq!(recent.0.lock().unwrap().len(), MAX_WINDOWS);
        assert!(!Arc::ptr_eq(&first, &recent.window("0".into(), now)), "the oldest made room");
    }

    #[test]
    fn pairs_are_read_again_after_a_while_but_not_while_they_load() {
        let recent = RecentPairs::default();
        let start = Instant::now();
        let first = recent.window("a".into(), start);
        let later = start + PAIRS_TTL + Duration::from_millis(1);
        assert!(Arc::ptr_eq(&first, &recent.window("a".into(), later)), "still loading");
        assert!(first.set(Arc::new(vec![])).is_ok());
        assert!(Arc::ptr_eq(&first, &recent.window("a".into(), start + PAIRS_TTL / 2)));
        assert!(!Arc::ptr_eq(&first, &recent.window("a".into(), later)));
    }

    #[tokio::test]
    async fn a_lookup_without_an_answer_is_given_up_but_keeps_its_place_until_it_ends() {
        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let slow = lookup_place().await.unwrap();
        // One slow name doesn't cost the others their answer
        let other = async { answer_in_time(lookup_place().await?, async { 1 }).await };
        assert_eq!(tokio::join!(answer_in_time(slow, ended), other), (None, Some(1)));

        let rest = INFO_LOOKUPS.acquire_many(MAX_INFO_LOOKUPS as u32 - 1).await.unwrap();
        assert!(lookup_place().await.is_none(), "the slow one still has its place");
        end.send(()).unwrap();
        assert!(lookup_place().await.is_some());
        drop(rest);
    }

    #[test]
    fn names_are_looked_up_as_complete_ones() {
        for (name, expected) in [("example.com", "example.com."), ("example.com.", "example.com."), ("9.9.9.9", "9.9.9.9"), ("2620:fe::fe", "2620:fe::fe")] {
            assert_eq!(complete_name(name), expected);
        }
    }

    #[test]
    fn local_pattern_escapes_dots_and_skips_invalid_entries() {
        assert_eq!(super::local_pattern(&[]), super::LOCAL_NAME_RE);
        let p = super::local_pattern(&["example.org".into(), "a'b".into(), "lab.example.net".into()]);
        assert!(p.ends_with(r"|(^|\.)(example\.org|lab\.example\.net)$"), "{p}");
        assert!(!p.contains('\''));
    }
}
