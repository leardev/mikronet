//! Access control and hardening across the API.

use axum::http::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use crate::common::{As, NewClient, TestApp, client, device};

#[tokio::test]
async fn viewers_cannot_change_anything() {
    let app = TestApp::new().await;
    let d = device(&app, "R1").await;
    let c = client(&app, NewClient::new("AA:BB:CC:DD:EE:01")).await;
    let cases = [
        (Method::POST, "/api/v1/devices".to_string()),
        (Method::PUT, format!("/api/v1/devices/{d}")),
        (Method::DELETE, format!("/api/v1/devices/{d}")),
        (Method::POST, format!("/api/v1/devices/{d}/reset-clients")),
        (Method::POST, "/api/v1/devices/probe-interface-lists".into()),
        (Method::PUT, format!("/api/v1/clients/{c}")),
        (Method::DELETE, "/api/v1/clients".into()),
        (Method::POST, "/api/v1/latency/hosts".into()),
        (Method::DELETE, format!("/api/v1/latency/hosts/{}", Uuid::new_v4())),
        (Method::PUT, "/api/v1/cloudflare/config".into()),
        (Method::DELETE, "/api/v1/cloudflare/config".into()),
        (Method::POST, "/api/v1/cloudflare/config/test".into()),
        (Method::DELETE, "/api/v1/cloudflare/cache".into()),
        (Method::POST, "/api/v1/unifi/sites".into()),
    ];
    for (method, path) in cases {
        for (who, expected) in [(As::Viewer, StatusCode::FORBIDDEN), (As::Anonymous, StatusCode::UNAUTHORIZED)] {
            let r = app.request(method.clone(), &path, Some(json!({})), who).await;
            assert_eq!(r.status, expected, "{method} {path} as {who:?}");
        }
    }
    assert_eq!((app.count("Devices").await, app.count("Clients").await), (1, 1));
}

#[tokio::test]
async fn cloudflare_lookups_need_a_viewer() {
    let app = TestApp::new().await;
    for (who, expected) in [(As::Anonymous, StatusCode::UNAUTHORIZED), (As::Viewer, StatusCode::OK)] {
        assert_eq!(app.request(Method::POST, "/api/v1/cloudflare/domains", Some(json!({ "domains": ["example.com"] })), who).await.status, expected);
        assert_eq!(app.get_as("/api/v1/cloudflare/domain?domain=example.com", who).await.status, expected);
    }
}

#[tokio::test]
async fn the_hub_needs_a_signed_in_user() {
    let app = TestApp::new().await;
    let negotiate = "/hubs/network/negotiate";
    assert_eq!(app.request(Method::POST, negotiate, None, As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.request(Method::POST, negotiate, None, As::Viewer).await.status, StatusCode::OK);

    // Past authorization, a plain GET fails for not being a WebSocket
    let token = app.token("someone", "viewer").await;
    assert_eq!(app.get_as("/hubs/network", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get_as("/hubs/network?access_token=nonsense", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(app.get_as(&format!("/hubs/network?access_token={token}"), As::Anonymous).await.status, StatusCode::BAD_REQUEST);
    // Nowhere else is a token taken from the URL
    assert_eq!(app.get_as(&format!("/api/v1/clients?access_token={token}"), As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn bootstrap_mode_ignores_other_websites() {
    let app = TestApp::with_config(|c| c.test_jwt_key = None).await;
    let purge = |headers: &'static [(&'static str, &'static str)]| app.request_with_headers(Method::DELETE, "/api/v1/clients", None, None, headers);
    assert_eq!(purge(&[]).await.status, StatusCode::OK);
    assert_eq!(purge(&[("host", "net.lan"), ("origin", "http://net.lan:8080")]).await.status, StatusCode::OK);
    assert_eq!(purge(&[("host", "net.lan"), ("origin", "https://evil.example")]).await.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn bootstrap_mode_fails_closed_when_settings_are_unreadable() {
    let app = TestApp::with_config(|c| c.test_jwt_key = None).await;
    assert_eq!(app.get_as("/api/v1/clients", As::Anonymous).await.status, StatusCode::OK);
    app.sql(r#"ALTER TABLE "AppSettings" RENAME TO "AppSettingsGone""#).await;
    assert_eq!(app.get_as("/api/v1/clients", As::Anonymous).await.status, StatusCode::INTERNAL_SERVER_ERROR);
    let r = app.request_with(Method::GET, "/api/v1/clients", None, Some("nonsense")).await;
    assert_eq!(r.status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn oidc_cannot_be_enabled_without_authority_and_client_id() {
    let app = TestApp::new().await;
    let r = app.put("/api/v1/auth/oidc-config", json!({ "enabled": true, "authority": "https://id.example" })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.get("/api/v1/auth/oidc-config").await.ok()["enabled"], false);
    let r = app.put("/api/v1/auth/oidc-config", json!({ "enabled": true, "authority": "https://id.example", "clientId": "app" })).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.text());
    let logged: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AuditLogEntries" WHERE "EntityType" = 'OidcConfig'"#).fetch_one(&app.db).await.unwrap();
    assert_eq!(logged, 1);
}

#[tokio::test]
async fn only_trusted_proxies_name_the_client() {
    for (trusted, expected) in [(vec![], "127.0.0.1"), (vec!["127.0.0.0/8".parse().unwrap()], "203.0.113.7")] {
        let app = TestApp::with_config(|c| c.trusted_proxies = trusted).await;
        let token = app.token("admin", "admin").await;
        let r = app.request_with_headers(Method::DELETE, "/api/v1/clients", None, Some(&token), &[("x-real-ip", "203.0.113.7")]).await;
        assert_eq!(r.status, StatusCode::OK);
        let ip: String = sqlx::query_scalar(r#"SELECT "IpAddress" FROM "AuditLogEntries""#).fetch_one(&app.db).await.unwrap();
        assert_eq!(ip, expected);
    }
}

#[tokio::test]
async fn responses_carry_security_headers() {
    let app = TestApp::new().await;
    let r = app.get("/api/v1/clients").await;
    assert_eq!(r.headers["x-content-type-options"], "nosniff");
    assert_eq!(r.headers["cache-control"], "no-store");
    assert!(r.headers["content-security-policy"].to_str().unwrap().contains("sandbox"));
}

#[tokio::test]
async fn cached_icons_that_are_not_images_are_not_served() {
    let app = TestApp::new().await;
    app.sql(
        r#"INSERT INTO "IconCacheEntries" ("CacheKey","Data","ContentType","FetchedAt","ExpiresAt") VALUES
           ('favicon:page.invalid','<script>','text/html',now(),now() + interval '1 day'),
           ('favicon:image.invalid','x','image/png',now(),now() + interval '1 day')"#,
    )
    .await;
    let r = app.get_as("/api/v1/icons/image.invalid", As::Anonymous).await;
    assert_eq!((r.status, r.content_type().as_str()), (StatusCode::OK, "image/png"));
    assert!(r.headers["cache-control"].to_str().unwrap().starts_with("public"));
    let r = app.get_as("/api/v1/icons/page.invalid", As::Anonymous).await;
    assert_ne!(r.content_type(), "text/html");
    assert!(!r.text().contains("<script>"));
}

#[tokio::test]
async fn csv_exports_neutralise_formulas() {
    let app = TestApp::new().await;
    client(&app, NewClient { hostname: Some("=HYPERLINK(\"http://evil\",\"x\")"), ..NewClient::new("AA:BB:CC:DD:EE:01") }).await;
    let text = app.get("/api/v1/export/clients/csv").await.text();
    assert!(text.contains(r#""'=HYPERLINK(""http://evil"",""x"")""#), "{text}");
}
