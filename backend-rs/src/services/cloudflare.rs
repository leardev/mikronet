//! Cloudflare Intel domain categorization with a 7-day database cache.

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};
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

pub async fn test_connection(account: &str, token: &str) -> bool {
    match client()
        .get(format!("https://api.cloudflare.com/client/v4/accounts/{}/intel/domain?domain=cloudflare.com", urlencoding::encode(account)))
        .bearer_auth(token)
        .header("Accept", "application/json")
        .send()
        .await
    {
        Ok(r) => r.status().is_success(),
        Err(e) => {
            tracing::warn!("Cloudflare API connection test failed: {e}");
            false
        }
    }
}

/// What one Intel lookup gave: an answer, a definite "nothing known", or a failure to retry later.
enum Lookup {
    Found(DomainIntelResult),
    NoData,
    Failed,
}

/// Only a successful answer without data, or 404, is definite; rate limits, outages and timeouts are not
/// remembered, so a domain first seen while Cloudflare fails is looked up again (the IDS relies on that).
fn outcome(domain: &str, status: reqwest::StatusCode, body: Option<&str>) -> Lookup {
    if status.is_success() {
        match body {
            Some(b) => parse(domain, b).map_or(Lookup::NoData, Lookup::Found),
            None => Lookup::Failed,
        }
    } else if status == reqwest::StatusCode::NOT_FOUND {
        Lookup::NoData
    } else {
        Lookup::Failed
    }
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
/// How long a domain Cloudflare definitely knows nothing about waits before it's asked again.
const RETRY_AFTER_MISS: Duration = Duration::hours(1);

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
    if needs.is_empty() || max_fetch == 0 {
        return Ok(out);
    }
    let Some(cfg) = sqlx::query_as::<_, CloudflareConfig>(r#"SELECT * FROM "CloudflareConfigs" WHERE "Enabled" LIMIT 1"#).fetch_optional(&ctx.db).await?
    else {
        return Ok(out);
    };
    // In parallel, a page of new domains takes about one lookup's time instead of twenty
    use futures::StreamExt;
    let fetched: Vec<(String, Lookup)> = futures::stream::iter(needs.into_iter().take(max_fetch))
        .map(|d| async {
            let Ok(_slot) = FETCH_SLOTS.acquire().await else { return (d, Lookup::Failed) };
            let r = fetch(ctx, &cfg, &d).await;
            (d, r)
        })
        .buffer_unordered(FETCH_CONCURRENCY)
        .collect()
        .await;
    for (d, r) in fetched {
        let r = match r {
            Lookup::Found(r) => r,
            Lookup::Failed => continue,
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
        for s in [S::TOO_MANY_REQUESTS, S::INTERNAL_SERVER_ERROR, S::BAD_GATEWAY, S::UNAUTHORIZED, S::FORBIDDEN] {
            assert!(matches!(outcome("x.example", s, Some("")), Lookup::Failed), "{s}");
        }
        assert!(matches!(outcome("x.example", S::OK, None), Lookup::Failed));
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
