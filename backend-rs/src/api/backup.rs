//! /api/v1/settings/export and /import: devices (with their passwords), sign-in, retention, alert rules
//! and alert channels in one password-encrypted file, to restore or move an installation.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::post;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::auth::check_oidc_complete;
use crate::api::devices::{expected_fingerprint, stored_password_allowed, tls_verify_input, trimmed, validate_basics};
use crate::api::{Body, audit};
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult, ok};
use crate::models::{ALERT_CHANNELS, ALERT_EVENT_TYPES, AlertRule, DEVICE_COLUMNS, Device, DeviceType, parse_enum};
use crate::polling::routeros_tls::{TlsSettings, VERIFY_PINNED};
use crate::services::alerts::{is_secret_key, moves_smtp_password, open_setting, seal_setting};
use crate::services::settings_backup::{self as backup, Envelope, OpenError};
use crate::services::{retention, settings};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/api/v1/settings/export", post(export)).route("/api/v1/settings/import", post(import))
}

/// Sign-in settings; the middleware reads everything under this prefix.
const OIDC_PREFIX: &str = "oidc.";
const MIN_PASSWORD: usize = 12;
const MAX_PASSWORD: usize = 1024;
/// Alert channel settings (SMTP, webhook, Telegram); the alert settings API takes any key under it too.
const ALERT_PREFIX: &str = "alert.";
const MAX_DEVICES: usize = 1000;
const MAX_ALERT_RULES: usize = 1000;
const MAX_SETTINGS: usize = 1000;
const MAX_VALUE: usize = 4096;

/// The decrypted content. Fields default so an older or hand-trimmed file still opens.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Contents {
    #[serde(default)]
    exported_at: Option<DateTime<Utc>>,
    /// Exported while sign-in was off: no device passwords or alert secrets; importing keeps the target's
    #[serde(default)]
    secrets_omitted: bool,
    #[serde(default)]
    devices: Vec<BackupDevice>,
    #[serde(default)]
    alert_rules: Vec<BackupAlertRule>,
    #[serde(default)]
    settings: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupAlertRule {
    /// Kept so importing into the same installation updates the rule instead of duplicating it
    id: Uuid,
    name: String,
    event_type: String,
    channel: String,
    threshold: Option<f64>,
    cooldown_minutes: i32,
    enabled: bool,
}

/// Settings this backup carries: sign-in, retention periods and alert channels.
fn is_backed_up(key: &str, retention_keys: &[&str]) -> bool {
    key.starts_with(OIDC_PREFIX) || retention_keys.contains(&key) || key.starts_with(ALERT_PREFIX)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupDevice {
    name: String,
    host: String,
    port: i32,
    #[serde(default)]
    username: String,
    /// `None` when the stored password couldn't be decrypted or was left out; importing then keeps the target's password.
    #[serde(default)]
    password: Option<String>,
    device_type: String,
    #[serde(default)]
    polling_interval_seconds: i32,
    lan_interface_list: Option<String>,
    wan_interface_list: Option<String>,
    #[serde(default)]
    use_tls: bool,
    tls_verify_mode: Option<String>,
    tls_ca_certificate: Option<String>,
    tls_fingerprint: Option<String>,
    /// "user" or "auto" (trusted on first use)
    #[serde(default)]
    tls_pinned_by: Option<String>,
}

fn password_error(message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": "password", "message": message, "error": message }))
}

fn file_error(message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": "file", "message": message, "error": message }))
}

/// Key derivation takes a CPU core for a moment; keep it off the async workers.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> anyhow::Result<T> {
    Ok(tokio::task::spawn_blocking(f).await?)
}

#[derive(Deserialize)]
struct ExportDto {
    #[serde(default)]
    password: String,
}

async fn export(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ExportDto>) -> ApiResult<Response> {
    // A backup holds every secret and can rewrite the sign-in settings: for people only
    user.deny_api_key()?;
    if d.password.chars().count() < MIN_PASSWORD {
        return Err(password_error(&format!("Use a password of at least {MIN_PASSWORD} characters.")));
    }
    if d.password.chars().count() > MAX_PASSWORD {
        return Err(password_error(&format!("Use a password of at most {MAX_PASSWORD} characters.")));
    }
    let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices" ORDER BY "Name""#)))
        .fetch_all(&ctx.db)
        .await?;
    let rules = sqlx::query_as::<_, AlertRule>(r#"SELECT * FROM "AlertRules" ORDER BY "Name""#).fetch_all(&ctx.db).await?;
    let retention_keys = retention::keys();
    let all_settings = settings::all(&ctx.db).await?;
    // Without sign-in anyone on the network can call this, so secrets stay out unless the server allows them
    let secrets = !user.bootstrap || ctx.config.export_secrets_without_sign_in;
    // `None` for a value that can't be decrypted (e.g. a lost key ring); an empty password is kept as ""
    let passwords: Vec<Option<String>> = devices.iter().map(|d| if secrets { ctx.creds.try_unprotect(&d.encrypted_password) } else { None }).collect();
    let unreadable: Vec<&str> =
        if secrets { devices.iter().zip(&passwords).filter(|(_, p)| p.is_none()).map(|(d, _)| d.name.as_str()).collect() } else { vec![] };
    let contents = Contents {
        exported_at: Some(Utc::now()),
        secrets_omitted: !secrets,
        devices: devices
            .iter()
            .zip(passwords)
            .map(|(d, password)| BackupDevice {
                name: d.name.clone(),
                host: d.host.clone(),
                port: d.port,
                username: d.username.clone(),
                password,
                device_type: d.device_type.as_str().into(),
                polling_interval_seconds: d.polling_interval_seconds,
                lan_interface_list: d.lan_interface_list.clone(),
                wan_interface_list: d.wan_interface_list.clone(),
                use_tls: d.use_tls,
                tls_verify_mode: Some(d.tls_verify_mode.clone()),
                tls_ca_certificate: d.tls_ca_certificate.clone(),
                tls_fingerprint: d.tls_fingerprint.clone(),
                tls_pinned_by: d.tls_pinned_by.clone(),
            })
            .collect(),
        alert_rules: rules
            .into_iter()
            .map(|r| BackupAlertRule {
                id: r.id,
                name: r.name,
                event_type: r.event_type,
                channel: r.channel,
                threshold: r.threshold,
                cooldown_minutes: r.cooldown_minutes,
                enabled: r.enabled,
            })
            .collect(),
        // In the clear inside the encrypted file: the key ring stays on this server
        settings: all_settings
            .into_iter()
            .filter(|(k, _)| is_backed_up(k, &retention_keys) && (secrets || !is_secret_key(k)))
            .map(|(k, v)| (k.clone(), open_setting(&ctx.creds, &k, v)))
            .collect(),
    };
    let plaintext = serde_json::to_vec(&contents).map_err(anyhow::Error::from)?;
    let envelope = blocking(move || backup::seal(&d.password, &plaintext)).await?;
    let mut details = format!("Exported a settings backup ({} devices, {} alert rules)", contents.devices.len(), contents.alert_rules.len());
    if !secrets {
        details += "; without passwords and alert secrets (sign-in is off)";
    }
    if !unreadable.is_empty() {
        details += &format!("; passwords left out, they can't be decrypted: {}", unreadable.join(", "));
    }
    audit(&ctx, &user, "Export", "Settings", None, Some(details)).await?;
    ok(json!({ "backup": envelope, "secretsIncluded": secrets, "unreadablePasswords": unreadable }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportDto {
    #[serde(default)]
    password: String,
    #[serde(default)]
    backup: Value,
    /// Confirmed in the UI: the file may turn sign-in off
    #[serde(default)]
    allow_sign_in_off: bool,
    /// From the server log; needed while sign-in is off and the file changes the sign-in settings
    setup_code: Option<String>,
}

/// A setting from the file, checked like the settings forms check it; `None` for keys this import ignores.
fn setting_value(key: &str, value: &str, retention_keys: &[&str]) -> Result<Option<String>, ApiError> {
    if retention_keys.contains(&key) {
        let days: i32 = value.trim().parse().map_err(|_| file_error(&format!("The backup has an invalid value for {key}.")))?;
        return Ok(Some(days.clamp(1, 3650).to_string()));
    }
    if !is_backed_up(key, retention_keys) || key.len() > 200 {
        return Ok(None);
    }
    if key == "oidc.enabled" && value != "true" && value != "false" {
        return Err(file_error("The backup has an invalid value for oidc.enabled."));
    }
    if value.len() > MAX_VALUE || value.chars().any(char::is_control) {
        return Err(file_error(&format!("The backup has an invalid value for {key}.")));
    }
    Ok(Some(value.to_string()))
}

/// An alert rule from the file, checked like the alert rule form.
fn alert_rule(r: BackupAlertRule) -> Result<BackupAlertRule, ApiError> {
    let name = r.name.trim().to_string();
    let invalid = |what: &str| file_error(&format!("Alert rule \"{name}\" in the backup has an invalid {what}."));
    if name.is_empty() || name.chars().count() > 200 {
        return Err(file_error("An alert rule in the backup has no name, or one longer than 200 characters."));
    }
    let event_type = parse_enum(ALERT_EVENT_TYPES, &r.event_type).ok_or_else(|| invalid("event type"))?;
    let channel = parse_enum(ALERT_CHANNELS, &r.channel).ok_or_else(|| invalid("channel"))?;
    if r.threshold.is_some_and(|t| !t.is_finite()) {
        return Err(invalid("threshold"));
    }
    Ok(BackupAlertRule { name, event_type: event_type.into(), channel: channel.into(), cooldown_minutes: r.cooldown_minutes.max(0), ..r })
}

/// A device from the file, validated like the device form, with its password encrypted for this installation.
struct DeviceRow {
    name: String,
    host: String,
    port: i32,
    username: String,
    /// `None`: keep the password of a device already at this host
    encrypted_password: Option<String>,
    device_type: DeviceType,
    polling_interval_seconds: i32,
    lan_interface_list: Option<String>,
    wan_interface_list: Option<String>,
    use_tls: bool,
    tls_verify_mode: &'static str,
    tls_ca_certificate: Option<String>,
    tls_fingerprint: Option<String>,
    tls_pinned_by: &'static str,
}

fn device_row(d: BackupDevice, ctx: &AppCtx) -> Result<DeviceRow, ApiError> {
    let name = d.name.trim().to_string();
    let name_shown: String = name.chars().take(60).collect();
    let invalid = |e: ApiError| {
        let reason = match &e {
            ApiError::BadRequest(v) => v["error"].as_str().unwrap_or_default().to_string(),
            _ => String::new(),
        };
        file_error(&format!("Device \"{name_shown}\" in the backup isn't valid. {reason}"))
    };
    let Some(device_type) = DeviceType::parse(&d.device_type) else {
        let shown: String = d.device_type.chars().take(40).collect();
        return Err(file_error(&format!("Device \"{name_shown}\" in the backup has an unknown type: {shown}")));
    };
    validate_basics(&d.name, &d.host, d.port).map_err(invalid)?;
    let use_tls = d.use_tls && device_type.is_routeros();
    let (tls_verify_mode, tls_ca_certificate) =
        if use_tls { tls_verify_input(d.tls_verify_mode.as_deref(), d.tls_ca_certificate.as_deref()).map_err(invalid)? } else { (VERIFY_PINNED, None) };
    let tls_fingerprint =
        if use_tls && tls_verify_mode == VERIFY_PINNED { expected_fingerprint(d.tls_fingerprint.as_deref()).map_err(invalid)? } else { None };
    Ok(DeviceRow {
        host: d.host.trim().to_string(),
        port: d.port,
        encrypted_password: d.password.map(|p| ctx.creds.protect(&p)),
        username: d.username,
        device_type,
        polling_interval_seconds: if d.polling_interval_seconds > 0 { d.polling_interval_seconds } else { 5 },
        lan_interface_list: trimmed(d.lan_interface_list),
        wan_interface_list: trimmed(d.wan_interface_list),
        use_tls,
        tls_verify_mode,
        tls_ca_certificate,
        tls_fingerprint,
        tls_pinned_by: if d.tls_pinned_by.as_deref() == Some("auto") { "auto" } else { "user" },
        name,
    })
}

async fn import(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ImportDto>) -> ApiResult<Response> {
    user.deny_api_key()?;
    if d.password.is_empty() || d.password.chars().count() > MAX_PASSWORD {
        return Err(password_error("Enter the password the backup was exported with."));
    }
    let envelope: Envelope = serde_json::from_value(d.backup).map_err(|_| file_error("This file isn't a MikroNet settings backup."))?;
    let plaintext = blocking(move || backup::open(&d.password, &envelope)).await?.map_err(|e| match e {
        OpenError::NotABackup => file_error("This file isn't a MikroNet settings backup, or it's from a newer version."),
        OpenError::WrongPassword => password_error("The password is wrong, or the file is damaged."),
    })?;
    let contents: Contents = serde_json::from_slice(&plaintext).map_err(|_| file_error("The backup's content can't be read."))?;
    if contents.devices.len() > MAX_DEVICES || contents.alert_rules.len() > MAX_ALERT_RULES || contents.settings.len() > MAX_SETTINGS {
        return Err(file_error("The backup holds more devices, alert rules or settings than can be imported."));
    }
    let retention_keys = retention::keys();
    let mut values = vec![];
    for (k, v) in &contents.settings {
        if let Some(v) = setting_value(k, v, &retention_keys)? {
            values.push((k.as_str(), v));
        }
    }
    // Push service addresses and the ntfy topic, checked like the Alerts form checks them
    let pushed: HashMap<String, String> = values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    if let Err(e) = crate::services::notify::validate(&pushed) {
        return Err(file_error(&format!("The backup has an invalid value for {}.", e.field)));
    }
    let devices = contents.devices.into_iter().map(|d| device_row(d, &ctx)).collect::<Result<Vec<_>, _>>()?;
    let rules = contents.alert_rules.into_iter().map(alert_rule).collect::<Result<Vec<_>, _>>()?;
    let mut hosts = BTreeSet::new();
    if let Some(d) = devices.iter().find(|d| !hosts.insert(d.host.to_lowercase())) {
        let host: String = d.host.chars().take(60).collect();
        return Err(file_error(&format!("The backup lists the address {host} more than once.")));
    }

    let mut tx = ctx.db.begin().await?;
    // The file's sign-in, retention and alert channel settings replace these: keys it lacks are removed
    let before: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings""#)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter(|(k, _)| is_backed_up(k, &retention_keys))
        .map(|(k, v)| (k.clone(), open_setting(&ctx.creds, &k, v)))
        .collect();
    let after: BTreeMap<&str, &str> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Turning sign-in off (no identity provider and no local account) opens every page and this export to
    // anyone on the network: only on purpose
    let enabled = |m: Option<&str>| m == Some("true");
    let local_accounts: bool = sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "Users")"#).fetch_one(&mut *tx).await?;
    if enabled(before.get("oidc.enabled").map(String::as_str)) && !enabled(after.get("oidc.enabled").copied()) && !local_accounts && !d.allow_sign_in_off {
        let message = "This backup turns sign-in off. Import it only if you mean to let anyone on your network open MikroNet without signing in.";
        return Err(ApiError::bad_request_json(json!({ "code": "sign_in_off", "message": message, "error": message })));
    }
    // A file without secrets keeps the ones stored here
    let removed = |k: &str| !after.contains_key(k) && !(contents.secrets_omitted && is_secret_key(k));
    // Secrets that stay must not follow the file to another address
    let old: HashMap<String, String> = before.clone().into_iter().collect();
    let new: HashMap<String, String> = contents.settings.clone().into_iter().collect();
    if !after.contains_key("alert.smtp.password") && !removed("alert.smtp.password") && moves_smtp_password(&old, &new) {
        return Err(file_error(
            "The backup has another SMTP server or encryption, but not its password. Change the SMTP settings under Alerts to match the backup first, then import it again.",
        ));
    }
    if let Some(secret) = crate::services::notify::moved_secret(&old, &new, |k| after.contains_key(k) || removed(k)) {
        return Err(file_error(&format!(
            "The backup has another server for {}, but not the {} itself. Change the server under Alerts to match the backup first, then import it again.",
            crate::services::notify::service_of(secret),
            crate::services::notify::secret_label(secret)
        )));
    }
    let saved_devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices""#))).fetch_all(&mut *tx).await?;
    for d in devices.iter().filter(|d| d.encrypted_password.is_none()) {
        let Some(saved) = saved_devices.iter().find(|s| s.host == d.host) else { continue };
        // As it will be stored: an existing device keeps its type, and with it whether it speaks TLS
        let tls = TlsSettings::new(d.use_tls && saved.device_type.is_routeros(), d.tls_verify_mode, d.tls_fingerprint.as_deref(), d.tls_ca_certificate.as_deref());
        if !ctx.creds.unprotect(&saved.encrypted_password).is_empty() && !stored_password_allowed(saved, &d.host, d.port, &tls) {
            let name: String = d.name.chars().take(60).collect();
            return Err(file_error(&format!(
                "The backup has another port or weaker encryption for device \"{name}\", but not its password. Edit the device to match the backup first, then import it again."
            )));
        }
    }
    let changed: BTreeSet<&str> = before
        .iter()
        .filter(|(k, v)| match after.get(k.as_str()) {
            Some(new) => new != v,
            None => removed(k),
        })
        .map(|(k, _)| k.as_str())
        .chain(after.keys().copied().filter(|k| !before.contains_key(*k)))
        .collect();
    if changed.iter().any(|k| k.starts_with(OIDC_PREFIX)) {
        ctx.ext.setup_code.check(&user, d.setup_code.as_deref())?;
    }
    for k in before.keys().filter(|k| removed(k)) {
        sqlx::query(r#"DELETE FROM "AppSettings" WHERE "Key" = $1"#).bind(k).execute(&mut *tx).await?;
    }
    for (k, v) in &values {
        settings::upsert(&mut *tx, k, &seal_setting(&ctx.creds, k, v)?).await?;
    }
    let oidc_enabled = check_oidc_complete(&mut tx).await?;
    let (mut added, mut updated, now, secrets_omitted) = (0, vec![], Utc::now(), contents.secrets_omitted);
    for d in &devices {
        // Hosts are unique: a device already at this address is updated in place and keeps its history and
        // its type (the device form can't change a type either: its metrics and interfaces depend on it), so TLS
        // stays off unless that stored type speaks RouterOS
        let (id, inserted): (Uuid, bool) = sqlx::query_as(
            r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","PollingIntervalSeconds","CreatedAt",
               "UseTls","TlsVerifyMode","TlsCaCertificate","TlsFingerprint","TlsPinnedAt","TlsPinnedBy","LanInterfaceList","WanInterfaceList")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)
               ON CONFLICT ("Host") DO UPDATE SET "Name"=EXCLUDED."Name","Port"=EXCLUDED."Port","Username"=EXCLUDED."Username",
                 "EncryptedPassword"=CASE WHEN $19 THEN EXCLUDED."EncryptedPassword" ELSE "Devices"."EncryptedPassword" END,
                 "PollingIntervalSeconds"=EXCLUDED."PollingIntervalSeconds",
                 "UseTls"=EXCLUDED."UseTls" AND "Devices"."DeviceType" IN ('RouterOsRouter','RouterOsSwitch'),"TlsVerifyMode"=EXCLUDED."TlsVerifyMode",
                 "TlsCaCertificate"=EXCLUDED."TlsCaCertificate","LanInterfaceList"=EXCLUDED."LanInterfaceList","WanInterfaceList"=EXCLUDED."WanInterfaceList",
                 "TlsCertificate"=CASE WHEN "Devices"."TlsFingerprint" IS NOT DISTINCT FROM EXCLUDED."TlsFingerprint" THEN "Devices"."TlsCertificate" END,
                 "TlsPinnedAt"=CASE WHEN "Devices"."TlsFingerprint" IS NOT DISTINCT FROM EXCLUDED."TlsFingerprint" THEN "Devices"."TlsPinnedAt" ELSE EXCLUDED."TlsPinnedAt" END,
                 "TlsPinnedBy"=CASE WHEN "Devices"."TlsFingerprint" IS NOT DISTINCT FROM EXCLUDED."TlsFingerprint" THEN "Devices"."TlsPinnedBy" ELSE EXCLUDED."TlsPinnedBy" END,
                 "TlsFingerprint"=EXCLUDED."TlsFingerprint","TlsPresentedFingerprint"=NULL,"TlsPresentedCertificate"=NULL
               RETURNING "Id", (xmax = 0)"#,
        )
        .bind(Uuid::new_v4())
        .bind(&d.name)
        .bind(&d.host)
        .bind(d.port)
        .bind(&d.username)
        .bind(d.encrypted_password.clone().unwrap_or_else(|| ctx.creds.protect("")))
        .bind(d.device_type.as_str())
        .bind("Pending")
        .bind(d.polling_interval_seconds)
        .bind(now)
        .bind(d.use_tls)
        .bind(d.tls_verify_mode)
        .bind(&d.tls_ca_certificate)
        .bind(&d.tls_fingerprint)
        .bind(d.tls_fingerprint.as_ref().map(|_| now))
        .bind(d.tls_fingerprint.as_ref().map(|_| d.tls_pinned_by))
        .bind(&d.lan_interface_list)
        .bind(&d.wan_interface_list)
        .bind(d.encrypted_password.is_some())
        .fetch_one(&mut *tx)
        .await?;
        if inserted { added += 1 } else { updated.push(id) }
    }
    for r in &rules {
        sqlx::query(
            r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","Threshold","CooldownMinutes","Enabled","CreatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,now())
               ON CONFLICT ("Id") DO UPDATE SET "Name"=EXCLUDED."Name","EventType"=EXCLUDED."EventType","Channel"=EXCLUDED."Channel",
                 "Threshold"=EXCLUDED."Threshold","CooldownMinutes"=EXCLUDED."CooldownMinutes","Enabled"=EXCLUDED."Enabled""#,
        )
        .bind(r.id)
        .bind(&r.name)
        .bind(&r.event_type)
        .bind(&r.channel)
        .bind(r.threshold)
        .bind(r.cooldown_minutes)
        .bind(r.enabled)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    for id in &updated {
        ctx.ext.disconnect_device(*id);
    }
    ctx.ext.invalidate_poll_cache(None);
    let exported = contents.exported_at.map_or_else(|| "an unknown date".into(), |t| t.format("%Y-%m-%d %H:%M UTC").to_string());
    // Names only: the values include passwords and tokens
    let keys = if changed.is_empty() { "none".to_string() } else { changed.iter().copied().collect::<Vec<_>>().join(", ") };
    let details = format!("Imported a settings backup from {exported}: {added} devices added, {} updated, {} alert rules; changed settings: {keys}", updated.len(), rules.len());
    audit(&ctx, &user, "Import", "Settings", None, Some(details)).await?;
    if changed.iter().any(|k| k.starts_with(OIDC_PREFIX)) {
        let state = if oidc_enabled { "enabled" } else { "disabled" };
        audit(&ctx, &user, "Update", "OidcConfig", None, Some(format!("Updated the authentication settings by a settings import ({state})"))).await?;
    }
    ok(json!({
        "devicesAdded": added,
        "devicesUpdated": updated.len(),
        "alertRulesRestored": rules.len(),
        "settingsRestored": values.len(),
        "secretsIncluded": !secrets_omitted,
    }))
}
