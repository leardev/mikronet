//! /api/v1/settings/export and /import: everything an admin can configure in one password-encrypted file, to
//! restore or move an installation. `tests/api/api_backup.rs` lists what is left out and why: a new table or
//! setting has to be added here or there.

mod accounts;
mod lists;
mod unifi;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use axum::routing::post;
use chrono::{DateTime, Utc};
use futures::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::api::auth::check_oidc_complete;
use crate::api::ids::MAX_ADDRESS_LISTS;
use crate::api::settings::{DNS_ENRICHMENT_KEY, DNS_LOCAL_DOMAINS_KEY, INSTANCE_NAME_KEY, apply_modules, checked_instance_name, parse_local_domains};
use crate::api::devices::{expected_fingerprint, stored_password_allowed, tls_verify_input, trimmed, validate_basics};
use crate::api::alerts::checked_rule_name;
use crate::api::insights::{MAX_IGNORED_SENSORS, are_sensor_keys, ignore_sensors};
use crate::api::unifi::spawn_test;
use crate::api::{Body, audit, audit_in};
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult, ok};
use crate::ids::threat_intel::{ABUSECH_AUTH_KEY_SETTING, FEEDS, setting_key as feed_key};
use crate::ids::ADDRESS_LISTS_SETTING;
use crate::models::{ALERT_CHANNELS, ALERT_EVENT_TYPES, AlertRule, DEVICE_COLUMNS, Device, DeviceType, parse_enum};
use crate::polling::routeros_tls::{TlsSettings, VERIFY_PINNED};
use crate::services::alerts::{is_secret_key, moves_smtp_password, open_setting, seal_setting};
use crate::services::settings_backup::{self as backup, Envelope, OpenError};
use crate::services::geoip::TOKEN_SETTING as GEOIP_TOKEN_SETTING;
use crate::services::insights::{AREA_HARDWARE, THRESHOLDS_KEY, Thresholds};
use crate::services::{modules, presence, retention, settings, updates};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/api/v1/settings/export", post(export)).route("/api/v1/settings/import", post(import).layer(DefaultBodyLimit::max(MAX_IMPORT)).layer(from_fn(read_to_end)))
}

/// A refused import is answered at once, while its file may still be on the way. The rest is read and thrown away for a
/// while: nginx answers 502 instead of passing on the reason when the connection closes under it.
async fn read_to_end(req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    let rest = Arc::new(Mutex::new(body.into_data_stream().fuse()));
    let body = rest.clone();
    let body = axum::body::Body::from_stream(stream::poll_fn(move |cx| body.lock().unwrap().poll_next_unpin(cx)));
    let response = next.run(Request::from_parts(parts, body)).await;
    if response.status().is_client_error() {
        tokio::spawn(tokio::time::timeout(Duration::from_secs(30), async move {
            let mut read = 0;
            while let Some(Ok(chunk)) = stream::poll_fn(|cx| rest.lock().unwrap().poll_next_unpin(cx)).next().await {
                read += chunk.len();
                if read > MAX_IMPORT {
                    break;
                }
            }
        }));
    }
    response
}

/// The largest request an import takes; frontend/api-proxy.conf and the Helm chart let as much through.
const MAX_IMPORT: usize = 32 * 1024 * 1024;
/// What the encrypted content may take of it, in base64; the rest is for the password and the file's header.
const MAX_CONTENT: usize = (MAX_IMPORT - 64 * 1024) / 4 * 3;

/// Sign-in settings; the middleware reads everything under this prefix.
const OIDC_PREFIX: &str = "oidc.";
const MIN_PASSWORD: usize = 12;
const MAX_PASSWORD: usize = 1024;
/// Alert channel settings (SMTP, webhook, Telegram); the alert settings API takes any key under it too.
const ALERT_PREFIX: &str = "alert.";
const MAX_DEVICES: usize = 1000;
const MAX_ALERT_RULES: usize = 1000;
const MAX_SETTINGS: usize = 1000;
/// Files without a version (1) have only devices, alert rules and the settings of [`is_in_first_version`]. Raise it with
/// every setting or list added to the backup: an import removes the settings a file of its own version lacks, so a
/// setting has to be known as missing from the versions before it (`in_file` in [`import`]).
const CONTENT_VERSION: u32 = 2;

fn first_version() -> u32 {
    1
}

/// The decrypted content. Fields default so an older or hand-trimmed file still opens.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Contents {
    #[serde(default = "first_version")]
    content_version: u32,
    #[serde(default)]
    exported_at: Option<DateTime<Utc>>,
    /// Exported while sign-in was off: no passwords, keys, tokens or accounts; importing keeps the target's
    #[serde(default)]
    secrets_omitted: bool,
    #[serde(default)]
    devices: Vec<BackupDevice>,
    #[serde(default)]
    alert_rules: Vec<BackupAlertRule>,
    #[serde(default)]
    settings: BTreeMap<String, String>,
    #[serde(default)]
    unifi: Option<unifi::BackupUnifi>,
}

/// The decrypted content as it is written. An import reads each part on its own: reading flattened parts first keeps
/// everything in memory in a form many times its size.
#[derive(Serialize)]
struct File {
    #[serde(flatten)]
    contents: Contents,
    #[serde(flatten)]
    accounts: accounts::Accounts,
    #[serde(flatten)]
    lists: lists::Lists,
}

impl Contents {
    /// More than an import takes; an export says so at once instead of making a file nobody can use.
    fn has_too_many_entries(&self) -> bool {
        self.devices.len() > MAX_DEVICES || self.alert_rules.len() > MAX_ALERT_RULES || self.settings.len() > MAX_SETTINGS
    }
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

/// Tokens of outside services, saved encrypted as a whole. A server can have them in its environment instead, so a
/// file without one doesn't remove the one here.
const TOKEN_KEYS: &[&str] = &[GEOIP_TOKEN_SETTING, ABUSECH_AUTH_KEY_SETTING];
const REPORTS_ENABLED_KEY: &str = "reports.enabled";
const REPORTS_EMAIL_KEY: &str = "reports.email.to";

fn is_in_first_version(key: &str, retention_keys: &[&str]) -> bool {
    key.starts_with(OIDC_PREFIX) || retention_keys.contains(&key) || key.starts_with(ALERT_PREFIX)
}

fn is_switch(key: &str) -> bool {
    ["oidc.enabled", DNS_ENRICHMENT_KEY, updates::ENABLED_KEY, REPORTS_ENABLED_KEY].contains(&key)
        || modules::ALL.iter().any(|m| modules::setting_key(m) == key)
        || FEEDS.iter().any(|f| feed_key(f.id) == key)
}

/// Settings this backup carries.
fn is_backed_up(key: &str, retention_keys: &[&str]) -> bool {
    is_in_first_version(key, retention_keys)
        || is_switch(key)
        || TOKEN_KEYS.contains(&key)
        || [DNS_LOCAL_DOMAINS_KEY, INSTANCE_NAME_KEY, presence::AWAY_MINUTES_KEY, THRESHOLDS_KEY, ADDRESS_LISTS_SETTING, REPORTS_EMAIL_KEY].contains(&key)
}

fn is_secret(key: &str) -> bool {
    is_secret_key(key) || TOKEN_KEYS.contains(&key)
}

/// A stored setting's value in the clear; empty when it can't be decrypted.
fn open_value(ctx: &AppCtx, key: &str, stored: String) -> String {
    if TOKEN_KEYS.contains(&key) { ctx.creds.unprotect(&stored) } else { open_setting(&ctx.creds, key, stored) }
}

fn seal_value(ctx: &AppCtx, key: &str, value: &str) -> anyhow::Result<String> {
    if !TOKEN_KEYS.contains(&key) {
        return seal_setting(&ctx.creds, key, value);
    }
    let sealed = ctx.creds.protect(value);
    anyhow::ensure!(!sealed.is_empty(), "{key} could not be encrypted");
    Ok(sealed)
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
    #[serde(default)]
    ignored_sensors: Vec<String>,
}

fn password_error(message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": "password", "message": message, "error": message }))
}

fn file_error(message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": "file", "message": message, "error": message }))
}

/// Why a form's check refused a value.
fn reason(e: &ApiError) -> String {
    match e {
        ApiError::BadRequest(v) => v["error"].as_str().or(v["title"].as_str()).unwrap_or_default().to_string(),
        _ => String::new(),
    }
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
    let mut unreadable: Vec<&str> =
        if secrets { devices.iter().zip(&passwords).filter(|(_, p)| p.is_none()).map(|(d, _)| d.name.as_str()).collect() } else { vec![] };
    let unifi = unifi::export(&ctx, secrets).await?;
    if secrets && unifi.as_ref().is_some_and(|u| u.api_key.is_none()) {
        unreadable.push("the UniFi console");
    }
    let mut ignored: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (id, item) in sqlx::query_as::<_, (Uuid, String)>(r#"SELECT "DeviceId","Item" FROM "DeviceIgnoredItems" WHERE "Area" = $1 ORDER BY "Item""#)
        .bind(AREA_HARDWARE)
        .fetch_all(&ctx.db)
        .await?
    {
        ignored.entry(id).or_default().push(item);
    }
    // In the clear inside the encrypted file: the key ring stays on this server
    let mut exported: BTreeMap<String, String> = all_settings
        .into_iter()
        .filter(|(k, _)| is_backed_up(k, &retention_keys) && (secrets || !is_secret(k)))
        .map(|(k, v)| (k.clone(), open_value(&ctx, &k, v)))
        .collect();
    for (key, name) in [(GEOIP_TOKEN_SETTING, "IPinfo"), (ABUSECH_AUTH_KEY_SETTING, "abuse.ch")] {
        if exported.get(key).is_some_and(String::is_empty) {
            exported.remove(key);
            unreadable.push(name);
        }
    }
    // One value an import would refuse would make the whole file useless
    let mut invalid: Vec<String> = vec![];
    exported.retain(|k, v| {
        let valid = setting_value(k, v, &retention_keys).is_ok();
        if !valid {
            invalid.push(format!("setting {k}"));
        }
        valid
    });
    let unifi = unifi.and_then(|u| {
        let host = u.api_host.clone();
        u.checked().inspect_err(|_| invalid.push(format!("UniFi console {host}"))).ok()
    });
    let mut lists = lists::load(&ctx.db).await?;
    invalid.extend(lists.drop_invalid());
    for items in ignored.values_mut() {
        items.retain(|i| !i.is_empty());
        items.truncate(MAX_IGNORED_SENSORS);
    }
    let contents = Contents {
        content_version: CONTENT_VERSION,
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
                ignored_sensors: ignored.remove(&d.id).unwrap_or_default(),
            })
            .collect(),
        alert_rules: rules
            .into_iter()
            .map(|r| BackupAlertRule {
                id: r.id,
                // Earlier versions took a rule without a name
                name: if r.name.trim().is_empty() { r.event_type.clone() } else { r.name },
                event_type: r.event_type,
                channel: r.channel,
                threshold: r.threshold,
                cooldown_minutes: r.cooldown_minutes,
                enabled: r.enabled,
            })
            .collect(),
        settings: exported,
        unifi,
    };
    // Password and key hashes are secrets too
    let accounts = if secrets { accounts::load(&ctx.db).await? } else { Default::default() };
    let file = File { contents, accounts, lists };
    let plaintext = serde_json::to_vec(&file).map_err(anyhow::Error::from)?;
    if file.contents.has_too_many_entries() || file.lists.have_too_many_entries() || plaintext.len() > MAX_CONTENT {
        return Err(ApiError::problem("The configuration is too large for one file, so it couldn't be imported again. Back up the database instead."));
    }
    let envelope = blocking(move || backup::seal(&d.password, &plaintext)).await?;
    let mut details = format!(
        "Exported a settings backup ({} devices, {} alert rules, {} users, {} API keys, {} other entries)",
        file.contents.devices.len(),
        file.contents.alert_rules.len(),
        file.accounts.users(),
        file.accounts.api_keys(),
        file.lists.len()
    );
    if !secrets {
        details += "; without passwords, other secrets and users (sign-in is off)";
    }
    if !unreadable.is_empty() {
        details += &format!("; passwords left out, they can't be decrypted: {}", unreadable.join(", "));
    }
    if !invalid.is_empty() {
        details += &format!("; left out, not valid: {}", names(&invalid));
    }
    audit(&ctx, &user, "Export", "Settings", None, Some(details)).await?;
    ok(json!({ "backup": envelope, "secretsIncluded": secrets, "unreadablePasswords": unreadable, "leftOut": invalid }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportDto {
    #[serde(default)]
    password: String,
    /// Read only once the caller may import: a generic value takes many times the memory of the file
    backup: Option<Box<RawValue>>,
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
    if !is_backed_up(key, retention_keys) || key.chars().count() > settings::MAX_KEY {
        return Ok(None);
    }
    let invalid = || file_error(&format!("The backup has an invalid value for {key}."));
    let valid = |ok: bool| if ok { Ok(Some(value.to_string())) } else { Err(invalid()) };
    match key {
        _ if is_switch(key) => valid(value == "true" || value == "false"),
        _ if TOKEN_KEYS.contains(&key) => valid(settings::is_valid_token(value)),
        DNS_LOCAL_DOMAINS_KEY => {
            let list: Vec<String> = value.split(',').map(str::to_string).collect();
            Ok(Some(parse_local_domains(&list).map_err(|_| invalid())?.join(",")))
        }
        INSTANCE_NAME_KEY => {
            let name = checked_instance_name(value).map_err(|_| invalid())?;
            Ok((!name.is_empty()).then_some(name))
        }
        presence::AWAY_MINUTES_KEY => valid(value.parse::<i64>().is_ok_and(|m| (1..=presence::MAX_AWAY_MINUTES).contains(&m))),
        THRESHOLDS_KEY => valid(serde_json::from_str::<Thresholds>(value).is_ok_and(|t| t.validate().is_ok())),
        ADDRESS_LISTS_SETTING => valid(value.chars().count() <= MAX_ADDRESS_LISTS && !value.chars().any(char::is_control)),
        _ => valid(value.chars().count() <= settings::MAX_VALUE && !value.chars().any(char::is_control)),
    }
}

/// An alert rule from the file, checked like the alert rule form.
fn alert_rule(r: BackupAlertRule) -> Result<BackupAlertRule, ApiError> {
    let name = checked_rule_name(&r.name).map_err(|_| file_error("An alert rule in the backup has no name, or one longer than 200 characters."))?;
    let invalid = |what: &str| file_error(&format!("Alert rule \"{name}\" in the backup has an invalid {what}."));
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
    ignored_sensors: Vec<String>,
}

fn device_row(d: BackupDevice, ctx: &AppCtx) -> Result<DeviceRow, ApiError> {
    let name = d.name.trim().to_string();
    let name_shown: String = name.chars().take(60).collect();
    let invalid = |e: ApiError| file_error(&format!("Device \"{name_shown}\" in the backup isn't valid. {}", reason(&e)));
    if !are_sensor_keys(&d.ignored_sensors) {
        return Err(file_error(&format!("Device \"{name_shown}\" in the backup isn't valid. Its ignored sensors can't be read.")));
    }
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
        ignored_sensors: d.ignored_sensors,
        name,
    })
}

/// What the running server holds in memory of the configuration, read again after an import. The import is already
/// stored, so each part is read whether or not another one fails.
async fn take_effect(ctx: &AppCtx, changed: &BTreeSet<&str>) -> anyhow::Result<()> {
    ctx.clients.invalidate();
    if changed.contains(GEOIP_TOKEN_SETTING) {
        ctx.geo.request_download();
    }
    let updates = async {
        if changed.contains(updates::ENABLED_KEY) && !updates::enabled(ctx).await? {
            updates::set_enabled(ctx, false).await?;
        }
        Ok(())
    };
    let feeds = async {
        if changed.iter().any(|k| k.starts_with("ids.feed.")) {
            ctx.ext.ids.intel.load_settings(ctx).await?;
            ctx.ext.ids.intel.request_refresh(changed.contains(ABUSECH_AUTH_KEY_SETTING));
        }
        Ok(())
    };
    let done: [anyhow::Result<()>; 6] = [
        apply_modules(ctx).await.map(|_| ()),
        updates.await,
        feeds.await,
        ctx.ext.shared_addresses.reload(&ctx.db).await,
        ctx.ext.ids.reload_public_services(&ctx.db).await,
        ctx.ext.ids.reload_suppressions(ctx).await,
    ];
    done.into_iter().collect()
}

/// At most 50 of them: a file can have thousands.
fn names(names: &[String]) -> String {
    const SHOWN: usize = 50;
    match names.len() {
        0 => "none".into(),
        n if n > SHOWN => format!("{} and {} more", names[..SHOWN].join("; "), n - SHOWN),
        _ => names.join("; "),
    }
}

async fn import(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<ImportDto>) -> ApiResult<Response> {
    user.deny_api_key()?;
    if d.password.is_empty() || d.password.chars().count() > MAX_PASSWORD {
        return Err(password_error("Enter the password the backup was exported with."));
    }
    let _one_at_a_time = ctx.ext.importing_settings.lock().await;
    let envelope: Envelope =
        d.backup.and_then(|b| serde_json::from_str(b.get()).ok()).ok_or_else(|| file_error("This file isn't a MikroNet settings backup."))?;
    let plaintext = blocking(move || backup::open(&d.password, &envelope)).await?.map_err(|e| match e {
        OpenError::NotABackup => file_error("This file isn't a MikroNet settings backup, or it's from a newer version."),
        OpenError::WrongPassword => password_error("The password is wrong, or the file is damaged."),
    })?;
    let unreadable = |_| file_error("The backup's content can't be read.");
    let contents: Contents = serde_json::from_slice(&plaintext).map_err(unreadable)?;
    if contents.content_version > CONTENT_VERSION {
        return Err(file_error("This backup is from a newer version of MikroNet. Update this installation first, then import it again."));
    }
    let accounts: accounts::Accounts = serde_json::from_slice(&plaintext).map_err(unreadable)?;
    let lists: lists::Lists = serde_json::from_slice(&plaintext).map_err(unreadable)?;
    drop(plaintext);
    if contents.has_too_many_entries() || lists.have_too_many_entries() {
        return Err(file_error("The backup holds more entries than can be imported."));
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
    let accounts = accounts.checked()?;
    let unifi = contents.unifi.map(unifi::BackupUnifi::checked).transpose()?;
    let lists = lists.checked()?;
    // Accounts turn sign-in on, and an API key would outlast turning it on
    if !accounts.is_empty() {
        ctx.ext.setup_code.check(&user, d.setup_code.as_deref())?;
    }
    let mut hosts = BTreeSet::new();
    if let Some(d) = devices.iter().find(|d| !hosts.insert(d.host.to_lowercase())) {
        let host: String = d.host.chars().take(60).collect();
        return Err(file_error(&format!("The backup lists the address {host} more than once.")));
    }

    // The pollers write many clients at once too, in another order
    let no_sync = if lists.has_clients() { Some(ctx.ext.polling.client_sync.lock().await) } else { None };
    let mut tx = ctx.db.begin().await?;
    // The file's settings replace these: keys it lacks are removed
    let before: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings""#)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .filter(|(k, _)| is_backed_up(k, &retention_keys))
        .map(|(k, v)| (k.clone(), open_value(&ctx, &k, v)))
        .collect();
    let after: BTreeMap<&str, &str> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
    // Turning sign-in off (no identity provider and no local account) opens every page and this export to
    // anyone on the network: only on purpose
    let enabled = |m: Option<&str>| m == Some("true");
    let local_accounts: bool = sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "Users")"#).fetch_one(&mut *tx).await?;
    if enabled(before.get("oidc.enabled").map(String::as_str)) && !enabled(after.get("oidc.enabled").copied()) && !local_accounts && accounts.users() == 0 && !d.allow_sign_in_off {
        let message = "This backup turns sign-in off. Import it only if you mean to let anyone on your network open MikroNet without signing in.";
        return Err(ApiError::bad_request_json(json!({ "code": "sign_in_off", "message": message, "error": message })));
    }
    // A file without secrets keeps the ones stored here, and one from an earlier version the settings it didn't have yet
    let in_file = |k: &str| contents.content_version > 1 || is_in_first_version(k, &retention_keys);
    let removed = |k: &str| !after.contains_key(k) && in_file(k) && !TOKEN_KEYS.contains(&k) && !(contents.secrets_omitted && is_secret_key(k));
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
        // Encrypted, a value is longer than in the file
        let stored = seal_value(&ctx, k, v)?;
        if stored.chars().count() > settings::MAX_VALUE {
            return Err(file_error(&format!("The backup's value for {k} is too long.")));
        }
        settings::upsert(&mut *tx, k, &stored).await?;
    }
    let saved_accounts = accounts.save(&mut tx, &user).await?;
    // Also checks that an enabled administrator remains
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
        if !d.ignored_sensors.is_empty() {
            ignore_sensors(&mut tx, id, &d.ignored_sensors).await?;
        }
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
    let unifi = match unifi {
        Some(u) => Some(u.save(&mut tx, &ctx).await?),
        None => None,
    };
    let saved_lists = lists.save(&mut tx, &user).await?;
    let other = saved_lists.entries + accounts.api_keys() + usize::from(unifi.is_some());
    // What weakens the protection or sends data elsewhere is on record by name, as when it is changed in the forms
    for (entity, details) in [
        ("IdsSuppression", (!saved_lists.mutes.is_empty()).then(|| format!("Mutes added or changed by a settings import: {}", names(&saved_lists.mutes)))),
        ("PublicService", (!saved_lists.public_services.is_empty()).then(|| format!("Marked as public by a settings import: {}", names(&saved_lists.public_services)))),
        ("UnifiConfig", unifi.as_ref().map(|c| format!("UniFi console {} set by a settings import", c.api_host))),
        (
            "User",
            (!accounts.is_empty()).then(|| {
                let accounts::Saved { added, updated, api_keys } = &saved_accounts;
                format!("Accounts from a settings import. Users added: {}. Updated: {}. API keys added: {}", names(added), names(updated), names(api_keys))
            }),
        ),
    ] {
        if let Some(details) = details {
            audit_in(&mut tx, &user, "Import", entity, None, Some(details)).await?;
        }
    }
    tx.commit().await?;
    drop(no_sync);
    for id in &updated {
        ctx.ext.disconnect_device(*id);
        ctx.ext.read_insights_next_poll(*id);
    }
    ctx.ext.invalidate_poll_cache(None);
    // In effect and on record: neither waits for the other to succeed
    let in_effect = take_effect(&ctx, &changed).await;
    if let Some(c) = &unifi {
        spawn_test(&ctx, c, ctx.creds.unprotect(&c.encrypted_api_key));
    }
    let exported = contents.exported_at.map_or_else(|| "an unknown date".into(), |t| t.format("%Y-%m-%d %H:%M UTC").to_string());
    // Names only: the values include passwords and tokens
    let keys = if changed.is_empty() { "none".to_string() } else { changed.iter().copied().collect::<Vec<_>>().join(", ") };
    let details = format!(
        "Imported a settings backup from {exported}: {added} devices added, {} updated, {} alert rules, {} users, {other} other entries; changed settings: {keys}",
        updated.len(),
        rules.len(),
        accounts.users()
    );
    audit(&ctx, &user, "Import", "Settings", None, Some(details)).await?;
    if changed.iter().any(|k| k.starts_with(OIDC_PREFIX)) {
        let state = if oidc_enabled { "enabled" } else { "disabled" };
        audit(&ctx, &user, "Update", "OidcConfig", None, Some(format!("Updated the authentication settings by a settings import ({state})"))).await?;
    }
    in_effect?;
    ok(json!({
        "devicesAdded": added,
        "devicesUpdated": updated.len(),
        "alertRulesRestored": rules.len(),
        "settingsRestored": values.len(),
        "usersRestored": accounts.users(),
        "otherEntriesRestored": other,
        "secretsIncluded": !secrets_omitted,
    }))
}
