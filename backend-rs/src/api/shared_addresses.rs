//! /api/v1/shared-addresses: addresses that move between hosts on purpose (load balancers, failover, clusters).

use std::net::{IpAddr, Ipv4Addr};

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, put};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::api::{Body, audit};
use crate::auth::{Admin, Principal};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::ids::models::ip_to_u128;
use crate::services::client_directory::ClientDirectorySnapshot;
use crate::services::net::address_range;
use crate::services::shared_addresses::{self, SharedAddress};
use crate::state::AppCtx;

/// Hosts listed per entry; a pool can have hundreds of addresses in use.
const HOLDERS_LISTED: usize = 100;
pub(super) const MAX_ENTRIES: i64 = 100;
pub(super) const MAX_ADDRESSES: usize = 100;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/shared-addresses", get(list).post(create))
        .route("/api/v1/shared-addresses/{id}", put(update).delete(delete))
}

fn dto(ctx: &AppCtx, clients: &ClientDirectorySnapshot, s: &SharedAddress) -> Value {
    let holders = ctx.ext.shared_addresses.holders_of(s, Utc::now());
    let listed: Vec<Value> = holders
        .iter()
        .take(HOLDERS_LISTED)
        .map(|h| {
            let client = clients.find_mac(Some(&h.mac));
            json!({ "ip": h.ip, "mac": h.mac, "clientId": client.as_ref().map(|c| c.id), "clientName": client.map(|c| c.name.clone()), "lastSeenAt": h.last_seen_at, "isCurrent": h.is_current })
        })
        .collect();
    let mut v = json!(s);
    v["holders"] = json!(listed);
    v["holderCount"] = json!(holders.len());
    v
}

async fn list(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let clients = ctx.clients.get().await;
    ok(shared_addresses::load(&ctx.db).await?.iter().map(|s| dto(&ctx, &clients, s)).collect::<Vec<_>>())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDto {
    #[serde(default)]
    name: String,
    #[serde(default)]
    addresses: Vec<String>,
}

fn field_error(field: &str, message: String) -> ApiError {
    ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message }))
}

/// Everything listed is no longer watched for conflicts and spoofing, so a slip such as 10.0.0.0/8 must not get through.
fn is_too_large((first, last): &(IpAddr, IpAddr)) -> bool {
    let bits = if first.is_ipv4() { 16 } else { 64 };
    ip_to_u128(last) - ip_to_u128(first) >= 1 << bits
}

/// IPv6 that covers IPv4 addresses (::ffff:10.0.0.0/104), which count as those and would get around the limit.
fn has_mapped_ipv4((first, last): &(IpAddr, IpAddr)) -> bool {
    first.is_ipv6() && ip_to_u128(first) <= ip_to_u128(&Ipv4Addr::BROADCAST.into()) && ip_to_u128(last) >= ip_to_u128(&Ipv4Addr::UNSPECIFIED.into())
}

/// The one way to write an address, network or range.
fn canonical(spec: &str, (first, last): (IpAddr, IpAddr)) -> String {
    match spec.split_once('/') {
        _ if first == last => first.to_string(),
        Some((_, prefix)) => format!("{first}/{prefix}"),
        None => format!("{first}-{last}"),
    }
}

pub(super) fn checked(s: SharedAddress) -> Result<SharedAddress, ApiError> {
    let name = s.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err(field_error("name", "Enter a name of up to 100 characters.".into()));
    }
    let mut addresses: Vec<String> = vec![];
    for a in s.addresses.iter().map(|a| a.trim()).filter(|a| !a.is_empty()) {
        let shown: String = a.chars().take(100).collect();
        let Some(range) = address_range(a) else {
            return Err(field_error("addresses", format!("{shown} is not an address, a network like 10.0.0.192/27 or a range like 10.0.0.50-10.0.0.69.")));
        };
        if has_mapped_ipv4(&range) {
            return Err(field_error("addresses", format!("{shown} covers IPv4 addresses. Write those as IPv4, like 10.0.0.5.")));
        }
        if is_too_large(&range) {
            return Err(field_error("addresses", format!("{shown} is too large. Use networks of at most /16 for IPv4 and /64 for IPv6.")));
        }
        let a = canonical(a, range);
        if addresses.contains(&a) {
            continue;
        }
        if addresses.len() == MAX_ADDRESSES {
            return Err(field_error("addresses", format!("Enter at most {MAX_ADDRESSES} addresses, networks or ranges.")));
        }
        addresses.push(a);
    }
    if addresses.is_empty() {
        return Err(field_error("addresses", "Enter at least one address.".into()));
    }
    Ok(SharedAddress { id: s.id, name, addresses })
}

/// Puts a change that is already stored into effect and on record; neither waits for the other to succeed.
async fn changed(ctx: &AppCtx, user: &Principal, action: &str, s: &SharedAddress) -> anyhow::Result<()> {
    let audited = audit(ctx, user, action, "SharedAddress", Some(s.id.to_string()), Some(format!("\"{}\": {}", s.name, s.addresses.join(", ")))).await;
    ctx.ext.shared_addresses.reload(&ctx.db).await?;
    audited
}

async fn create(State(ctx): State<AppCtx>, Admin(user): Admin, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    let s = checked(SharedAddress { id: Uuid::new_v4(), name: d.name, addresses: d.addresses })?;
    let n = sqlx::query(r#"INSERT INTO "SharedAddresses" ("Id", "Name", "Addresses") SELECT $1, $2, $3 WHERE (SELECT count(*) FROM "SharedAddresses") < $4"#)
        .bind(s.id)
        .bind(&s.name)
        .bind(&s.addresses)
        .bind(MAX_ENTRIES)
        .execute(&ctx.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::problem(format!("There are already {MAX_ENTRIES} entries. Add the addresses to one of them.")));
    }
    changed(&ctx, &user, "Create", &s).await?;
    let clients = ctx.clients.get().await;
    created(dto(&ctx, &clients, &s))
}

async fn update(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(d): Body<SaveDto>) -> ApiResult<Response> {
    let s = checked(SharedAddress { id, name: d.name, addresses: d.addresses })?;
    let n = sqlx::query(r#"UPDATE "SharedAddresses" SET "Name" = $2, "Addresses" = $3 WHERE "Id" = $1"#)
        .bind(id)
        .bind(&s.name)
        .bind(&s.addresses)
        .execute(&ctx.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    changed(&ctx, &user, "Update", &s).await?;
    let clients = ctx.clients.get().await;
    ok(dto(&ctx, &clients, &s))
}

async fn delete(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let deleted = sqlx::query_as::<_, SharedAddress>(r#"DELETE FROM "SharedAddresses" WHERE "Id" = $1 RETURNING "Id", "Name", "Addresses""#).bind(id).fetch_optional(&ctx.db).await?;
    let Some(s) = deleted else { return Err(ApiError::NotFound) };
    changed(&ctx, &user, "Delete", &s).await?;
    no_content()
}
