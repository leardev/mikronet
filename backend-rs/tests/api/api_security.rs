//! Access control and hardening across the API.

use axum::http::{Method, StatusCode};
use futures::StreamExt;
use serde_json::{Value, json};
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
async fn live_updates_need_a_signed_in_user_and_no_url_carries_a_token() {
    let app = TestApp::new().await;
    assert_eq!(app.open_stream("/api/v1/events", As::Anonymous).await.0, StatusCode::UNAUTHORIZED);
    let token = app.token("someone", "viewer").await;
    for path in [format!("/api/v1/events?access_token={token}"), format!("/api/v1/clients?access_token={token}")] {
        assert_eq!(app.open_stream(&path, As::Anonymous).await.0, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn live_updates_stream_server_sent_events() {
    let app = TestApp::new().await;
    let (status, headers, body) = app.open_stream("/api/v1/events", As::Viewer).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "text/event-stream");
    assert_eq!(headers["x-accel-buffering"], "no");

    let mut frames = body.into_data_stream();
    let mut next = async || {
        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), frames.next()).await.expect("no frame in time");
        String::from_utf8(chunk.unwrap().unwrap().to_vec()).unwrap()
    };
    assert!(next().await.starts_with(':'), "opens with a comment");
    app.ctx.hub.send("ProblemsChanged", json!({ "n": 1 }));
    assert_eq!(next().await, "event: ProblemsChanged\ndata: {\"n\":1}\n\n");
}

#[tokio::test]
async fn a_token_past_its_expiry_but_within_the_leeway_keeps_its_stream_open() {
    let app = TestApp::new().await;
    let token_expired = |secs_ago: i64| {
        let exp = chrono::Utc::now().timestamp() - secs_ago;
        app.signed_token(json!({
            "sub": "late-viewer", "role": "viewer", "iss": "test-issuer", "aud": "test-audience",
            "exp": exp, "iat": exp - 300,
        }))
    };
    // Accepted like any request with it; the stream used to end right after its opening comment, and the
    // browser reconnected every second
    let (status, _, body) = app.open_stream_with("/api/v1/events", Some(&token_expired(60))).await;
    assert_eq!(status, StatusCode::OK);
    let mut frames = body.into_data_stream();
    let wait = |ms| std::time::Duration::from_millis(ms);
    let first = tokio::time::timeout(wait(5000), frames.next()).await.expect("no frame in time");
    assert!(first.is_some(), "opens with a comment");
    // Still open a moment later: neither a frame nor the end of the stream
    let quiet = tokio::time::timeout(wait(300), frames.next()).await;
    assert!(quiet.is_err(), "the stream ended or sent something: {quiet:?}");
    app.ctx.hub.send("ProblemsChanged", json!({ "n": 1 }));
    let frame = tokio::time::timeout(wait(5000), frames.next()).await.expect("no frame in time").expect("the stream is still open").unwrap();
    assert_eq!(String::from_utf8(frame.to_vec()).unwrap(), "event: ProblemsChanged\ndata: {\"n\":1}\n\n");

    // Past the leeway too: rejected before a stream opens
    let late = (mikrotik_network::auth::JWT_LEEWAY_SECS + 60) as i64;
    assert_eq!(app.open_stream_with("/api/v1/events", Some(&token_expired(late))).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn one_user_cannot_hold_unlimited_streams() {
    let app = TestApp::new().await;
    let mut open = Vec::new();
    for _ in 0..mikrotik_network::hub::MAX_STREAMS_PER_USER {
        let (status, _, body) = app.open_stream("/api/v1/events", As::Viewer).await;
        assert_eq!(status, StatusCode::OK);
        open.push(body);
    }
    let (status, headers, _) = app.open_stream("/api/v1/events", As::Viewer).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(headers.contains_key("retry-after"));
    // Another user is not affected, and a closed stream frees its place
    assert_eq!(app.open_stream("/api/v1/events", As::Admin).await.0, StatusCode::OK);
    drop(open.pop());
    assert_eq!(app.open_stream("/api/v1/events", As::Viewer).await.0, StatusCode::OK);
}

#[tokio::test]
async fn a_stream_that_falls_behind_is_told_to_reload() {
    let app = TestApp::new().await;
    let (_, _, body) = app.open_stream("/api/v1/events", As::Viewer).await;
    let mut frames = body.into_data_stream();
    frames.next().await.unwrap().unwrap(); // the opening comment
    // More than the hub buffers while this stream reads nothing
    for n in 0..1100 {
        app.ctx.hub.send("MetricsUpdated", json!({ "n": n }));
    }
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), frames.next()).await.unwrap().unwrap().unwrap();
    assert_eq!(String::from_utf8(chunk.to_vec()).unwrap(), "event: Resync\ndata: {}\n\n");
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
async fn without_sign_in_only_someone_with_the_setup_code_changes_the_sign_in_settings() {
    let app = TestApp::with_config(|c| c.test_jwt_key = None).await;
    let provider = json!({ "enabled": true, "authority": "https://evil.example", "clientId": "app" });
    let put = |code: Option<&str>| {
        let mut body = provider.clone();
        if let Some(code) = code {
            body["setupCode"] = json!(code);
        }
        app.request(Method::PUT, "/api/v1/auth/oidc-config", Some(body), As::Anonymous)
    };
    for code in [None, Some(""), Some("0000-0000-0000")] {
        let r = put(code).await;
        assert_eq!((r.status, r.json()["code"].as_str()), (StatusCode::BAD_REQUEST, Some("setup_code")), "{code:?}");
    }
    let shown = app.get_as("/api/v1/auth/oidc-config/admin", As::Anonymous).await.ok();
    assert_eq!((&shown["enabled"], &shown["authority"], &shown["setupCodeRequired"]), (&json!(false), &Value::Null, &json!(true)));
    assert!(!shown.to_string().contains(app.ctx.ext.setup_code.as_str()));

    let code = format!(" {} ", app.ctx.ext.setup_code.as_str().to_uppercase());
    assert_eq!(put(Some(&code)).await.status, StatusCode::OK);
    assert_eq!(app.get_as("/api/v1/clients", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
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
