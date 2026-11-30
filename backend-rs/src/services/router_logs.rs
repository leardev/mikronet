//! Streams /log/listen from the first RouterOS router into a ring buffer (+ SignalR, IDS).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::Utc;
use parking_lot::Mutex;
use serde::Serialize;

use crate::models::{DEVICE_COLUMNS, Device, Ts};
use crate::polling::routeros_client::RouterOsClient;
use crate::state::AppCtx;

const BUFFER_SIZE: usize = 5000;

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RouterLogEntry {
    pub timestamp: Ts,
    pub time: String,
    pub topics: String,
    pub message: String,
}

#[derive(Default)]
pub struct RouterLogStream {
    buffer: Mutex<VecDeque<RouterLogEntry>>,
    connected: AtomicBool,
}

impl RouterLogStream {
    /// Buffers a log line and broadcasts it to the open Logs pages.
    pub fn push(&self, ctx: &AppCtx, entry: RouterLogEntry) {
        {
            let mut b = self.buffer.lock();
            b.push_back(entry.clone());
            while b.len() > BUFFER_SIZE {
                b.pop_front();
            }
        }
        ctx.hub.send("RouterLog", serde_json::to_value(&entry).unwrap_or_default());
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub async fn recent(&self, ctx: &AppCtx) -> Vec<RouterLogEntry> {
        let days: i64 = sqlx::query_scalar::<_, String>(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'retention.logs.days'"#)
            .fetch_optional(&ctx.db)
            .await
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(30);
        let cutoff = Utc::now() - chrono::Duration::days(days);
        self.buffer.lock().iter().filter(|e| e.timestamp >= cutoff).cloned().collect()
    }

    pub async fn run(ctx: AppCtx) {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let me = &ctx.ext.router_logs;
        loop {
            if !ctx.modules.get().await.needs_router_log_stream() {
                me.buffer.lock().clear();
                tokio::time::sleep(Duration::from_secs(15)).await;
                continue;
            }
            if let Err(e) = Self::stream(&ctx).await {
                me.connected.store(false, Ordering::Relaxed);
                tracing::warn!("Log stream disconnected, reconnecting in 15s: {e}");
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        }
    }

    async fn stream(ctx: &AppCtx) -> anyhow::Result<()> {
        let me = &ctx.ext.router_logs;
        let device = sqlx::query_as::<_, Device>(&format!(
            r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "DeviceType" = 'RouterOsRouter' AND "Status" <> 'Error' ORDER BY "Name" LIMIT 1"#
        ))
        .fetch_optional(&ctx.db)
        .await?;
        let Some(device) = device else {
            tokio::time::sleep(Duration::from_secs(30)).await;
            return Ok(());
        };
        let pw = ctx.creds.unprotect(&device.encrypted_password);
        let mut c = RouterOsClient::connect(&device.host, device.port as u16, Duration::from_secs(30)).await?;
        c.login(&device.username, &pw).await?;
        me.connected.store(true, Ordering::Relaxed);
        tracing::info!("Log stream connected to {}", device.name);
        c.subscribe("/log/listen").await?;
        while let Some(row) = c.next_streamed().await? {
            let state = ctx.modules.current();
            if !state.needs_router_log_stream() {
                break;
            }
            let entry = RouterLogEntry {
                timestamp: Utc::now(),
                time: row.get("time").cloned().unwrap_or_default(),
                topics: row.get("topics").cloned().unwrap_or_default(),
                message: row.get("message").cloned().unwrap_or_default(),
            };
            if state.security() {
                ctx.ext.ids.observe_router_log(ctx, &entry);
            }
            if !state.logs() {
                me.buffer.lock().clear();
                continue;
            }
            me.push(ctx, entry);
        }
        me.connected.store(false, Ordering::Relaxed);
        Ok(())
    }
}
