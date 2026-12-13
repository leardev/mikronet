use axum::http::StatusCode;
use serde_json::json;

use mikrotik_network::services::cloudflare;

use crate::common::TestApp;

/// Saving or removing the config ends the process-wide lookup pause, so the tests that do either run one at a time.
static PAUSE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn cache_entry(app: &TestApp, domain: &str, expires_in_days: i32) {
    sqlx::query(
        r#"INSERT INTO "DomainCategoryCache" ("Domain","CategoriesJson","FetchedAt","ExpiresAt")
           VALUES ($1,'[{"id":1,"name":"Technology"}]',now() - interval '10 days',now() + make_interval(days => $2))"#,
    )
    .bind(domain)
    .bind(expires_in_days)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn config_not_configured() {
    let app = TestApp::new().await;
    assert_eq!(app.get("/api/v1/cloudflare/config").await.ok()["configured"], false);
}

#[tokio::test]
async fn upsert_creates_config_with_encrypted_token() {
    let _pause = PAUSE_LOCK.lock().await;
    let app = TestApp::new().await;
    let r = app.put("/api/v1/cloudflare/config", json!({ "accountId": "test-account-123", "apiToken": "test-token-xyz", "enabled": true })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());

    let (account, token, enabled): (String, String, bool) =
        sqlx::query_as(r#"SELECT "AccountId","EncryptedApiToken","Enabled" FROM "CloudflareConfigs""#).fetch_one(&app.db).await.unwrap();
    assert_eq!(account, "test-account-123");
    assert!(enabled);
    assert!(token.starts_with("DPAPI:"), "{token}");
    assert!(!token.contains("test-token-xyz"));

    let config = app.get("/api/v1/cloudflare/config").await.ok();
    assert_eq!(config["configured"], true);
    assert_eq!(config["accountId"], "test-account-123");
}

/// The only test that touches the process-wide pause, so parallel tests can't race on it.
#[tokio::test]
async fn config_reports_a_pause_until_a_new_token_is_saved_or_cloudflare_is_removed() {
    let _pause = PAUSE_LOCK.lock().await;
    let app = TestApp::new().await;
    let put = || app.put("/api/v1/cloudflare/config", json!({ "accountId": "account", "apiToken": "token", "enabled": true }));
    put().await.ok();
    cloudflare::pause("The account's Intel lookup quota is used up.".into());
    let c = app.get("/api/v1/cloudflare/config").await.ok();
    assert_eq!(c["lookupsPausedReason"], "The account's Intel lookup quota is used up.");
    let until: chrono::DateTime<chrono::Utc> = c["lookupsPausedUntil"].as_str().expect("until").parse().unwrap();
    assert!(until > chrono::Utc::now());

    // A new token gets a fresh try
    put().await.ok();
    let c = app.get("/api/v1/cloudflare/config").await.ok();
    assert!(c["lookupsPausedUntil"].is_null() && c["lookupsPausedReason"].is_null(), "{c}");

    // So does removing the integration
    cloudflare::pause("quota".into());
    assert_eq!(app.delete("/api/v1/cloudflare/config").await.status, StatusCode::NO_CONTENT);
    assert!(cloudflare::paused().is_none());
}

#[tokio::test]
async fn upsert_updates_the_existing_config() {
    let _pause = PAUSE_LOCK.lock().await;
    let app = TestApp::new().await;
    app.put("/api/v1/cloudflare/config", json!({ "accountId": "account-1", "apiToken": "token-1", "enabled": true })).await;
    app.put("/api/v1/cloudflare/config", json!({ "accountId": "account-2", "apiToken": "token-2", "enabled": false })).await;
    let accounts: Vec<String> = sqlx::query_scalar(r#"SELECT "AccountId" FROM "CloudflareConfigs""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(accounts, ["account-2"]);
}

#[tokio::test]
async fn upsert_requires_account_and_token() {
    let app = TestApp::new().await;
    assert_eq!(app.put("/api/v1/cloudflare/config", json!({ "accountId": "", "apiToken": "token" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.put("/api/v1/cloudflare/config", json!({ "accountId": "account", "apiToken": "" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.count("CloudflareConfigs").await, 0);
}

#[tokio::test]
async fn delete_removes_config_and_cache() {
    let _pause = PAUSE_LOCK.lock().await;
    let app = TestApp::new().await;
    assert_eq!(app.delete("/api/v1/cloudflare/config").await.status, StatusCode::NOT_FOUND);
    app.put("/api/v1/cloudflare/config", json!({ "accountId": "account", "apiToken": "token", "enabled": true })).await;
    cache_entry(&app, "example.com", 7).await;

    assert_eq!(app.delete("/api/v1/cloudflare/config").await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.count("CloudflareConfigs").await, 0);
    assert_eq!(app.count("DomainCategoryCache").await, 0);
}

#[tokio::test]
async fn bulk_lookup_rejects_empty_and_oversized_requests() {
    let app = TestApp::new().await;
    assert_eq!(app.post("/api/v1/cloudflare/domains", json!({ "domains": [] })).await.status, StatusCode::BAD_REQUEST);
    let many: Vec<String> = (0..101).map(|i| format!("domain{i}.com")).collect();
    assert_eq!(app.post("/api/v1/cloudflare/domains", json!({ "domains": many })).await.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn cache_stats_count_valid_and_expired_entries() {
    let app = TestApp::new().await;
    cache_entry(&app, "valid.com", 7).await;
    cache_entry(&app, "expired.com", -3).await;
    let stats = app.get("/api/v1/cloudflare/cache/stats").await.ok();
    assert_eq!(stats["total"], 2);
    assert_eq!(stats["expired"], 1);
    assert_eq!(stats["valid"], 1);
}

#[tokio::test]
async fn clear_cache_deletes_everything() {
    let app = TestApp::new().await;
    cache_entry(&app, "a.com", 7).await;
    cache_entry(&app, "b.com", 7).await;
    app.delete("/api/v1/cloudflare/cache").await.ok();
    assert_eq!(app.count("DomainCategoryCache").await, 0);
}

#[tokio::test]
async fn expired_cache_entries_count_as_uncached_so_the_ids_looks_them_up_again() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "DomainCategoryCache" ("Domain","CategoriesJson","RiskTypesJson","FetchedAt","ExpiresAt") VALUES
           ('fresh.example.com','[]','[]',now(),now() + interval '1 hour'),
           ('stale.example.com','[]','[]',now() - interval '2 hours',now() - interval '1 hour')"#,
    )
    .await;
    let names: Vec<String> = ["fresh.example.com", "stale.example.com", "new.example.com"].map(String::from).to_vec();
    let mut todo = mikrotik_network::services::cloudflare::uncached(&app.ctx, &names).await.unwrap();
    todo.sort();
    assert_eq!(todo, ["new.example.com", "stale.example.com"]);
}
