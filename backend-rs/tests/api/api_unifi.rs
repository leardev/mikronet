use axum::http::StatusCode;
use serde_json::json;

use crate::common::TestApp;

// A closed local port: the connection test spawned on save must never reach a real console
const HOST: &str = "https://127.0.0.1:1";
const FP: &str = "AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89";

fn fp_hex() -> String {
    FP.replace(':', "").to_lowercase()
}

#[tokio::test]
async fn a_self_signed_console_is_saved_with_its_pinned_certificate() {
    let app = TestApp::new().await;
    let r = app
        .post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k", "siteName": "s1", "trustSelfSignedCert": true, "tlsFingerprint": FP }))
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let c = app.get("/api/v1/unifi/config").await.ok();
    assert_eq!(c["trustSelfSignedCert"], true);
    assert_eq!(c["tlsFingerprint"], fp_hex());

    // A pin is only forgotten for a new one: the saved key is never sent under trust on first use
    let forget = app.put("/api/v1/unifi/config", json!({ "forgetPin": true })).await;
    assert_eq!(forget.status, StatusCode::BAD_REQUEST);
    assert_eq!(forget.json()["field"], "tlsFingerprint");
    let new_fp = "12".repeat(32);
    let c = app.put("/api/v1/unifi/config", json!({ "forgetPin": true, "tlsFingerprint": new_fp })).await.ok();
    assert_eq!(c["tlsFingerprint"], new_fp);

    // A pin from the client is stored normalized, and turning pinning off drops it
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "tlsFingerprint": FP })).await.ok()["tlsFingerprint"], fp_hex());
    let c = app.put("/api/v1/unifi/config", json!({ "trustSelfSignedCert": false })).await.ok();
    assert_eq!(c["tlsFingerprint"], serde_json::Value::Null);

    // Turning pinning back on, or moving to another console, needs a checked certificate unless a new key comes along
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "trustSelfSignedCert": true })).await.status, StatusCode::BAD_REQUEST);
    app.put("/api/v1/unifi/config", json!({ "trustSelfSignedCert": true, "tlsFingerprint": FP })).await.ok();
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "apiHost": "https://127.0.0.2:1" })).await.status, StatusCode::BAD_REQUEST);
    let moved = app.put("/api/v1/unifi/config", json!({ "apiHost": " https://127.0.0.2:1/ ", "apiKey": "k2" })).await.ok();
    assert_eq!((moved["apiHost"].as_str(), &moved["tlsFingerprint"]), (Some("https://127.0.0.2:1"), &serde_json::Value::Null));
}

#[tokio::test]
async fn an_unpinned_console_keeps_its_saved_key_and_hosts_must_be_https() {
    let app = TestApp::new().await;
    for bad in ["http://127.0.0.1:1", "127.0.0.1", "https://"] {
        let r = app.post("/api/v1/unifi/config", json!({ "apiHost": bad, "apiKey": "k" })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("apiHost")), "{bad}");
    }
    assert_eq!(app.post("/api/v1/unifi/sites", json!({ "apiHost": "http://127.0.0.1:1", "apiKey": "k" })).await.json()["field"], "apiHost");

    // Pinning on, nothing pinned yet: the saved key doesn't move to another address unchecked
    app.post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k", "trustSelfSignedCert": true })).await;
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "apiHost": "https://127.0.0.2:1" })).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "apiHost": "http://127.0.0.1:1" })).await.json()["field"], "apiHost");
    // Other settings of the same console still save
    assert_eq!(app.put("/api/v1/unifi/config", json!({ "apiHost": HOST, "pollingIntervalSeconds": 120 })).await.ok()["pollingIntervalSeconds"], 120);
}

#[tokio::test]
async fn the_saved_key_does_not_move_to_another_console() {
    let app = TestApp::new().await;
    // Checked by a public CA, or pinned: a valid certificate for another address proves nothing about it
    app.post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k" })).await;
    for change in [
        json!({ "apiHost": "https://127.0.0.2:1" }),
        json!({ "apiHost": "https://127.0.0.2:1", "apiKey": "" }),
        json!({ "apiHost": "https://127.0.0.2:1", "trustSelfSignedCert": true, "tlsFingerprint": FP }),
    ] {
        let r = app.put("/api/v1/unifi/config", change.clone()).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("apiKey")), "{change}");
    }
    assert_eq!(app.get("/api/v1/unifi/config").await.ok()["apiHost"], HOST);
    let moved = app.put("/api/v1/unifi/config", json!({ "apiHost": "https://127.0.0.2:1", "apiKey": "k2" })).await.ok();
    assert_eq!(moved["apiHost"], "https://127.0.0.2:1");
}

#[tokio::test]
async fn the_saved_key_is_withheld_until_the_certificate_is_checked() {
    let app = TestApp::new().await;
    app.post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k", "trustSelfSignedCert": true, "tlsFingerprint": FP })).await;
    // Pinned mode without an expected certificate: only the certificate is fetched, without the key
    let probe = app.post("/api/v1/unifi/sites", json!({ "apiHost": HOST, "trustSelfSignedCert": true })).await;
    assert_eq!(probe.status, StatusCode::BAD_REQUEST);
    assert!(probe.json()["error"].as_str().unwrap().starts_with("Couldn't reach the console"), "{}", probe.text());
    // With the certificate to expect, the sites are fetched with the saved key
    let pinned = app.post("/api/v1/unifi/sites", json!({ "apiHost": HOST, "trustSelfSignedCert": true, "tlsFingerprint": FP })).await;
    assert!(pinned.json()["error"].as_str().unwrap().starts_with("Failed to fetch sites"), "{}", pinned.text());
}

#[tokio::test]
async fn a_fingerprint_is_ignored_without_pinning_and_must_be_sha256() {
    let app = TestApp::new().await;
    let bad = app
        .post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k", "trustSelfSignedCert": true, "tlsFingerprint": "abcd" }))
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    assert_eq!(bad.json()["field"], "tlsFingerprint");

    let c = app.post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k", "tlsFingerprint": FP })).await.json();
    assert_eq!(c["trustSelfSignedCert"], false);
    assert_eq!(c["tlsFingerprint"], serde_json::Value::Null);
}

#[tokio::test]
async fn the_saved_key_is_only_sent_to_the_saved_console() {
    let app = TestApp::new().await;
    // No saved console: a key is required
    assert_eq!(app.post("/api/v1/unifi/sites", json!({ "apiHost": HOST })).await.status, StatusCode::BAD_REQUEST);

    app.post("/api/v1/unifi/config", json!({ "apiHost": HOST, "apiKey": "k" })).await;
    let other = app.post("/api/v1/unifi/sites", json!({ "apiHost": "https://127.0.0.2:1" })).await;
    assert_eq!(other.status, StatusCode::BAD_REQUEST);
    assert_eq!(other.json()["error"], "apiKey is required");

    // The saved console with the saved key gets as far as connecting (and fails: nothing listens there)
    let same = app.post("/api/v1/unifi/sites", json!({ "apiHost": format!("{HOST}/") })).await;
    assert_eq!(same.status, StatusCode::BAD_REQUEST);
    assert!(same.json()["error"].as_str().unwrap().starts_with("Failed to fetch sites"), "{}", same.text());
}

#[tokio::test]
async fn the_demo_console_is_never_contacted() {
    let app = TestApp::with_config_and_tokens(|c| c.seed_demo_data = true).await;
    mikrotik_network::services::demo_seed::seed(&app.db).await.unwrap();
    // Its name could belong to a real console on the network the demo runs in
    assert_eq!(app.post("/api/v1/unifi/sync", json!({})).await.status, StatusCode::CONFLICT);
    assert_eq!(app.get("/api/v1/unifi/sites").await.status, StatusCode::CONFLICT);
    let saved_key = json!({ "apiHost": "https://unifi.home.arpa", "apiKey": "", "trustSelfSignedCert": false });
    assert_eq!(app.post("/api/v1/unifi/sites", saved_key).await.status, StatusCode::CONFLICT);
    assert_eq!(app.get("/api/v1/unifi/config").await.ok()["connectionStatus"], "Connected");
}
