//! /api/v1/auth

use axum::Router;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{get, post};
use chrono::{Duration, Utc};
use jsonwebtoken::{EncodingKey, Header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{Body, audit};
use crate::services::settings;
use crate::auth::{ADMIN_ROLE, Admin, AnyUser, VIEWER_ROLE, oidc_settings, padded_test_key};
use crate::error::{ApiError, ApiResult, ok};
use crate::services::local_auth;
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/auth/status", get(status))
        .route("/api/v1/auth/oidc-config", get(oidc_config).put(update_oidc_config))
        .route("/api/v1/auth/oidc-config/admin", get(admin_oidc_config))
        .route("/api/v1/auth/test-token", post(test_token))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatusDto {
    auth_enabled: bool,
    authenticated: bool,
    username: Option<String>,
    role: String,
    authority: Option<String>,
    client_id: Option<String>,
    oidc_enabled: bool,
    /// Local accounts exist: the sign-in screen offers a password and passkeys
    local_sign_in: bool,
    /// How the caller signed in: "local", "oidc", "apiKey", or none
    account: Option<&'static str>,
}

async fn status(State(ctx): State<AppCtx>, AnyUser(user): AnyUser) -> ApiResult<Response> {
    let s = oidc_settings(&ctx.db).await?;
    let oidc_enabled = s.get("oidc.enabled").map(String::as_str) == Some("true");
    let local_sign_in = local_auth::local_users_exist(&ctx.db).await?;
    let auth_required = oidc_enabled || local_sign_in || ctx.config.test_jwt_key.is_some();
    let account = match (&user, user.bootstrap) {
        (_, true) => None,
        (u, _) if u.api_key => Some("apiKey"),
        (u, _) if u.user_id.is_some() => Some("local"),
        (u, _) if u.authenticated => Some("oidc"),
        _ => None,
    };
    let role = if user.is_admin() {
        ADMIN_ROLE
    } else if user.is_viewer() {
        VIEWER_ROLE
    } else if !auth_required {
        ADMIN_ROLE
    } else {
        "none"
    };
    ok(AuthStatusDto {
        auth_enabled: auth_required,
        authenticated: user.authenticated || !auth_required,
        username: user.name.clone(),
        role: role.into(),
        authority: s.get("oidc.authority").cloned(),
        client_id: s.get("oidc.clientId").cloned(),
        oidc_enabled,
        local_sign_in,
        account,
    })
}

async fn oidc_config(State(ctx): State<AppCtx>) -> ApiResult<Response> {
    let s = oidc_settings(&ctx.db).await?;
    ok(json!({
        "enabled": s.get("oidc.enabled").map(String::as_str) == Some("true"),
        "authority": s.get("oidc.authority"),
        "clientId": s.get("oidc.clientId"),
    }))
}

fn admin_dto(s: &std::collections::HashMap<String, String>, setup_code_required: bool) -> Value {
    json!({
        "enabled": s.get("oidc.enabled").map(String::as_str) == Some("true"),
        "authority": s.get("oidc.authority"),
        "clientId": s.get("oidc.clientId"),
        "adminGroups": s.get("oidc.adminGroups"),
        "viewerGroups": s.get("oidc.viewerGroups"),
        "groupsClaim": s.get("oidc.groupsClaim").cloned().unwrap_or_else(|| "groups".into()),
        "setupCodeRequired": setup_code_required,
    })
}

async fn admin_oidc_config(State(ctx): State<AppCtx>, Admin(user): Admin) -> ApiResult<Response> {
    ok(admin_dto(&oidc_settings(&ctx.db).await?, user.bootstrap))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OidcConfigUpdateDto {
    enabled: Option<bool>,
    authority: Option<String>,
    client_id: Option<String>,
    admin_groups: Option<String>,
    viewer_groups: Option<String>,
    groups_claim: Option<String>,
    /// From the server log; needed while sign-in is off
    setup_code: Option<String>,
}

async fn update_oidc_config(State(ctx): State<AppCtx>, Admin(user): Admin, Body(dto): Body<OidcConfigUpdateDto>) -> ApiResult<Response> {
    user.deny_api_key()?;
    ctx.ext.setup_code.check(&user, dto.setup_code.as_deref())?;
    let mut tx = ctx.db.begin().await?;
    if let Some(e) = dto.enabled {
        settings::upsert_bool(&mut *tx, "oidc.enabled", e).await?;
    }
    for (k, v) in [
        ("oidc.authority", dto.authority),
        ("oidc.clientId", dto.client_id),
        ("oidc.adminGroups", dto.admin_groups),
        ("oidc.viewerGroups", dto.viewer_groups),
        ("oidc.groupsClaim", dto.groups_claim),
    ] {
        if let Some(v) = v {
            settings::upsert(&mut *tx, k, &v).await?;
        }
    }
    let enabled = check_oidc_complete(&mut tx).await?;
    tx.commit().await?;
    audit(&ctx, &user, "Update", "OidcConfig", None, Some(format!("Updated the authentication settings ({})", if enabled { "enabled" } else { "disabled" }))).await?;
    let sign_in_off = !local_auth::sign_in_required(&ctx.db).await?;
    ok(admin_dto(&oidc_settings(&ctx.db).await?, sign_in_off && !ctx.config.is_test_mode()))
}

/// Whether the identity provider is on after the pending changes; turning it on without an authority and a
/// client ID would lock everyone out (no token can be validated), and so would turning it off while the local
/// accounts have no administrator: both are refused.
pub(crate) async fn check_oidc_complete(tx: &mut sqlx::PgConnection) -> ApiResult<bool> {
    let (enabled, complete): (bool, bool) = sqlx::query_as(
        r#"SELECT COUNT(*) FILTER (WHERE "Key" = 'oidc.enabled' AND "Value" = 'true') = 1,
                  COUNT(*) FILTER (WHERE "Key" IN ('oidc.authority','oidc.clientId') AND btrim("Value") <> '') = 2 FROM "AppSettings""#,
    )
    .fetch_one(&mut *tx)
    .await?;
    if enabled && !complete {
        return Err(ApiError::bad_request_json(json!({ "error": "Enter the authority and the client ID before enabling authentication." })));
    }
    local_auth::check_admin_remains(tx).await?;
    Ok(enabled)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TestTokenRequestDto {
    username: Option<String>,
    role: Option<String>,
    groups: Option<Vec<String>>,
}

async fn test_token(State(ctx): State<AppCtx>, Body(req): Body<Option<TestTokenRequestDto>>) -> ApiResult<Response> {
    let Some(key) = ctx.config.test_jwt_key.clone() else { return Err(ApiError::NotFound) };
    let req = req.unwrap_or(TestTokenRequestDto { username: None, role: None, groups: None });
    let user = req.username.unwrap_or_else(|| "test-user".into());
    let mut claims = serde_json::Map::new();
    claims.insert("sub".into(), json!(user));
    claims.insert("unique_name".into(), json!(user));
    claims.insert("preferred_username".into(), json!(user));
    if let Some(g) = req.groups {
        claims.insert("groups".into(), if g.len() == 1 { json!(g[0]) } else { json!(g) });
    }
    if let Some(r) = req.role {
        if r == ADMIN_ROLE {
            claims.insert("role".into(), json!([r, VIEWER_ROLE]));
        } else {
            claims.insert("role".into(), json!(r));
        }
    }
    let now = Utc::now();
    claims.insert("exp".into(), json!((now + Duration::days(7)).timestamp()));
    claims.insert("nbf".into(), json!(now.timestamp()));
    claims.insert("iat".into(), json!(now.timestamp()));
    claims.insert("iss".into(), json!("test-issuer"));
    claims.insert("aud".into(), json!("test-audience"));
    let token = jsonwebtoken::encode(&Header::default(), &Value::Object(claims), &EncodingKey::from_secret(&padded_test_key(&key))?)?;
    ok(json!({ "token": token }))
}
