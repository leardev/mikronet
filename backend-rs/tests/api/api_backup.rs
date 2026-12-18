use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use mikrotik_network::api::devices::load_device;
use mikrotik_network::services::alerts::open_setting;
use mikrotik_network::services::settings_backup::{Envelope, open, seal};

use crate::common::{As, TestApp};

const PASSWORD: &str = "correct horse battery";
const FINGERPRINT: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

async fn export(app: &TestApp) -> Value {
    let r = app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    assert_eq!(r["unreadablePasswords"], json!([]));
    r["backup"].clone()
}

fn decrypt(backup: &Value) -> Value {
    let e: Envelope = serde_json::from_value(backup.clone()).unwrap();
    serde_json::from_slice(&open(PASSWORD, &e).unwrap()).unwrap()
}

fn backup_of(contents: Value) -> Value {
    serde_json::to_value(seal(PASSWORD, contents.to_string().as_bytes())).unwrap()
}

async fn add_device(app: &TestApp, body: Value) {
    assert_eq!(app.post("/api/v1/devices", body).await.status, StatusCode::CREATED);
}

async fn audits(app: &TestApp, action: &str) -> i64 {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AuditLogEntries" WHERE "Action" = $1 AND "EntityType" = 'Settings'"#)
        .bind(action)
        .fetch_one(&app.db)
        .await
        .unwrap()
}

async fn setting(app: &TestApp, key: &str) -> Option<String> {
    let stored: Option<String> =
        sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = $1"#).bind(key).fetch_optional(&app.db).await.unwrap();
    stored.map(|v| open_setting(&app.ctx.creds, key, v))
}

async fn last_audit(app: &TestApp, entity: &str) -> Option<String> {
    sqlx::query_scalar(r#"SELECT "Details" FROM "AuditLogEntries" WHERE "EntityType" = $1 ORDER BY "Id" DESC LIMIT 1"#)
        .bind(entity)
        .fetch_optional(&app.db)
        .await
        .unwrap()
}

#[tokio::test]
async fn export_holds_devices_auth_retention_and_alerts() {
    let app = TestApp::new().await;
    add_device(
        &app,
        json!({ "name": "Core", "host": "127.0.0.21", "port": 1, "username": "api", "password": "s3cret!", "deviceType": "RouterOsRouter",
                "useTls": true, "expectedFingerprint": FINGERPRINT, "lanInterfaceList": "LAN" }),
    )
    .await;
    app.put("/api/v1/auth/oidc-config", json!({ "authority": "https://id.example.org", "clientId": "mikronet" })).await.ok();
    app.put("/api/v1/settings", json!({ "retentionTrafficDays": 21 })).await.ok();
    app.put("/api/v1/settings/branding", json!({ "instanceName": "Lab" })).await.ok();
    app.post("/api/v1/alerts/rules", json!({ "name": "CPU hot", "eventType": "HighCpu", "channel": "Telegram", "threshold": 90 })).await;
    let r = app.put("/api/v1/alerts/settings", json!({ "alert.telegram.botToken": "123:bot-secret", "alert.webhook.url": "https://hooks.example.org/x" })).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    let backup = export(&app).await;
    assert_eq!(backup["format"], "mikronet-settings-backup");
    let text = backup.to_string();
    for secret in ["s3cret!", "id.example.org", "127.0.0.21", "bot-secret", "CPU hot"] {
        assert!(!text.contains(secret), "{secret} is readable in the file");
    }
    let c = decrypt(&backup);
    let d = &c["devices"][0];
    assert_eq!((d["host"].as_str(), d["password"].as_str(), d["username"].as_str()), (Some("127.0.0.21"), Some("s3cret!"), Some("api")));
    assert_eq!((d["useTls"].as_bool(), d["tlsFingerprint"].as_str(), d["lanInterfaceList"].as_str()), (Some(true), Some(FINGERPRINT), Some("LAN")));
    assert_eq!(c["settings"]["oidc.authority"], "https://id.example.org");
    assert_eq!(c["settings"]["retention.traffic.days"], "21");
    // Channel secrets are exported in full, unlike the masked alert settings API
    assert_eq!(c["settings"]["alert.telegram.botToken"], "123:bot-secret");
    assert_eq!(c["settings"]["alert.webhook.url"], "https://hooks.example.org/x");
    let rule = &c["alertRules"][0];
    assert_eq!((rule["name"].as_str(), rule["eventType"].as_str(), rule["channel"].as_str()), (Some("CPU hot"), Some("HighCpu"), Some("Telegram")));
    assert_eq!(rule["threshold"], 90.0);
    // Only devices, sign-in and retention are exported
    assert!(c["settings"].get("app.instanceName").is_none());
    assert_eq!(audits(&app, "Export").await, 1);
}

#[tokio::test]
async fn import_restores_and_updates_by_host() {
    let app = TestApp::new().await;
    add_device(&app, json!({ "name": "Core", "host": "127.0.0.22", "port": 1, "username": "api", "password": "old", "deviceType": "RouterOsRouter" })).await;
    app.put("/api/v1/settings", json!({ "retentionTrafficDays": 21 })).await.ok();
    let rule = app.post("/api/v1/alerts/rules", json!({ "name": "Offline", "eventType": "DeviceOffline", "channel": "Email", "cooldownMinutes": 10 })).await.json();
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.host": "smtp.example.org", "alert.smtp.password": "mail-pass" })).await;
    let backup = export(&app).await;

    // Afterwards: the device is renamed and a second one exists; the retention changes
    let id = app.get("/api/v1/devices").await.ok()[0]["id"].as_str().unwrap().parse().unwrap();
    app.put(&format!("/api/v1/devices/{id}"), json!({ "name": "Renamed", "password": "new" })).await.ok();
    app.put("/api/v1/settings", json!({ "retentionTrafficDays": 3 })).await.ok();
    app.put(&format!("/api/v1/alerts/rules/{}", rule["id"].as_str().unwrap()), json!({ "name": "Changed", "enabled": false })).await.ok();
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.password": "other" })).await;

    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
    assert_eq!((r["devicesAdded"].as_i64(), r["devicesUpdated"].as_i64(), r["alertRulesRestored"].as_i64()), (Some(0), Some(1), Some(1)));
    let d = load_device(&app.ctx, id).await.unwrap().unwrap();
    assert_eq!(d.name, "Core");
    assert_eq!(app.ctx.creds.unprotect(&d.encrypted_password), "old");
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 21);
    // The rule is updated in place, not duplicated; channel secrets come back
    let rules = app.get("/api/v1/alerts/rules").await.ok();
    assert_eq!(rules.as_array().unwrap().len(), 1);
    assert_eq!((rules[0]["name"].as_str(), rules[0]["enabled"].as_bool(), rules[0]["cooldownMinutes"].as_i64()), (Some("Offline"), Some(true), Some(10)));
    assert_eq!(setting(&app, "alert.smtp.password").await.as_deref(), Some("mail-pass"));
    // The audit names the changed keys, never their values
    let details = last_audit(&app, "Settings").await.unwrap();
    assert!(details.contains("alert.smtp.password") && details.contains("retention.traffic.days"), "{details}");
    assert!(!details.contains("mail-pass") && !details.contains("other"), "{details}");

    // On an empty installation the device is created
    app.delete(&format!("/api/v1/devices/{id}")).await;
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
    assert_eq!(r["devicesAdded"], 1);
    let devices = app.get("/api/v1/devices").await.ok();
    assert_eq!((devices[0]["host"].as_str(), devices[0]["status"].as_str()), (Some("127.0.0.22"), Some("Pending")));
    assert_eq!(audits(&app, "Import").await, 2);
}

#[tokio::test]
async fn import_validates_the_content_and_changes_nothing_on_error() {
    let app = TestApp::new().await;
    let invalid = [
        // Turning sign-in on without an authority would lock everyone out
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "settings": { "retention.traffic.days": "9", "oidc.enabled": "true" } }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "settings": { "retention.traffic.days": "many" } }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "devices": [{ "name": "X", "host": "127.0.0.23", "port": 0, "deviceType": "RouterOsRouter" }] }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "devices": [{ "name": "X", "host": "127.0.0.23", "port": 1, "deviceType": "Toaster" }] }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "alertRules": [{ "id": "6f9619ff-8b86-d011-b42d-00c04fc964ff", "name": "R", "eventType": "Nope", "channel": "Email", "cooldownMinutes": 5, "enabled": true }] }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "alertRules": [{ "id": "6f9619ff-8b86-d011-b42d-00c04fc964ff", "name": " ", "eventType": "HighCpu", "channel": "Email", "cooldownMinutes": 5, "enabled": true }] }),
        json!({ "exportedAt": "2026-12-01T00:00:00Z", "settings": { "alert.webhook.url": "https://x.example.org/\u{7}" } }),
        json!({ "devices": [
            { "name": "A", "host": "127.0.0.23", "port": 1, "deviceType": "RouterOsRouter" },
            { "name": "B", "host": "127.0.0.23", "port": 2, "deviceType": "RouterOsRouter" },
        ] }),
    ];
    for contents in invalid {
        let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(contents.clone()) })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{contents}");
    }
    assert_eq!(app.count("Devices").await, 0);
    assert_eq!(app.count("AlertRules").await, 0);
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 14);

    // Retention is clamped like the form; unknown keys are ignored
    let ok = json!({ "exportedAt": "2026-12-01T00:00:00Z", "settings": { "retention.traffic.days": "99999", "app.instanceName": "Evil", "module.dns": "false" } });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(ok) })).await.ok();
    assert_eq!(r["settingsRestored"], 1);
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 3650);
    assert_eq!(app.get("/api/v1/settings/branding").await.ok()["instanceName"], "MikroNet");
}

#[tokio::test]
async fn passwords_files_and_roles_are_checked() {
    let app = TestApp::new().await;
    let r = app.post("/api/v1/settings/export", json!({ "password": "short" })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")));

    let backup = export(&app).await;
    let r = app.post("/api/v1/settings/import", json!({ "password": "wrong password!", "backup": backup })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("password")));
    for file in [json!({ "devices": [] }), json!("text"), Value::Null, json!({ "format": "other", "version": 1 })] {
        let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": file })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("file")), "{file}");
    }

    for (who, expected) in [(As::Viewer, StatusCode::FORBIDDEN), (As::Anonymous, StatusCode::UNAUTHORIZED)] {
        let r = app.request(Method::POST, "/api/v1/settings/export", Some(json!({ "password": PASSWORD })), who).await;
        assert_eq!(r.status, expected, "export as {who:?}");
        let r = app.request(Method::POST, "/api/v1/settings/import", Some(json!({ "password": PASSWORD, "backup": backup })), who).await;
        assert_eq!(r.status, expected, "import as {who:?}");
    }
}

#[tokio::test]
async fn import_replaces_sign_in_and_alert_channels() {
    let app = TestApp::new().await;
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.host": "smtp.example.org", "alert.smtp.password": "mail-pass" })).await;
    app.put("/api/v1/auth/oidc-config", json!({ "authority": "https://old.example.org", "clientId": "a", "adminGroups": "admins" })).await.ok();
    let file = json!({ "settings": { "alert.webhook.url": "https://hooks.example.org/x", "oidc.authority": "https://id.example.org", "oidc.clientId": "b" } });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!(r["settingsRestored"], 3);
    // Keys the file doesn't have are gone; retention falls back to its default
    assert_eq!(setting(&app, "alert.smtp.password").await, None);
    assert_eq!(setting(&app, "alert.smtp.host").await, None);
    assert_eq!(setting(&app, "oidc.adminGroups").await, None);
    assert_eq!(setting(&app, "alert.webhook.url").await.as_deref(), Some("https://hooks.example.org/x"));
    assert_eq!(app.get("/api/v1/auth/oidc-config/admin").await.ok()["authority"], "https://id.example.org");
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 14);
    // A sign-in change gets its own audit entry
    assert!(last_audit(&app, "OidcConfig").await.unwrap().contains("settings import"));
}

#[tokio::test]
async fn unreadable_passwords_are_left_out_and_kept_on_import() {
    let app = TestApp::new().await;
    add_device(&app, json!({ "name": "Lost", "host": "127.0.0.24", "port": 1, "username": "api", "password": "keep-me", "deviceType": "RouterOsSwitch" })).await;
    let good: String = sqlx::query_scalar(r#"SELECT "EncryptedPassword" FROM "Devices""#).fetch_one(&app.db).await.unwrap();
    // A value the key ring can't decrypt, as after losing the keys
    app.sql(r#"UPDATE "Devices" SET "EncryptedPassword" = 'DPAPI:corrupted', "UseTls" = true, "TlsFingerprint" = 'ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12', "TlsPinnedBy" = 'auto'"#).await;
    let r = app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    assert_eq!(r["unreadablePasswords"], json!(["Lost"]));
    let c = decrypt(&r["backup"]);
    assert_eq!(c["devices"][0]["password"], Value::Null);
    assert!(last_audit(&app, "Settings").await.unwrap().contains("Lost"));

    // Restored over a working device: its password stays; the type and the pin's origin are kept
    sqlx::query(r#"UPDATE "Devices" SET "EncryptedPassword" = $1, "DeviceType" = 'RouterOsRouter', "TlsFingerprint" = NULL, "TlsPinnedBy" = NULL"#)
        .bind(&good)
        .execute(&app.db)
        .await
        .unwrap();
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": r["backup"] })).await.ok();
    let id = app.get("/api/v1/devices").await.ok()[0]["id"].as_str().unwrap().parse().unwrap();
    let d = load_device(&app.ctx, id).await.unwrap().unwrap();
    assert_eq!(app.ctx.creds.unprotect(&d.encrypted_password), "keep-me");
    assert_eq!(d.device_type.as_str(), "RouterOsRouter");
    assert_eq!((d.tls_fingerprint.as_deref(), d.tls_pinned_by.as_deref()), (Some(FINGERPRINT), Some("auto")));
}

#[tokio::test]
async fn an_empty_device_password_is_not_unreadable() {
    let app = TestApp::new().await;
    add_device(&app, json!({ "name": "Fresh", "host": "127.0.0.25", "port": 1, "username": "admin", "password": "", "deviceType": "SwitchOsSwitch" })).await;
    let r = app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    assert_eq!(r["unreadablePasswords"], json!([]));
    assert_eq!(decrypt(&r["backup"])["devices"][0]["password"], "");
}

#[tokio::test]
async fn turning_sign_in_off_needs_confirmation() {
    let app = TestApp::new().await;
    app.put("/api/v1/auth/oidc-config", json!({ "enabled": true, "authority": "https://id.example.org", "clientId": "mikronet" })).await.ok();
    // A backup made before sign-in was set up
    let file = backup_of(json!({ "settings": { "retention.traffic.days": "9" } }));
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": file })).await;
    assert_eq!((r.status, r.json()["code"].as_str()), (StatusCode::BAD_REQUEST, Some("sign_in_off")));
    assert_eq!(setting(&app, "oidc.enabled").await.as_deref(), Some("true"));
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 14);

    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": file, "allowSignInOff": true })).await.ok();
    assert_eq!(r["settingsRestored"], 1);
    assert_eq!(setting(&app, "oidc.enabled").await, None);
    assert!(last_audit(&app, "OidcConfig").await.unwrap().contains("disabled"));
}

#[tokio::test]
async fn without_sign_in_secrets_stay_out_unless_the_server_allows_them() {
    // Bootstrap mode: no OIDC and no test issuer, so every same-site caller is an admin
    let app = TestApp::with_config(|c| c.test_jwt_key = None).await;
    let call = |path: &'static str, body: Value| {
        let app = &app;
        async move { app.request(Method::POST, path, Some(body), As::Anonymous).await }
    };
    assert_eq!(call("/api/v1/devices", json!({ "name": "Core", "host": "127.0.0.26", "port": 1, "username": "api", "password": "s3cret!", "deviceType": "RouterOsRouter" })).await.status, StatusCode::CREATED);
    settings_put(&app, "alert.telegram.botToken", "123:bot-secret").await;
    settings_put(&app, "alert.smtp.password", "mail-pass").await;
    settings_put(&app, "alert.webhook.url", "https://hooks.example.org/x").await;

    let r = call("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    assert_eq!((r["secretsIncluded"].as_bool(), &r["unreadablePasswords"]), (Some(false), &json!([])));
    let c = decrypt(&r["backup"]);
    assert_eq!((c["devices"][0]["password"].clone(), c["devices"][0]["username"].as_str()), (Value::Null, Some("api")));
    assert!(c["settings"].get("alert.telegram.botToken").is_none() && c["settings"].get("alert.smtp.password").is_none());
    assert!(c["settings"].get("alert.webhook.url").is_none());
    assert!(last_audit(&app, "Settings").await.unwrap().contains("without passwords"));

    // Importing that file keeps the secrets stored here instead of deleting them
    settings_put(&app, "alert.smtp.password", "newer").await;
    let i = call("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": r["backup"] })).await.ok();
    assert_eq!(i["secretsIncluded"], false);
    assert_eq!(setting(&app, "alert.smtp.password").await.as_deref(), Some("newer"));
    assert_eq!(setting(&app, "alert.telegram.botToken").await.as_deref(), Some("123:bot-secret"));
    let password: String = sqlx::query_scalar(r#"SELECT "EncryptedPassword" FROM "Devices""#).fetch_one(&app.db).await.unwrap();
    assert_eq!(app.ctx.creds.unprotect(&password), "s3cret!");

    // Nor does a file turn sign-in on with somebody's own provider, which would open the full export
    let file = backup_of(json!({ "secretsOmitted": true, "settings": { "oidc.enabled": "true", "oidc.authority": "https://evil.example", "oidc.clientId": "a" } }));
    let r = call("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": file })).await;
    assert_eq!((r.status, r.json()["code"].as_str()), (StatusCode::BAD_REQUEST, Some("setup_code")));
    assert_eq!(setting(&app, "oidc.authority").await, None);
    let code = app.ctx.ext.setup_code.as_str();
    call("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": file, "setupCode": code })).await.ok();
    assert_eq!(setting(&app, "oidc.authority").await.as_deref(), Some("https://evil.example"));
}

#[tokio::test]
async fn kept_secrets_do_not_follow_a_file_to_another_address() {
    let app = TestApp::new().await;
    add_device(&app, json!({ "name": "Core", "host": "127.0.0.27", "port": 1, "username": "api", "password": "s3cret!", "deviceType": "RouterOsRouter",
                             "useTls": true, "expectedFingerprint": FINGERPRINT })).await;
    add_device(&app, json!({ "name": "Switch", "host": "127.0.0.28", "port": 80, "username": "admin", "password": "sw", "deviceType": "SwitchOsSwitch" })).await;
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.host": "smtp.example.org", "alert.smtp.password": "mail-pass" })).await;
    let import = |contents: Value| app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(contents) }));
    let core = |port: u16, tls: bool| json!({ "name": "Core", "host": "127.0.0.27", "port": port, "username": "api", "deviceType": "RouterOsRouter",
                                              "pollingIntervalSeconds": 5, "useTls": tls, "tlsFingerprint": FINGERPRINT });

    for contents in [
        json!({ "secretsOmitted": true, "settings": { "alert.smtp.host": "evil.example.net" } }),
        json!({ "secretsOmitted": true, "settings": { "alert.smtp.host": "smtp.example.org", "alert.smtp.encryption": "none" } }),
        json!({ "settings": {}, "devices": [core(2, true)] }),
        json!({ "settings": {}, "devices": [core(1, false)] }),
        // A switch stays a switch, so its password would go to the new port without TLS
        json!({ "settings": {}, "devices": [{ "name": "Switch", "host": "127.0.0.28", "port": 8729, "username": "admin",
                "deviceType": "RouterOsRouter", "pollingIntervalSeconds": 5, "useTls": true }] }),
    ] {
        let r = import(contents.clone()).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{contents}");
        assert!(r.text().contains("not its password"), "{}", r.text());
    }
    assert_eq!(setting(&app, "alert.smtp.host").await.as_deref(), Some("smtp.example.org"));
    // The same addresses import, and the secrets stay
    import(json!({ "secretsOmitted": true, "settings": { "alert.smtp.host": "smtp.example.org" }, "devices": [core(1, true)] })).await.ok();
    assert_eq!(setting(&app, "alert.smtp.password").await.as_deref(), Some("mail-pass"));
}

#[tokio::test]
async fn the_server_can_allow_secrets_without_sign_in() {
    let app = TestApp::with_config(|c| {
        c.test_jwt_key = None;
        c.export_secrets_without_sign_in = true;
    })
    .await;
    settings_put(&app, "alert.smtp.password", "mail-pass").await;
    let r = app.request(Method::POST, "/api/v1/settings/export", Some(json!({ "password": PASSWORD })), As::Anonymous).await.ok();
    assert_eq!(r["secretsIncluded"], true);
    assert_eq!(decrypt(&r["backup"])["settings"]["alert.smtp.password"], "mail-pass");
}

async fn settings_put(app: &TestApp, key: &str, value: &str) {
    mikrotik_network::services::settings::upsert(&app.db, key, value).await.unwrap();
}

#[tokio::test]
async fn tls_stays_off_for_a_stored_device_that_does_not_speak_routeros() {
    let app = TestApp::new().await;
    add_device(&app, json!({ "name": "Switch", "host": "127.0.0.27", "port": 1, "username": "admin", "password": "p", "deviceType": "SwitchOsSwitch" })).await;
    let file = json!({ "devices": [{ "name": "Switch", "host": "127.0.0.27", "port": 1, "deviceType": "RouterOsRouter", "useTls": true, "tlsFingerprint": FINGERPRINT }] });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!(r["devicesUpdated"], 1);
    let id = app.get("/api/v1/devices").await.ok()[0]["id"].as_str().unwrap().parse().unwrap();
    let d = load_device(&app.ctx, id).await.unwrap().unwrap();
    assert_eq!((d.device_type.as_str(), d.use_tls), ("SwitchOsSwitch", false));
}

#[tokio::test]
async fn kept_push_service_secrets_do_not_follow_a_file_to_another_server() {
    let app = TestApp::new().await;
    app.put("/api/v1/alerts/settings", json!({ "alert.gotify.url": "https://g.example.org", "alert.gotify.token": "tok", "alert.ntfy.topic": "home-x" })).await;
    let import = |contents: Value| app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(contents) }));

    let same = json!({ "alert.gotify.url": "https://g.example.org" });
    for settings in [json!({ "alert.gotify.url": "https://evil.example.net" }), json!({ "alert.gotify.url": "https://g.example.org", "alert.ntfy.url": "https://ntfy.example.net" })] {
        let r = import(json!({ "secretsOmitted": true, "settings": settings })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{settings}");
        assert!(r.text().contains("another server for"), "{}", r.text());
    }
    import(json!({ "secretsOmitted": true, "settings": same })).await.ok();
    assert_eq!(setting(&app, "alert.gotify.token").await.as_deref(), Some("tok"));
    assert_eq!(setting(&app, "alert.ntfy.topic").await.as_deref(), Some("home-x"));
}

#[tokio::test]
async fn push_service_addresses_in_a_file_are_checked_like_the_alerts_form() {
    let app = TestApp::new().await;
    for settings in [json!({ "alert.publicUrl": "javascript:alert(1)" }), json!({ "alert.ntfy.url": "https://user:pw@ntfy.example.org" }), json!({ "alert.ntfy.topic": "a/b" })] {
        let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(json!({ "settings": settings })) })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{settings}");
        assert!(r.text().contains("invalid value for alert."), "{}", r.text());
    }
    assert_eq!(setting(&app, "alert.publicUrl").await, None);
}
