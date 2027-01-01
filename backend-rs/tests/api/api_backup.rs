use axum::http::{Method, StatusCode};
use serde_json::{Value, json};

use mikrotik_network::api::devices::load_device;
use mikrotik_network::services::alerts::open_setting;
use mikrotik_network::services::settings_backup::{Envelope, MIN_ITERATIONS, open, seal_with};

use crate::common::{As, NewClient, TestApp, client};

const PASSWORD: &str = "correct horse battery";
const FINGERPRINT: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

async fn export(app: &TestApp) -> Value {
    let r = export_result(app).await;
    assert_eq!(r["unreadablePasswords"], json!([]));
    r["backup"].clone()
}

async fn export_result(app: &TestApp) -> Value {
    app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok()
}

fn decrypt(backup: &Value) -> Value {
    let e: Envelope = serde_json::from_value(backup.clone()).unwrap();
    serde_json::from_slice(&open(PASSWORD, &e).unwrap()).unwrap()
}

fn backup_of(contents: Value) -> Value {
    serde_json::to_value(seal_with(PASSWORD, contents.to_string().as_bytes(), MIN_ITERATIONS)).unwrap()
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
    assert_eq!(c["settings"]["app.instanceName"], "Lab");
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
    app.put("/api/v1/alerts/settings", json!({ "alert.smtp.password": "newer-pass" })).await;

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
    assert!(!details.contains("mail-pass") && !details.contains("newer-pass"), "{details}");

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
    let ok = json!({ "exportedAt": "2026-12-01T00:00:00Z", "settings": { "retention.traffic.days": "99999", "app.setupState": "completed", "module.dns": "false" } });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(ok) })).await.ok();
    assert_eq!(r["settingsRestored"], 1);
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 3650);
    assert_eq!((setting(&app, "app.setupState").await, setting(&app, "module.dns").await), (None, None));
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

/// Tables without a part in the backup: what MikroNet collected, and what it keeps for itself. A new table fails
/// `every_table_is_backed_up_or_left_out_on_purpose` until it is exported or listed here.
const NOT_BACKED_UP: &[&str] = &[
    "AlertNotifications", "ArpEntries", "AuditLogEntries", "BridgeHostEntries", "ClientSessions", "ClientUploadHours", "DeviceConfigChanges", "DeviceConfigs",
    "DeviceCounterSamples", "DeviceEvents", "DeviceHealthReadings", "DeviceHealthSensors", "DeviceInsightAreas", "DeviceItemStates", "DeviceMetrics",
    "DevicePortSamples", "DeviceUplinks", "DeviceVlans", "DnsQueries", "FirmwareReleases", "GeoTrafficSummaries", "IconCacheEntries", "IdsIncidents", "Incidents",
    "LatencyMeasurements", "NetworkReports", "SchemaMigrations", "TopologyLinks", "TrafficEntries", "UnifiClients", "UnifiDevices", "UnifiNetworks",
    "UnifiWifiBroadcasts", "WanInfos", "WatchdogChecks", "WatchdogEvents",
];
const BACKED_UP: &[&str] = &[
    "AlertRules", "AppSettings", "AuthTokens", "Clients", "DashboardLayouts", "DeviceIgnoredItems", "Devices", "IdsSuppressions", "MaintenanceWindows",
    "MonitoredHosts", "Passkeys", "PublicServices", "ServiceNames", "SharedAddresses", "UnifiConfigs", "Users", "WatchdogTargets",
];

#[tokio::test]
async fn every_table_is_backed_up_or_left_out_on_purpose() {
    let app = TestApp::new().await;
    let tables: Vec<String> = sqlx::query_scalar("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' ORDER BY 1").fetch_all(&app.db).await.unwrap();
    let mut known: Vec<&str> = NOT_BACKED_UP.iter().chain(BACKED_UP).copied().collect();
    known.sort_unstable();
    assert_eq!(tables, known, "add a new table to the settings backup (src/api/backup/), or to NOT_BACKED_UP");
}

const MAC: &str = "AA:BB:CC:00:11:22";

/// Changes every setting and list an admin can change, except accounts.
async fn configure(app: &TestApp) {
    add_device(app, json!({ "name": "Core", "host": "127.0.0.31", "port": 1, "username": "api", "password": "s3cret!", "deviceType": "RouterOsRouter" })).await;
    let device = app.get("/api/v1/devices").await.ok()[0]["id"].as_str().unwrap().to_string();
    assert_eq!(app.put(&format!("/api/v1/devices/{device}/health/ignored"), json!({ "sensorKeys": ["fan1-speed"] })).await.status, StatusCode::NO_CONTENT);
    app.put("/api/v1/settings", json!({ "retentionTrafficDays": 21, "dnsEnrichment": false, "dnsLocalDomains": ["example.com", "lab.example.org"] })).await.ok();
    app.put("/api/v1/settings/branding", json!({ "instanceName": "Lab" })).await.ok();
    app.put("/api/v1/settings/updates", json!({ "enabled": false })).await.ok();
    app.put("/api/v1/settings/geoip", json!({ "token": "geo123" })).await.ok();
    app.put("/api/v1/settings/setup", json!({ "state": "completed" })).await.ok();
    app.put("/api/v1/modules", json!({ "modules": { "topology": false } })).await.ok();
    app.put("/api/v1/presence/settings", json!({ "awayAfterMinutes": 25 })).await.ok();
    let mut thresholds = app.get("/api/v1/settings/monitoring-thresholds").await.ok();
    thresholds["cpuTemp"]["warn"] = json!(61.0);
    app.put("/api/v1/settings/monitoring-thresholds", thresholds).await.ok();
    app.put("/api/v1/ids/settings", json!({ "addressListPatterns": ["blocked*", "scanners"] })).await.ok();
    app.put("/api/v1/ids/feeds/abusech-key", json!({ "authKey": "abuse456" })).await.ok();
    let feed = app.get("/api/v1/ids/feeds").await.ok()[0]["id"].as_str().unwrap().to_string();
    app.put(&format!("/api/v1/ids/feeds/{feed}?enabled=false"), json!({})).await.ok();
    app.put("/api/v1/reports/settings", json!({ "enabled": true, "emailTo": "ops@example.org" })).await.ok();
    let channels = json!({ "alert.publicUrl": "https://mikronet.example.org", "alert.ntfy.url": "https://ntfy.example.org", "alert.ntfy.topic": "home-x",
                           "alert.smtp.host": "smtp.example.org", "alert.smtp.password": "mail-pass" });
    assert_eq!(app.put("/api/v1/alerts/settings", channels).await.status, StatusCode::NO_CONTENT);
    app.post("/api/v1/alerts/rules", json!({ "name": "CPU hot", "eventType": "HighCpu", "channel": "Ntfy", "threshold": 90 })).await;

    let created = |r: crate::common::Resp| assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    created(app.post("/api/v1/shared-addresses", json!({ "name": "Ingress", "addresses": ["10.0.0.192/27", "2001:db8::10-2001:db8::1f"] })).await);
    created(app.post("/api/v1/latency/hosts", json!({ "host": "2001:db8::53", "label": "DNS" })).await);
    created(app.post("/api/v1/watchdog/targets", json!({ "label": "Site", "hostname": "www.example.org", "checkType": "Dns", "dnsServer": "192.0.2.53" })).await);
    created(app.post("/api/v1/ids/suppressions", json!({ "name": "Scanner", "peer": "203.0.113.9", "maxSeverity": "warning", "durationHours": 48 })).await);
    app.put("/api/v1/ids/services/public", json!({ "client": "10.0.0.200", "protocol": "TCP", "port": 443, "public": true })).await.ok();
    app.put("/api/v1/ids/services/name", json!({ "client": "10.0.0.200", "port": 443, "name": "Web" })).await.ok();
    let now = chrono::Utc::now();
    let window = json!({ "name": "Upgrade", "startsAt": now, "endsAt": now + chrono::Duration::hours(4), "deviceIds": [device] });
    created(app.post("/api/v1/maintenance", window).await);
    let layout = json!({ "layoutJson": r#"[{"id":"wan","type":"wan","x":0,"y":0,"w":12,"h":1}]"# });
    app.put("/api/v1/dashboard/layout", layout).await.ok();
    created(app.post("/api/v1/unifi/config", json!({ "apiHost": "https://127.0.0.1:1", "apiKey": "unifi-key", "siteName": "s1", "trustSelfSignedCert": true, "tlsFingerprint": FINGERPRINT })).await);
    let id = client(app, NewClient::new(MAC)).await;
    app.put(&format!("/api/v1/clients/{id}"), json!({ "displayName": "Ada's phone", "icon": "phone", "trackPresence": true, "person": "Ada" })).await.ok();
    client(app, NewClient::new("AA:BB:CC:00:11:33")).await;
}

/// A file's content without what differs between two exports of the same configuration.
fn comparable(backup: &Value) -> Value {
    let mut c = decrypt(backup);
    c.as_object_mut().unwrap().remove("exportedAt");
    // Listed by name, which a rule without one only gets in the file
    c["alertRules"].as_array_mut().unwrap().sort_by_key(|r| r["id"].to_string());
    c
}

#[tokio::test]
async fn everything_configurable_moves_to_another_installation() {
    let old = TestApp::new().await;
    configure(&old).await;
    let device = old.get("/api/v1/devices").await.ok()[0]["id"].as_str().unwrap().to_string();
    for keys in [json!([""]), json!(["x".repeat(129)])] {
        let r = old.put(&format!("/api/v1/devices/{device}/health/ignored"), json!({ "sensorKeys": keys })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{keys}");
    }
    for to in ["a@example.org\nb@example.org".to_string(), "x".repeat(501)] {
        assert_eq!(old.put("/api/v1/reports/settings", json!({ "emailTo": to })).await.status, StatusCode::BAD_REQUEST);
    }
    // Rows an import would refuse, saved before the forms checked them, don't spoil the file
    settings_put(&old, "alert.old", "a\nb").await;
    old.sql(r#"INSERT INTO "DeviceIgnoredItems" ("DeviceId","Area","Item") SELECT "DeviceId","Area",'' FROM "DeviceIgnoredItems""#).await;
    old.sql(r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt") VALUES (gen_random_uuid(),' ','HighCpu','Email',5,true,now())"#).await;
    old.request(Method::PUT, "/api/v1/dashboard/layout", Some(json!({ "layoutJson": "not json" })), As::Viewer).await.ok();
    old.sql(r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES (gen_random_uuid(),'Old','https://x',true,9)"#).await;
    let r = export_result(&old).await;
    assert_eq!(r["leftOut"], json!(["setting alert.old", "latency target https://x", "dashboard of test-viewer"]));
    let backup = r["backup"].clone();
    let details = last_audit(&old, "Settings").await.unwrap();
    assert!(details.contains("not valid: setting alert.old; latency target https://x; dashboard of test-viewer"), "{details}");
    let c = decrypt(&backup);
    assert_eq!(c["dashboardLayouts"].as_array().unwrap().len(), 1);
    // The client nobody changed anything about stays out
    assert_eq!(c["clients"].as_array().unwrap().len(), 1);
    let mut left_out: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "AppSettings""#).fetch_all(&old.db).await.unwrap();
    left_out.retain(|k| c["settings"].get(k).is_none());
    left_out.sort_unstable();
    assert_eq!(left_out, ["alert.old", "app.setupState"], "add a new setting to the settings backup, or here");

    let new = TestApp::new().await;
    let r = new.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
    assert_eq!((r["devicesAdded"].as_i64(), r["usersRestored"].as_i64()), (Some(1), Some(0)));
    assert!(r["otherEntriesRestored"].as_i64().unwrap() >= 10, "{r}");
    assert_eq!(comparable(&export(&new).await), comparable(&backup));

    // And it is in effect, not just stored
    assert!(new.ctx.ext.shared_addresses.contains("10.0.0.200"));
    assert!(!new.ctx.modules.get().await.topology());
    assert!(new.ctx.ext.ids.intel.has_auth_key());
    assert!(!new.ctx.ext.ids.intel.status()[0].enabled);
    assert_eq!(setting(&new, "alert.publicUrl").await.as_deref(), Some("https://mikronet.example.org"));
    assert_eq!(new.ctx.creds.unprotect(&setting(&new, "geoip.token").await.unwrap()), "geo123");
    let device = new.get("/api/v1/devices").await.ok()[0]["id"].clone();
    assert_eq!(new.get("/api/v1/maintenance").await.ok()[0]["deviceIds"], json!([device]));
    let clients = new.get("/api/v1/clients").await.ok();
    assert_eq!((clients[0]["displayName"].as_str(), clients[0]["person"].as_str(), clients[0]["isConnected"].as_bool()), (Some("Ada's phone"), Some("Ada"), Some(false)));
    assert!(last_audit(&new, "Client").await.unwrap().contains("Presence tracking on"));
    for (entity, named) in [("IdsSuppression", "\"Scanner\""), ("PublicService", "10.0.0.200 TCP 443"), ("UnifiConfig", "https://127.0.0.1:1")] {
        let details = last_audit(&new, entity).await.unwrap();
        assert!(details.contains(named), "{details}");
    }

    // Importing it again updates the same entries
    let id = &clients[0]["id"];
    new.put(&format!("/api/v1/clients/{id}"), json!({ "person": "Bob" })).await.ok();
    new.sql(r#"DELETE FROM "AuditLogEntries""#).await;
    new.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
    assert_eq!(comparable(&export(&new).await), comparable(&backup));
    assert_eq!(last_audit(&new, "Client").await.unwrap(), "Presence person changed, by a settings import");
    // Only mutes and services that changed are on record
    assert_eq!((last_audit(&new, "IdsSuppression").await, last_audit(&new, "PublicService").await), (None, None));
}

#[tokio::test]
async fn entries_the_file_lacks_stay() {
    let app = TestApp::new().await;
    configure(&app).await;
    let before = comparable(&export(&app).await);
    let file = json!({ "contentVersion": 2, "secretsOmitted": true, "settings": before["settings"],
                       "sharedAddresses": [{ "id": "6f9619ff-8b86-d011-b42d-00c04fc964ff", "name": "VIP", "addresses": ["10.0.0.5"] }] });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!(r["otherEntriesRestored"], 1);
    let after = comparable(&export(&app).await);
    assert_eq!(after["sharedAddresses"].as_array().unwrap().len(), 2);
    for list in ["monitoredHosts", "watchdogTargets", "mutes", "publicServices", "serviceNames", "clients", "maintenanceWindows", "dashboardLayouts", "unifi", "devices"] {
        assert_eq!(after[list], before[list], "{list}");
    }
}

#[tokio::test]
async fn a_file_from_an_earlier_version_keeps_the_settings_it_did_not_have() {
    let app = TestApp::new().await;
    configure(&app).await;
    let file = json!({ "settings": { "retention.traffic.days": "9" } });
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!(app.get("/api/v1/settings").await.ok()["retentionTrafficDays"], 9);
    assert_eq!(app.get("/api/v1/settings/branding").await.ok()["instanceName"], "Lab");
    assert!(!app.ctx.modules.get().await.topology());
    // One from this version replaces them; a service token stays, since the other server may have it in its environment
    let file = json!({ "contentVersion": 2, "settings": { "retention.traffic.days": "9" } });
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!(app.get("/api/v1/settings/branding").await.ok()["instanceName"], "MikroNet");
    assert!(app.ctx.modules.get().await.topology());
    assert!(setting(&app, "geoip.token").await.is_some());
}

/// Dashboards of `users` users, each just within the limit.
async fn add_layouts(app: &TestApp, users: i32) {
    app.sql(&format!(
        r#"INSERT INTO "DashboardLayouts" ("Username","LayoutJson","UpdatedAt") SELECT 'user' || i, '["' || repeat('x', 65000) || '"]', now() FROM generate_series(1, {users}) i"#
    ))
    .await;
}

#[tokio::test]
async fn a_large_file_can_be_imported() {
    let old = TestApp::new().await;
    add_layouts(&old, 40).await;
    let backup = export(&old).await;
    assert!(backup.to_string().len() > 3 * 1024 * 1024);
    let new = TestApp::new().await;
    let r = new.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
    assert!(r["otherEntriesRestored"].as_i64().unwrap() >= 40, "{r}");
    assert_eq!(new.count("DashboardLayouts").await, 40);
}

#[tokio::test]
async fn two_imports_at_once_both_succeed() {
    let old = TestApp::new().await;
    configure(&old).await;
    let backup = export(&old).await;
    let new = TestApp::new().await;
    let import = || new.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup }));
    let (a, b) = tokio::join!(import(), import());
    a.ok();
    b.ok();
    assert_eq!(comparable(&export(&new).await), comparable(&backup));
}

#[tokio::test]
async fn a_refused_import_is_answered_at_once_and_still_read_to_its_end() {
    let app = TestApp::new().await;
    let (mut send, body) = futures::channel::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(0);
    let status = app.post_stream("/api/v1/settings/import", axum::body::Body::from_stream(body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "without waiting for the body");
    for _ in 0..50 {
        futures::SinkExt::send(&mut send, Ok(vec![b'x'; 64 * 1024])).await.expect("still read");
    }
}

#[tokio::test]
async fn mutes_and_shared_addresses_with_countless_entries_are_refused_at_once() {
    let app = TestApp::new().await;
    let id = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    let many = |prefix: &str| (0..200_000).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>();
    for list in [
        json!({ "mutes": [{ "id": id, "enabled": true, "ruleIds": many("r"), "clients": [], "createdAt": "2026-12-01T00:00:00Z" }] }),
        json!({ "mutes": [{ "id": id, "enabled": true, "ruleIds": [], "clients": many("c"), "createdAt": "2026-12-01T00:00:00Z" }] }),
        json!({ "sharedAddresses": [{ "id": id, "name": "All", "addresses": many("a") }] }),
        json!({ "maintenanceWindows": [{ "id": id, "name": "x", "startsAt": "2098-12-31T00:00:00Z", "endsAt": "2099-01-01T00:00:00Z", "allDevices": false, "hosts": many("h") }] }),
    ] {
        let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(list) })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        assert!(r.text().contains("It can have up to"), "{}", r.text());
    }
    // The form has the same limit; repeats don't count
    let mut clients: Vec<String> = (0..100).map(|i| format!("10.0.0.{i}")).collect();
    clients.extend_from_within(..);
    let r = app.post("/api/v1/ids/suppressions", json!({ "ruleIds": ["port-forward", " port-forward "], "clients": clients })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["ruleIds"], json!(["port-forward"]));
    assert_eq!(r.json()["clients"], json!(clients[..100]));
    let r = app.post("/api/v1/ids/suppressions", json!({ "ruleIds": many("r")[..101] })).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.text().contains("At most 100 rules"), "{}", r.text());
}

#[tokio::test]
async fn an_export_that_could_not_be_imported_is_refused() {
    let app = TestApp::new().await;
    let refused = || async {
        let r = app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        assert!(r.text().contains("too large"), "{}", r.text());
    };
    add_layouts(&app, 400).await;
    refused().await;
    app.sql(r#"DELETE FROM "DashboardLayouts""#).await;
    app.sql(r#"INSERT INTO "ServiceNames" ("ClientIp","Port","Name") SELECT '10.0.0.1', i, 'x' FROM generate_series(1, 10001) i"#).await;
    refused().await;
    app.sql(r#"DELETE FROM "ServiceNames" WHERE "Port" = 1"#).await;
    export(&app).await;
}

#[tokio::test]
async fn setting_names_too_long_to_store_are_ignored() {
    let app = TestApp::new().await;
    let longest = format!("alert.{}", "x".repeat(94));
    let too_long = format!("{longest}x");
    let file = json!({ "contentVersion": 2, "settings": { longest.as_str(): "a", too_long.as_str(): "b" } });
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await.ok();
    assert_eq!((setting(&app, &longest).await.as_deref(), setting(&app, &too_long).await), (Some("a"), None));
}

#[tokio::test]
async fn a_mute_keeps_rule_ids_that_differ_in_case() {
    let app = TestApp::new().await;
    // Only the second one matches a rule
    let mute = json!({ "id": "6f9619ff-8b86-d011-b42d-00c04fc964ff", "enabled": true, "ruleIds": ["Port-Forward", "port-forward"], "clients": [], "createdAt": "2026-12-01T00:00:00Z" });
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(json!({ "mutes": [mute] })) })).await.ok();
    assert_eq!(decrypt(&export(&app).await)["mutes"][0]["ruleIds"], json!(["Port-Forward", "port-forward"]));
}

#[tokio::test]
async fn a_file_from_a_newer_version_is_refused() {
    let app = TestApp::new().await;
    let file = json!({ "contentVersion": 3, "settings": { "retention.traffic.days": "9" } });
    let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await;
    assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("file")));
    assert!(r.text().contains("newer version"), "{}", r.text());
    assert_ne!(setting(&app, "retention.traffic.days").await.as_deref(), Some("9"));
}

#[tokio::test]
async fn invalid_entries_are_refused_and_nothing_changes() {
    let app = TestApp::new().await;
    let id = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
    let at = "2026-12-01T00:00:00Z";
    let target = |check: &str, dns: &str| json!({ "label": "L", "hostname": "h", "checkType": check, "dnsServer": dns, "checkIntervalSeconds": 60, "enabled": true,
                                                  "sortOrder": 0, "latencyWindowMinutes": 15, "latencyChangePercent": 50.0 });
    let client = |mac: &str, icon: &str| json!({ "macAddress": mac, "icon": icon, "trackPresence": false, "source": "UniFi", "firstSeenAt": at, "lastSeenAt": at });
    let user = |hash: &str, role: &str| json!({ "id": id, "username": "ada", "passwordHash": hash, "role": role, "enabled": true, "createdAt": at });
    let unifi = |host: &str| json!({ "apiHost": host, "apiKey": "k", "enabled": true, "pollingIntervalSeconds": 60, "trustSelfSignedCert": false });
    for bad in [
        json!({ "sharedAddresses": [{ "id": id, "name": "All", "addresses": ["10.0.0.0/8"] }] }),
        json!({ "monitoredHosts": [{ "label": "x", "host": "a b", "enabled": true, "sortOrder": 1 }] }),
        json!({ "watchdogTargets": [target("Http", "192.0.2.1")] }),
        json!({ "watchdogTargets": [target("Dns", "nope")] }),
        json!({ "mutes": [{ "id": id, "enabled": true, "ruleIds": [], "clients": [], "createdAt": at }] }),
        json!({ "publicServices": [{ "clientIp": "10.0.0.1", "protocol": "ICMP", "port": 1 }] }),
        json!({ "serviceNames": [{ "clientIp": "10.0.0.1", "port": 0, "name": "x" }] }),
        json!({ "clients": [client("nope", "phone")] }),
        json!({ "clients": [client(MAC, "toaster")] }),
        json!({ "maintenanceWindows": [{ "id": id, "name": "x", "startsAt": "2026-12-01T00:00:00Z", "endsAt": "2099-01-01T00:00:00Z", "allDevices": true, "hosts": [] }] }),
        json!({ "maintenanceWindows": [{ "id": id, "name": "x", "startsAt": "2098-12-31T00:00:00Z", "endsAt": "2099-01-01T00:00:00Z", "allDevices": false, "hosts": ["127.0.0.99"] }] }),
        json!({ "dashboardLayouts": [{ "username": "ada", "layoutJson": "{}" }] }),
        json!({ "unifi": unifi("http://127.0.0.1:1") }),
        json!({ "users": [user("plain", "admin")] }),
        json!({ "users": [user("$argon2id$v=19$m=4000000,t=2,p=1$c29tZXNhbHQ$iWh06vD8Fy27wf9npn6FXWiCX4K6pW6Ue1Bnzz07Z8A", "admin")] }),
        json!({ "apiKeys": [{ "tokenHash": "AAAA", "name": "x", "role": "admin", "createdAt": at, "expiresAt": "2099-01-01T00:00:00Z" }] }),
        json!({ "settings": { "module.dns.enabled": "maybe" } }),
        json!({ "settings": { "geoip.token": "a&b" } }),
        json!({ "settings": { "reports.email.to": "x".repeat(501) } }),
        json!({ "settings": { "alert.smtp.password": "x".repeat(500) } }),
        json!({ "settings": { "alert.smtp.host": "x".repeat(501) } }),
        json!({ "settings": { "presence.awayMinutes": "0" } }),
        json!({ "settings": { "monitoring.thresholds": "{\"cpuTemp\":{\"warn\":90,\"crit\":80}}" } }),
        json!({ "settings": { "dns.localDomains": "not a domain" } }),
    ] {
        // Ahead of it something valid, which must not stay behind
        let mut file = json!({ "contentVersion": 2, "serviceNames": [{ "clientIp": "10.0.0.7", "port": 80, "name": "Web" }] });
        file.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await;
        assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("file")), "{bad}: {}", r.text());
    }
    assert_eq!((app.count("ServiceNames").await, app.count("Users").await), (0, 0));
    assert_eq!(app.count("MaintenanceWindows").await, 0);
}

/// Gives a user passkeys with these credential ids (each a hex byte, repeated).
async fn add_passkeys(app: &TestApp, username: &str, ids: std::ops::Range<u8>) {
    // A P-256 key: the fixed SubjectPublicKeyInfo header and an uncompressed point
    let spki = format!("3059301306072a8648ce3d020106082a8648ce3d03010703420004{}", "11".repeat(64));
    for id in ids {
        app.sql(&format!(
            r#"INSERT INTO "Passkeys" ("Id","UserId","Name","CredentialId","PublicKey","Algorithm","RpId","SignCount","CreatedAt")
               SELECT gen_random_uuid(), "Id", 'Phone', decode(repeat('{id:02x}', 16), 'hex'), decode('{spki}', 'hex'), -7, 'mikronet.example.org', 3, now() FROM "Users" WHERE "Username" = '{username}'"#
        ))
        .await;
    }
}

async fn login(app: &TestApp, name: &str, password: &str) -> crate::common::Resp {
    app.request_with(Method::POST, "/api/v1/auth/login", Some(json!({ "username": name, "password": password })), None).await
}

async fn status_with(app: &TestApp, token: &str) -> StatusCode {
    app.request_with(Method::GET, "/api/v1/settings", None, Some(token)).await.status
}

#[tokio::test]
async fn users_passkeys_and_api_keys_move_to_a_new_server() {
    let old = TestApp::new().await;
    for (name, role) in [("Ada", "admin"), ("Bob", "viewer")] {
        assert_eq!(old.post("/api/v1/users", json!({ "username": name, "password": PASSWORD, "role": role })).await.status, StatusCode::CREATED);
    }
    let session = login(&old, "ada", PASSWORD).await.ok()["token"].as_str().unwrap().to_string();
    let key = old.request_with(Method::POST, "/api/v1/api-keys", Some(json!({ "name": "Script", "role": "admin", "expiresInHours": null })), Some(&session)).await;
    assert_eq!(key.status, StatusCode::CREATED, "{}", key.text());
    let key = key.json()["token"].as_str().unwrap().to_string();
    add_passkeys(&old, "Ada", 0xab..0xac).await;
    // Saved before control characters were taken out of names
    old.sql(r#"UPDATE "Passkeys" SET "Name" = E'Pho\tne'"#).await;
    let backup = export(&old).await;
    let text = decrypt(&backup).to_string();
    assert!(!text.contains(PASSWORD) && !text.contains(&key) && !text.contains(&session), "only hashes, and no sessions");

    // A new server without sign-in: accounts turn it on, which needs the setup code
    let new = TestApp::with_config(|c| c.test_jwt_key = None).await;
    let import = |body: Value| new.request_with(Method::POST, "/api/v1/settings/import", Some(body), None);
    let r = import(json!({ "password": PASSWORD, "backup": backup })).await;
    assert_eq!((r.status, r.json()["code"].as_str()), (StatusCode::BAD_REQUEST, Some("setup_code")));
    assert_eq!(new.count("Users").await, 0);
    let r = import(json!({ "password": PASSWORD, "backup": backup, "setupCode": new.ctx.ext.setup_code.as_str() })).await.ok();
    assert_eq!(r["usersRestored"], 2);
    let details = last_audit(&new, "User").await.unwrap();
    assert!(details.contains("added: Ada (role admin, passkeys added: 1); Bob (role viewer).") && details.contains("Script (role admin)"), "{details}");
    assert_eq!(new.get_as("/api/v1/settings", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    let session = login(&new, "ada", PASSWORD).await.ok()["token"].as_str().unwrap().to_string();
    assert_eq!((status_with(&new, &session).await, status_with(&new, &key).await), (StatusCode::OK, StatusCode::OK));
    assert_eq!(new.request_with(Method::GET, "/api/v1/auth/me/passkeys", None, Some(&session)).await.ok()[0]["name"], "Phone");
    // The key still ends with the account that made it
    new.sql(r#"UPDATE "Users" SET "Role" = 'admin' WHERE "Username" = 'Bob'"#).await;
    new.sql(r#"DELETE FROM "Users" WHERE "Username" = 'Ada'"#).await;
    assert_eq!(status_with(&new, &key).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_import_restores_changed_users_and_keeps_an_administrator() {
    let app = TestApp::new().await;
    for (name, role) in [("Ada", "admin"), ("Bob", "viewer")] {
        assert_eq!(app.post("/api/v1/users", json!({ "username": name, "password": PASSWORD, "role": role })).await.status, StatusCode::CREATED);
    }
    let backup = export(&app).await;
    let ada = login(&app, "ada", PASSWORD).await.ok()["token"].as_str().unwrap().to_string();
    let bob = login(&app, "bob", PASSWORD).await.ok()["token"].as_str().unwrap().to_string();
    let import = |backup: &Value| {
        let body = json!({ "password": PASSWORD, "backup": backup });
        let (app, ada) = (&app, &ada);
        async move { app.request_with(Method::POST, "/api/v1/settings/import", Some(body), Some(ada)).await }
    };
    // The same accounts: nobody is signed out
    import(&backup).await.ok();
    assert_eq!(app.count("Users").await, 2);
    assert_ne!(status_with(&app, &bob).await, StatusCode::UNAUTHORIZED);

    // Renamed and with another password: restored in place, and sessions from the other password end
    let id: String = sqlx::query_scalar(r#"SELECT "Id"::text FROM "Users" WHERE "Username" = 'Bob'"#).fetch_one(&app.db).await.unwrap();
    app.put(&format!("/api/v1/users/{id}"), json!({ "username": "Robert", "password": "another password" })).await.ok();
    let robert = login(&app, "robert", "another password").await.ok()["token"].as_str().unwrap().to_string();
    import(&backup).await.ok();
    assert!(last_audit(&app, "User").await.unwrap().contains("Updated: Ada; Bob (renamed from Robert, password changed)"));
    assert_eq!(app.count("Users").await, 2);
    assert_eq!(status_with(&app, &robert).await, StatusCode::UNAUTHORIZED);
    assert_eq!(login(&app, "bob", PASSWORD).await.status, StatusCode::OK);
    assert_eq!(status_with(&app, &ada).await, StatusCode::OK);

    // A file that leaves nobody in charge changes nothing
    let mut c = decrypt(&backup);
    c["users"][0]["role"] = json!("viewer");
    let r = import(&backup_of(c)).await;
    assert_eq!((r.status, r.json()["code"].as_str()), (StatusCode::CONFLICT, Some("last_admin")));
    assert_eq!(status_with(&app, &ada).await, StatusCode::OK);
}

#[tokio::test]
async fn an_import_ends_access_the_file_does_not_give() {
    let app = TestApp::new().await;
    for (name, role) in [("Ada", "admin"), ("Bob", "viewer"), ("Carl", "viewer")] {
        assert_eq!(app.post("/api/v1/users", json!({ "username": name, "password": PASSWORD, "role": role })).await.status, StatusCode::CREATED);
    }
    add_passkeys(&app, "Bob", 1..2).await;
    let passkeys = || async { sqlx::query_scalar::<_, String>(r#"SELECT encode(substr("CredentialId", 1, 1), 'hex') FROM "Passkeys" ORDER BY 1"#).fetch_all(&app.db).await.unwrap() };
    let import = |contents: &Value| app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(contents.clone()) }));
    let mut file = decrypt(&export(&app).await);

    // With the same password, passkeys made since the export stay; a removed one comes back, which is on record
    app.sql(r#"DELETE FROM "Passkeys""#).await;
    add_passkeys(&app, "Bob", 2..3).await;
    import(&file).await.ok();
    assert_eq!(passkeys().await, ["01", "02"]);
    assert!(last_audit(&app, "User").await.unwrap().contains("Bob (passkeys added: 1)"));

    // With another password only the file's passkeys are left
    let bob: String = sqlx::query_scalar(r#"SELECT "Id"::text FROM "Users" WHERE "Username" = 'Bob'"#).fetch_one(&app.db).await.unwrap();
    app.put(&format!("/api/v1/users/{bob}"), json!({ "password": "another password" })).await.ok();
    add_passkeys(&app, "Bob", 3..4).await;
    import(&file).await.ok();
    assert_eq!(passkeys().await, ["01"]);
    assert!(last_audit(&app, "User").await.unwrap().contains("Bob (password changed, passkeys added: 1)"));

    // A user the file disables is signed out
    let carl = login(&app, "carl", PASSWORD).await.ok()["token"].as_str().unwrap().to_string();
    file["users"][2]["enabled"] = json!(false);
    import(&file).await.ok();
    assert_eq!(status_with(&app, &carl).await, StatusCode::UNAUTHORIZED);
    assert!(last_audit(&app, "User").await.unwrap().contains("Carl (disabled)"));
}

#[tokio::test]
async fn accounts_that_do_not_fit_are_refused() {
    let app = TestApp::new().await;
    for (name, role) in [("Ada", "admin"), ("Bob", "viewer")] {
        assert_eq!(app.post("/api/v1/users", json!({ "username": name, "password": PASSWORD, "role": role })).await.status, StatusCode::CREATED);
    }
    add_passkeys(&app, "Bob", 1..11).await;
    let file = decrypt(&export(&app).await);
    let refused = |file: Value, why: &'static str| {
        let app = &app;
        async move {
            let r = app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(file) })).await;
            assert_eq!((r.status, r.json()["field"].as_str()), (StatusCode::BAD_REQUEST, Some("file")));
            assert!(r.text().contains(why), "{}", r.text());
        }
    };
    // Two users of the file with one id, or one name
    for (field, value) in [("id", file["users"][1]["id"].clone()), ("username", json!("BOB"))] {
        let mut twice = file.clone();
        let mut user = twice["users"][1].clone();
        user["id"] = json!("6f9619ff-8b86-d011-b42d-00c04fc964ff");
        user["username"] = json!("carl");
        user[field] = value;
        twice["users"].as_array_mut().unwrap().push(user);
        refused(twice, "someone else here has that name now").await;
    }
    // 10 from the file and 11 others
    app.sql(r#"DELETE FROM "Passkeys""#).await;
    add_passkeys(&app, "Bob", 20..31).await;
    refused(file.clone(), "more than 20 passkeys").await;
    assert_eq!(app.count("Passkeys").await, 11);

    // Bob was renamed, and someone else took the name
    app.sql(r#"UPDATE "Users" SET "Username" = 'Robert' WHERE "Username" = 'Bob'"#).await;
    assert_eq!(app.post("/api/v1/users", json!({ "username": "bob", "password": PASSWORD, "role": "viewer" })).await.status, StatusCode::CREATED);
    refused(file.clone(), "someone else here has that name now").await;

    // Ada was deleted, and Bob got the name: both of the file's users would end up in one account
    app.sql(r#"DELETE FROM "Users" WHERE "Username" IN ('Ada', 'bob')"#).await;
    app.sql(r#"UPDATE "Users" SET "Username" = 'Ada', "Role" = 'admin'"#).await;
    refused(file.clone(), "someone else here has that name now").await;
    assert_eq!(app.count("Users").await, 1);

    app.sql(r#"UPDATE "Users" SET "Username" = 'Bob'; DELETE FROM "Passkeys""#).await;
    app.sql(
        r#"INSERT INTO "Users" ("Id","Username","PasswordHash","Role","Enabled","CreatedAt")
           SELECT gen_random_uuid(), 'user' || i, "PasswordHash", 'viewer', true, now() FROM "Users", generate_series(1, 499) i"#,
    )
    .await;
    refused(file, "more than 500 users").await;
    assert_eq!(app.count("Users").await, 500);
}

#[tokio::test]
async fn without_sign_in_keys_tokens_and_users_stay_out() {
    let app = TestApp::new().await;
    configure(&app).await;
    let stored = |app: &TestApp| {
        let (db, creds) = (app.db.clone(), app.ctx.creds.clone());
        async move {
            let key: String = sqlx::query_scalar(r#"SELECT "EncryptedApiKey" FROM "UnifiConfigs""#).fetch_one(&db).await.unwrap();
            creds.unprotect(&key)
        }
    };
    let full = decrypt(&export(&app).await);
    assert_eq!((full["unifi"]["apiKey"].as_str(), full["settings"]["geoip.token"].as_str()), (Some("unifi-key"), Some("geo123")));

    let open = TestApp::with_config(|c| c.test_jwt_key = None).await;
    let call = |path: &'static str, body: Value| open.request_with(Method::POST, path, Some(body), None);
    assert_eq!(call("/api/v1/unifi/config", json!({ "apiHost": "https://127.0.0.1:1", "apiKey": "unifi-key", "siteName": "s1" })).await.status, StatusCode::CREATED);
    settings_put(&open, "geoip.token", &open.ctx.creds.protect("geo123")).await;
    let r = call("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    let c = decrypt(&r["backup"]);
    assert_eq!((&c["unifi"]["apiKey"], &c["unifi"]["siteName"], &c["users"]), (&Value::Null, &json!("s1"), &json!([])));
    assert!(c["settings"].get("geoip.token").is_none());

    // Its import keeps the key stored here, but never for another console or an unconfirmed certificate
    call("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": r["backup"] })).await.ok();
    assert_eq!(stored(&open).await, "unifi-key");
    for (field, value) in [("apiHost", json!("https://127.0.0.2:1")), ("trustSelfSignedCert", json!(true))] {
        let mut moved = c.clone();
        moved["unifi"][field] = value;
        let r = call("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup_of(moved) })).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{field}");
        assert!(r.text().contains("not its API key"), "{}", r.text());
    }
}

#[tokio::test]
async fn a_unifi_address_from_an_earlier_version_is_left_out() {
    let app = TestApp::new().await;
    configure(&app).await;
    app.sql(r#"UPDATE "UnifiConfigs" SET "ApiHost" = 'http://192.0.2.1'"#).await;
    let backup = export(&app).await;
    assert_eq!(decrypt(&backup)["unifi"], Value::Null);
    assert!(last_audit(&app, "Settings").await.unwrap().contains("UniFi console http://192.0.2.1"));
    app.post("/api/v1/settings/import", json!({ "password": PASSWORD, "backup": backup })).await.ok();
}

#[tokio::test]
async fn keys_that_cannot_be_decrypted_are_named() {
    let app = TestApp::new().await;
    configure(&app).await;
    app.sql(r#"UPDATE "UnifiConfigs" SET "EncryptedApiKey" = 'DPAPI:corrupted'"#).await;
    app.sql(r#"UPDATE "AppSettings" SET "Value" = 'DPAPI:corrupted' WHERE "Key" = 'geoip.token'"#).await;
    let r = app.post("/api/v1/settings/export", json!({ "password": PASSWORD })).await.ok();
    assert_eq!(r["unreadablePasswords"], json!(["the UniFi console", "IPinfo"]));
    assert!(decrypt(&r["backup"])["settings"].get("geoip.token").is_none());
}
