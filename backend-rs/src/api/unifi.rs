//! /api/v1/unifi

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::api::{Body, audit};
use crate::auth::Admin;
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{Ts, UnifiConfig};
use crate::polling::routeros_tls::normalize_fingerprint;
use crate::services::unifi_api::{UnifiCertificateChanged, UnifiConn, UnifiTls, error_status, test_connection, untrusted_certificate};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/unifi/config", get(get_config).post(create).put(update).delete(delete))
        .route("/api/v1/unifi/sites", get(sites).post(sites_with))
        .route("/api/v1/unifi/sync", post(sync))
        .route("/api/v1/unifi/devices", get(devices))
        .route("/api/v1/unifi/clients", get(clients))
        .route("/api/v1/unifi/networks", get(networks))
        .route("/api/v1/unifi/wifi/broadcasts", get(broadcasts))
}

pub(super) async fn load(ctx: &AppCtx) -> anyhow::Result<Option<UnifiConfig>> {
    Ok(sqlx::query_as::<_, UnifiConfig>(r#"SELECT * FROM "UnifiConfigs" LIMIT 1"#).fetch_optional(&ctx.db).await?)
}

fn dto(c: &UnifiConfig) -> serde_json::Value {
    json!({
        "id": c.id, "apiHost": c.api_host, "siteName": c.site_name, "enabled": c.enabled, "pollingIntervalSeconds": c.polling_interval_seconds,
        "connectionStatus": c.connection_status, "trustSelfSignedCert": c.trust_self_signed_cert, "tlsFingerprint": c.tls_fingerprint,
        "createdAt": c.created_at, "lastPolledAt": c.last_polled_at,
    })
}

fn err(m: String) -> ApiError {
    ApiError::bad_request_json(json!({ "error": m }))
}

async fn get_config(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    match load(&ctx).await? {
        Some(c) => ok(dto(&c)),
        None => no_content(),
    }
}

/// A connection to a console, except the demo data's: there is none behind it, and the name could belong to
/// a real one.
fn connect(ctx: &AppCtx, host: &str, key: &str, tls: &UnifiTls) -> ApiResult<UnifiConn> {
    if ctx.config.seed_demo_data && host.eq_ignore_ascii_case(crate::services::demo_seed::DEMO_UNIFI_HOST) {
        return Err(ApiError::Conflict(json!({ "error": "This UniFi console is demo data, so MikroNet doesn't contact it." })));
    }
    Ok(ctx.ext.unifi.connect(host, key, tls)?)
}

pub(super) fn spawn_test(ctx: &AppCtx, c: &UnifiConfig, key: String) {
    let (ctx, id, host, tls) = (ctx.clone(), c.id, c.api_host.clone(), UnifiTls::for_config(c));
    tokio::spawn(async move {
        let status = match connect(&ctx, &host, &key, &tls) {
            Ok(conn) => test_connection(&ctx.db, id, &conn).await,
            Err(e) => {
                tracing::warn!("UniFi connection test failed for {host}: {e:?}");
                "Error"
            }
        };
        let _ = sqlx::query(r#"UPDATE "UnifiConfigs" SET "ConnectionStatus" = $2 WHERE "Id" = $1"#).bind(id).bind(status).execute(&ctx.db).await;
    });
}

/// The console's base URL: HTTPS only, since the API key goes with every request.
pub(super) fn console_url(host: &str) -> ApiResult<String> {
    let h = host.trim().trim_end_matches('/');
    let https = h.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"));
    if !https || reqwest::Url::parse(h).ok().and_then(|u| u.host_str().map(str::to_string)).is_none() {
        return Err(ApiError::bad_request_json(json!({
            "field": "apiHost",
            "error": "Enter the console's https:// address, such as https://192.168.1.1.",
        })));
    }
    Ok(h.to_string())
}

/// A pinned fingerprint from the client: SHA-256 as hex, with or without separators.
pub(super) fn parse_fingerprint(fp: &str) -> ApiResult<Option<String>> {
    let n = normalize_fingerprint(fp);
    match n.len() {
        0 if fp.trim().is_empty() => Ok(None),
        64 => Ok(Some(n)),
        _ => Err(ApiError::bad_request_json(json!({ "field": "tlsFingerprint", "error": "The certificate fingerprint must be a SHA-256 hash (64 hex digits)." }))),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateDto {
    #[serde(default)]
    api_host: String,
    #[serde(default)]
    api_key: String,
    site_name: Option<String>,
    polling_interval_seconds: Option<i32>,
    #[serde(default)]
    trust_self_signed_cert: bool,
    /// The certificate seen while fetching the sites; pinned on the first connection when absent.
    #[serde(default)]
    tls_fingerprint: Option<String>,
}

async fn create(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<CreateDto>) -> ApiResult<Response> {
    if load(&ctx).await?.is_some() {
        return Err(ApiError::Conflict(json!({ "error": "UniFi config already exists. Use PUT to update." })));
    }
    let c = UnifiConfig {
        id: Uuid::new_v4(),
        api_host: console_url(&d.api_host)?,
        encrypted_api_key: ctx.creds.protect(&d.api_key),
        site_name: d.site_name,
        enabled: true,
        trust_self_signed_cert: d.trust_self_signed_cert,
        tls_fingerprint: match (d.trust_self_signed_cert, d.tls_fingerprint.as_deref()) {
            (true, Some(fp)) => parse_fingerprint(fp)?,
            _ => None,
        },
        polling_interval_seconds: d.polling_interval_seconds.unwrap_or(60),
        connection_status: "Pending".into(),
        created_at: Utc::now(),
        last_polled_at: None,
    };
    sqlx::query(
        r#"INSERT INTO "UnifiConfigs" ("Id","ApiHost","EncryptedApiKey","SiteName","Enabled","TrustSelfSignedCert","TlsFingerprint","PollingIntervalSeconds","ConnectionStatus","CreatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
    )
    .bind(c.id)
    .bind(&c.api_host)
    .bind(&c.encrypted_api_key)
    .bind(&c.site_name)
    .bind(c.enabled)
    .bind(c.trust_self_signed_cert)
    .bind(&c.tls_fingerprint)
    .bind(c.polling_interval_seconds)
    .bind(&c.connection_status)
    .bind(c.created_at)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Create", "UnifiConfig", Some(c.id.to_string()), Some(format!("Created UniFi config for {}", c.api_host))).await?;
    spawn_test(&ctx, &c, d.api_key);
    created(dto(&c))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateDto {
    api_host: Option<String>,
    api_key: Option<String>,
    site_name: Option<String>,
    enabled: Option<bool>,
    polling_interval_seconds: Option<i32>,
    trust_self_signed_cert: Option<bool>,
    /// Pin this certificate (seen while fetching the sites)
    tls_fingerprint: Option<String>,
    /// Forget the pinned certificate; needs the new one in `tlsFingerprint`
    #[serde(default)]
    forget_pin: bool,
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<UpdateDto>) -> ApiResult<Response> {
    let Some(mut c) = load(&ctx).await? else { return Err(ApiError::NotFound) };
    let new_key = d.api_key.filter(|k| !k.is_empty());
    let key_was_protected = c.tls_fingerprint.is_some() || !c.trust_self_signed_cert;
    let mut host_changed = false;
    if let Some(h) = d.api_host {
        let h = console_url(&h)?;
        // Another console has another certificate
        if !h.eq_ignore_ascii_case(&c.api_host) {
            c.tls_fingerprint = None;
            host_changed = true;
        }
        c.api_host = h;
    }
    if let Some(s) = d.site_name {
        c.site_name = Some(s);
    }
    if let Some(e) = d.enabled {
        c.enabled = e;
    }
    if let Some(p) = d.polling_interval_seconds {
        c.polling_interval_seconds = p;
    }
    if let Some(t) = d.trust_self_signed_cert {
        c.trust_self_signed_cert = t;
    }
    if d.forget_pin {
        c.tls_fingerprint = None;
    }
    if let Some(fp) = d.tls_fingerprint.as_deref() {
        c.tls_fingerprint = parse_fingerprint(fp)?;
    }
    if !c.trust_self_signed_cert {
        c.tls_fingerprint = None;
    }
    // The saved key was entered for the saved console: no certificate makes another address the same one
    if host_changed && new_key.is_none() {
        return Err(ApiError::bad_request_json(json!({
            "field": "apiKey",
            "error": "Enter the API key again. The saved one is only sent to the console it was saved for.",
        })));
    }
    // The saved key is never sent under trust on first use: whoever answers first would get it
    if c.trust_self_signed_cert && c.tls_fingerprint.is_none() && (d.forget_pin || new_key.is_none() && key_was_protected) {
        return Err(ApiError::bad_request_json(json!({
            "field": "tlsFingerprint",
            "error": "Fetch the sites to check the console's certificate, then save.",
        })));
    }
    let mut key = ctx.creds.unprotect(&c.encrypted_api_key);
    if let Some(k) = new_key {
        c.encrypted_api_key = ctx.creds.protect(&k);
        key = k;
    }
    c.connection_status = "Pending".into();
    sqlx::query(
        r#"UPDATE "UnifiConfigs" SET "ApiHost"=$2,"EncryptedApiKey"=$3,"SiteName"=$4,"Enabled"=$5,"TrustSelfSignedCert"=$6,"PollingIntervalSeconds"=$7,"ConnectionStatus"=$8,"TlsFingerprint"=$9 WHERE "Id"=$1"#,
    )
    .bind(c.id)
    .bind(&c.api_host)
    .bind(&c.encrypted_api_key)
    .bind(&c.site_name)
    .bind(c.enabled)
    .bind(c.trust_self_signed_cert)
    .bind(c.polling_interval_seconds)
    .bind(&c.connection_status)
    .bind(&c.tls_fingerprint)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Update", "UnifiConfig", Some(c.id.to_string()), Some("Updated UniFi config".into())).await?;
    spawn_test(&ctx, &c, key);
    ok(dto(&c))
}

async fn delete(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return Err(ApiError::NotFound) };
    sqlx::query(r#"DELETE FROM "UnifiConfigs" WHERE "Id" = $1"#).bind(c.id).execute(&ctx.db).await?;
    audit(&ctx, &user, "Delete", "UnifiConfig", Some(c.id.to_string()), Some(format!("Deleted UniFi config for {}", c.api_host))).await?;
    no_content()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SitesDto {
    #[serde(default)]
    api_host: String,
    /// Empty: the saved key, when `api_host` is the saved console
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    trust_self_signed_cert: bool,
    /// The certificate to expect; without one, any certificate is accepted and reported back
    #[serde(default)]
    tls_fingerprint: Option<String>,
}

/// The sites of the saved controller.
async fn sites(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return Err(err("No UniFi config. POST apiHost and apiKey instead.".into())) };
    list_sites(connect(&ctx, &c.api_host, &ctx.creds.unprotect(&c.encrypted_api_key), &UnifiTls::for_config(&c))?).await
}

/// The sites of a controller with settings that are not saved yet. A POST, so that the key stays out of
/// access logs. The saved key is only sent to the saved console's address.
async fn sites_with(State(ctx): State<AppCtx>, _a: Admin, Body(d): Body<SitesDto>) -> ApiResult<Response> {
    if d.api_host.trim().is_empty() {
        return Err(err("apiHost is required".into()));
    }
    let host = console_url(&d.api_host)?;
    let host = host.as_str();
    let saved_key = d.api_key.is_empty();
    let key = match (saved_key, load(&ctx).await?) {
        (false, _) => d.api_key,
        (true, Some(c)) if c.api_host.eq_ignore_ascii_case(host) => ctx.creds.unprotect(&c.encrypted_api_key),
        (true, _) => return Err(err("apiKey is required".into())),
    };
    let fp = match d.tls_fingerprint.as_deref() {
        Some(fp) => parse_fingerprint(fp)?,
        None => None,
    };
    let conn = connect(&ctx, host, &key, &UnifiTls::new(d.trust_self_signed_cert, fp.as_deref()))?;
    // The saved key is only sent under a pin: without one, report the certificate for the admin to check
    if saved_key && conn.pins_on_first_use() {
        return match conn.probe_certificate().await {
            Ok(fp) => ok(json!({ "sites": [], "certificateFingerprint": fp, "certificateUnconfirmed": true })),
            Err(e) => Err(err(format!("Couldn't reach the console: {e:#}"))),
        };
    }
    list_sites(conn).await
}

/// The sites, and in pinned mode the fingerprint of the certificate the console presented.
async fn list_sites(conn: UnifiConn) -> ApiResult<Response> {
    match conn.sites().await {
        Ok(s) => ok(json!({
            "sites": s.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
            "certificateFingerprint": conn.presented_fingerprint(),
            "certificateUnconfirmed": false,
        })),
        Err(e) if e.downcast_ref::<UnifiCertificateChanged>().is_some() => Err(err(format!("{e}"))),
        Err(e) if untrusted_certificate(&e) => Err(err(
            "The console's certificate isn't trusted. If it uses a self-signed certificate, choose to pin it.".into(),
        )),
        Err(e) => Err(err(format!("Failed to fetch sites: {e:#}"))),
    }
}

fn freq(f: f64) -> String {
    let s = format!("{f:.1}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

async fn sync(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return Err(ApiError::NotFoundWith(json!({ "error": "No UniFi config." }))) };
    let Some(site) = c.site_name.clone() else { return Err(err("Site not configured.".into())) };
    let key = ctx.creds.unprotect(&c.encrypted_api_key);
    let api = connect(&ctx, &c.api_host, &key, &UnifiTls::for_config(&c))?;
    let r = tokio::try_join!(api.devices(&site), api.clients(&site), api.networks(&site), api.wifi_broadcasts(&site));
    let (devs, cls, nets, bcs) = match r {
        Ok(v) => {
            crate::services::unifi_api::pin_first_certificate(&ctx.db, c.id, &api).await?;
            v
        }
        Err(e) => {
            sqlx::query(r#"UPDATE "UnifiConfigs" SET "ConnectionStatus" = $2 WHERE "Id" = $1"#).bind(c.id).bind(error_status(&e)).execute(&ctx.db).await?;
            return Err(err(format!("Sync failed: {e}")));
        }
    };
    let now = Utc::now();
    let mut tx = ctx.db.begin().await?;
    for t in ["UnifiDevices", "UnifiClients", "UnifiNetworks", "UnifiWifiBroadcasts"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(r#"DELETE FROM "{t}" WHERE "UnifiConfigId" = $1"#))).bind(c.id).execute(&mut *tx).await?;
    }
    for d in &devs {
        let dtype = d.features.as_ref().filter(|f| !f.is_empty()).map(|f| {
            if f.iter().any(|x| x == "accessPoint") {
                "AP".into()
            } else if f.iter().any(|x| x == "switching") {
                "Switch".into()
            } else if f.iter().any(|x| x == "gateway") {
                "Gateway".into()
            } else {
                f[0].clone()
            }
        });
        sqlx::query(
            r#"INSERT INTO "UnifiDevices" ("UnifiConfigId","Name","Mac","Model","FirmwareVersion","Status","Ip","DeviceType","LastSeenAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
               ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
        )
        .bind(c.id)
        .bind(&d.name)
        .bind(d.mac_address.clone().unwrap_or_default())
        .bind(&d.model)
        .bind(&d.firmware_version)
        .bind(d.state.clone().unwrap_or_else(|| "Unknown".into()))
        .bind(&d.ip_address)
        .bind(dtype)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    for cl in &cls {
        sqlx::query(
            r#"INSERT INTO "UnifiClients" ("UnifiConfigId","Hostname","Ip","Mac","IsWired","LastSeenAt") VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
        )
        .bind(c.id)
        .bind(&cl.name)
        .bind(&cl.ip_address)
        .bind(cl.id.clone().unwrap_or_default())
        .bind(cl.type_.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("WIRED")))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    for n in &nets {
        sqlx::query(
            r#"INSERT INTO "UnifiNetworks" ("UnifiConfigId","Name","VlanId","Purpose","DhcpEnabled","LastUpdatedAt") VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT ("UnifiConfigId","Name") DO NOTHING"#,
        )
        .bind(c.id)
        .bind(n.name.clone().unwrap_or_default())
        .bind(n.vlan_id)
        .bind(&n.management)
        .bind(n.enabled.unwrap_or(false))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    for b in &bcs {
        sqlx::query(
            r#"INSERT INTO "UnifiWifiBroadcasts" ("UnifiConfigId","BroadcastId","Name","Enabled","HideName","SecurityType","WifiType","BroadcastingFrequencies",
                 "ClientIsolationEnabled","BroadcastingDeviceFilterType","LastUpdatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)"#,
        )
        .bind(c.id)
        .bind(b.id.clone().unwrap_or_default())
        .bind(b.name.clone().unwrap_or_default())
        .bind(b.enabled.unwrap_or(false))
        .bind(b.hide_name.unwrap_or(false))
        .bind(b.security_configuration.as_ref().and_then(|s| s.type_.clone()))
        .bind(&b.type_)
        .bind(b.broadcasting_frequencies_ghz.as_ref().map(|f| f.iter().map(|x| freq(*x)).collect::<Vec<_>>().join(",")))
        .bind(b.client_isolation_enabled.unwrap_or(false))
        .bind(b.broadcasting_device_filter.as_ref().and_then(|s| s.type_.clone()))
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(r#"UPDATE "UnifiConfigs" SET "LastPolledAt" = $2, "ConnectionStatus" = 'Connected' WHERE "Id" = $1"#)
        .bind(c.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    ok(json!({ "devices": devs.len(), "clients": cls.len(), "networks": nets.len(), "wifiBroadcasts": bcs.len() }))
}

async fn devices(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return ok(Vec::<()>::new()) };
    let rows = sqlx::query_as::<_, crate::models::UnifiDevice>(r#"SELECT * FROM "UnifiDevices" WHERE "UnifiConfigId" = $1 ORDER BY "Name""#)
        .bind(c.id)
        .fetch_all(&ctx.db)
        .await?;
    ok(rows
        .into_iter()
        .map(|d| {
            json!({ "id": d.id.to_string(), "name": d.name, "macAddress": d.mac, "model": d.model, "firmwareVersion": d.firmware_version,
                    "state": d.status, "ipAddress": d.ip, "uptimeSeconds": d.uptime_seconds, "deviceType": d.device_type, "lastSeenAt": d.last_seen_at })
        })
        .collect::<Vec<_>>())
}

async fn clients(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return ok(Vec::<()>::new()) };
    let rows: Vec<(i64, Option<String>, Option<String>, String, bool, Ts)> = sqlx::query_as(
        r#"SELECT "Id","Hostname","Ip","Mac","IsWired","LastSeenAt" FROM "UnifiClients" WHERE "UnifiConfigId" = $1 ORDER BY "Hostname""#,
    )
    .bind(c.id)
    .fetch_all(&ctx.db)
    .await?;
    ok(rows
        .into_iter()
        .map(|(id, h, ip, mac, w, l)| {
            json!({ "id": id.to_string(), "name": h, "ipAddress": ip, "macAddress": mac, "type": if w { "WIRED" } else { "WIRELESS" },
                    "connectedAt": null, "lastSeenAt": l })
        })
        .collect::<Vec<_>>())
}

async fn networks(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return ok(Vec::<()>::new()) };
    let rows = sqlx::query_as::<_, crate::models::UnifiNetwork>(r#"SELECT * FROM "UnifiNetworks" WHERE "UnifiConfigId" = $1 ORDER BY "Name""#)
        .bind(c.id)
        .fetch_all(&ctx.db)
        .await?;
    ok(rows
        .into_iter()
        .map(|n| {
            json!({ "id": n.id.to_string(), "name": n.name, "management": n.purpose, "vlanId": n.vlan_id, "enabled": n.dhcp_enabled,
                    "isDefault": false, "lastUpdatedAt": n.last_updated_at })
        })
        .collect::<Vec<_>>())
}

async fn broadcasts(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let Some(c) = load(&ctx).await? else { return ok(Vec::<()>::new()) };
    let rows = sqlx::query_as::<_, crate::models::UnifiWifiBroadcast>(r#"SELECT * FROM "UnifiWifiBroadcasts" WHERE "UnifiConfigId" = $1 ORDER BY "Name""#)
        .bind(c.id)
        .fetch_all(&ctx.db)
        .await?;
    ok(rows
        .into_iter()
        .map(|b| {
            json!({ "id": b.id.to_string(), "name": b.name, "enabled": b.enabled, "hideName": b.hide_name, "securityType": b.security_type,
                    "wifiType": b.wifi_type, "broadcastingFrequencies": b.broadcasting_frequencies, "clientIsolationEnabled": b.client_isolation_enabled,
                    "broadcastingDeviceFilterType": b.broadcasting_device_filter_type, "lastUpdatedAt": b.last_updated_at })
        })
        .collect::<Vec<_>>())
}
