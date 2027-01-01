//! Services wired up after the core state, startup tasks and background workers.

use hickory_resolver::TokioResolver;
use hickory_resolver::config::{GOOGLE, ResolverConfig};
use hickory_resolver::net::runtime::TokioRuntimeProvider;

use crate::ids::IdsService;
use crate::polling::service::PollingService;
use crate::server::RateLimiter;
use crate::services::cache::MemCache;
use crate::services::router_logs::RouterLogStream;
use crate::services::unifi_api::UnifiApi;
use crate::state::AppCtx;

pub struct Ext {
    pub rate_limiter: RateLimiter,
    pub setup_code: crate::auth::SetupCode,
    /// One settings import at a time: a file can take a lot of memory
    pub importing_settings: tokio::sync::Mutex<()>,
    pub sign_in_throttle: crate::services::local_auth::SignInThrottle,
    pub passkey_challenges: crate::services::passkeys::Challenges,
    pub polling: PollingService,
    pub ids: IdsService,
    pub shared_addresses: crate::services::shared_addresses::SharedAddresses,
    pub unifi: UnifiApi,
    pub resolver: TokioResolver,
    pub cache: MemCache,
    pub dns_pairs: crate::api::dns::RecentPairs,
    pub router_logs: RouterLogStream,
    pub updates: crate::services::updates::UpdateChecks,
}

impl Ext {
    pub fn new(config: &crate::config::Config) -> Self {
        // Without a usable system configuration, fall back to Google's public resolvers
        let resolver = TokioResolver::builder_tokio().and_then(|b| b.build()).unwrap_or_else(|_| {
            TokioResolver::builder_with_config(ResolverConfig::udp_and_tcp(&GOOGLE), TokioRuntimeProvider::default())
                .build()
                .expect("default resolver configuration")
        });
        Ext {
            rate_limiter: RateLimiter::default(),
            setup_code: Default::default(),
            importing_settings: Default::default(),
            sign_in_throttle: Default::default(),
            passkey_challenges: Default::default(),
            polling: PollingService::default(),
            ids: IdsService::new(config.ids_rules_file.clone(), config.geoip_mmdb_path.as_deref()),
            shared_addresses: Default::default(),
            unifi: UnifiApi::new(),
            resolver,
            cache: MemCache::default(),
            dns_pairs: Default::default(),
            router_logs: RouterLogStream::default(),
            updates: Default::default(),
        }
    }
}

impl Ext {
    pub fn invalidate_poll_cache(&self, device: Option<uuid::Uuid>) {
        self.polling.invalidate_cache(device);
    }

    /// Reads every insight area of a device on its next poll.
    pub fn read_insights_next_poll(&self, device: uuid::Uuid) {
        self.polling.read_insights_next_poll(device);
    }

    /// Reconnects a device on its next poll (after its host, credentials or TLS settings changed).
    pub fn disconnect_device(&self, device: uuid::Uuid) {
        self.polling.disconnect(device);
    }
}

/// One-off startup work that must finish before serving (Program.cs).
pub async fn startup(ctx: &AppCtx) -> anyhow::Result<()> {
    ctx.ext.shared_addresses.reload(&ctx.db).await?;
    let devices: Vec<(uuid::Uuid, String)> =
        sqlx::query_as(r#"SELECT "Id","EncryptedPassword" FROM "Devices" WHERE "EncryptedPassword" NOT LIKE 'DPAPI:%'"#)
            .fetch_all(&ctx.db)
            .await?;
    for (id, pw) in &devices {
        sqlx::query(r#"UPDATE "Devices" SET "EncryptedPassword" = $2 WHERE "Id" = $1"#)
            .bind(id)
            .bind(ctx.creds.migrate_legacy(pw))
            .execute(&ctx.db)
            .await?;
    }
    let configs: Vec<(uuid::Uuid, String)> =
        sqlx::query_as(r#"SELECT "Id","EncryptedApiKey" FROM "UnifiConfigs" WHERE "EncryptedApiKey" NOT LIKE 'DPAPI:%'"#)
            .fetch_all(&ctx.db)
            .await?;
    for (id, k) in &configs {
        sqlx::query(r#"UPDATE "UnifiConfigs" SET "EncryptedApiKey" = $2 WHERE "Id" = $1"#)
            .bind(id)
            .bind(ctx.creds.migrate_legacy(k))
            .execute(&ctx.db)
            .await?;
    }
    if !devices.is_empty() || !configs.is_empty() {
        tracing::info!(
            "[Startup] Migrated {} device passwords and {} API keys from Base64 to DPAPI encryption",
            devices.len(),
            configs.len()
        );
    }
    if !ctx.config.is_test_mode() && !crate::services::local_auth::sign_in_required(&ctx.db).await? {
        ctx.ext.setup_code.log();
    }
    // Alerts still read the plain values, so a failure here must not stop the server
    match crate::services::alerts::seal_stored_secrets(&ctx.db, &ctx.creds).await {
        Ok(n) if n > 0 => tracing::info!("[Startup] Encrypted {n} alert channel secrets"),
        Ok(_) => {}
        Err(e) => tracing::error!("[Startup] Encrypting the alert channel secrets failed: {e:#}"),
    }
    Ok(())
}

pub fn spawn_background(ctx: &AppCtx) {
    if ctx.config.disable_background {
        return;
    }
    tokio::spawn(ctx.alerts.clone().run());
    tokio::spawn(crate::services::geoip::run_mmdb_update(ctx.clone()));
    tokio::spawn(PollingService::run(ctx.clone()));
    tokio::spawn(crate::services::retention::run(ctx.clone()));
    tokio::spawn(crate::services::firmware::run(ctx.clone()));
    tokio::spawn(crate::services::updates::run(ctx.clone()));
    tokio::spawn(crate::services::dns_syslog::run(ctx.clone()));
    tokio::spawn(crate::services::watchdog::run(ctx.clone()));
    tokio::spawn(RouterLogStream::run(ctx.clone()));
    tokio::spawn(crate::services::reports::run(ctx.clone()));
    tokio::spawn(crate::services::problems::run(ctx.clone()));
    tokio::spawn(crate::services::network_alerts::upload::run(ctx.clone()));
    tokio::spawn(crate::services::config_history::run(ctx.clone()));
    tokio::spawn(crate::ids::threat_intel::ThreatIntel::run(ctx.clone()));
    tokio::spawn(crate::ids::IdsService::run(ctx.clone()));
}
