//! Module switches (sections of the app that can be turned off), cached for background loops.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use parking_lot::Mutex;
use sqlx::PgPool;

pub const CLIENTS: &str = "clients";
pub const TRAFFIC: &str = "traffic";
pub const CONNECTIONS: &str = "connections";
pub const SECURITY: &str = "security";
pub const MAP: &str = "map";
pub const TOPOLOGY: &str = "topology";
pub const DNS: &str = "dns";
pub const WATCHDOG: &str = "watchdog";
pub const LOGS: &str = "logs";
pub const REPORTS: &str = "reports";

pub const ALL: &[&str] = &[CLIENTS, TRAFFIC, CONNECTIONS, SECURITY, MAP, TOPOLOGY, DNS, WATCHDOG, LOGS, REPORTS];

pub fn setting_key(module: &str) -> String {
    format!("module.{module}.enabled")
}

#[derive(Debug, Clone, Default)]
pub struct ModuleState {
    pub disabled: HashSet<String>,
}

impl ModuleState {
    pub fn is_enabled(&self, m: &str) -> bool {
        !self.disabled.contains(m)
    }
    pub fn clients(&self) -> bool {
        self.is_enabled(CLIENTS)
    }
    pub fn traffic(&self) -> bool {
        self.is_enabled(TRAFFIC)
    }
    pub fn connections(&self) -> bool {
        self.is_enabled(CONNECTIONS)
    }
    pub fn security(&self) -> bool {
        self.is_enabled(SECURITY)
    }
    pub fn map(&self) -> bool {
        self.is_enabled(MAP)
    }
    pub fn topology(&self) -> bool {
        self.is_enabled(TOPOLOGY)
    }
    pub fn dns(&self) -> bool {
        self.is_enabled(DNS)
    }
    pub fn watchdog(&self) -> bool {
        self.is_enabled(WATCHDOG)
    }
    pub fn logs(&self) -> bool {
        self.is_enabled(LOGS)
    }
    pub fn reports(&self) -> bool {
        self.is_enabled(REPORTS)
    }
    pub fn needs_connection_table(&self) -> bool {
        self.clients() || self.traffic() || self.connections() || self.security() || self.map() || self.reports()
    }
    pub fn needs_flow_details(&self) -> bool {
        self.traffic() || self.connections() || self.security() || self.map() || self.reports()
    }
    pub fn writes_traffic_entries(&self) -> bool {
        self.traffic() || self.map() || self.reports()
    }
    pub fn needs_router_log_stream(&self) -> bool {
        self.logs() || self.security()
    }

    pub fn from_settings(settings: &HashMap<String, String>) -> Self {
        ModuleState {
            disabled: ALL
                .iter()
                .filter(|m| settings.get(&setting_key(m)).map(String::as_str) == Some("false"))
                .map(|m| m.to_string())
                .collect(),
        }
    }
}

pub async fn load(db: &PgPool) -> anyhow::Result<ModuleState> {
    let rows: HashMap<String, String> =
        sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings" WHERE "Key" LIKE 'module.%'"#)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect();
    Ok(ModuleState::from_settings(&rows))
}

pub struct ModuleSettings {
    db: PgPool,
    current: ArcSwap<ModuleState>,
    loaded_at: Mutex<Instant>,
    refreshing: tokio::sync::Mutex<()>,
}

const MAX_AGE: Duration = Duration::from_secs(10);

impl ModuleSettings {
    pub fn new(db: PgPool) -> Arc<Self> {
        Arc::new(ModuleSettings {
            db,
            current: ArcSwap::from_pointee(ModuleState::default()),
            loaded_at: Mutex::new(Instant::now() - MAX_AGE * 2),
            refreshing: tokio::sync::Mutex::new(()),
        })
    }

    fn is_stale(&self) -> bool {
        self.loaded_at.lock().elapsed() > MAX_AGE
    }

    pub fn set(&self, s: ModuleState) {
        self.current.store(Arc::new(s));
        *self.loaded_at.lock() = Instant::now();
    }

    /// The last loaded state without waiting; triggers a background refresh when stale.
    pub fn current(self: &Arc<Self>) -> Arc<ModuleState> {
        if self.is_stale() {
            let me = self.clone();
            tokio::spawn(async move {
                me.get().await;
            });
        }
        self.current.load_full()
    }

    pub async fn get(&self) -> Arc<ModuleState> {
        if !self.is_stale() {
            return self.current.load_full();
        }
        let Ok(_g) = self.refreshing.try_lock() else { return self.current.load_full() };
        if !self.is_stale() {
            return self.current.load_full();
        }
        match load(&self.db).await {
            Ok(s) => self.set(s),
            Err(e) => {
                tracing::warn!("Module settings refresh failed: {e}");
                *self.loaded_at.lock() = Instant::now();
            }
        }
        self.current.load_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled_only(modules: &[&str]) -> ModuleState {
        ModuleState { disabled: ALL.iter().filter(|m| !modules.contains(m)).map(|m| m.to_string()).collect() }
    }

    #[test]
    fn security_only_reads_the_connection_table_but_writes_no_history() {
        let security_only = enabled_only(&[SECURITY]);
        assert!(security_only.needs_connection_table());
        assert!(security_only.needs_flow_details());
        assert!(security_only.needs_router_log_stream());
        assert!(!security_only.writes_traffic_entries());
        assert!(!security_only.topology());
    }

    #[test]
    fn nothing_needing_flows_skips_the_connection_table() {
        let state = enabled_only(&[DNS, TOPOLOGY, WATCHDOG, LOGS]);
        assert!(!state.needs_connection_table());
        assert!(!state.needs_flow_details());
        assert!(!state.writes_traffic_entries());
        assert!(state.dns());
    }

    #[test]
    fn settings_disable_only_modules_set_to_false() {
        let settings = HashMap::from([(setting_key(DNS), "false".to_string()), (setting_key(MAP), "true".to_string())]);
        let state = ModuleState::from_settings(&settings);
        assert!(!state.dns());
        assert!(state.map());
        assert!(state.security());
    }
}
