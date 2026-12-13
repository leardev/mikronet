//! Cloudflare Intel domain categorization with a 7-day database cache.

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};

use crate::models::{CloudflareConfig, DomainCategoryCache};
use crate::state::AppCtx;

/// Stored snake_case without nulls; returned camelCase by the API.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DomainCategory {
    pub id: i32,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub super_category_id: Option<i32>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DomainIntelResult {
    pub domain: String,
    pub categories: Vec<serde_json::Value>,
    pub risk_types: Vec<serde_json::Value>,
    pub popularity_rank: Option<i32>,
    pub risk_score: Option<f64>,
    pub application: Option<String>,
    #[serde(skip)]
    pub raw_categories: Vec<DomainCategory>,
    #[serde(skip)]
    pub raw_risk_types: Vec<DomainCategory>,
}

fn api_cat(c: &DomainCategory) -> serde_json::Value {
    serde_json::json!({ "id": c.id, "name": c.name, "superCategoryId": c.super_category_id })
}

fn result(domain: String, cats: Vec<DomainCategory>, risks: Vec<DomainCategory>, rank: Option<i32>, score: Option<f64>, app: Option<String>) -> DomainIntelResult {
    DomainIntelResult {
        domain,
        categories: cats.iter().map(api_cat).collect(),
        risk_types: risks.iter().map(api_cat).collect(),
        popularity_rank: rank,
        risk_score: score,
        application: app,
        raw_categories: cats,
        raw_risk_types: risks,
    }
}

pub fn normalize(d: &str) -> String {
    d.to_lowercase().trim().trim_end_matches('.').to_string()
}

pub fn is_lookupable(d: &str) -> bool {
    let n = d.chars().count();
    n > 3
        && n <= 253
        && d.contains('.')
        && !d.ends_with(".arpa")
        && !d.ends_with(".local")
        && !d.ends_with(".lan")
        && !d.ends_with(".home.arpa")
        && !d.ends_with(".internal")
}

fn parse_cats(json: &str) -> Vec<DomainCategory> {
    if json.trim().is_empty() {
        return vec![];
    }
    serde_json::from_str(json).unwrap_or_default()
}

fn from_cache(c: &DomainCategoryCache) -> DomainIntelResult {
    result(c.domain.clone(), parse_cats(&c.categories_json), parse_cats(&c.risk_types_json), c.popularity_rank, c.risk_score, c.application.clone())
}

#[derive(Deserialize, Default)]
struct CfResponse {
    #[serde(default)]
    success: bool,
    result: Option<CfResult>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CfResult {
    content_categories: Option<Vec<DomainCategory>>,
    inherited_content_categories: Option<Vec<DomainCategory>>,
    risk_type: Option<Vec<DomainCategory>>,
    risk_types: Option<Vec<DomainCategory>>,
    inherited_risk_types: Option<Vec<DomainCategory>>,
    popularity_rank: Option<i32>,
    risk_score: Option<f64>,
    application: Option<CfApp>,
}

#[derive(Deserialize, Default)]
struct CfApp {
    name: Option<String>,
}

fn distinct_by_id(v: impl IntoIterator<Item = DomainCategory>) -> Vec<DomainCategory> {
    let mut out: Vec<DomainCategory> = vec![];
    for c in v {
        if !out.iter().any(|o| o.id == c.id) {
            out.push(c);
        }
    }
    out
}

pub fn parse(domain: &str, json: &str) -> Option<DomainIntelResult> {
    let r: CfResponse = serde_json::from_str(json).ok()?;
    if !r.success {
        return None;
    }
    let r = r.result?;
    let cats = distinct_by_id(r.content_categories.unwrap_or_default().into_iter().chain(r.inherited_content_categories.unwrap_or_default()));
    let all_risk = distinct_by_id(
        r.risk_type.unwrap_or_default().into_iter().chain(r.risk_types.unwrap_or_default()).chain(r.inherited_risk_types.unwrap_or_default()),
    );
    let specific: Vec<DomainCategory> = all_risk.iter().filter(|c| c.super_category_id.is_some()).cloned().collect();
    let risks = if specific.is_empty() { all_risk } else { specific };
    Some(result(domain.to_string(), cats, risks, r.popularity_rank, r.risk_score, r.application.and_then(|a| a.name)))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(StdDuration::from_secs(10)).build().unwrap_or_default()
}

/// Tries one lookup with the given credentials; the error says what Cloudflare refused, for the admin.
pub async fn test_connection(account: &str, token: &str) -> Result<(), String> {
    let r = client()
        .get(format!("https://api.cloudflare.com/client/v4/accounts/{}/intel/domain?domain=cloudflare.com", urlencoding::encode(account)))
        .bearer_auth(token)
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|e| {
            tracing::warn!("Cloudflare API connection test failed: {e}");
            "Couldn't reach Cloudflare. Check the server's internet connection.".to_string()
        })?;
    let status = r.status();
    if status.is_success() {
        return Ok(());
    }
    let body = r.text().await.unwrap_or_default();
    Err(refusal(status, &body).unwrap_or_else(|| format!("Cloudflare answered with an error (HTTP {}). Try again later.", status.as_u16())))
}

/// What one Intel lookup gave: an answer, a definite "nothing known", Cloudflare refusing every lookup
/// (quota, token, rate limit), or a failure of this one request to retry later.
enum Lookup {
    Found(DomainIntelResult),
    NoData,
    Refused(String),
    Failed,
}

/// Error codes in Cloudflare's response envelope, `{"errors":[{"code":10403,…}]}`.
fn error_codes(body: &str) -> Vec<i64> {
    #[derive(Deserialize)]
    struct Envelope {
        #[serde(default)]
        errors: Vec<CfError>,
    }
    #[derive(Deserialize)]
    struct CfError {
        code: Option<i64>,
    }
    serde_json::from_str::<Envelope>(body).map(|e| e.errors.into_iter().filter_map(|e| e.code).collect()).unwrap_or_default()
}

/// Cloudflare's code for "intel.api_domain_limit exceeded": the account's monthly Intel quota is used up.
const QUOTA_EXCEEDED: i64 = 10403;

/// Why Cloudflare refuses lookups for the whole account, worded for the admin; None for other errors.
fn refusal(status: reqwest::StatusCode, body: &str) -> Option<String> {
    use reqwest::StatusCode as S;
    match status {
        S::FORBIDDEN if error_codes(body).contains(&QUOTA_EXCEEDED) => {
            Some("The account's Intel lookup quota is used up. Check the Intel plan and usage in Cloudflare.".into())
        }
        S::TOO_MANY_REQUESTS => Some("Cloudflare's rate limit was reached.".into()),
        S::UNAUTHORIZED | S::FORBIDDEN => {
            Some("Cloudflare rejected the API token. It needs Intel Read permission for this account.".into())
        }
        _ => None,
    }
}

/// Only a successful answer without data, or 404, is definite; outages and timeouts are not remembered,
/// so a domain first seen while Cloudflare fails is looked up again (the IDS relies on that).
fn outcome(domain: &str, status: reqwest::StatusCode, body: Option<&str>) -> Lookup {
    if status.is_success() {
        match body {
            Some(b) => parse(domain, b).map_or(Lookup::NoData, Lookup::Found),
            None => Lookup::Failed,
        }
    } else if status == reqwest::StatusCode::NOT_FOUND {
        Lookup::NoData
    } else if let Some(reason) = refusal(status, body.unwrap_or_default()) {
        Lookup::Refused(reason)
    } else {
        Lookup::Failed
    }
}

/// Lookups stop while Cloudflare refuses them, so the IDS and page loads don't keep sending requests
/// that can only fail (and might count against the quota).
#[derive(Clone, Debug, PartialEq)]
pub struct Pause {
    pub until: DateTime<Utc>,
    pub reason: String,
    since: DateTime<Utc>,
    strikes: u32,
}

static PAUSE: parking_lot::Mutex<Option<Pause>> = parking_lot::Mutex::new(None);

/// 1 h after the first refusal, doubling with every refusal in a row, at most a day.
fn pause_length(strikes: u32) -> Duration {
    Duration::hours(1i64 << strikes.saturating_sub(1).min(5)).min(Duration::hours(24))
}

/// The current pause, if lookups are paused now.
pub fn paused() -> Option<Pause> {
    PAUSE.lock().clone().filter(|p| p.until > Utc::now())
}

/// Stops lookups after Cloudflare refused one. Public so the API tests can put the service in this state.
pub fn pause(reason: String) {
    let mut g = PAUSE.lock();
    let now = Utc::now();
    // Lookups already under way when the pause started don't count as another refusal
    if g.as_ref().is_some_and(|p| p.until > now) {
        return;
    }
    let strikes = g.as_ref().map_or(0, |p| p.strikes) + 1;
    let until = now + pause_length(strikes);
    tracing::warn!("Cloudflare refused domain lookups, pausing them until {until}: {reason}");
    *g = Some(Pause { until, reason, since: now, strikes });
}

/// A new or removed token ends the pause and its backoff.
pub fn clear_pause() {
    *PAUSE.lock() = None;
}

/// An answer from Cloudflare ends the backoff, unless a refusal paused lookups after the batch with the
/// answer had started (under a rate limit answers and refusals mix).
fn answered_since(started: DateTime<Utc>) {
    let mut g = PAUSE.lock();
    if g.as_ref().is_some_and(|p| p.since < started) {
        *g = None;
    }
}

/// DNS suffixes of the local network, each with its leading dot: the local domains set under Settings and
/// those of client names (nas.home.example → .home.example). Cloudflare knows nothing about them, so they are
/// never looked up.
pub async fn local_suffixes(ctx: &AppCtx) -> std::collections::HashSet<String> {
    let dir = ctx.clients.get().await;
    let mut out: std::collections::HashSet<String> = dir
        .addresses()
        .iter()
        .filter_map(|(_, c)| c.name.find('.').filter(|&i| i > 0 && i < c.name.len() - 1).map(|i| c.name[i..].to_lowercase()))
        // A device can name itself "x.com"; a one-label suffix such as ".com" would hide a whole TLD
        .filter(|s| s.matches('.').count() >= 2)
        .collect();
    match crate::services::settings::get_list(&ctx.db, crate::api::settings::DNS_LOCAL_DOMAINS_KEY).await {
        Ok(l) => out.extend(l.into_iter().flatten().map(|d| format!(".{}", normalize(&d).trim_start_matches('.')))),
        Err(e) => tracing::debug!("Couldn't read the local domains: {e}"),
    }
    out
}

/// Whether a normalized domain is one of the suffixes or below one (".example.com" covers example.com too).
pub fn is_local(domain: &str, suffixes: &std::collections::HashSet<String>) -> bool {
    let dotted = format!(".{domain}");
    suffixes.iter().any(|s| dotted.ends_with(s.as_str()))
}

async fn fetch(ctx: &AppCtx, cfg: &CloudflareConfig, domain: &str) -> Lookup {
    let token = ctx.creds.unprotect(&cfg.encrypted_api_token);
    let r = client()
        .get(format!(
            "https://api.cloudflare.com/client/v4/accounts/{}/intel/domain?domain={}",
            urlencoding::encode(&cfg.account_id),
            urlencoding::encode(domain)
        ))
        .bearer_auth(token)
        .header("Accept", "application/json")
        .send()
        .await;
    match r {
        Ok(resp) => {
            let status = resp.status();
            if !status.is_success() {
                tracing::debug!("Cloudflare Intel API returned {status} for {domain}");
            }
            let body = resp.text().await.ok();
            outcome(domain, status, body.as_deref())
        }
        Err(e) => {
            tracing::warn!("Failed to fetch Cloudflare Intel for {domain}: {e}");
            Lookup::Failed
        }
    }
}

/// Cloudflare lookups running at once, across all requests, so page loads can't exhaust the token's rate limit.
const FETCH_CONCURRENCY: usize = 8;
static FETCH_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(FETCH_CONCURRENCY);
/// How long a domain Cloudflare definitely knows nothing about waits before it's asked again: as long as an
/// answer is kept, since asking hourly spent most of the Intel quota on names Cloudflare doesn't know.
const RETRY_AFTER_MISS: Duration = Duration::days(7);

pub async fn bulk(ctx: &AppCtx, domains: &[String], max_fetch: usize) -> anyhow::Result<Vec<(String, DomainIntelResult)>> {
    let mut seen = std::collections::HashSet::new();
    let normalized: Vec<String> = domains.iter().map(|d| normalize(d)).filter(|d| is_lookupable(d)).filter(|d| seen.insert(d.clone())).collect();
    let mut out: Vec<(String, DomainIntelResult)> = vec![];
    if normalized.is_empty() {
        return Ok(out);
    }
    let cached: HashMap<String, DomainCategoryCache> =
        sqlx::query_as::<_, DomainCategoryCache>(r#"SELECT * FROM "DomainCategoryCache" WHERE "Domain" = ANY($1)"#)
            .bind(&normalized)
            .fetch_all(&ctx.db)
            .await?
            .into_iter()
            .map(|c| (c.domain.clone(), c))
            .collect();
    let now = Utc::now();
    let mut needs = vec![];
    for d in &normalized {
        if let Some(c) = cached.get(d) {
            out.push((d.clone(), from_cache(c)));
            if c.expires_at > now {
                continue;
            }
        }
        needs.push(d.clone());
    }
    if needs.is_empty() || max_fetch == 0 || paused().is_some() {
        return Ok(out);
    }
    let local = local_suffixes(ctx).await;
    needs.retain(|d| !is_local(d, &local));
    let started = Utc::now();
    let Some(cfg) = sqlx::query_as::<_, CloudflareConfig>(r#"SELECT * FROM "CloudflareConfigs" WHERE "Enabled" LIMIT 1"#).fetch_optional(&ctx.db).await?
    else {
        return Ok(out);
    };
    // In parallel, a page of new domains takes about one lookup's time instead of twenty
    use futures::StreamExt;
    let fetched: Vec<(String, Lookup)> = futures::stream::iter(needs.into_iter().take(max_fetch))
        .map(|d| async {
            let Ok(_slot) = FETCH_SLOTS.acquire().await else { return (d, Lookup::Failed) };
            // A refusal while this lookup waited for a slot pauses the rest; Failed only means "not asked", so
            // nothing is stored
            if paused().is_some() {
                return (d, Lookup::Failed);
            }
            let r = fetch(ctx, &cfg, &d).await;
            (d, r)
        })
        .buffer_unordered(FETCH_CONCURRENCY)
        .collect()
        .await;
    if let Some(reason) = fetched.iter().find_map(|(_, r)| if let Lookup::Refused(m) = r { Some(m.clone()) } else { None }) {
        pause(reason);
    } else if fetched.iter().any(|(_, r)| matches!(r, Lookup::Found(_) | Lookup::NoData)) {
        answered_since(started);
    }
    for (d, r) in fetched {
        let r = match r {
            Lookup::Found(r) => r,
            Lookup::Failed | Lookup::Refused(_) => continue,
            // Remember the miss (keeping any older answer), so reloads don't ask again right away
            Lookup::NoData => {
                let _ = sqlx::query(
                    r#"INSERT INTO "DomainCategoryCache" ("Domain","CategoriesJson","RiskTypesJson","FetchedAt","ExpiresAt") VALUES ($1,'[]','[]',$2,$3)
                       ON CONFLICT ("Domain") DO UPDATE SET "ExpiresAt" = EXCLUDED."ExpiresAt""#,
                )
                .bind(&d)
                .bind(now)
                .bind(now + RETRY_AFTER_MISS)
                .execute(&ctx.db)
                .await;
                continue;
            }
        };
        let app = r.application.as_ref().map(|a| a.chars().take(100).collect::<String>());
        let _ = sqlx::query(
            r#"INSERT INTO "DomainCategoryCache" ("Domain","CategoriesJson","RiskTypesJson","Application","PopularityRank","RiskScore","FetchedAt","ExpiresAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
               ON CONFLICT ("Domain") DO UPDATE SET "CategoriesJson"=EXCLUDED."CategoriesJson","RiskTypesJson"=EXCLUDED."RiskTypesJson",
                 "Application"=EXCLUDED."Application","PopularityRank"=EXCLUDED."PopularityRank","RiskScore"=EXCLUDED."RiskScore",
                 "FetchedAt"=EXCLUDED."FetchedAt","ExpiresAt"=EXCLUDED."ExpiresAt""#,
        )
        .bind(&d)
        .bind(crate::json::to_string(&r.raw_categories)?)
        .bind(crate::json::to_string(&r.raw_risk_types)?)
        .bind(app)
        .bind(r.popularity_rank)
        .bind(r.risk_score)
        .bind(now)
        .bind(now + Duration::days(7))
        .execute(&ctx.db)
        .await;
        match out.iter_mut().find(|(k, _)| *k == d) {
            Some(e) => e.1 = r,
            None => out.push((d, r)),
        }
    }
    Ok(out)
}

/// Domains without a current cache entry: never looked up, or expired (including remembered misses).
pub async fn uncached(ctx: &AppCtx, domains: &[String]) -> anyhow::Result<Vec<String>> {
    let mut seen = std::collections::HashSet::new();
    let normalized: Vec<String> = domains.iter().map(|d| normalize(d)).filter(|d| is_lookupable(d)).filter(|d| seen.insert(d.clone())).collect();
    if normalized.is_empty() {
        return Ok(vec![]);
    }
    let known: std::collections::HashSet<String> =
        sqlx::query_scalar::<_, String>(r#"SELECT "Domain" FROM "DomainCategoryCache" WHERE "Domain" = ANY($1) AND "ExpiresAt" > now()"#)
            .bind(&normalized)
            .fetch_all(&ctx.db)
            .await?
            .into_iter()
            .collect();
    Ok(normalized.into_iter().filter(|d| !known.contains(d)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_definite_answers_count_as_no_data() {
        use reqwest::StatusCode as S;
        let ok = r#"{"success":true,"result":{"domain":"x.example","content_categories":[{"id":81,"name":"Technology"}]}}"#;
        assert!(matches!(outcome("x.example", S::OK, Some(ok)), Lookup::Found(_)));
        assert!(matches!(outcome("x.example", S::OK, Some(r#"{"success":true,"result":null}"#)), Lookup::NoData));
        assert!(matches!(outcome("x.example", S::NOT_FOUND, None), Lookup::NoData));
        for s in [S::INTERNAL_SERVER_ERROR, S::BAD_GATEWAY] {
            assert!(matches!(outcome("x.example", s, Some("")), Lookup::Failed), "{s}");
        }
        assert!(matches!(outcome("x.example", S::OK, None), Lookup::Failed));
    }

    #[test]
    fn quota_token_and_rate_limit_errors_refuse_every_lookup() {
        use reqwest::StatusCode as S;
        // Cloudflare's live answer once the account's Intel quota is used up
        let quota = r#"{"result":null,"success":false,"errors":[{"code":10403,"message":"intel.api_domain_limit exceeded"}],"messages":null}"#;
        let Lookup::Refused(m) = outcome("x.example", S::FORBIDDEN, Some(quota)) else { panic!("quota not refused") };
        assert!(m.contains("quota"), "{m}");
        let bad_token = r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}]}"#;
        for s in [S::UNAUTHORIZED, S::FORBIDDEN] {
            let Lookup::Refused(m) = outcome("x.example", s, Some(bad_token)) else { panic!("{s} not refused") };
            assert!(m.contains("Intel Read"), "{m}");
        }
        assert!(matches!(outcome("x.example", S::TOO_MANY_REQUESTS, Some("")), Lookup::Refused(_)));
        // A rate-limit body that mentions a limit is a rate limit, not the quota
        let Lookup::Refused(m) = outcome("x.example", S::TOO_MANY_REQUESTS, Some("rate limit exceeded")) else { panic!("429") };
        assert!(m.contains("rate limit"), "{m}");
        // Outages are retried, whatever their page says
        assert!(refusal(S::BAD_GATEWAY, "").is_none());
        assert!(refusal(S::BAD_GATEWAY, "upstream limit exceeded 10403").is_none());
        assert!(refusal(S::INTERNAL_SERVER_ERROR, quota).is_none());
    }

    #[test]
    fn local_suffixes_cover_the_domain_itself_and_its_subdomains() {
        let s: std::collections::HashSet<String> = [".appeldorn.loc".to_string(), ".lan".to_string()].into();
        assert!(is_local("gw01.appeldorn.loc", &s));
        assert!(is_local("appeldorn.loc", &s));
        assert!(!is_local("notappeldorn.loc", &s));
        assert!(!is_local("google.com", &s));
    }

    #[test]
    fn pauses_double_up_to_a_day() {
        let hours: Vec<i64> = (1..=8).map(|n| pause_length(n).num_hours()).collect();
        assert_eq!(hours, [1, 2, 4, 8, 16, 24, 24, 24]);
    }

    #[test]
    fn a_refusal_pauses_lookups_and_a_new_token_resumes_them() {
        clear_pause();
        pause("quota".into());
        let p = paused().expect("paused");
        assert_eq!(p.reason, "quota");
        assert!(p.until > Utc::now() + Duration::minutes(59));
        // Refusals of lookups already under way don't lengthen the pause
        pause("again".into());
        assert_eq!(paused(), Some(p.clone()));
        // An answer from a batch that started before the refusal doesn't end it, a later one does
        answered_since(p.since - Duration::seconds(1));
        assert!(paused().is_some());
        answered_since(p.since + Duration::seconds(1));
        assert!(paused().is_none());
        pause("quota".into());
        clear_pause();
        assert!(paused().is_none());
    }

    #[test]
    fn parse_reads_risk_type_verdict_apart_from_content_categories() {
        // Cloudflare's live answer for its own malware test domain (trimmed); note "risk_type" is singular
        let json = r#"{
          "result": {
            "domain": "malware.testcategory.com",
            "application": { "id": 1, "name": "Example" },
            "risk_type": [
              { "id": 117, "super_category_id": 21, "name": "Malware" },
              { "id": 21, "name": "Security threats" }
            ],
            "content_categories": [
              { "id": 182, "super_category_id": 34, "name": "CIPA Filter" },
              { "id": 34, "name": "CIPA" }
            ],
            "type": "Subdomain",
            "popularity_rank": 1000
          },
          "success": true,
          "errors": [],
          "messages": []
        }"#;
        let r = parse("malware.testcategory.com", json).unwrap();
        let names = |v: &[DomainCategory]| v.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&r.raw_categories), ["CIPA Filter", "CIPA"]);
        assert_eq!(names(&r.raw_risk_types), ["Malware"]); // the "Security threats" group is dropped
        assert_eq!(r.risk_types[0]["superCategoryId"], 21);
        assert_eq!(r.application.as_deref(), Some("Example"));
        assert_eq!(r.popularity_rank, Some(1000));
    }

    #[test]
    fn parse_failed_response_is_none() {
        assert!(parse("x.com", r#"{ "success": false, "errors": [{ "code": 10000 }] }"#).is_none());
    }

    #[test]
    fn is_lookupable_skips_names_cloudflare_cannot_know() {
        let cases = [
            ("google.com", true),
            ("10.3.32.10.in-addr.arpa", false),
            ("pve01.example.loc", true),
            ("nas.local", false),
            ("printer.lan", false),
            ("localhost", false),
        ];
        for (domain, expected) in cases {
            assert_eq!(is_lookupable(domain), expected, "{domain}");
        }
    }
}
