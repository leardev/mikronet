//! Local accounts: sign-in with a password or passkey, the signed-in user's own password and passkeys,
//! user management and API keys (/api/v1/auth/login…, /api/v1/auth/me…, /api/v1/users, /api/v1/api-keys).

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Uri};
use axum::response::Response;
use axum::routing::{delete, post, put};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::{Body, audit};
use crate::auth::{Admin, AnyUser, Principal, Viewer, is_cross_site};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::services::local_auth::{
    self, API_KEY_PREFIX, check_admin_remains, check_password, check_role, check_username, field_error, lock_users,
};
use crate::services::passkeys::{self, ALGORITHMS, Challenge};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/logout", post(logout))
        .route("/api/v1/auth/passkeys/options", post(passkey_sign_in_options))
        .route("/api/v1/auth/passkeys/login", post(passkey_sign_in))
        .route("/api/v1/auth/me/password", put(change_password))
        .route("/api/v1/auth/me/passkeys", axum::routing::get(my_passkeys).post(add_passkey))
        .route("/api/v1/auth/me/passkeys/options", post(passkey_register_options))
        .route("/api/v1/auth/me/passkeys/{id}", delete(delete_passkey))
        .route("/api/v1/users", axum::routing::get(list_users).post(create_user))
        .route("/api/v1/users/{id}", put(update_user).delete(delete_user))
        .route("/api/v1/api-keys", axum::routing::get(list_api_keys).post(create_api_key))
        .route("/api/v1/api-keys/{id}", delete(delete_api_key))
}

fn b64(v: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(v)
}

fn unb64(field: &str, v: &str) -> ApiResult<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(v.trim_end_matches('=')).map_err(|_| field_error(field, "This isn't valid base64url."))
}

pub(super) fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(d) if d.is_unique_violation())
}

/// The caller as the account that just signed in, for the audit log.
fn signed_in(caller: &Principal, username: &str) -> Principal {
    Principal { name: Some(username.to_string()), remote_ip: caller.remote_ip.clone(), ..Default::default() }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionDto {
    token: String,
    expires_at: DateTime<Utc>,
}

/* ───────────── Sign-in with a password ───────────── */

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginDto {
    username: String,
    password: String,
}

async fn login(State(ctx): State<AppCtx>, AnyUser(caller): AnyUser, Body(dto): Body<LoginDto>) -> ApiResult<Response> {
    let ip = caller.remote_ip.clone().unwrap_or_default();
    let throttle = &ctx.ext.sign_in_throttle;
    throttle.attempt(&ip, &dto.username)?;
    let row: Option<(Uuid, String, String, bool)> =
        sqlx::query_as(r#"SELECT "Id","Username","PasswordHash","Enabled" FROM "Users" WHERE lower("Username") = lower($1)"#)
            .bind(dto.username.trim())
            .fetch_optional(&ctx.db)
            .await?;
    let valid = local_auth::verify_password(local_auth::password_for_check(&dto.password), row.as_ref().map(|r| r.2.clone())).await;
    let Some((id, username, _, true)) = row.clone().filter(|_| valid) else {
        // Not the name tried: people type their password there by mistake
        let reason = match row {
            None => "unknown user name",
            Some((.., false)) if valid => "account disabled",
            Some(_) => "wrong password",
        };
        tracing::warn!("Failed sign-in from {ip}: {reason}");
        let message = "The user name or password is wrong.";
        return Err(ApiError::bad_request_json(json!({ "code": "sign_in_failed", "message": message, "error": message })));
    };
    throttle.succeeded(&ip, &dto.username);
    let (token, expires_at) = local_auth::create_session(&ctx.db, id).await?;
    audit(&ctx, &signed_in(&caller, &username), "SignIn", "User", Some(id.to_string()), Some("Signed in with a password".into())).await?;
    ok(SessionDto { token, expires_at })
}

async fn logout(State(ctx): State<AppCtx>, AnyUser(user): AnyUser) -> ApiResult<Response> {
    if let Some(id) = user.token_id {
        sqlx::query(r#"DELETE FROM "AuthTokens" WHERE "Id" = $1 AND "Kind" = 'session'"#).bind(id).execute(&ctx.db).await?;
    }
    no_content()
}

/* ───────────── Passkeys ───────────── */

/// The page asking (its origin) and the host name passkeys are bound to. Browsers allow passkeys only on
/// https or localhost, and only for host names.
fn relying_party(ctx: &AppCtx, headers: &HeaderMap) -> ApiResult<(String, String)> {
    let origin = headers.get("origin").and_then(|v| v.to_str().ok()).filter(|o| *o != "null");
    let Some(origin) = origin else { return Err(ApiError::bad_request("Open MikroNet in a browser to use passkeys.")) };
    if is_cross_site(headers, &ctx.config.cors_origins) {
        return Err(ApiError::Forbidden);
    }
    let uri: Uri = origin.parse().map_err(|_| ApiError::bad_request("The page's address isn't valid."))?;
    let host = uri.host().unwrap_or_default().to_ascii_lowercase();
    let local = host == "localhost" || host.ends_with(".localhost");
    if host.is_empty() || host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
        return Err(ApiError::bad_request("Passkeys need a host name. Open MikroNet by its name (like https://mikronet.home.arpa) instead of its IP address."));
    }
    if uri.scheme_str() != Some("https") && !local {
        return Err(ApiError::bad_request("Passkeys need a secure connection. Open MikroNet with https://."));
    }
    Ok((origin.to_string(), host))
}

fn issue(ctx: &AppCtx, caller: &Principal, headers: &HeaderMap, user: Option<Uuid>) -> ApiResult<(Uuid, Challenge)> {
    let (origin, rp_id) = relying_party(ctx, headers)?;
    let ip = caller.remote_ip.as_deref().unwrap_or_default();
    ctx.ext.passkey_challenges.issue(ip, origin, rp_id, user).ok_or_else(|| {
        ApiError::Status(axum::http::StatusCode::TOO_MANY_REQUESTS, json!("Too many passkey requests right now. Try again in a few minutes."))
    })
}

fn expired_challenge() -> ApiError {
    ApiError::bad_request_json(json!({ "code": "challenge_expired", "message": "That took too long. Try again.", "error": "That took too long. Try again." }))
}

async fn passkey_sign_in_options(State(ctx): State<AppCtx>, AnyUser(caller): AnyUser, headers: HeaderMap) -> ApiResult<Response> {
    let (id, c) = issue(&ctx, &caller, &headers, None)?;
    ok(json!({
        "challengeId": id,
        "publicKey": { "challenge": b64(&c.bytes), "rpId": c.rp_id, "timeout": passkeys::TIMEOUT_MS, "userVerification": "required" },
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasskeySignInDto {
    challenge_id: Uuid,
    credential_id: String,
    client_data_json: String,
    authenticator_data: String,
    signature: String,
    user_handle: Option<String>,
}

async fn passkey_sign_in(State(ctx): State<AppCtx>, AnyUser(caller): AnyUser, Body(dto): Body<PasskeySignInDto>) -> ApiResult<Response> {
    let challenge = ctx.ext.passkey_challenges.take(dto.challenge_id).filter(|c| c.user.is_none()).ok_or_else(expired_challenge)?;
    let credential_id = unb64("credentialId", &dto.credential_id)?;
    let client_data = unb64("clientDataJson", &dto.client_data_json)?;
    let auth_data = unb64("authenticatorData", &dto.authenticator_data)?;
    let signature = unb64("signature", &dto.signature)?;
    let row: Option<(Uuid, Uuid, String, Vec<u8>, i32, String, i64)> = sqlx::query_as(
        r#"SELECT p."Id", u."Id", u."Username", p."PublicKey", p."Algorithm", p."RpId", p."SignCount"
           FROM "Passkeys" p JOIN "Users" u ON u."Id" = p."UserId" WHERE p."CredentialId" = $1 AND u."Enabled""#,
    )
    .bind(&credential_id)
    .fetch_optional(&ctx.db)
    .await?;
    let checked = (|| {
        let (_, user_id, _, key, alg, rp_id, stored) = row.as_ref().ok_or("unknown passkey or disabled user")?;
        if *rp_id != challenge.rp_id {
            return Err("the passkey belongs to another host name");
        }
        if let Some(h) = &dto.user_handle
            && URL_SAFE_NO_PAD.decode(h.trim_end_matches('=')).ok().as_deref() != Some(user_id.as_bytes().as_slice())
        {
            return Err("the passkey belongs to another user");
        }
        passkeys::check_client_data(&client_data, "webauthn.get", &challenge)?;
        let counter = passkeys::check_authenticator_data(&auth_data, &challenge.rp_id)?;
        if !passkeys::verify_signature(*alg, key, &auth_data, &client_data, &signature) {
            return Err("the signature is wrong");
        }
        if !passkeys::counter_ok(*stored as u32, counter) {
            return Err("the signature counter didn't rise: the passkey may have been copied");
        }
        Ok(counter)
    })();
    let (counter, passkey_id, user_id, username) = match (checked, row) {
        (Ok(counter), Some((passkey_id, user_id, username, ..))) => (counter, passkey_id, user_id, username),
        (checked, _) => {
            tracing::warn!("Passkey sign-in refused from {}: {}", caller.remote_ip.as_deref().unwrap_or("?"), checked.err().unwrap_or_default());
            let message = "This passkey can't sign in here. Use another passkey or your password.";
            return Err(ApiError::bad_request_json(json!({ "code": "passkey_failed", "message": message, "error": message })));
        }
    };
    // Two sign-ins with the same counter at once: only one gets through
    let updated = sqlx::query(r#"UPDATE "Passkeys" SET "SignCount" = $2, "LastUsedAt" = now() WHERE "Id" = $1 AND ("SignCount" < $2 OR $2 = 0)"#)
        .bind(passkey_id)
        .bind(i64::from(counter))
        .execute(&ctx.db)
        .await?;
    if updated.rows_affected() == 0 {
        let message = "This passkey can't sign in here. Use another passkey or your password.";
        return Err(ApiError::bad_request_json(json!({ "code": "passkey_failed", "message": message, "error": message })));
    }
    ctx.ext.sign_in_throttle.remember(caller.remote_ip.as_deref().unwrap_or_default(), &username);
    let (token, expires_at) = local_auth::create_session(&ctx.db, user_id).await?;
    audit(&ctx, &signed_in(&caller, &username), "SignIn", "User", Some(user_id.to_string()), Some("Signed in with a passkey".into())).await?;
    ok(SessionDto { token, expires_at })
}

/// The local account of the caller; people signed in through the identity provider have none here.
fn local_account(user: &Principal) -> ApiResult<Uuid> {
    user.user_id.ok_or_else(|| {
        ApiError::Status(axum::http::StatusCode::FORBIDDEN, json!("Your account is managed by your identity provider."))
    })
}

/// The caller's password, checked like a sign-in: a stolen session alone must not add a passkey, which
/// would outlast a password change.
async fn confirm_password(ctx: &AppCtx, user: &Principal, uid: Uuid, password: &str) -> ApiResult<()> {
    let ip = user.remote_ip.clone().unwrap_or_default();
    let username = user.name.clone().unwrap_or_default();
    ctx.ext.sign_in_throttle.attempt(&ip, &username)?;
    let hash: Option<String> = sqlx::query_scalar(r#"SELECT "PasswordHash" FROM "Users" WHERE "Id" = $1"#).bind(uid).fetch_optional(&ctx.db).await?;
    if !local_auth::verify_password(local_auth::password_for_check(password), hash).await {
        return Err(field_error("currentPassword", "That isn't your current password."));
    }
    ctx.ext.sign_in_throttle.succeeded(&ip, &username);
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyRegisterOptionsDto {
    current_password: String,
}

async fn passkey_register_options(
    State(ctx): State<AppCtx>,
    Viewer(user): Viewer,
    headers: HeaderMap,
    Body(dto): Body<PasskeyRegisterOptionsDto>,
) -> ApiResult<Response> {
    let uid = local_account(&user)?;
    user.deny_api_key()?;
    confirm_password(&ctx, &user, uid, &dto.current_password).await?;
    let existing: Vec<(Vec<u8>,)> = sqlx::query_as(r#"SELECT "CredentialId" FROM "Passkeys" WHERE "UserId" = $1"#).bind(uid).fetch_all(&ctx.db).await?;
    let (id, c) = issue(&ctx, &user, &headers, Some(uid))?;
    let name = user.name.clone().unwrap_or_default();
    ok(json!({
        "challengeId": id,
        "publicKey": {
            "challenge": b64(&c.bytes),
            "rp": { "id": c.rp_id, "name": "MikroNet" },
            "user": { "id": b64(uid.as_bytes()), "name": name, "displayName": name },
            "pubKeyCredParams": ALGORITHMS.iter().map(|a| json!({ "type": "public-key", "alg": a })).collect::<Vec<_>>(),
            "timeout": passkeys::TIMEOUT_MS,
            "attestation": "none",
            "authenticatorSelection": { "residentKey": "required", "requireResidentKey": true, "userVerification": "required" },
            "excludeCredentials": existing.iter().map(|(id,)| json!({ "type": "public-key", "id": b64(id) })).collect::<Vec<_>>(),
        },
    }))
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct PasskeyDto {
    #[sqlx(rename = "Id")]
    id: Uuid,
    #[sqlx(rename = "Name")]
    name: String,
    #[sqlx(rename = "RpId")]
    host: String,
    #[sqlx(rename = "CreatedAt")]
    created_at: DateTime<Utc>,
    #[sqlx(rename = "LastUsedAt")]
    last_used_at: Option<DateTime<Utc>>,
}

const PASSKEY_COLUMNS: &str = r#""Id","Name","RpId","CreatedAt","LastUsedAt""#;

async fn my_passkeys(State(ctx): State<AppCtx>, Viewer(user): Viewer) -> ApiResult<Response> {
    let uid = local_account(&user)?;
    let rows: Vec<PasskeyDto> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"SELECT {PASSKEY_COLUMNS} FROM "Passkeys" WHERE "UserId" = $1 ORDER BY "CreatedAt""#)))
            .bind(uid)
            .fetch_all(&ctx.db)
            .await?;
    ok(rows)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddPasskeyDto {
    challenge_id: Uuid,
    name: Option<String>,
    credential_id: String,
    client_data_json: String,
    authenticator_data: String,
    /// `AuthenticatorAttestationResponse.getPublicKey()`: a DER SubjectPublicKeyInfo
    public_key: String,
    algorithm: i32,
}

pub(super) const MAX_PASSKEYS: i64 = 20;

/// The name a passkey is listed under, from what its owner typed.
pub(super) fn passkey_name(typed: Option<&str>) -> String {
    let name: String = typed.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(64).collect();
    if name.is_empty() { "Passkey".into() } else { name }
}

async fn add_passkey(State(ctx): State<AppCtx>, Viewer(user): Viewer, Body(dto): Body<AddPasskeyDto>) -> ApiResult<Response> {
    let uid = local_account(&user)?;
    user.deny_api_key()?;
    let challenge = ctx.ext.passkey_challenges.take(dto.challenge_id).filter(|c| c.user == Some(uid)).ok_or_else(expired_challenge)?;
    let credential_id = unb64("credentialId", &dto.credential_id)?;
    let client_data = unb64("clientDataJson", &dto.client_data_json)?;
    let auth_data = unb64("authenticatorData", &dto.authenticator_data)?;
    let public_key = unb64("publicKey", &dto.public_key)?;
    let checked = passkeys::check_client_data(&client_data, "webauthn.create", &challenge)
        .and_then(|_| passkeys::check_authenticator_data(&auth_data, &challenge.rp_id))
        .and_then(|counter| {
            if !(16..=1023).contains(&credential_id.len()) {
                return Err("the credential id has an invalid length");
            }
            if !passkeys::is_supported_key(dto.algorithm, &public_key) {
                return Err("the key type isn't supported");
            }
            Ok(counter)
        });
    let counter = checked.map_err(|reason| {
        tracing::warn!(user = user.name.as_deref().unwrap_or("?"), reason, "Passkey registration refused");
        ApiError::bad_request("This passkey can't be used. Try another one, or a password manager that supports passkeys.")
    })?;
    let name = passkey_name(dto.name.as_deref());
    let mut tx = ctx.db.begin().await?;
    // Counted under the user's row lock, so two registrations at once can't both pass the limit
    sqlx::query(r#"SELECT 1 FROM "Users" WHERE "Id" = $1 FOR UPDATE"#).bind(uid).execute(&mut *tx).await?;
    let count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Passkeys" WHERE "UserId" = $1"#).bind(uid).fetch_one(&mut *tx).await?;
    if count >= MAX_PASSKEYS {
        return Err(ApiError::conflict(format!("You already have {MAX_PASSKEYS} passkeys. Remove one you no longer use first.")));
    }
    let id = Uuid::new_v4();
    let inserted = sqlx::query(
        r#"INSERT INTO "Passkeys" ("Id","UserId","Name","CredentialId","PublicKey","Algorithm","RpId","SignCount","CreatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,now())"#,
    )
    .bind(id)
    .bind(uid)
    .bind(&name)
    .bind(&credential_id)
    .bind(&public_key)
    .bind(dto.algorithm)
    .bind(&challenge.rp_id)
    .bind(i64::from(counter))
    .execute(&mut *tx)
    .await;
    match inserted {
        Err(e) if is_unique_violation(&e) => return Err(ApiError::conflict("This passkey is already added.")),
        r => r?,
    };
    tx.commit().await?;
    audit(&ctx, &user, "Create", "Passkey", Some(id.to_string()), Some(format!("Added passkey \"{name}\" for {}", challenge.rp_id))).await?;
    let row: PasskeyDto = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"SELECT {PASSKEY_COLUMNS} FROM "Passkeys" WHERE "Id" = $1"#)))
        .bind(id)
        .fetch_one(&ctx.db)
        .await?;
    created(row)
}

async fn delete_passkey(State(ctx): State<AppCtx>, Viewer(user): Viewer, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let uid = local_account(&user)?;
    user.deny_api_key()?;
    let name: Option<String> = sqlx::query_scalar(r#"DELETE FROM "Passkeys" WHERE "Id" = $1 AND "UserId" = $2 RETURNING "Name""#)
        .bind(id)
        .bind(uid)
        .fetch_optional(&ctx.db)
        .await?;
    let Some(name) = name else { return Err(ApiError::NotFound) };
    audit(&ctx, &user, "Delete", "Passkey", Some(id.to_string()), Some(format!("Removed passkey \"{name}\""))).await?;
    no_content()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordDto {
    current_password: String,
    new_password: String,
}

async fn change_password(State(ctx): State<AppCtx>, Viewer(user): Viewer, Body(dto): Body<ChangePasswordDto>) -> ApiResult<Response> {
    let uid = local_account(&user)?;
    user.deny_api_key()?;
    confirm_password(&ctx, &user, uid, &dto.current_password).await?;
    check_password(&dto.new_password, "newPassword")?;
    let hash = local_auth::hash_password(dto.new_password).await?;
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"UPDATE "Users" SET "PasswordHash" = $2 WHERE "Id" = $1"#).bind(uid).bind(hash).execute(&mut *tx).await?;
    // Signs out everywhere else: whoever knew the old password is out
    sqlx::query(r#"DELETE FROM "AuthTokens" WHERE "UserId" = $1 AND "Id" IS DISTINCT FROM $2"#).bind(uid).bind(user.token_id).execute(&mut *tx).await?;
    tx.commit().await?;
    audit(&ctx, &user, "Update", "User", Some(uid.to_string()), Some("Changed their password".into())).await?;
    no_content()
}

/* ───────────── Users ───────────── */

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct UserDto {
    #[sqlx(rename = "Id")]
    id: Uuid,
    #[sqlx(rename = "Username")]
    username: String,
    #[sqlx(rename = "Role")]
    role: String,
    #[sqlx(rename = "Enabled")]
    enabled: bool,
    #[sqlx(rename = "CreatedAt")]
    created_at: DateTime<Utc>,
    #[sqlx(rename = "LastSignInAt")]
    last_sign_in_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "PasskeyCount")]
    passkey_count: i64,
}

const USER_SELECT: &str = r#"SELECT u."Id",u."Username",u."Role",u."Enabled",u."CreatedAt",u."LastSignInAt",
    (SELECT COUNT(*) FROM "Passkeys" p WHERE p."UserId" = u."Id") AS "PasskeyCount" FROM "Users" u"#;

async fn fetch_user(db: &sqlx::PgPool, id: Uuid) -> ApiResult<UserDto> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{USER_SELECT} WHERE u."Id" = $1"#))).bind(id).fetch_optional(db).await?.ok_or(ApiError::NotFound)
}

async fn list_users(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    user.deny_api_key()?;
    let rows: Vec<UserDto> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{USER_SELECT} ORDER BY lower(u."Username") LIMIT {MAX_USERS}"#))).fetch_all(&ctx.db).await?;
    ok(rows)
}

/// A household or a small team; also bounds the list
pub(super) const MAX_USERS: i64 = 500;

fn username_taken() -> ApiError {
    let message = "That user name is taken.";
    ApiError::Conflict(json!({ "field": "username", "message": message, "error": message }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateUserDto {
    username: String,
    password: String,
    role: String,
    enabled: Option<bool>,
    /// From the server log: the first account turns sign-in on
    setup_code: Option<String>,
}

async fn create_user(State(ctx): State<AppCtx>, Admin(user): Admin, Body(dto): Body<CreateUserDto>) -> ApiResult<Response> {
    user.deny_api_key()?;
    ctx.ext.setup_code.check(&user, dto.setup_code.as_deref())?;
    let username = check_username(&dto.username)?;
    check_password(&dto.password, "password")?;
    check_role(&dto.role)?;
    let hash = local_auth::hash_password(dto.password).await?;
    let id = Uuid::new_v4();
    let mut tx = ctx.db.begin().await?;
    lock_users(&mut tx).await?;
    if sqlx::query_scalar::<_, i64>(r#"SELECT COUNT(*) FROM "Users""#).fetch_one(&mut *tx).await? >= MAX_USERS {
        return Err(ApiError::conflict(format!("MikroNet holds at most {MAX_USERS} users. Delete one you no longer need first.")));
    }
    let inserted = sqlx::query(r#"INSERT INTO "Users" ("Id","Username","PasswordHash","Role","Enabled","CreatedAt") VALUES ($1,$2,$3,$4,$5,now())"#)
        .bind(id)
        .bind(&username)
        .bind(hash)
        .bind(&dto.role)
        .bind(dto.enabled.unwrap_or(true))
        .execute(&mut *tx)
        .await;
    match inserted {
        Err(e) if is_unique_violation(&e) => return Err(username_taken()),
        r => r?,
    };
    check_admin_remains(&mut tx).await?;
    tx.commit().await?;
    audit(&ctx, &user, "Create", "User", Some(id.to_string()), Some(format!("Added {} \"{username}\"", dto.role))).await?;
    created(fetch_user(&ctx.db, id).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateUserDto {
    username: Option<String>,
    role: Option<String>,
    enabled: Option<bool>,
    /// A new password, set by an administrator
    password: Option<String>,
}

async fn update_user(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>, Body(dto): Body<UpdateUserDto>) -> ApiResult<Response> {
    user.deny_api_key()?;
    let username = dto.username.as_deref().map(check_username).transpose()?;
    if let Some(r) = &dto.role {
        check_role(r)?;
    }
    let hash = match dto.password.filter(|p| !p.is_empty()) {
        Some(p) => {
            check_password(&p, "password")?;
            Some(local_auth::hash_password(p).await?)
        }
        None => None,
    };
    let mut tx = ctx.db.begin().await?;
    lock_users(&mut tx).await?;
    let updated = sqlx::query(
        r#"UPDATE "Users" SET "Username" = COALESCE($2,"Username"), "Role" = COALESCE($3,"Role"), "Enabled" = COALESCE($4,"Enabled"),
           "PasswordHash" = COALESCE($5,"PasswordHash") WHERE "Id" = $1"#,
    )
    .bind(id)
    .bind(&username)
    .bind(&dto.role)
    .bind(dto.enabled)
    .bind(&hash)
    .execute(&mut *tx)
    .await;
    match updated {
        Err(e) if is_unique_violation(&e) => return Err(username_taken()),
        Ok(r) if r.rows_affected() == 0 => return Err(ApiError::NotFound),
        r => r?,
    };
    // A disabled account or a reset password ends the account's sessions
    if dto.enabled == Some(false) || hash.is_some() {
        sqlx::query(r#"DELETE FROM "AuthTokens" WHERE "UserId" = $1"#).bind(id).execute(&mut *tx).await?;
    }
    // A reset is how an account is taken back: passkeys someone else may have added go too
    if hash.is_some() {
        sqlx::query(r#"DELETE FROM "Passkeys" WHERE "UserId" = $1"#).bind(id).execute(&mut *tx).await?;
    }
    check_admin_remains(&mut tx).await?;
    tx.commit().await?;
    let saved = fetch_user(&ctx.db, id).await?;
    let mut changes = vec![];
    if username.is_some() {
        changes.push("name".to_string());
    }
    if let Some(r) = &dto.role {
        changes.push(format!("role {r}"));
    }
    if let Some(e) = dto.enabled {
        changes.push(if e { "enabled" } else { "disabled" }.to_string());
    }
    if hash.is_some() {
        changes.push("password reset, passkeys removed".into());
    }
    audit(&ctx, &user, "Update", "User", Some(id.to_string()), Some(format!("Updated \"{}\" ({})", saved.username, changes.join(", ")))).await?;
    ok(saved)
}

async fn delete_user(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    user.deny_api_key()?;
    let mut tx = ctx.db.begin().await?;
    lock_users(&mut tx).await?;
    let name: Option<String> =
        sqlx::query_scalar(r#"DELETE FROM "Users" WHERE "Id" = $1 RETURNING "Username""#).bind(id).fetch_optional(&mut *tx).await?;
    let Some(name) = name else { return Err(ApiError::NotFound) };
    check_admin_remains(&mut tx).await?;
    // (With the test issuer sign-in stays on regardless)
    if !ctx.config.is_test_mode() && !local_auth::sign_in_required(&mut *tx).await? {
        let message = "This is the last account. Without it, sign-in would turn off and anyone on your network could open MikroNet.";
        return Err(ApiError::Conflict(json!({ "code": "last_admin", "message": message, "error": message })));
    }
    tx.commit().await?;
    audit(&ctx, &user, "Delete", "User", Some(id.to_string()), Some(format!("Deleted \"{name}\""))).await?;
    no_content()
}

/* ───────────── API keys ───────────── */

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
struct ApiKeyDto {
    #[sqlx(rename = "Id")]
    id: Uuid,
    #[sqlx(rename = "Name")]
    name: String,
    #[sqlx(rename = "Role")]
    role: String,
    #[sqlx(rename = "CreatedBy")]
    created_by: Option<String>,
    #[sqlx(rename = "CreatedAt")]
    created_at: DateTime<Utc>,
    /// `None`: works until revoked
    #[sqlx(rename = "ExpiresAt")]
    expires_at: Option<DateTime<Utc>>,
    #[sqlx(rename = "LastUsedAt")]
    last_used_at: Option<DateTime<Utc>>,
}

const API_KEY_SELECT: &str = r#"SELECT "Id","Name","Role","CreatedBy","CreatedAt","ExpiresAt","LastUsedAt" FROM "AuthTokens" WHERE "Kind" = 'apikey'"#;
/// The longest lifetime a key with an expiry can have; a key may also have none and work until revoked
pub const MAX_API_KEY_HOURS: i64 = 90 * 24;
pub(super) const MAX_API_KEYS: i64 = 100;

/// API keys are managed by a signed-in administrator only. While sign-in is off anyone on the network is
/// an administrator, and a key made then would stay valid after sign-in is turned on.
fn may_manage_api_keys(user: &Principal) -> ApiResult<()> {
    user.deny_api_key()?;
    if user.bootstrap {
        return Err(ApiError::conflict("Turn on sign-in before you create API keys: add a user or set up single sign-on."));
    }
    Ok(())
}

async fn list_api_keys(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    may_manage_api_keys(&user)?;
    let rows: Vec<ApiKeyDto> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{API_KEY_SELECT} ORDER BY COALESCE("ExpiresAt" < now(), false), "CreatedAt" DESC LIMIT {MAX_API_KEYS}"#))).fetch_all(&ctx.db).await?;
    ok(rows)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateApiKeyDto {
    name: String,
    role: String,
    /// Required: an explicit `null` asks for a key without expiry, so a client that leaves the field out
    /// doesn't get one by accident. Outer `None`: the field is missing.
    #[serde(default, deserialize_with = "present")]
    expires_in_hours: Option<Option<i64>>,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(d).map(Some)
}

async fn create_api_key(State(ctx): State<AppCtx>, Admin(user): Admin, Body(dto): Body<CreateApiKeyDto>) -> ApiResult<Response> {
    may_manage_api_keys(&user)?;
    let name = dto.name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(field_error("name", "Enter a name of up to 64 characters, so you know later what the key is for."));
    }
    check_role(&dto.role)?;
    let Some(expires_in_hours) = dto.expires_in_hours else {
        return Err(field_error("expiresInHours", "Choose a lifetime between 1 hour and 90 days, or no expiry."));
    };
    if expires_in_hours.is_some_and(|h| !(1..=MAX_API_KEY_HOURS).contains(&h)) {
        return Err(field_error("expiresInHours", "Choose a lifetime between 1 hour and 90 days, or no expiry."));
    }
    // A key without expiry ends with the local account that made it. MikroNet can't see when someone
    // leaves the identity provider, so keys made through single sign-on always expire.
    if expires_in_hours.is_none() && user.user_id.is_none() {
        return Err(field_error("expiresInHours", "Keys made through single sign-on need a lifetime: MikroNet can't tell when your account there is removed."));
    }
    let mut tx = ctx.db.begin().await?;
    // One key created at a time, so the limit holds
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('mikronet.api-keys'))").execute(&mut *tx).await?;
    local_auth::purge_expired(&mut tx).await?;
    let count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AuthTokens" WHERE "Kind" = 'apikey'"#).fetch_one(&mut *tx).await?;
    if count >= MAX_API_KEYS {
        return Err(ApiError::conflict(format!("There are already {MAX_API_KEYS} API keys. Revoke or delete ones you no longer need first.")));
    }
    let (token, hash) = local_auth::new_token(API_KEY_PREFIX);
    let id = Uuid::new_v4();
    let now = Utc::now();
    sqlx::query(
        r#"INSERT INTO "AuthTokens" ("Id","TokenHash","Kind","Name","Role","CreatedBy","CreatedByUserId","CreatedAt","ExpiresAt")
           VALUES ($1,$2,'apikey',$3,$4,$5,$6,$7,$8)"#,
    )
    .bind(id)
    .bind(hash)
    .bind(name)
    .bind(&dto.role)
    .bind(user.name.as_deref().map(|n| n.chars().take(100).collect::<String>()))
    .bind(user.user_id)
    .bind(now)
    .bind(expires_in_hours.map(|h| now + chrono::Duration::hours(h)))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    audit(&ctx, &user, "Create", "ApiKey", Some(id.to_string()), Some(match expires_in_hours {
        Some(h) => format!("Created {} API key \"{name}\" for {h} h", dto.role),
        None => format!("Created {} API key \"{name}\" without expiry", dto.role),
    })).await?;
    let key: ApiKeyDto = sqlx::query_as(sqlx::AssertSqlSafe(format!(r#"{API_KEY_SELECT} AND "Id" = $1"#))).bind(id).fetch_one(&ctx.db).await?;
    created(json!({ "apiKey": key, "token": token }))
}

async fn delete_api_key(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    may_manage_api_keys(&user)?;
    let name: Option<String> = sqlx::query_scalar(r#"DELETE FROM "AuthTokens" WHERE "Id" = $1 AND "Kind" = 'apikey' RETURNING "Name""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?;
    let Some(name) = name else { return Err(ApiError::NotFound) };
    audit(&ctx, &user, "Delete", "ApiKey", Some(id.to_string()), Some(format!("Revoked API key \"{name}\""))).await?;
    no_content()
}
