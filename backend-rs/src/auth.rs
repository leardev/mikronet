//! Authentication: JWT bearer (OIDC via JWKS, or the TEST_JWT_KEY HS256 test issuer), local sessions and
//! API keys, bootstrap mode when neither an OIDC provider nor a local account exists, and Admin/Viewer
//! policy extractors.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use parking_lot::RwLock;
use serde_json::Value;

use crate::error::ApiError;
use crate::services::local_auth;
use crate::state::AppCtx;

pub const ADMIN_ROLE: &str = "admin";
pub const VIEWER_ROLE: &str = "viewer";
/// How long after its `exp` a JWT is still accepted (clock skew between the identity provider and us).
pub const JWT_LEEWAY_SECS: u64 = 300;

#[derive(Debug, Clone, Default)]
pub struct Principal {
    pub authenticated: bool,
    pub name: Option<String>,
    /// The token's issuer and subject (`iss` + `sub`): a stable id, unlike the display name. `None` without a token.
    pub subject: Option<String>,
    pub roles: HashSet<String>,
    pub remote_ip: Option<String>,
    /// When the bearer token stops being valid (its `exp`); `None` without a token.
    pub expires_at: Option<chrono::DateTime<chrono::Utc>>,
    /// An admin only because sign-in is off, so anyone on the network.
    pub bootstrap: bool,
    /// Signed in with an API key: may use the API, but not manage accounts, keys or sign-in.
    pub api_key: bool,
    /// The local account, when signed in with a password or passkey
    pub user_id: Option<uuid::Uuid>,
    /// The local session or API key the token belongs to
    pub token_id: Option<uuid::Uuid>,
}

impl Principal {
    pub fn is_admin(&self) -> bool {
        self.roles.contains(ADMIN_ROLE)
    }
    pub fn is_viewer(&self) -> bool {
        self.roles.contains(VIEWER_ROLE)
    }
    /// Accounts, API keys and the sign-in settings are managed by people, never with an API key: a leaked
    /// key must not be able to create more keys or accounts.
    pub fn deny_api_key(&self) -> Result<(), ApiError> {
        if self.api_key { Err(ApiError::Forbidden) } else { Ok(()) }
    }
}

/// Proves access to the server while sign-in is off: without it anyone on the network could connect an
/// identity provider of their own, become admin for good and export every stored password. New on each start
/// and only shown in the server log.
pub struct SetupCode {
    code: String,
    logged_at: parking_lot::Mutex<Option<Instant>>,
}

impl Default for SetupCode {
    fn default() -> Self {
        let id = uuid::Uuid::new_v4().simple().to_string();
        SetupCode { code: format!("{}-{}-{}", &id[..4], &id[4..8], &id[8..12]), logged_at: Default::default() }
    }
}

impl SetupCode {
    pub fn as_str(&self) -> &str {
        &self.code
    }

    /// At most once a minute: anyone on the network can ask for it.
    pub fn log(&self) {
        let mut logged_at = self.logged_at.lock();
        if logged_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            *logged_at = Some(Instant::now());
            tracing::warn!("Sign-in is off. Setup code for changing the sign-in settings: {}", self.code);
        }
    }

    /// Refuses a change of the sign-in settings by a bootstrap admin who doesn't know the code.
    pub fn check(&self, user: &Principal, given: Option<&str>) -> Result<(), ApiError> {
        if !user.bootstrap {
            return Ok(());
        }
        let given = given.unwrap_or_default().trim().to_ascii_lowercase();
        // Compared in full, so the time taken says nothing about the matching part
        if given.len() == self.code.len() && given.bytes().zip(self.code.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0 {
            return Ok(());
        }
        let message = if given.is_empty() {
            self.log();
            "Enter the setup code from the server log."
        } else {
            "That isn't the current setup code. It changes when the server restarts: use the last one in the log."
        };
        Err(ApiError::bad_request_json(serde_json::json!({ "code": "setup_code", "field": "setupCode", "message": message, "error": message })))
    }
}

/// Settings with keys starting with "oidc.".
pub async fn oidc_settings(db: &sqlx::PgPool) -> anyhow::Result<HashMap<String, String>> {
    crate::services::settings::with_prefix(db, "oidc.").await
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
        if !force
            && let Some((at, k)) = self.entries.read().get(authority)
            && at.elapsed() < Duration::from_secs(3600)
        {
            return Ok(k.clone());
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

    if let Some(k) = test_key
        && matches!(header.alg, Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512)
    {
        let mut v = Validation::new(header.alg);
        if let Some(authority) = authority.filter(|_| oidc_enabled) {
            v.set_issuer(&[authority.as_str(), "test-issuer"]);
            match client_id {
                Some(c) => v.set_audience(&[c.as_str(), "test-audience"]),
                None => v.validate_aud = false,
            }
        } else {
            v.set_issuer(&["test-issuer"]);
            v.set_audience(&["test-audience"]);
        }
        v.leeway = JWT_LEEWAY_SECS;
        let secret = DecodingKey::from_secret(&padded_test_key(k)).ok()?;
        return decode::<Value>(token, &secret, &v).ok().map(|d| d.claims);
    }
    // Without a client id the audience cannot be checked, and any token the provider issued (for any
    // other application) would be accepted
    let (true, Some(authority), Some(client_id)) = (oidc_enabled, authority, client_id) else { return None };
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
            v.set_audience(&[client_id.as_str()]);
            v.leeway = JWT_LEEWAY_SECS;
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
    let expires_at = claims.get("exp").and_then(Value::as_i64).and_then(|s| chrono::DateTime::from_timestamp(s, 0));
    let subject = claims.get("sub").and_then(Value::as_str).map(|sub| format!("{} {sub}", claims.get("iss").and_then(Value::as_str).unwrap_or_default()));
    Principal { authenticated: true, name, subject, roles, expires_at, ..Default::default() }
}

/// Whether a browser sent this request on behalf of another website. Only matters in bootstrap mode, where
/// requests carry no token a foreign site would have to know: without this check any page an administrator
/// visits could change the configuration (form posts and WebSockets are not stopped by CORS).
pub(crate) fn is_cross_site(headers: &HeaderMap, allowed_origins: &[String]) -> bool {
    let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
    let origin = text("origin");
    if origin.is_some_and(|o| allowed_origins.iter().any(|a| a.trim_end_matches('/').eq_ignore_ascii_case(o))) {
        return false;
    }
    // Browsers send this on https and localhost, and it is right behind proxies that rewrite Host too
    if let Some(site) = text("sec-fetch-site") {
        return !matches!(site, "same-origin" | "none");
    }
    let Some(origin) = origin else { return false };
    // Ports are left out: nginx's $host drops them
    let host_of = |u: &str| u.parse::<Uri>().ok().and_then(|u| u.host().map(str::to_ascii_lowercase));
    let from = host_of(origin);
    from.is_none() || from != text(header::HOST.as_str()).and_then(host_of)
}

/// The bearer token of the Authorization header. Never taken from the URL, since URLs end up in logs.
fn bearer_token(req: &Request) -> Option<String> {
    req.headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

/// Middleware: authenticates the request and stores a [`Principal`] in the extensions.
///
/// Fails closed: when the settings cannot be read, it is unknown whether authentication is on, so the
/// request is refused instead of being treated as bootstrap mode (which grants the admin role).
pub async fn authenticate(State(ctx): State<AppCtx>, mut req: Request, next: Next) -> Response {
    let remote_ip = crate::server::client_ip(&ctx, &req).map(|ip| ip.to_string());
    let token = bearer_token(&req);

    let mut principal = Principal::default();
    if let Some(t) = token {
        if local_auth::is_local_token(&t) {
            match local_auth::principal_for_token(&ctx.db, &t).await {
                Ok(p) => principal = p.unwrap_or_default(),
                Err(e) => return ApiError::Internal(e.context("checking a session")).into_response(),
            }
        } else {
            let s = match oidc_settings(&ctx.db).await {
                Ok(s) => s,
                Err(e) => return ApiError::Internal(e.context("reading the authentication settings")).into_response(),
            };
            if let Some(claims) = validate_token(&ctx, &t, &s).await {
                principal = principal_from_claims(&claims, &s);
            }
        }
    }
    if !principal.authenticated && ctx.config.test_jwt_key.as_deref().unwrap_or("").is_empty() {
        let required = match local_auth::sign_in_required(&ctx.db).await {
            Ok(v) => v,
            Err(e) => return ApiError::Internal(e.context("reading the authentication settings")).into_response(),
        };
        if !required && !is_cross_site(req.headers(), &ctx.config.cors_origins) {
            principal = Principal {
                authenticated: true,
                name: Some("bootstrap-user".into()),
                roles: [ADMIN_ROLE.to_string(), VIEWER_ROLE.to_string()].into_iter().collect(),
                bootstrap: true,
                ..Default::default()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn cross_site(h: &[(&'static str, &str)]) -> bool {
        let mut m = HeaderMap::new();
        for (k, v) in h {
            m.insert(*k, v.parse().unwrap());
        }
        is_cross_site(&m, &["http://localhost:5173".to_string()])
    }

    #[test]
    fn cross_site_requests_are_recognised() {
        // Scripts and other non-browser clients send neither header
        assert!(!cross_site(&[("host", "10.0.0.5")]));
        // The app itself, with and without the port nginx drops
        assert!(!cross_site(&[("host", "10.0.0.5"), ("origin", "http://10.0.0.5:8080")]));
        assert!(!cross_site(&[("host", "nas.lan:8080"), ("origin", "http://nas.lan:8080")]));
        assert!(!cross_site(&[("host", "[fd00::1]:8080"), ("origin", "http://[fd00::1]:8080")]));
        // A proxy that rewrites Host: the browser's own verdict counts
        assert!(!cross_site(&[("host", "backend"), ("origin", "https://net.example.com"), ("sec-fetch-site", "same-origin")]));
        // Configured origins
        assert!(!cross_site(&[("host", "backend:8080"), ("origin", "http://localhost:5173"), ("sec-fetch-site", "cross-site")]));

        assert!(cross_site(&[("host", "10.0.0.5"), ("origin", "https://evil.example")]));
        assert!(cross_site(&[("host", "10.0.0.5"), ("origin", "null")]));
        assert!(cross_site(&[("host", "localhost"), ("origin", "https://evil.example"), ("sec-fetch-site", "cross-site")]));
        assert!(cross_site(&[("host", "localhost"), ("sec-fetch-site", "cross-site")]));
    }
}
