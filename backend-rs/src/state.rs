//! Shared application state (the DI container of the .NET version).

use std::sync::Arc;

use sqlx::PgPool;

use crate::auth::JwksCache;
use crate::config::Config;
use crate::hub::Hub;
use crate::services::alerts::AlertService;
use crate::services::client_directory::ClientDirectory;
use crate::services::dataprotection::CredentialProtection;
use crate::services::geoip::{GeoIpService, IconService};
use crate::services::mac_vendor::MacVendorService;
use crate::services::modules::ModuleSettings;

pub struct AppState {
    pub db: PgPool,
    pub config: Config,
    pub http: reqwest::Client,
    pub hub: Hub,
    pub jwks: JwksCache,
    pub creds: Arc<CredentialProtection>,
    pub modules: Arc<ModuleSettings>,
    pub clients: ClientDirectory,
    pub geo: Arc<GeoIpService>,
    pub mac_vendor: Arc<MacVendorService>,
    pub icons: IconService,
    pub alerts: Arc<AlertService>,
    pub ext: crate::state_ext::Ext,
}

pub type AppCtx = Arc<AppState>;
