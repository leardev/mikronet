//! Live updates: events the server pushes to every signed-in browser over the Server-Sent Events
//! stream at `/api/v1/events` (see [`crate::api::events`]). Push-only; browsers never send anything.

use chrono::Utc;
use serde_json::{Value, json};
use tokio::sync::broadcast;

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<String>,
    /// Set when the server shuts down: open streams end, so they don't hold up a graceful shutdown.
    closing: std::sync::Arc<tokio::sync::watch::Sender<bool>>,
    /// Open streams per user, so one caller can't hold an unbounded number of connections.
    open: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
}

/// Most streams one user may hold open. The browser shares one stream across its tabs, so this
/// leaves room for a few browsers and for reconnects the server hasn't noticed yet.
pub const MAX_STREAMS_PER_USER: usize = 8;

/// One open stream of a user; frees its place when dropped.
pub struct StreamSlot {
    open: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, usize>>>,
    who: String,
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(n) = open.get_mut(&self.who) {
            *n -= 1;
            if *n == 0 {
                open.remove(&self.who);
            }
        }
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Hub { tx, closing: std::sync::Arc::new(tokio::sync::watch::channel(false).0), open: Default::default() }
    }

    /// Broadcasts `event` to every open live-updates stream, as a ready Server-Sent Events frame.
    /// Serialized JSON has no raw line breaks, so the data always fits on one `data:` line.
    pub fn send(&self, event: &str, data: Value) {
        let data = crate::json::to_string(&data).unwrap_or_default();
        let _ = self.tx.send(format!("event: {event}\ndata: {data}\n\n"));
    }

    pub fn device_status_changed(&self, device_id: uuid::Uuid, name: &str, status: &str) {
        self.send("DeviceStatusChanged", json!({ "deviceId": device_id, "name": name, "status": status, "timestamp": Utc::now() }));
    }
    pub fn client_connected(&self, mac: &str, hostname: Option<&str>, ip: Option<&str>) {
        self.send("ClientConnected", json!({ "macAddress": mac, "hostname": hostname, "ipAddress": ip, "timestamp": Utc::now() }));
    }
    pub fn client_disconnected(&self, mac: &str, hostname: Option<&str>) {
        self.send("ClientDisconnected", json!({ "macAddress": mac, "hostname": hostname, "timestamp": Utc::now() }));
    }
    pub fn metrics_updated(&self, device_id: uuid::Uuid) {
        self.send("MetricsUpdated", json!({ "deviceId": device_id, "timestamp": Utc::now() }));
    }
    pub fn latency_alert(&self, host: &str, latency_ms: Option<f64>, is_timeout: bool) {
        self.send("LatencyAlert", json!({ "host": host, "latencyMs": latency_ms, "isTimeout": is_timeout, "timestamp": Utc::now() }));
    }
    pub fn alert_triggered(&self, event_type: &str, severity: &str, message: &str, link: &str) {
        self.send("AlertTriggered", json!({ "eventType": event_type, "severity": severity, "message": message, "link": link, "timestamp": Utc::now() }));
    }
    pub fn firmware_available(&self, version: &str, channel: &str) {
        self.send("FirmwareAvailable", json!({ "version": version, "channel": channel, "timestamp": Utc::now() }));
    }
    pub fn audit_event(&self, action: &str, entity_type: &str, username: Option<&str>) {
        self.send("AuditEvent", json!({ "action": action, "entityType": entity_type, "username": username, "timestamp": Utc::now() }));
    }

    pub fn subscribe(&self) -> broadcast::Receiver<String> {
        self.tx.subscribe()
    }

    /// Takes one of `who`'s [`MAX_STREAMS_PER_USER`] stream places; `None` when all are in use.
    pub fn open_stream(&self, who: String) -> Option<StreamSlot> {
        let mut open = self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = open.entry(who.clone()).or_default();
        if *n >= MAX_STREAMS_PER_USER {
            return None;
        }
        *n += 1;
        Some(StreamSlot { open: self.open.clone(), who })
    }

    /// Ends every open live-updates stream (server shutdown).
    pub fn close(&self) {
        self.closing.send_replace(true);
    }

    /// Resolves once [`Hub::close`] was called.
    pub fn closed(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        let mut rx = self.closing.subscribe();
        async move {
            let _ = rx.wait_for(|closing| *closing).await;
        }
    }
}
