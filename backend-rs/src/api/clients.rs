//! /api/v1/clients

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, ok};
use crate::models::{Client, ClientSession, Ts};
use crate::services::client_directory::is_placeholder_mac;
use crate::services::device_types;
use crate::state::AppCtx;

pub const AVAILABLE_ICONS: &[&str] = &[
    "laptop", "desktop", "phone", "tablet", "tv", "speaker", "camera", "printer", "console", "server", "router", "switch", "ap", "iot",
    "thermostat", "doorbell", "light", "plug", "watch", "headphones", "nas", "vacuum", "unknown",
];

/// Longest person name on the "Who's home" view.
const MAX_PERSON_LEN: usize = 100;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/clients", get(get_all).delete(reset_all))
        .route("/api/v1/clients/icons", get(icons))
        .route("/api/v1/clients/{id}", get(get_by_id).put(update))
        .route("/api/v1/clients/{id}/sessions", get(sessions))
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ClientDto {
    pub id: i64,
    pub mac_address: String,
    pub ip_address: Option<String>,
    pub ipv6_address: Option<String>,
    pub hostname: Option<String>,
    pub display_name: Option<String>,
    /// The type shown: the one an admin picked, else the rules' guess, else "unknown"
    pub icon: String,
    /// "manual" (an admin picked it), "auto" (data/device-types.json) or "none"
    pub icon_source: &'static str,
    pub mac_vendor: Option<String>,
    pub dhcp_vendor_class: Option<String>,
    pub is_randomized_mac: bool,
    pub source: String,
    pub interface: Option<String>,
    pub is_wired: Option<bool>,
    pub wifi_technology: Option<String>,
    pub wifi_channel: Option<i32>,
    pub link_speed_mbps: Option<i32>,
    pub rssi: Option<i32>,
    pub signal: Option<i32>,
    pub is_connected: bool,
    pub tx_rate: i64,
    pub rx_rate: i64,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
    pub uptime_seconds: Option<i64>,
    pub first_seen_at: Ts,
    pub last_seen_at: Ts,
    pub track_presence: bool,
    pub person: Option<String>,
}

pub fn is_randomized_mac(mac: &str) -> bool {
    crate::services::net::is_randomized_mac(mac) && !is_placeholder_mac(mac)
}

/// The type to show for a client and where it comes from.
pub fn effective_icon(c: &Client) -> (String, device_types::Source) {
    device_types::effective(
        &c.icon,
        device_types::Hints {
            hostname: c.hostname.as_deref(),
            vendor: c.mac_vendor.as_deref(),
            dhcp_vendor_class: c.dhcp_vendor_class.as_deref(),
            mac: Some(&c.mac_address),
            randomized_mac: is_randomized_mac(&c.mac_address),
        },
    )
}

pub fn to_dto(c: Client) -> ClientDto {
    let (icon, source) = effective_icon(&c);
    ClientDto {
        is_randomized_mac: is_randomized_mac(&c.mac_address),
        icon,
        icon_source: source.as_str(),
        track_presence: c.track_presence,
        person: c.person,
        id: c.id,
        mac_address: c.mac_address,
        ip_address: c.ip_address,
        ipv6_address: c.ipv6_address,
        hostname: c.hostname,
        display_name: c.display_name,
        mac_vendor: c.mac_vendor,
        dhcp_vendor_class: c.dhcp_vendor_class,
        source: c.source,
        interface: c.interface,
        is_wired: c.is_wired,
        wifi_technology: c.wifi_technology,
        wifi_channel: c.wifi_channel,
        link_speed_mbps: c.link_speed_mbps,
        rssi: c.rssi,
        signal: c.signal,
        is_connected: c.is_connected,
        tx_rate: c.tx_rate,
        rx_rate: c.rx_rate,
        tx_bytes: c.tx_bytes,
        rx_bytes: c.rx_bytes,
        uptime_seconds: c.uptime_seconds,
        first_seen_at: c.first_seen_at,
        last_seen_at: c.last_seen_at,
    }
}

#[derive(Deserialize)]
struct ListQuery {
    search: Option<String>,
    source: Option<String>,
}

async fn get_all(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<ListQuery>) -> ApiResult<Response> {
    let source = q.source.filter(|s| !s.trim().is_empty());
    let term = q.search.filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_lowercase());
    let rows = sqlx::query_as::<_, Client>(
        r#"SELECT * FROM "Clients" c
           WHERE ($1::text IS NULL OR c."Source" = $1)
             AND ($2::text IS NULL OR
                  strpos(lower(c."IpAddress"), $2) > 0 OR strpos(lower(c."Ipv6Address"), $2) > 0 OR
                  strpos(lower(c."MacAddress"), $2) > 0 OR strpos(lower(c."Hostname"), $2) > 0 OR
                  strpos(lower(c."DisplayName"), $2) > 0 OR strpos(lower(c."MacVendor"), $2) > 0 OR
                  strpos(lower(c."DhcpVendorClass"), $2) > 0)
           ORDER BY c."LastSeenAt" DESC"#,
    )
    .bind(source)
    .bind(term)
    .fetch_all(&ctx.db)
    .await?;
    ok(rows.into_iter().map(to_dto).collect::<Vec<_>>())
}

async fn load(ctx: &AppCtx, id: i64) -> anyhow::Result<Option<Client>> {
    Ok(sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" WHERE "Id" = $1"#).bind(id).fetch_optional(&ctx.db).await?)
}

async fn get_by_id(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>) -> ApiResult<Response> {
    match load(&ctx, id).await? {
        Some(c) => ok(to_dto(c)),
        None => Err(ApiError::NotFound),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientUpdateDto {
    display_name: Option<String>,
    /// A type from AVAILABLE_ICONS; "unknown" returns to the automatic guess
    icon: Option<String>,
    track_presence: Option<bool>,
    /// Empty clears it
    person: Option<String>,
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<i64>, Body(d): Body<ClientUpdateDto>) -> ApiResult<Response> {
    let Some(mut c) = load(&ctx, id).await? else { return Err(ApiError::NotFound) };
    // Absent leaves the name alone; an empty name clears it, so the hostname shows again
    if let Some(n) = d.display_name {
        let n = n.trim();
        c.display_name = (!n.is_empty()).then(|| n.to_string());
    }
    if let Some(i) = d.icon {
        if !AVAILABLE_ICONS.contains(&i.as_str()) {
            return Err(ApiError::bad_request_json(
                json!({ "error": format!("Invalid icon. Must be one of: {}", AVAILABLE_ICONS.join(", ")) }),
            ));
        }
        c.icon = i;
    }
    let presence_before = (c.track_presence, c.person.clone());
    if let Some(t) = d.track_presence {
        c.track_presence = t;
    }
    if let Some(p) = d.person {
        let p = p.trim();
        if p.chars().count() > MAX_PERSON_LEN {
            return Err(ApiError::bad_request_json(json!({ "error": format!("Use up to {MAX_PERSON_LEN} characters for the person.") })));
        }
        if p.chars().any(char::is_control) {
            return Err(ApiError::bad_request_json(json!({ "error": "Use letters, digits, spaces and punctuation for the person." })));
        }
        c.person = (!p.is_empty()).then(|| p.to_string());
    }
    // Off means off: the person goes too
    if !c.track_presence {
        c.person = None;
    }
    sqlx::query(r#"UPDATE "Clients" SET "DisplayName" = $2, "Icon" = $3, "TrackPresence" = $4, "Person" = $5 WHERE "Id" = $1"#)
        .bind(id)
        .bind(&c.display_name)
        .bind(&c.icon)
        .bind(c.track_presence)
        .bind(&c.person)
        .execute(&ctx.db)
        .await?;
    ctx.clients.invalidate();
    // Tracking a person's presence is sensitive: who turned it on or off is audited
    if presence_before != (c.track_presence, c.person.clone()) {
        // The person's name stays out of the audit log
        let detail = match (presence_before.0, c.track_presence) {
            (false, true) => "Presence tracking on",
            (true, false) => "Presence tracking off",
            _ => "Presence person changed",
        };
        audit(&ctx, &user, "Update", "Client", Some(c.mac_address.clone()), Some(detail.into())).await?;
    }
    ok(to_dto(c))
}

async fn icons(_v: Viewer) -> ApiResult<Response> {
    ok(AVAILABLE_ICONS)
}

#[derive(Deserialize)]
struct LimitQ {
    limit: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientSessionDto {
    id: i64,
    client_id: i64,
    connected_at: Ts,
    disconnected_at: Option<Ts>,
    tx_bytes: i64,
    rx_bytes: i64,
    ip_address: Option<String>,
    interface: Option<String>,
    signal: Option<i32>,
    wifi_channel: Option<i32>,
    hostname: Option<String>,
}

async fn sessions(State(ctx): State<AppCtx>, _v: Viewer, Path(id): Path<i64>, Q(q): Q<LimitQ>) -> ApiResult<Response> {
    if load(&ctx, id).await?.is_none() {
        return Err(ApiError::NotFound);
    }
    let rows = sqlx::query_as::<_, ClientSession>(r#"SELECT * FROM "ClientSessions" WHERE "ClientId" = $1 ORDER BY "ConnectedAt" DESC LIMIT $2"#)
        .bind(id)
        .bind(q.limit.unwrap_or(50).clamp(1, 200))
        .fetch_all(&ctx.db)
        .await?;
    ok(rows
        .into_iter()
        .map(|s| ClientSessionDto {
            id: s.id,
            client_id: s.client_id,
            connected_at: s.connected_at,
            disconnected_at: s.disconnected_at,
            tx_bytes: s.tx_bytes,
            rx_bytes: s.rx_bytes,
            ip_address: s.ip_address,
            interface: s.interface,
            signal: s.signal,
            wifi_channel: s.wifi_channel,
            hostname: s.hostname,
        })
        .collect::<Vec<_>>())
}

async fn reset_all(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    // A running sync writes back the clients it loaded
    let _no_sync = ctx.ext.polling.client_sync.lock().await;
    let n = sqlx::query(r#"DELETE FROM "Clients""#).execute(&ctx.db).await?.rows_affected();
    ctx.clients.invalidate();
    audit(&ctx, &user, "Reset", "Client", None, Some(format!("Deleted all {n} clients"))).await?;
    ok(json!({ "deleted": n }))
}
