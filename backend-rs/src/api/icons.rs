//! /api/v1/icons — favicon proxy with in-memory + database cache.

use std::sync::{Arc, LazyLock};
use std::time::Duration as StdDuration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use chrono::{Duration, Utc};
use dashmap::DashMap;
use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use parking_lot::RwLock;
use regex::Regex;
use serde_json::json;

use crate::auth::Admin;
use crate::error::{ApiResult, ok};
use crate::services::net::{ICON_FETCH_GATE, is_public_ip};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/icons/cache", delete(clear_cache))
        .route("/api/v1/icons/cache/stats", get(cache_stats))
        .route("/api/v1/icons/resolve/{*name}", get(resolve))
        .route("/api/v1/icons/{domain}", get(get_icon))
}

#[derive(Clone, Debug)]
pub struct CachedIcon {
    data: Arc<Vec<u8>>,
    content_type: String,
}

impl CachedIcon {
    fn missing() -> Self {
        CachedIcon { data: Arc::new(vec![]), content_type: String::new() }
    }
    fn is_missing(&self) -> bool {
        self.data.is_empty() && self.content_type.is_empty()
    }
}

// Transparent, with a mid-grey globe, so it reads on the dark and the light theme alike
const BUILTIN_FALLBACK: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">
  <circle cx="16" cy="16" r="11" fill="none" stroke="#8b94a3" stroke-width="2.2"/>
  <path d="M5 16h22M16 5c3.8 3.9 3.8 18.1 0 22M16 5c-3.8 3.9-3.8 18.1 0 22" fill="none" stroke="#8b94a3" stroke-width="2.2" stroke-linecap="round"/>
</svg>"##;

static DEFAULT_GLOBE: LazyLock<RwLock<(bool, Option<Arc<Vec<u8>>>)>> = LazyLock::new(|| RwLock::new((false, None)));
static IN_FLIGHT: LazyLock<DashMap<String, Shared<BoxFuture<'static, Option<CachedIcon>>>>> = LazyLock::new(DashMap::new);
static NOISE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(inc|corp|co|ltd|llc|gmbh|ag|sa|srl|bv|pty|plc|group|holding|solutions|technology|technologies|electronics|electric|communication|communications|networks|systems|industries|industrial|precision|international|company|server|computing|computer|semiconductor|devices|digital)\b").unwrap()
});
static EMBEDDED_IP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{1,3}[-.]\d{1,3}[-.]\d{1,3}[-.]\d{1,3}").unwrap());
/// These endpoints are open (an `<img>` cannot send a token) and fetch from whatever domain is named, so the
/// client only ever connects to public addresses: names are checked after resolving them, which also covers
/// redirects and DNS rebinding, and addresses in URLs are refused.
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(StdDuration::from_secs(5))
        .user_agent(crate::services::net::USER_AGENT.as_str())
        .pool_max_idle_per_host(1)
        .dns_resolver(PublicDns)
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() > 5 || !is_fetchable(a.url()) { a.stop() } else { a.follow() }
        }))
        .build()
        .expect("icon HTTP client")
});

/// Resolves names to their public addresses only.
#[derive(Clone)]
struct PublicDns;

impl reqwest::dns::Resolve for PublicDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<std::net::SocketAddr> = found.filter(|a| is_public_ip(&a.ip())).collect();
            if public.is_empty() {
                return Err(format!("{} has no public address", name.as_str()).into());
            }
            Ok(Box::new(public.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// HTTPS to a host name on the default port. Addresses (also the short forms like "127.1", which URL parsing
/// expands) never reach the resolver above.
fn is_fetchable(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.domain().is_some() && url.port().is_none()
}

/// Larger than any sensible favicon.
const MAX_ICON_BYTES: usize = 512 * 1024;

/// The media type to serve an icon with, or `None` for anything but an image: it comes from a third party
/// and is served from our own origin, where an HTML page could act as the signed-in user.
fn icon_type(content_type: &str) -> Option<String> {
    let ct = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    ct.starts_with("image/").then_some(ct)
}

async fn read_limited(mut r: reqwest::Response) -> Option<Vec<u8>> {
    let mut out = vec![];
    while let Some(chunk) = r.chunk().await.ok()? {
        if out.len() + chunk.len() > MAX_ICON_BYTES {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some(out)
}

/// Names that only exist inside a network. They have no public icon, and looking one up would tell the
/// icon services about them.
const LOCAL_SUFFIXES: &[&str] = &[
    ".loc", ".local", ".lan", ".internal", ".intranet", ".private", ".corp", ".home", ".localdomain", ".localhost", ".arpa", ".test", ".invalid",
];

fn is_local_name(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_lowercase();
    !d.contains('.') || LOCAL_SUFFIXES.iter().any(|s| d.ends_with(s))
}

const NO_WEBSITE_SUFFIXES: &[&str] = &[
    ".int", ".compute.amazonaws.com",
    ".cloudfront.net", ".akamaitechnologies.com", ".akamaiedge.net", ".akadns.net", ".1e100.net", ".googleusercontent.com", ".mcast.net",
    ".root-servers.net", ".cloudapp.azure.com", ".fastly.net", ".awsglobalaccelerator.com", ".anchors.atlas.ripe.net",
];

pub fn might_serve_own_favicon(domain: &str) -> bool {
    let d = domain.to_lowercase();
    !is_local_name(&d) && !EMBEDDED_IP_RE.is_match(&d) && !NO_WEBSITE_SUFFIXES.iter().any(|s| d.ends_with(s))
}

fn guess_vendor_domain(vendor: &str) -> Option<String> {
    let cleaned = NOISE_RE.replace_all(vendor, "").replace([',', '.', '(', ')'], " ");
    let first = cleaned.split(' ').map(str::trim).find(|w| w.chars().count() > 1)?;
    let g = first.to_lowercase();
    let n = g.chars().count();
    if !(2..=30).contains(&n) {
        return None;
    }
    Some(format!("{g}.com"))
}

fn is_default(data: &[u8]) -> bool {
    DEFAULT_GLOBE.read().1.as_ref().is_some_and(|g| g.as_slice() == data)
}

fn file(icon: &CachedIcon, max_age: u32) -> Response {
    let mut r = (*icon.data).clone().into_response();
    if let Ok(v) = HeaderValue::from_str(&icon.content_type) {
        r.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    cache_header(&mut r, max_age);
    r
}

fn cache_header(r: &mut Response, max_age: u32) {
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_str(&format!("public,max-age={max_age}")).unwrap());
}

fn status(s: StatusCode, max_age: u32) -> Response {
    let mut r = s.into_response();
    cache_header(&mut r, max_age);
    r
}

async fn get_icon(State(ctx): State<AppCtx>, Path(domain): Path<String>) -> Response {
    if domain.trim().is_empty() || domain.chars().count() > 253 || !domain.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') {
        return status(StatusCode::BAD_REQUEST, 86400);
    }
    match fetch_favicon(&ctx, &domain).await {
        Some(i) => file(&i, 86400),
        None => status(StatusCode::NOT_FOUND, 86400),
    }
}

async fn resolve(State(ctx): State<AppCtx>, Path(name): Path<String>) -> Response {
    const MAX_AGE: u32 = 604800;
    if name.trim().is_empty() || name.chars().count() > 300 {
        return status(StatusCode::BAD_REQUEST, MAX_AGE);
    }
    let key = format!("icon-resolve:{}", name.to_lowercase());
    if let Some(c) = ctx.ext.cache.get::<CachedIcon>(&key) {
        return file(&c, MAX_AGE);
    }
    let ttl = StdDuration::from_secs(7 * 86400);
    if let Some(d) = ctx.icons.icon_domain(&name).map(str::to_string)
        && let Some(i) = fetch_favicon(&ctx, &d).await
    {
        ctx.ext.cache.set(key, i.clone(), ttl);
        return file(&i, MAX_AGE);
    }
    for d in [ctx.icons.vendor_domain(&name).map(str::to_string), guess_vendor_domain(&name)].into_iter().flatten() {
        if let Some(i) = fetch_favicon(&ctx, &d).await
            && !is_default(&i.data)
        {
            ctx.ext.cache.set(key, i.clone(), ttl);
            return file(&i, MAX_AGE);
        }
    }
    let fallback = default_favicon(&ctx).await;
    ctx.ext.cache.set(key, fallback.clone(), ttl);
    file(&fallback, MAX_AGE)
}

async fn default_favicon(ctx: &AppCtx) -> CachedIcon {
    let globe = || DEFAULT_GLOBE.read().1.clone().filter(|g| !g.is_empty());
    if let Some(g) = globe() {
        return CachedIcon { data: g, content_type: "image/png".into() };
    }
    let _ = fetch_favicon(ctx, "this-domain-does-not-exist.invalid").await;
    match globe() {
        Some(g) => CachedIcon { data: g, content_type: "image/png".into() },
        None => CachedIcon { data: Arc::new(BUILTIN_FALLBACK.as_bytes().to_vec()), content_type: "image/svg+xml".into() },
    }
}

async fn fetch_favicon(ctx: &AppCtx, domain: &str) -> Option<CachedIcon> {
    let key = format!("favicon:{domain}");
    if let Some(c) = ctx.ext.cache.get::<CachedIcon>(&key) {
        return if c.is_missing() { None } else { Some(c) };
    }
    let row: Option<(Vec<u8>, String, chrono::DateTime<Utc>)> =
        sqlx::query_as(r#"SELECT "Data","ContentType","ExpiresAt" FROM "IconCacheEntries" WHERE "CacheKey" = $1 LIMIT 1"#)
            .bind(&key)
            .fetch_optional(&ctx.db)
            .await
            .ok()
            .flatten();
    if let Some((data, ct, exp)) = row {
        let now = Utc::now();
        // Rows cached before only images were accepted are fetched again
        if exp > now && (data.is_empty() || icon_type(&ct).is_some()) {
            if data.is_empty() {
                ctx.ext.cache.set(key, CachedIcon::missing(), (exp - now).to_std().unwrap_or_default());
                return None;
            }
            let icon = CachedIcon { data: Arc::new(data), content_type: ct };
            ctx.ext.cache.set(key, icon.clone(), StdDuration::from_secs(86400));
            return Some(icon);
        }
    }
    let fut = {
        let entry = IN_FLIGHT.entry(key.clone()).or_insert_with(|| {
            let c = ctx.clone();
            let (d, k) = (domain.to_string(), key.clone());
            let handle = tokio::spawn(async move {
                let r = fetch_upstream(&c, &d, &k).await;
                IN_FLIGHT.remove(&k);
                r
            });
            async move { handle.await.ok().flatten() }.boxed().shared()
        });
        entry.value().clone()
    };
    fut.await
}

async fn fetch_upstream(ctx: &AppCtx, domain: &str, key: &str) -> Option<CachedIcon> {
    let _permit = ICON_FETCH_GATE.acquire().await.ok()?;
    let loaded = DEFAULT_GLOBE.read().0;
    if !loaded {
        let mut globe = None;
        if let Ok(r) = HTTP.get("https://www.google.com/s2/favicons?domain=this-domain-does-not-exist.invalid&sz=32").send().await
            && r.status().is_success()
        {
            globe = r.bytes().await.ok().map(|b| Arc::new(b.to_vec()));
        }
        *DEFAULT_GLOBE.write() = (true, globe);
    }
    if is_local_name(domain) {
        return None;
    }
    let enc = urlencoding::encode(domain).into_owned();
    let providers = [
        ("google", format!("https://www.google.com/s2/favicons?domain={enc}&sz=32"), true),
        ("duckduckgo", format!("https://icons.duckduckgo.com/ip3/{enc}.ico"), false),
        ("direct", format!("https://{domain}/favicon.ico"), false),
    ];
    let mut answered = false;
    for (name, url, check_default) in providers {
        if name == "direct" && !might_serve_own_favicon(domain) {
            continue;
        }
        if !url.parse().is_ok_and(|u| is_fetchable(&u)) {
            continue;
        }
        let Ok(resp) = HTTP.get(&url).send().await else { continue };
        answered = true;
        if !resp.status().is_success() {
            continue;
        }
        let Some(ct) = icon_type(resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("image/png")) else { continue };
        let Some(bytes) = read_limited(resp).await else { continue };
        if bytes.is_empty() || (check_default && is_default(&bytes)) {
            continue;
        }
        let icon = CachedIcon { data: Arc::new(bytes), content_type: ct };
        ctx.ext.cache.set(key, icon.clone(), StdDuration::from_secs(86400));
        upsert_db(ctx, key, &icon.data, &icon.content_type, false).await;
        return Some(icon);
    }
    if answered {
        ctx.ext.cache.set(key, CachedIcon::missing(), StdDuration::from_secs(86400));
        upsert_db(ctx, key, &[], "", true).await;
    } else {
        ctx.ext.cache.set(key, CachedIcon::missing(), StdDuration::from_secs(600));
    }
    None
}

async fn upsert_db(ctx: &AppCtx, key: &str, data: &[u8], ct: &str, missing: bool) {
    let expires = if missing {
        Utc::now() + Duration::days(1)
    } else {
        let days = crate::services::retention::ICON_CACHE.load_days(&ctx.db).await;
        Utc::now() + Duration::days(days as i64)
    };
    let _ = sqlx::query(
        r#"INSERT INTO "IconCacheEntries" ("CacheKey","Data","ContentType","FetchedAt","ExpiresAt") VALUES ($1,$2,$3,$4,$5)
           ON CONFLICT ("CacheKey") DO UPDATE SET "Data"=EXCLUDED."Data","ContentType"=EXCLUDED."ContentType","FetchedAt"=EXCLUDED."FetchedAt","ExpiresAt"=EXCLUDED."ExpiresAt""#,
    )
    .bind(key)
    .bind(data)
    .bind(ct)
    .bind(Utc::now())
    .bind(expires)
    .execute(&ctx.db)
    .await;
}

async fn clear_cache(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    ctx.ext.cache.clear();
    *DEFAULT_GLOBE.write() = (false, None);
    let n = sqlx::query(r#"DELETE FROM "IconCacheEntries""#).execute(&ctx.db).await?.rows_affected();
    ok(json!({ "deleted": n }))
}

async fn cache_stats(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let (total, expired): (i64, i64) =
        sqlx::query_as(r#"SELECT COUNT(*)::bigint, COUNT(*) FILTER (WHERE "ExpiresAt" < now())::bigint FROM "IconCacheEntries""#).fetch_one(&ctx.db).await?;
    ok(json!({ "total": total, "expired": expired, "valid": total - expired }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_images_are_served() {
        assert_eq!(icon_type("image/svg+xml; charset=utf-8").as_deref(), Some("image/svg+xml"));
        assert_eq!(icon_type("Image/X-Icon").as_deref(), Some("image/x-icon"));
        for ct in ["text/html", "text/html; x=image/png", "application/javascript", ""] {
            assert_eq!(icon_type(ct), None, "{ct}");
        }
    }

    #[test]
    fn only_https_host_names_are_fetched() {
        let ok = |u: &str| is_fetchable(&u.parse().unwrap());
        assert!(ok("https://github.com/favicon.ico"));
        for u in [
            "http://github.com/favicon.ico", "https://127.0.0.1/favicon.ico", "https://127.1/favicon.ico", "https://0x7f.1/favicon.ico",
            "https://2130706433/favicon.ico", "https://[::1]/favicon.ico", "https://github.com:8443/favicon.ico",
        ] {
            assert!(!ok(u), "{u}");
        }
    }

    #[tokio::test]
    async fn names_of_internal_hosts_do_not_resolve() {
        use reqwest::dns::Resolve;
        assert!(PublicDns.resolve("localhost".parse().unwrap()).await.is_err());
    }

    #[test]
    fn local_names_are_not_looked_up() {
        for d in ["router", "nas.lan", "NAS.Home.LAN", "nas.lan.", "fw01.corp.internal", "fw01.corp", "wiki.intranet", "db.private", "app.localhost", "app.test", "printer.local", "host.home.arpa", "home.arpa"] {
            assert!(is_local_name(d), "{d}");
        }
        for d in ["quad9.net", "dns.quad9.net", "who.int", "lan.example.com", "d111.cloudfront.net"] {
            assert!(!is_local_name(d), "{d}");
        }
    }

    #[test]
    fn might_serve_own_favicon_skips_infrastructure_hostnames() {
        let cases = [
            // Real sites keep the direct favicon.ico attempt
            ("github.com", true),
            ("telekom.de", true),
            ("eu.battle.net", true),
            // Hostnames from network traffic that never serve a site of their own
            ("gw01.example.loc", false),
            ("a.root-servers.net", false),
            ("ec2-18-185-31-196.eu-central-1.compute.amazonaws.com", false),
            ("172-238-118-237.ip.linodeusercontent.com", false),
            ("93.243.107.34.bc.googleusercontent.com", false),
            ("lcfrai-in-f188.1e100.net", false),
            ("server-13-226-155-100.dus51.r.cloudfront.net", false),
            ("mdns.mcast.net", false),
            ("unifi01.example.loc", false),
            ("localhost", false),
        ];
        for (domain, expected) in cases {
            assert_eq!(might_serve_own_favicon(domain), expected, "{domain}");
        }
    }
}
