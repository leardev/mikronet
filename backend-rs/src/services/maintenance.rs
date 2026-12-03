//! Maintenance windows: planned work during which alerts about the affected devices stay quiet.
//!
//! Incidents are still recorded. One that is still open when its window ends raises its alert then
//! (see [`crate::services::incidents`]), so planned work cannot hide a problem it caused.

use std::collections::HashSet;

use serde::Serialize;
use uuid::Uuid;

use crate::models::Ts;
use crate::services::alerts::AlertEvent;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
pub struct MaintenanceWindow {
    pub id: Uuid,
    pub name: String,
    pub starts_at: Ts,
    pub ends_at: Ts,
    /// The whole network; `device_ids` is empty then.
    pub all_devices: bool,
    pub device_ids: Vec<Uuid>,
    pub created_by: Option<String>,
    pub created_at: Ts,
}

/// What is under maintenance at one moment.
#[derive(Debug, Default, Clone)]
pub struct Active {
    pub all: bool,
    pub devices: HashSet<Uuid>,
}

impl Active {
    /// Device problems, and (for the whole network) problems that belong to no device.
    pub fn covers(&self, device: Option<Uuid>) -> bool {
        self.all || device.is_some_and(|d| self.devices.contains(&d))
    }

    /// Security findings and changed TLS certificates always alert: planned work explains outages, not those.
    pub fn silences(&self, evt: &AlertEvent) -> bool {
        !matches!(evt.event_type, "IdsIncident" | "TlsCertificateChanged") && self.covers(evt.device_id())
    }
}

pub async fn active(db: &sqlx::PgPool, at: Ts) -> anyhow::Result<Active> {
    let rows: Vec<(bool, Vec<Uuid>)> = sqlx::query_as(r#"SELECT "AllDevices","DeviceIds" FROM "MaintenanceWindows" WHERE "StartsAt" <= $1 AND "EndsAt" > $1"#)
        .bind(at)
        .fetch_all(db)
        .await?;
    let mut a = Active::default();
    for (all, devices) in rows {
        a.all |= all;
        a.devices.extend(devices);
    }
    Ok(a)
}
