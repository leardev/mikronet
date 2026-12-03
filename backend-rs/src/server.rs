//! Startup (Program.cs): configuration, migrations, background services, HTTP pipeline.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State, WebSocketUpgrade};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use dashmap::DashMap;
use tower_http::cors::{AllowHeaders, AllowMethods, AllowOrigin, CorsLayer};

use crate::config::Config;
use crate::hub::Hub;
use crate::services;
use crate::state::{AppCtx, AppState};

pub async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("RUST_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,sqlx=warn,hyper=warn,hickory=warn")),
        )
        .init();
    let _ = rustls::crypto::ring::default_provider().install_default();

    let config = Config::from_env();
    tracing::info!("Starting MikroNet (Rust) on {}", config.listen);
    if config.is_test_mode() {
        tracing::warn!("TEST_JWT_KEY is set: anyone can get an admin token from /api/v1/auth/test-token. Never use this outside tests.");
    }

    // Signature files (traffic classification + icon domains)
    let signatures = match std::env::var("APP_SIGNATURES_PATH").ok().and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(s) => s,
        None => services::classifier::EMBEDDED_SIGNATURES.to_string(),
    };
    services::classifier::set_global(services::classifier::Classifier::from_json(&signatures)?);
    let icons = services::geoip::IconService::from_json(&signatures);

    crate::db::migrate(&config.connection_string).await?;
    let db = crate::db::connect(&config.connection_string, 32).await?;
    if config.seed_demo_data {
        services::demo_seed::seed(&db).await?;
    }

    let state = build_state(config, db, icons).await?;

    crate::state_ext::startup(&state).await?;
    crate::state_ext::spawn_background(&state);
    if state.config.seed_demo_data {
        tokio::spawn(services::demo_seed::run_live(state.clone()));
    }
    {
        let state = state.clone();
        tokio::spawn(async move {
            if !state.modules.get().await.writes_traffic_entries() {
                return;
            }
            match services::demo_seed::reclassify_traffic(&state.db).await {
                Ok(n) if n > 0 => tracing::info!("[Startup] Reclassified {n} traffic entries with updated port mappings"),
                Ok(_) => {}
                Err(e) => tracing::warn!("[Startup] Background traffic reclassification failed: {e}"),
            }
        });
    }

    let app = build_router(state.clone());
    let listener = tokio::net::TcpListener::bind(&state.config.listen).await?;
    tracing::info!("Now listening on: http://{}", state.config.listen);
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

/// Wires up the shared services around an open (and migrated) database.
pub async fn build_state(config: Config, db: sqlx::PgPool, icons: services::geoip::IconService) -> anyhow::Result<AppCtx> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(100))
        .user_agent("MikroNet/1.0")
        .build()?;
    let hub = Hub::new();
    let modules = services::modules::ModuleSettings::new(db.clone());
    modules.set(services::modules::load(&db).await?);

    Ok(Arc::new(AppState {
        db: db.clone(),
        http: http.clone(),
        hub: hub.clone(),
        jwks: Default::default(),
        creds: services::dataprotection::CredentialProtection::new(&config.dpapi_keys_path),
        modules,
        clients: services::client_directory::ClientDirectory::new(db.clone()),
        geo: Arc::new(services::geoip::GeoIpService::new(config.geoip_mmdb_path.clone())),
        mac_vendor: Arc::new(services::mac_vendor::MacVendorService::new()),
        icons,
        alerts: services::alerts::AlertService::new(db.clone(), http.clone(), hub.clone()),
        ext: crate::state_ext::Ext::new(&config),
        config,
    }))
}

async fn security_headers(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(HeaderName::from_static("x-content-type-options"), HeaderValue::from_static("nosniff"));
    h.insert(HeaderName::from_static("x-frame-options"), HeaderValue::from_static("DENY"));
    h.insert(HeaderName::from_static("referrer-policy"), HeaderValue::from_static("strict-origin-when-cross-origin"));
    h.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
    );
    // Nothing the API returns is a page; opened directly, it must not run scripts (icons are third-party files)
    h.insert(
        HeaderName::from_static("content-security-policy"),
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; sandbox"),
    );
    // Device and client data stays out of browser and proxy caches; icons set their own lifetime
    h.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    res
}

/// The address the request came from: the peer, or what a trusted proxy reports in `X-Real-IP`.
/// From anyone else the header is ignored, since a client could use it to forge audit entries and
/// dodge the rate limit.
pub fn client_ip(ctx: &AppCtx, req: &Request) -> Option<IpAddr> {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>()?.0.ip().to_canonical();
    if ctx.config.trusted_proxies.iter().any(|n| n.contains(&peer))
        && let Some(ip) = req.headers().get("x-real-ip").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<IpAddr>().ok())
    {
        return Some(ip.to_canonical());
    }
    Some(peer)
}

/// Global fixed-window limiter: 600 requests per minute per client IP (off in test mode).
#[derive(Default)]
pub struct RateLimiter {
    windows: DashMap<String, (Instant, u32)>,
}

async fn rate_limit(State(ctx): State<AppCtx>, req: Request, next: Next) -> Response {
    if ctx.config.is_test_mode() {
        return next.run(req).await;
    }
    let ip = client_ip(&ctx, &req).map(|ip| ip.to_string()).unwrap_or_else(|| "unknown".into());
    {
        // Forget callers whose window is over, so the table cannot grow without bound
        if ctx.ext.rate_limiter.windows.len() > 10_000 {
            ctx.ext.rate_limiter.windows.retain(|_, w| w.0.elapsed() < Duration::from_secs(60));
        }
        let mut e = ctx.ext.rate_limiter.windows.entry(ip).or_insert((Instant::now(), 0));
        if e.0.elapsed() >= Duration::from_secs(60) {
            *e = (Instant::now(), 0);
        }
        if e.1 >= 600 {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        }
        e.1 += 1;
    }
    next.run(req).await
}

pub fn build_router(state: AppCtx) -> Router {
    let origins: Vec<HeaderValue> = state.config.cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_headers(AllowHeaders::mirror_request())
        .allow_methods(AllowMethods::mirror_request())
        .allow_credentials(true);
    let _ = Method::GET;

    let hub_routes: Router<AppCtx> = Router::new()
        .route("/hubs/network/negotiate", post(crate::hub::negotiate))
        .route(
            "/hubs/network",
            get(|State(ctx): State<AppCtx>, _v: crate::auth::Viewer, ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>| async move {
                crate::hub::connect(ctx.hub.clone(), ws.ok()).await
            }),
        );

    crate::api::router(state.clone())
        .merge(hub_routes)
        .layer(middleware::from_fn_with_state(state.clone(), crate::auth::authenticate))
        .layer(middleware::from_fn_with_state(state.clone(), rate_limit))
        .layer(middleware::from_fn(security_headers))
        .layer(cors)
        .with_state(state)
}
