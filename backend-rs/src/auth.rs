//! Authentication: JWT bearer (OIDC via JWKS, or the TEST_JWT_KEY HS256 test issuer), bootstrap
//! mode when no OIDC provider is configured, and Admin/Viewer policy extractors.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use parking_lot::RwLock;
use serde_json::Value;

use crate::error::ApiError;
use crate::state::AppCtx;

pub const ADMIN_ROLE: &str = "admin";
pub const VIEWER_ROLE: &str = "viewer";

#[derive(Debug, Clone, Default)]
pub struct Principal {
    pub authenticated: bool,
    pub name: Option<String>,
    pub roles: HashSet<String>,
    pub remote_ip: Option<String>,
}

impl Principal {
    pub fn is_admin(&self) -> bool {
        self.roles.contains(ADMIN_ROLE)
    }
    pub fn is_viewer(&self) -> bool {
        self.roles.contains(VIEWER_ROLE)
    }
}

/// Settings with keys starting with "oidc.".
pub async fn oidc_settings(db: &sqlx::PgPool) -> anyhow::Result<HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings" WHERE "Key" LIKE 'oidc.%'"#)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

pub fn padded_test_key(k: &str) -> Vec<u8> {
    let mut s = k.to_string();
    while s.chars().count() < 32 {
        s.push(' ');
    }
    s.into_bytes()
}

#[derive(Default)]
pub struct JwksCache {
    entries: RwLock<HashMap<String, (Instant, Arc<Vec<(Option<String>, DecodingKey, Algorithm)>>)>>,
}

impl JwksCache {
    async fn keys(
        &self,
        http: &reqwest::Client,
        authority: &str,
        force: bool,
    ) -> anyhow::Result<Arc<Vec<(Option<String>, DecodingKey, Algorithm)>>> {
        if !force {
            if let Some((at, k)) = self.entries.read().get(authority) {
                if at.elapsed() < Duration::from_secs(3600) {
                    return Ok(k.clone());
                }
            }
        }
        let meta: Value = http
            .get(format!("{}/.well-known/openid-configuration", authority.trim_end_matches('/')))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let jwks_uri = meta.get("jwks_uri").and_then(|v| v.as_str()).ok_or_else(|| anyhow::anyhow!("no jwks_uri"))?;
        let set: jsonwebtoken::jwk::JwkSet = http.get(jwks_uri).send().await?.error_for_status()?.json().await?;
        let mut keys = vec![];
        for jwk in &set.keys {
            let Ok(dk) = DecodingKey::from_jwk(jwk) else { continue };
            let alg = match &jwk.common.key_algorithm {
                Some(a) => format!("{a:?}").parse::<Algorithm>().unwrap_or(Algorithm::RS256),
                None => match &jwk.algorithm {
                    jsonwebtoken::jwk::AlgorithmParameters::EllipticCurve(_) => Algorithm::ES256,
                    _ => Algorithm::RS256,
                },
            };
            keys.push((jwk.common.key_id.clone(), dk, alg));
        }
        let keys = Arc::new(keys);
        self.entries.write().insert(authority.to_string(), (Instant::now(), keys.clone()));
        Ok(keys)
    }
}

fn claim_values(claims: &Value, name: &str) -> Vec<String> {
    match claims.get(name) {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        Some(Value::Null) | None => vec![],
        Some(other) => vec![other.to_string()],
    }
}

const ROLE_CLAIM_URI: &str = "http://schemas.microsoft.com/ws/2008/06/identity/claims/role";
const NAME_CLAIM_URI: &str = "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/name";

async fn validate_token(ctx: &AppCtx, token: &str, settings: &HashMap<String, String>) -> Option<Value> {
    let header = decode_header(token).ok()?;
    let test_key = ctx.config.test_jwt_key.as_deref().filter(|k| !k.is_empty());
    let oidc_enabled = settings.get("oidc.enabled").map(String::as_str) == Some("true");
    let authority = settings.get("oidc.authority").filter(|a| !a.is_empty());
    let client_id = settings.get("oidc.clientId").filter(|a| !a.is_empty());

    if let Some(k) = test_key {
        if matches!(header.alg, Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512) {
            let mut v = Validation::new(header.alg);
            if oidc_enabled && authority.is_some() {
                v.set_issuer(&[authority.unwrap().as_str(), "test-issuer"]);
                match client_id {
                    Some(c) => v.set_audience(&[c.as_str(), "test-audience"]),
                    None => v.validate_aud = false,
                }
            } else {
                v.set_issuer(&["test-issuer"]);
                v.set_audience(&["test-audience"]);
            }
            v.leeway = 300;
            return decode::<Value>(token, &DecodingKey::from_secret(&padded_test_key(k)), &v).ok().map(|d| d.claims);
        }
    }
    if !(oidc_enabled && authority.is_some()) {
        return None;
    }
    let authority = authority.unwrap();
    for force in [false, true] {
        let keys = ctx.jwks.keys(&ctx.http, authority, force).await.ok()?;
        let candidates: Vec<_> = keys
            .iter()
            .filter(|(kid, _, _)| header.kid.is_none() || kid.is_none() || *kid == header.kid)
            .collect();
        if candidates.is_empty() && !force {
            continue;
        }
        for (_, dk, _) in candidates {
            let mut v = Validation::new(header.alg);
            v.set_issuer(&[authority.as_str()]);
            match client_id {
                Some(c) => v.set_audience(&[c.as_str()]),
                None => v.validate_aud = false,
            }
            v.leeway = 300;
            if let Ok(d) = decode::<Value>(token, dk, &v) {
                return Some(d.claims);
            }
        }
        break;
    }
    None
}

fn principal_from_claims(claims: &Value, settings: &HashMap<String, String>) -> Principal {
    let mut roles: HashSet<String> = HashSet::new();
    for c in ["role", "roles", ROLE_CLAIM_URI] {
        roles.extend(claim_values(claims, c));
    }
    let groups_claim = settings.get("oidc.groupsClaim").cloned().unwrap_or_else(|| "groups".into());
    let split = |k: &str| -> HashSet<String> {
        settings
            .get(k)
            .map(|s| s.split(',').map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect())
            .unwrap_or_default()
    };
    let admin_groups = split("oidc.adminGroups");
    let viewer_groups = split("oidc.viewerGroups");
    let mut groups = claim_values(claims, &groups_claim);
    if groups_claim != "groups" {
        groups.extend(claim_values(claims, "groups"));
    }
    let is_admin = groups.iter().any(|g| admin_groups.contains(&g.to_lowercase()));
    let is_viewer = groups.iter().any(|g| viewer_groups.contains(&g.to_lowercase()));
    if is_admin {
        roles.insert(ADMIN_ROLE.into());
    }
    if is_admin || is_viewer {
        roles.insert(VIEWER_ROLE.into());
    }
    let name = claim_values(claims, "unique_name")
        .into_iter()
        .chain(claim_values(claims, NAME_CLAIM_URI))
        .chain(claim_values(claims, "preferred_username"))
        .chain(claim_values(claims, "name"))
        .next();
    Principal { authenticated: true, name, roles, remote_ip: None }
}

/// Middleware: authenticates the request and stores a [`Principal`] in the extensions.
pub async fn authenticate(State(ctx): State<AppCtx>, mut req: Request, next: Next) -> Response {
    let remote_ip = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| match c.0.ip() {
            std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(|v4| v4.to_string()).unwrap_or_else(|| v6.to_string()),
            ip => ip.to_string(),
        });
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(|t| t.trim().to_string());

    let mut principal = Principal::default();
    let mut settings: Option<HashMap<String, String>> = None;
    if let Some(t) = token.filter(|t| !t.is_empty()) {
        let s = oidc_settings(&ctx.db).await.unwrap_or_default();
        if let Some(claims) = validate_token(&ctx, &t, &s).await {
            principal = principal_from_claims(&claims, &s);
        }
        settings = Some(s);
    }
    if !principal.authenticated && ctx.config.test_jwt_key.as_deref().unwrap_or("").is_empty() {
        let enabled = match &settings {
            Some(s) => s.get("oidc.enabled").cloned(),
            None => sqlx::query_scalar::<_, String>(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'oidc.enabled'"#)
                .fetch_optional(&ctx.db)
                .await
                .ok()
                .flatten(),
        };
        if enabled.as_deref() != Some("true") {
            principal = Principal {
                authenticated: true,
                name: Some("bootstrap-user".into()),
                roles: [ADMIN_ROLE.to_string(), VIEWER_ROLE.to_string()].into_iter().collect(),
                remote_ip: None,
            };
        }
    }
    principal.remote_ip = remote_ip;
    req.extensions_mut().insert(principal);
    next.run(req).await
}

/// Any caller (anonymous allowed).
pub struct AnyUser(pub Principal);
/// [Authorize(Policy = "Viewer")]
pub struct Viewer(pub Principal);
/// [Authorize(Policy = "Admin")]
pub struct Admin(pub Principal);

fn principal_of(parts: &Parts) -> Principal {
    parts.extensions.get::<Principal>().cloned().unwrap_or_default()
}

impl<S: Send + Sync> FromRequestParts<S> for AnyUser {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(AnyUser(principal_of(parts)))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Viewer {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let p = principal_of(parts);
        if !p.authenticated {
            return Err(ApiError::Unauthorized);
        }
        if !(p.is_viewer() || p.is_admin()) {
            return Err(ApiError::Forbidden);
        }
        Ok(Viewer(p))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Admin {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let p = principal_of(parts);
        if !p.authenticated {
            return Err(ApiError::Unauthorized);
        }
        if !p.is_admin() {
            return Err(ApiError::Forbidden);
        }
        Ok(Admin(p))
    }
}
