use std::sync::Arc;

use axum::Router;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use mikrotik_network::services::updates;
use mikrotik_network::version::BuildInfo;
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::{As, TestApp};

const URL: &str = "/api/v1/settings/updates";
const CHECK: &str = "/api/v1/settings/updates/check";
const COMMIT: &str = "abc12345";

/// A local stand-in for the GitHub API.
#[derive(Clone)]
struct GitHub {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    /// The latest release, or the error status to answer with.
    latest: Arc<Mutex<Result<&'static str, u16>>>,
    /// Answers wait while a test holds this.
    gate: Arc<tokio::sync::Mutex<()>>,
}

/// `comparison` is the status GitHub reports for the build's commit; `None` if it doesn't know it.
async fn github(tag: &'static str, comparison: Option<&'static str>) -> GitHub {
    let requests: Arc<Mutex<Vec<String>>> = Default::default();
    let latest = Arc::new(Mutex::new(Ok(tag)));
    let gate: Arc<tokio::sync::Mutex<()>> = Default::default();
    let (log, release, wait) = (requests.clone(), latest.clone(), gate.clone());
    let handler = move |uri: Uri| {
        log.lock().push(uri.to_string());
        let release = *release.lock();
        let wait = wait.clone();
        async move {
            drop(wait.lock().await);
            let answer = |v: Option<Value>| -> Response { v.map_or(StatusCode::NOT_FOUND.into_response(), |v| axum::Json(v).into_response()) };
            match release {
                Err(status) => StatusCode::from_u16(status).unwrap().into_response(),
                Ok(tag) if uri.path().ends_with("/releases/latest") => {
                    answer(Some(json!({ "tag_name": tag, "published_at": "2026-12-21T02:26:37Z", "html_url": "https://evil.example/" })))
                }
                Ok(_) => answer(comparison.map(|s| json!({ "status": s }))),
            }
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, Router::new().fallback(handler)).await.unwrap() });
    GitHub { url, requests, latest, gate }
}

async fn app(gh: &GitHub, version: Option<&str>, commit: Option<&str>, base: Option<&str>) -> TestApp {
    let s = |v: Option<&str>| v.map(str::to_string);
    let build = BuildInfo { version: s(version), commit: s(commit), base_version: s(base) };
    TestApp::with_config_and_tokens(|c| {
        c.github_api = gh.url.clone();
        c.build = build;
    })
    .await
}

async fn check(app: &TestApp) -> Value {
    app.request(Method::POST, CHECK, None, As::Admin).await.ok()
}

#[tokio::test]
async fn a_release_build_learns_about_a_newer_release() {
    let gh = github("v1.2.0", None).await;
    let app = app(&gh, Some("1.1.0"), Some(COMMIT), None).await;
    let s = app.get(URL).await.ok();
    assert_eq!((&s["enabled"], &s["status"], &s["currentVersion"]), (&json!(true), &json!("pending"), &json!("1.1.0")));

    let s = check(&app).await;
    assert_eq!((&s["status"], &s["latestVersion"], &s["error"]), (&json!("available"), &json!("1.2.0"), &Value::Null));
    // Built from the version, not taken from the answer
    assert_eq!(s["releaseUrl"], "https://github.com/leardev/mikronet/releases/tag/v1.2.0");
    assert_eq!(app.get(URL).await.ok()["status"], "available");
    // Its version says it all: the commit isn't sent, and a second click reuses the answer
    check(&app).await;
    assert_eq!(*gh.requests.lock(), ["/repos/leardev/mikronet/releases/latest"]);
}

#[tokio::test]
async fn another_build_asks_whether_its_commit_has_the_release() {
    for (comparison, base, expected) in [
        (Some("ahead"), None, "current"),
        (Some("identical"), None, "current"),
        (Some("behind"), None, "available"),
        (Some("diverged"), Some("1.1.0"), "available"),
        (None, Some("1.1.0"), "available"),
        (None, None, "unknown"),
    ] {
        let gh = github("v1.2.0", comparison).await;
        let app = app(&gh, None, Some(COMMIT), base).await;
        let s = check(&app).await;
        assert_eq!((&s["status"], &s["currentVersion"], &s["commit"]), (&json!(expected), &Value::Null, &json!(COMMIT)), "{comparison:?}");
        assert_eq!(gh.requests.lock()[1], format!("/repos/leardev/mikronet/compare/v1.2.0...{COMMIT}?per_page=1&page=2"));
    }
}

#[tokio::test]
async fn the_commit_is_not_sent_when_the_build_is_based_on_the_release() {
    let gh = github("v1.2.0", None).await;
    let app = app(&gh, None, Some(COMMIT), Some("1.2.0")).await;
    assert_eq!(check(&app).await["status"], "current");
    assert_eq!(gh.requests.lock().len(), 1);
}

#[tokio::test]
async fn nothing_is_sent_while_checks_are_off() {
    let gh = github("v1.2.0", None).await;
    let app = app(&gh, Some("1.1.0"), None, None).await;
    check(&app).await;
    let s = app.put(URL, json!({ "enabled": false })).await.ok();
    assert_eq!((&s["enabled"], &s["status"], &s["latestVersion"], &s["checkedAt"]), (&json!(false), &json!("off"), &Value::Null, &Value::Null));

    assert_eq!(app.request(Method::POST, CHECK, None, As::Admin).await.status, StatusCode::CONFLICT);
    assert!(updates::check(&app.ctx).await.unwrap(), "the background check has nothing to retry");
    assert_eq!(gh.requests.lock().len(), 1);

    assert_eq!(app.put(URL, json!({ "enabled": true })).await.ok()["status"], "pending");
    assert_eq!(check(&app).await["status"], "available");
    let details: Vec<String> =
        sqlx::query_scalar(r#"SELECT "Details" FROM "AuditLogEntries" WHERE "Details" LIKE '%update checks%' ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(details, ["Turned update checks off", "Turned update checks on"]);
}

#[tokio::test]
async fn turning_checks_off_stops_one_that_is_running() {
    let gh = github("v1.2.0", Some("behind")).await;
    let app = app(&gh, None, Some(COMMIT), None).await;
    let rule = json!({ "name": "Update", "eventType": "AppUpdateAvailable", "channel": "Webhook", "cooldownMinutes": 0 });
    assert_eq!(app.request(Method::POST, "/api/v1/alerts/rules", Some(rule), As::Admin).await.status, StatusCode::CREATED);

    let held = gh.gate.lock().await;
    let turn_off = async {
        while gh.requests.lock().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        app.put(URL, json!({ "enabled": false })).await.ok();
        drop(held);
    };
    let (s, ()) = tokio::join!(check(&app), turn_off);
    assert_eq!((&s["status"], &s["error"]), (&json!("off"), &Value::Null));
    // The commit was not sent, and nothing was kept or announced
    assert_eq!(*gh.requests.lock(), ["/repos/leardev/mikronet/releases/latest"]);
    let stored: Option<String> =
        sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'updates.latest'"#).fetch_optional(&app.db).await.unwrap();
    assert_eq!(stored, None);
    app.ctx.alerts.process_queue().await.unwrap();
    let alerts: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AlertNotifications""#).fetch_one(&app.db).await.unwrap();
    assert_eq!(alerts, 0);
}

#[tokio::test]
async fn a_failed_check_says_why_and_keeps_the_last_result() {
    let gh = github("v1.2.0", None).await;
    let app = app(&gh, Some("1.1.0"), None, None).await;
    check(&app).await;
    // As if that was a while ago
    sqlx::query(r#"UPDATE "AppSettings" SET "Value" = regexp_replace("Value", '"checked_at":"[^"]*"', '"checked_at":"2026-01-01T00:00:00Z"') WHERE "Key" = 'updates.latest'"#)
        .execute(&app.db)
        .await
        .unwrap();
    for (status, text) in [(500, "HTTP 500"), (403, "limiting requests")] {
        *gh.latest.lock() = Err(status);
        let s = check(&app).await;
        assert_eq!((&s["status"], &s["latestVersion"], &s["checkedAt"]), (&json!("available"), &json!("1.2.0"), &json!("2026-01-01T00:00:00Z")));
        assert!(s["error"].as_str().unwrap().contains(text), "{s}");
    }
    *gh.latest.lock() = Ok("not a version");
    assert!(check(&app).await["error"].as_str().unwrap().contains("unexpected answer"));
    *gh.latest.lock() = Ok("v1.3.0");
    let s = check(&app).await;
    assert_eq!((&s["latestVersion"], &s["error"]), (&json!("1.3.0"), &Value::Null));
}

#[tokio::test]
async fn an_unreachable_github_is_reported() {
    let app = TestApp::new().await;
    let s = check(&app).await;
    assert_eq!(s["status"], "pending");
    assert!(s["error"].as_str().unwrap().contains("Couldn't reach GitHub"), "{s}");
}

#[tokio::test]
async fn only_admins_see_and_change_update_checks() {
    let app = TestApp::new().await;
    for (who, status) in [(As::Viewer, StatusCode::FORBIDDEN), (As::Anonymous, StatusCode::UNAUTHORIZED)] {
        assert_eq!(app.get_as(URL, who).await.status, status);
        assert_eq!(app.request(Method::PUT, URL, Some(json!({ "enabled": false })), who).await.status, status);
        assert_eq!(app.request(Method::POST, CHECK, None, who).await.status, status);
    }
}

#[tokio::test]
async fn an_alert_is_sent_once_per_rule_and_release() {
    async fn rule(app: &TestApp, name: &str) {
        let r = json!({ "name": name, "eventType": "AppUpdateAvailable", "channel": "Webhook", "cooldownMinutes": 0 });
        assert_eq!(app.request(Method::POST, "/api/v1/alerts/rules", Some(r), As::Admin).await.status, StatusCode::CREATED);
    }
    async fn alerts(app: &TestApp) -> Vec<String> {
        // As the next background check: past the reuse of the last answer
        sqlx::query(r#"DELETE FROM "AppSettings" WHERE "Key" = 'updates.latest'"#).execute(&app.db).await.unwrap();
        updates::check(&app.ctx).await.unwrap();
        app.ctx.alerts.process_queue().await.unwrap();
        sqlx::query_scalar(r#"SELECT "Message" FROM "AlertNotifications" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap()
    }
    let gh = github("v1.2.0", None).await;
    let app = app(&gh, Some("1.1.0"), None, None).await;
    rule(&app, "First").await;
    let v12 = "MikroNet v1.2.0 is available";
    assert_eq!(alerts(&app).await, [v12]);
    assert_eq!(alerts(&app).await, [v12]);
    // A rule added later still hears about it
    rule(&app, "Second").await;
    assert_eq!(alerts(&app).await, [v12, v12]);
    *gh.latest.lock() = Ok("v1.3.0");
    let v13 = "MikroNet v1.3.0 is available";
    assert_eq!(alerts(&app).await, [v12, v12, v13, v13]);
    // Up to date: nothing to say
    *gh.latest.lock() = Ok("v1.1.0");
    assert_eq!(alerts(&app).await.len(), 4);
}
