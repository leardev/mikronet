//! /api/v1/devices: CRUD, connection test and TLS trust.

use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::dashboard::unifi_device_dto;
use crate::api::dto::DeviceDto;
use crate::api::insights::enrich_devices;
use crate::api::{Body, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{DEVICE_COLUMNS, Device, DeviceType, UnifiDevice};
use crate::polling::routeros_client::RouterOsClient;
use crate::polling::routeros_tls::{
    CertificateChanged, DEFAULT_TLS_PORT, TlsFailure, TlsHandshakeFailed, TlsSettings, VERIFY_CA, VERIFY_PINNED, certificate_info, normalize_fingerprint, parse_ca_pem,
};
use crate::polling::service::DeviceErrorKind;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/devices", get(get_all).post(create))
        .route("/api/v1/devices/refresh-config", post(refresh_config))
        .route("/api/v1/devices/probe-interface-lists", post(probe_interface_lists))
        .route("/api/v1/devices/test-connection", post(test_connection))
        .route("/api/v1/devices/{id}", get(get_by_id).put(update).delete(delete))
        .route("/api/v1/devices/{id}/interface-lists", get(interface_lists))
        .route("/api/v1/devices/{id}/reset-clients", post(reset_clients))
        .route("/api/v1/devices/{id}/tls", get(tls_details))
        .route("/api/v1/devices/{id}/tls/trust", post(tls_trust))
}

pub async fn load_device(ctx: &AppCtx, id: Uuid) -> anyhow::Result<Option<Device>> {
    Ok(sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "Id" = $1"#)))
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?)
}

fn unifi_guid(id: i64) -> Uuid {
    let mut b = [0u8; 16];
    b[0] = 0xAA;
    b[8..16].copy_from_slice(&id.to_le_bytes());
    Uuid::from_bytes_le(b)
}

/// 400 with the field the message belongs to, so the form can show it there.
fn field_error(field: &str, message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message }))
}

async fn get_all(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(
        r#"SELECT {DEVICE_COLUMNS} FROM "Devices" ORDER BY CASE "DeviceType" WHEN 'RouterOsRouter' THEN 0 WHEN 'RouterOsSwitch' THEN 1
           WHEN 'SwitchOsSwitch' THEN 2 ELSE 3 END, "Name""#
    )))
    .fetch_all(&ctx.db)
    .await?;
    let mut all: Vec<DeviceDto> = devices.iter().map(DeviceDto::from).collect();
    enrich_devices(&ctx, &mut all).await?;
    let unifi = sqlx::query_as::<_, UnifiDevice>(r#"SELECT * FROM "UnifiDevices" ORDER BY "Name""#).fetch_all(&ctx.db).await?;
    for d in &unifi {
        let mut dto = unifi_device_dto(d);
        dto.id = unifi_guid(d.id);
        dto.name = d.name.clone().unwrap_or_else(|| d.mac.clone());
        dto.host = d.ip.clone().unwrap_or_default();
        all.push(dto);
    }
    ok(all)
}

async fn get_by_id(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    match load_device(&ctx, id).await? {
        Some(d) => {
            let mut v = vec![DeviceDto::from(&d)];
            enrich_devices(&ctx, &mut v).await?;
            ok(v.remove(0))
        }
        None => {
            // UniFi devices are listed with a synthetic id
            let unifi = sqlx::query_as::<_, UnifiDevice>(r#"SELECT * FROM "UnifiDevices""#).fetch_all(&ctx.db).await?;
            match unifi.iter().find(|u| unifi_guid(u.id) == id) {
                Some(u) => {
                    let mut dto = unifi_device_dto(u);
                    dto.id = id;
                    dto.name = u.name.clone().unwrap_or_else(|| u.mac.clone());
                    dto.host = u.ip.clone().unwrap_or_default();
                    ok(dto)
                }
                None => Err(ApiError::NotFound),
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceCreateDto {
    #[serde(default)]
    name: String,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: i32,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    device_type: String,
    polling_interval_seconds: Option<i32>,
    lan_interface_list: Option<String>,
    wan_interface_list: Option<String>,
    #[serde(default)]
    use_tls: bool,
    tls_verify_mode: Option<String>,
    tls_ca_certificate: Option<String>,
    /// Pin this fingerprint now (confirmed after a successful connection test).
    expected_fingerprint: Option<String>,
}

/// "Pinned" unless "Ca" is asked for; "Ca" needs a parsable CA certificate.
pub(crate) fn tls_verify_input(mode: Option<&str>, ca: Option<&str>) -> Result<(&'static str, Option<String>), ApiError> {
    let ca = ca.map(str::trim).filter(|c| !c.is_empty());
    match mode.map(str::trim) {
        None | Some("") => Ok((VERIFY_PINNED, None)),
        Some(m) if m.eq_ignore_ascii_case(VERIFY_PINNED) => Ok((VERIFY_PINNED, None)),
        Some(m) if m.eq_ignore_ascii_case(VERIFY_CA) => {
            let Some(pem) = ca else {
                return Err(field_error("tlsCaCertificate", "Paste a PEM certificate (it starts with -----BEGIN CERTIFICATE-----)."));
            };
            parse_ca_pem(pem).map_err(|_| field_error("tlsCaCertificate", "Paste a PEM certificate (it starts with -----BEGIN CERTIFICATE-----)."))?;
            Ok((VERIFY_CA, Some(pem.to_string())))
        }
        Some(m) => Err(field_error("tlsVerifyMode", &format!("Invalid TLS verification mode: {m}"))),
    }
}

pub(crate) fn validate_basics(name: &str, host: &str, port: i32) -> Result<(), ApiError> {
    if name.trim().is_empty() {
        return Err(field_error("name", "Enter a name."));
    }
    if host.trim().is_empty() {
        return Err(field_error("host", "Enter the host name or IP address."));
    }
    if !(1..=65535).contains(&port) {
        return Err(field_error("port", "Enter a port between 1 and 65535."));
    }
    Ok(())
}

/// Whether the stored password may be used for a connection to `host`:`port` with `tls`. It was entered for
/// the saved one: another address or weaker encryption could hand it to somebody else.
pub(crate) fn stored_password_allowed(saved: &Device, host: &str, port: i32, tls: &TlsSettings) -> bool {
    let current = TlsSettings::for_device(saved);
    // Turning encryption on moves the router's API to its other port. Only to the standard one: what answers on
    // any other port of the address may be another machine behind it
    let same_port = saved.port == port || current == TlsSettings::Off && *tls != TlsSettings::Off && port == i32::from(DEFAULT_TLS_PORT);
    saved.host.trim().eq_ignore_ascii_case(host.trim()) && same_port && current.password_may_move_to(tls)
}

fn password_again() -> ApiError {
    field_error("password", "Enter the password again. The saved one is only used with the address and encryption it was saved for.")
}

pub(crate) fn expected_fingerprint(v: Option<&str>) -> Result<Option<String>, ApiError> {
    match v.map(normalize_fingerprint).filter(|f| !f.is_empty()) {
        Some(f) if f.len() == 64 => Ok(Some(f)),
        Some(_) => Err(field_error("expectedFingerprint", "A SHA-256 fingerprint has 64 hex digits.")),
        None => Ok(None),
    }
}

pub(crate) fn trimmed(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string())
}

async fn create(State(ctx): State<AppCtx>, Admin(user): Admin, Body(dto): Body<DeviceCreateDto>) -> ApiResult<Response> {
    let Some(dt) = DeviceType::parse(&dto.device_type) else {
        return Err(field_error("deviceType", &format!("Invalid device type: {}", dto.device_type)));
    };
    validate_basics(&dto.name, &dto.host, dto.port)?;
    let (verify_mode, ca) = tls_verify_input(dto.tls_verify_mode.as_deref(), dto.tls_ca_certificate.as_deref())?;
    let use_tls = dto.use_tls && dt.is_routeros();
    let pin = if use_tls && verify_mode == VERIFY_PINNED { expected_fingerprint(dto.expected_fingerprint.as_deref())? } else { None };
    let now = Utc::now();
    let d = Device {
        id: Uuid::new_v4(),
        name: dto.name.trim().to_string(),
        host: dto.host.trim().to_string(),
        port: dto.port,
        username: dto.username,
        encrypted_password: ctx.creds.protect(&dto.password),
        device_type: dt,
        status: "Pending".into(),
        model: None,
        firmware_version: None,
        mac_address: None,
        serial_number: None,
        lan_interface_list: trimmed(dto.lan_interface_list),
        wan_interface_list: trimmed(dto.wan_interface_list),
        polling_interval_seconds: dto.polling_interval_seconds.filter(|p| *p > 0).unwrap_or(5),
        cpu_usage: None,
        memory_used: None,
        memory_total: None,
        uptime_seconds: None,
        created_at: now,
        last_seen_at: None,
        use_tls,
        tls_verify_mode: verify_mode.into(),
        tls_pinned_at: pin.as_ref().map(|_| now),
        tls_pinned_by: pin.as_ref().map(|_| "user".to_string()),
        tls_fingerprint: pin,
        tls_certificate: None,
        tls_presented_fingerprint: None,
        tls_presented_certificate: None,
        tls_presented_at: None,
        tls_version: None,
        tls_ca_certificate: ca,
        last_error: None,
        last_error_kind: None,
    };
    sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","PollingIntervalSeconds","CreatedAt",
           "UseTls","TlsVerifyMode","TlsCaCertificate","TlsFingerprint","TlsPinnedAt","TlsPinnedBy","LanInterfaceList","WanInterfaceList")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)"#,
    )
    .bind(d.id)
    .bind(&d.name)
    .bind(&d.host)
    .bind(d.port)
    .bind(&d.username)
    .bind(&d.encrypted_password)
    .bind(d.device_type.as_str())
    .bind(&d.status)
    .bind(d.polling_interval_seconds)
    .bind(d.created_at)
    .bind(d.use_tls)
    .bind(&d.tls_verify_mode)
    .bind(&d.tls_ca_certificate)
    .bind(&d.tls_fingerprint)
    .bind(d.tls_pinned_at)
    .bind(&d.tls_pinned_by)
    .bind(&d.lan_interface_list)
    .bind(&d.wan_interface_list)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Create", "Device", Some(d.id.to_string()), Some(format!("Created device '{}' ({})", d.name, d.device_type))).await?;
    created(DeviceDto::from(&d))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceUpdateDto {
    name: Option<String>,
    host: Option<String>,
    port: Option<i32>,
    username: Option<String>,
    password: Option<String>,
    lan_interface_list: Option<String>,
    wan_interface_list: Option<String>,
    polling_interval_seconds: Option<i32>,
    use_tls: Option<bool>,
    tls_verify_mode: Option<String>,
    tls_ca_certificate: Option<String>,
    expected_fingerprint: Option<String>,
    /// Drop the pinned certificate; the next one the router presents is trusted.
    #[serde(default)]
    forget_pin: bool,
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(dto): Body<DeviceUpdateDto>) -> ApiResult<Response> {
    let Some(mut d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let saved = d.clone();
    let before = (d.host.clone(), d.port, d.username.clone(), d.encrypted_password.clone(), TlsSettings::for_device(&d));
    if dto.use_tls.is_some() || dto.tls_verify_mode.is_some() || dto.tls_ca_certificate.is_some() {
        let use_tls = dto.use_tls.unwrap_or(d.use_tls) && d.device_type.is_routeros();
        let mode = dto.tls_verify_mode.as_deref().or(Some(d.tls_verify_mode.as_str()));
        let ca = dto.tls_ca_certificate.as_deref().or(d.tls_ca_certificate.as_deref());
        let (mode, ca) = if use_tls { tls_verify_input(mode, ca)? } else { (VERIFY_PINNED, None) };
        let mode_changed = d.use_tls != use_tls || d.tls_verify_mode != mode;
        d.use_tls = use_tls;
        d.tls_verify_mode = mode.into();
        d.tls_ca_certificate = ca;
        if mode_changed || !use_tls {
            clear_pin(&mut d);
        }
    }
    if dto.forget_pin {
        clear_pin(&mut d);
    }
    if d.use_tls
        && d.tls_verify_mode == VERIFY_PINNED
        && let Some(fp) = expected_fingerprint(dto.expected_fingerprint.as_deref())?
        && d.tls_fingerprint.as_deref() != Some(fp.as_str())
    {
        d.tls_fingerprint = Some(fp);
        d.tls_pinned_at = Some(Utc::now());
        d.tls_pinned_by = Some("user".into());
        d.tls_certificate = None;
        d.tls_presented_fingerprint = None;
        d.tls_presented_certificate = None;
    }
    if let Some(v) = dto.name {
        d.name = v.trim().to_string();
    }
    if let Some(v) = dto.host {
        // The pinned certificate is kept; a different one at the new address stops polling for review
        d.host = v.trim().to_string();
    }
    if let Some(v) = dto.port {
        d.port = v;
    }
    validate_basics(&d.name, &d.host, d.port)?;
    if let Some(v) = dto.username {
        d.username = v;
    }
    if let Some(v) = dto.password {
        d.encrypted_password = ctx.creds.protect(&v);
    } else if !stored_password_allowed(&saved, &d.host, d.port, &TlsSettings::for_device(&d)) && !ctx.creds.unprotect(&saved.encrypted_password).is_empty() {
        return Err(password_again());
    }
    d.lan_interface_list = trimmed(dto.lan_interface_list);
    d.wan_interface_list = trimmed(dto.wan_interface_list);
    if let Some(p) = dto.polling_interval_seconds.filter(|p| *p > 0) {
        d.polling_interval_seconds = p;
    }
    sqlx::query(
        r#"UPDATE "Devices" SET "Name"=$2,"Host"=$3,"Port"=$4,"Username"=$5,"EncryptedPassword"=$6,"LanInterfaceList"=$7,
           "WanInterfaceList"=$8,"PollingIntervalSeconds"=$9,"UseTls"=$10,"TlsVerifyMode"=$11,"TlsCaCertificate"=$12,
           "TlsFingerprint"=$13,"TlsPinnedAt"=$14,"TlsPresentedFingerprint"=$15,"TlsPinnedBy"=$16,"TlsCertificate"=$17,
           "TlsPresentedCertificate"=$18 WHERE "Id"=$1"#,
    )
    .bind(d.id)
    .bind(&d.name)
    .bind(&d.host)
    .bind(d.port)
    .bind(&d.username)
    .bind(&d.encrypted_password)
    .bind(&d.lan_interface_list)
    .bind(&d.wan_interface_list)
    .bind(d.polling_interval_seconds)
    .bind(d.use_tls)
    .bind(&d.tls_verify_mode)
    .bind(&d.tls_ca_certificate)
    .bind(&d.tls_fingerprint)
    .bind(d.tls_pinned_at)
    .bind(&d.tls_presented_fingerprint)
    .bind(&d.tls_pinned_by)
    .bind(&d.tls_certificate)
    .bind(&d.tls_presented_certificate)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Update", "Device", Some(d.id.to_string()), Some(format!("Updated device '{}'", d.name))).await?;
    if before != (d.host.clone(), d.port, d.username.clone(), d.encrypted_password.clone(), TlsSettings::for_device(&d)) {
        ctx.ext.disconnect_device(d.id);
    }
    ctx.ext.invalidate_poll_cache(Some(d.id));
    ok(DeviceDto::from(&d))
}

fn clear_pin(d: &mut Device) {
    d.tls_fingerprint = None;
    d.tls_pinned_at = None;
    d.tls_pinned_by = None;
    d.tls_certificate = None;
    d.tls_presented_fingerprint = None;
    d.tls_presented_certificate = None;
}

async fn refresh_config(State(ctx): State<AppCtx>, _v: Viewer) -> ApiResult<Response> {
    ctx.ext.invalidate_poll_cache(None);
    no_content()
}

async fn list_interface_lists(host: &str, port: i32, user: &str, password: &str, tls: &TlsSettings) -> anyhow::Result<Vec<String>> {
    let mut c = RouterOsClient::connect(host, port as u16, Duration::from_secs(5), tls).await?;
    c.login(user, password).await?;
    let rows = c.execute("/interface/list/print", &[]).await?;
    let mut names: Vec<String> =
        rows.into_iter().filter_map(|r| r.get("name").cloned()).filter(|n| !n.trim().is_empty()).collect();
    names.sort();
    Ok(names)
}

async fn interface_lists(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let pw = ctx.creds.unprotect(&d.encrypted_password);
    let tls = TlsSettings::for_device_pinned_only(&d).unwrap_or(TlsSettings::Off);
    if d.use_tls && tls == TlsSettings::Off {
        // Not pinned yet: never send the password to an unverified certificate
        return ok(Vec::<String>::new());
    }
    ok(list_interface_lists(&d.host, d.port, &d.username, &pw, &tls).await.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeDto {
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: i32,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    use_tls: bool,
    tls_verify_mode: Option<String>,
    tls_ca_certificate: Option<String>,
}

async fn probe_interface_lists(_a: Admin, Body(d): Body<ProbeDto>) -> ApiResult<Response> {
    validate_basics("x", &d.host, d.port)?;
    let (mode, ca) = tls_verify_input(d.tls_verify_mode.as_deref(), d.tls_ca_certificate.as_deref())?;
    let tls = TlsSettings::new(d.use_tls, mode, None, ca.as_deref());
    ok(list_interface_lists(&d.host, d.port, &d.username, &d.password, &tls).await.unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestConnectionDto {
    device_id: Option<Uuid>,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: i32,
    #[serde(default)]
    use_tls: bool,
    tls_verify_mode: Option<String>,
    tls_ca_certificate: Option<String>,
    #[serde(default)]
    username: String,
    /// Optional with `deviceId`: the stored password is used then.
    password: Option<String>,
}

const TEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The UI's error code for a failed connection attempt.
pub fn connection_error_code(e: &anyhow::Error) -> &'static str {
    if e.downcast_ref::<CertificateChanged>().is_some() {
        return "cert_mismatch";
    }
    if let Some(h) = e.downcast_ref::<TlsHandshakeFailed>() {
        return match h.failure {
            TlsFailure::NoCertificate => "tls_no_certificate",
            TlsFailure::NotTls => "not_tls",
            TlsFailure::CaUntrusted => "ca_untrusted",
            TlsFailure::HostnameMismatch => "hostname_mismatch",
            TlsFailure::Expired => "cert_expired",
            TlsFailure::Other => "tls_handshake_failed",
        };
    }
    let msg = format!("{e:#}");
    if msg.contains("failed to lookup address") || msg.contains("Name or service not known") || msg.contains("nodename nor servname") {
        return "dns_failed";
    }
    if msg.contains("Connection refused") {
        return "connection_refused";
    }
    match DeviceErrorKind::classify(e) {
        DeviceErrorKind::Timeout => "timeout",
        DeviceErrorKind::AuthFailed => "auth_failed",
        DeviceErrorKind::PermissionDenied => "permission_denied",
        DeviceErrorKind::Unreachable => "connection_refused",
        _ => "other",
    }
}

async fn try_connect(host: &str, port: u16, tls: &TlsSettings, user: &str, password: &str) -> anyhow::Result<(RouterOsClient, Option<String>, Option<String>)> {
    let mut c = RouterOsClient::connect(host, port, TEST_TIMEOUT, tls).await?;
    tokio::time::timeout(TEST_TIMEOUT, c.login(user, password)).await.map_err(|_| anyhow::anyhow!("Login timed out"))??;
    let version = c.execute_single("/system/resource/print").await?.and_then(|r| r.get("version").cloned());
    let identity = c.execute_single("/system/identity/print").await.ok().flatten().and_then(|r| r.get("name").cloned());
    Ok((c, version, identity))
}

/// Connects with the given settings and reports what happened. Never stores anything.
async fn test_connection(State(ctx): State<AppCtx>, _a: Admin, Body(dto): Body<TestConnectionDto>) -> ApiResult<Response> {
    validate_basics("x", &dto.host, dto.port)?;
    let (mode, ca) = tls_verify_input(dto.tls_verify_mode.as_deref(), dto.tls_ca_certificate.as_deref())?;
    // Pin mode shows whatever the router presents, so the user can confirm it
    let mut tls = TlsSettings::new(dto.use_tls, mode, None, ca.as_deref());
    let password = match (dto.password.filter(|p| !p.is_empty()), dto.device_id) {
        (Some(p), _) => p,
        (None, Some(id)) => {
            let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
            // The stored password only goes to the certificate that is trusted already
            if let (TlsSettings::Pinned(None), pinned @ TlsSettings::Pinned(Some(_))) = (&tls, TlsSettings::for_device(&d)) {
                tls = pinned;
            }
            let password = ctx.creds.unprotect(&d.encrypted_password);
            if !password.is_empty() && !stored_password_allowed(&d, &dto.host, dto.port, &tls) {
                return Err(password_again());
            }
            password
        }
        (None, None) => String::new(),
    };
    let host = dto.host.trim();
    let port = dto.port as u16;
    let result = tokio::time::timeout(TEST_TIMEOUT * 2, try_connect(host, port, &tls, &dto.username, &password))
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("Connection to {host}:{port} timed out")));
    match result {
        Ok((c, version, identity)) => ok(json!({
            "ok": true,
            "tlsVersion": c.tls_version,
            "routerOsVersion": version,
            "identity": identity,
            "certificate": c.tls_certificate.as_deref().map(certificate_info),
        })),
        Err(e) => {
            let mut code = connection_error_code(&e);
            let certificate = match e.downcast_ref::<CertificateChanged>() {
                Some(c) => Some(certificate_info(&c.certificate)),
                None => e.downcast_ref::<TlsHandshakeFailed>().and_then(|h| h.certificate.as_deref()).map(certificate_info),
            };
            // Plain API against an api-ssl port: the router hangs up on the login. Check for TLS there.
            if !dto.use_tls && matches!(code, "connection_refused" | "other" | "timeout") && !format!("{e:#}").contains("refused") {
                let probe = RouterOsClient::connect(host, port, Duration::from_secs(5), &TlsSettings::Pinned(None)).await;
                if probe.is_ok_and(|c| c.tls_certificate.is_some()) {
                    code = "tls_on_plain";
                }
            }
            let message = e.to_string();
            let detail = e.downcast_ref::<TlsHandshakeFailed>().map(|h| h.reason.clone());
            ok(json!({
                "ok": false,
                "error": { "code": code, "message": crate::polling::service::truncate(&message, 300), "detail": detail },
                "certificate": certificate,
            }))
        }
    }
}

async fn tls_details(State(ctx): State<AppCtx>, _a: Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let pinned = d.tls_fingerprint.as_ref().map(|fp| {
        let mut v = match &d.tls_certificate {
            Some(der) => serde_json::to_value(certificate_info(der)).unwrap_or(Value::Null),
            None => json!({ "fingerprintSha256": fp }),
        };
        v["pinnedAt"] = json!(d.tls_pinned_at);
        v["pinnedBy"] = json!(d.tls_pinned_by);
        v
    });
    let presented = d.tls_presented_fingerprint.as_ref().map(|fp| {
        let mut v = match &d.tls_presented_certificate {
            Some(der) => serde_json::to_value(certificate_info(der)).unwrap_or(Value::Null),
            None => json!({ "fingerprintSha256": fp }),
        };
        v["firstSeenAt"] = json!(d.tls_presented_at);
        v
    });
    ok(json!({ "pinned": pinned, "presented": presented }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrustDto {
    #[serde(default)]
    fingerprint_sha256: String,
}

/// Trusts the certificate a pinned device presented instead of the pinned one and resumes polling.
async fn tls_trust(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(dto): Body<TrustDto>) -> ApiResult<Response> {
    let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    let wanted = normalize_fingerprint(&dto.fingerprint_sha256);
    if d.tls_presented_fingerprint.as_deref() != Some(wanted.as_str()) {
        return Err(ApiError::Conflict(json!({ "code": "fingerprint_changed", "presented": d.tls_presented_fingerprint })));
    }
    sqlx::query(
        r#"UPDATE "Devices" SET "TlsFingerprint"=$2,"TlsCertificate"="TlsPresentedCertificate","TlsPinnedAt"=$3,"TlsPinnedBy"='user',
           "TlsPresentedFingerprint"=NULL,"TlsPresentedCertificate"=NULL,"TlsPresentedAt"=NULL,"LastError"=NULL,"LastErrorKind"=NULL,"Status"='Pending'
           WHERE "Id"=$1"#,
    )
    .bind(id)
    .bind(&wanted)
    .bind(Utc::now())
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "TrustCertificate", "Device", Some(id.to_string()), Some(format!("Trusted the new TLS certificate {wanted} of '{}'", d.name))).await?;
    ctx.ext.disconnect_device(id);
    no_content()
}

async fn reset_clients(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(d) = load_device(&ctx, id).await? else { return Err(ApiError::NotFound) };
    sqlx::query(r#"DELETE FROM "ArpEntries" WHERE "DeviceId" = $1"#).bind(id).execute(&ctx.db).await?;
    // A running sync writes back the state it loaded
    let _no_sync = ctx.ext.polling.client_sync.lock().await;
    sqlx::query(r#"UPDATE "Clients" SET "IsConnected" = false, "TxRate" = 0, "RxRate" = 0 WHERE "Source" IN ('Mikrotik','Multiple')"#)
        .execute(&ctx.db)
        .await?;
    audit(&ctx, &user, "ResetClients", "Device", Some(id.to_string()), Some(format!("Reset the clients of '{}'", d.name))).await?;
    no_content()
}

async fn delete(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let Some(name) = sqlx::query_scalar::<_, String>(r#"DELETE FROM "Devices" WHERE "Id" = $1 RETURNING "Name""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Delete", "Device", Some(id.to_string()), Some(format!("Deleted device '{name}'"))).await?;
    no_content()
}
