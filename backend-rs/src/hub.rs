//! Minimal ASP.NET Core SignalR server (JSON hub protocol, WebSocket transport) for /hubs/network.
//! The hub is push-only: the server broadcasts events, clients never invoke methods.

use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::broadcast;

/// The hub's WebSocket endpoint.
pub const PATH: &str = "/hubs/network";

const RS: char = '\u{1e}';

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<String>,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Hub { tx }
    }

    pub fn send(&self, target: &str, arg: Value) {
        let frame = format!("{}{RS}", crate::json::to_string(&json!({ "type": 1, "target": target, "arguments": [arg] })).unwrap_or_default());
        let _ = self.tx.send(frame);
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
    pub fn metrics_updated(&self) {
        self.send("MetricsUpdated", json!({ "timestamp": Utc::now() }));
    }
    pub fn latency_alert(&self, host: &str, latency_ms: Option<f64>, is_timeout: bool) {
        self.send("LatencyAlert", json!({ "host": host, "latencyMs": latency_ms, "isTimeout": is_timeout, "timestamp": Utc::now() }));
    }
    pub fn alert_triggered(&self, event_type: &str, severity: &str, message: &str) {
        self.send("AlertTriggered", json!({ "eventType": event_type, "severity": severity, "message": message, "timestamp": Utc::now() }));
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
}

/// POST /hubs/network/negotiate
pub async fn negotiate(_v: crate::auth::Viewer) -> Response {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let token = uuid::Uuid::new_v4().simple().to_string();
    axum::Json(json!({
        "negotiateVersion": 1,
        "connectionId": id,
        "connectionToken": token,
        "availableTransports": [{ "transport": "WebSockets", "transferFormats": ["Text", "Binary"] }]
    }))
    .into_response()
}

/// GET /hubs/network (WebSocket upgrade)
pub async fn connect(hub: Hub, ws: Option<WebSocketUpgrade>) -> Response {
    match ws {
        Some(ws) => ws.on_upgrade(move |socket| run(socket, hub)),
        None => (axum::http::StatusCode::BAD_REQUEST, "Connection ID required").into_response(),
    }
}

async fn run(socket: WebSocket, hub: Hub) {
    let (mut sink, mut stream) = socket.split();

    // Handshake: {"protocol":"json","version":1}\x1e
    let handshake = tokio::time::timeout(Duration::from_secs(15), async {
        let mut buf = String::new();
        while let Some(Ok(msg)) = stream.next().await {
            match msg {
                Message::Text(t) => buf.push_str(&t),
                Message::Binary(b) => buf.push_str(&String::from_utf8_lossy(&b)),
                Message::Close(_) => return None,
                _ => continue,
            }
            if let Some(pos) = buf.find(RS) {
                return Some(buf[..pos].to_string());
            }
        }
        None
    })
    .await;
    let Ok(Some(hs)) = handshake else { return };
    let proto = serde_json::from_str::<Value>(&hs).ok().and_then(|v| v.get("protocol").and_then(|p| p.as_str()).map(str::to_string));
    if proto.as_deref() != Some("json") {
        let _ = sink
            .send(Message::Text(format!("{}{RS}", json!({ "error": "Requested protocol is not available." })).into()))
            .await;
        return;
    }
    if sink.send(Message::Text(format!("{{}}{RS}").into())).await.is_err() {
        return;
    }

    let mut rx = hub.subscribe();
    let mut ping = tokio::time::interval(Duration::from_secs(15));
    ping.tick().await;
    loop {
        tokio::select! {
            msg = rx.recv() => match msg {
                Ok(frame) => {
                    if sink.send(Message::Text(frame.into())).await.is_err() { break; }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            _ = ping.tick() => {
                if sink.send(Message::Text(format!("{{\"type\":6}}{RS}").into())).await.is_err() { break; }
            }
            incoming = stream.next() => match incoming {
                Some(Ok(Message::Text(t))) => {
                    for part in t.split(RS).filter(|p| !p.is_empty()) {
                        let v: Value = serde_json::from_str(part).unwrap_or(Value::Null);
                        match v.get("type").and_then(|t| t.as_i64()) {
                            Some(7) => return,
                            Some(1) => {
                                // No server methods: answer invocations that expect a result
                                if let Some(id) = v.get("invocationId").and_then(|i| i.as_str()) {
                                    let target = v.get("target").and_then(|t| t.as_str()).unwrap_or("");
                                    let frame = json!({ "type": 3, "invocationId": id, "error": format!("Failed to invoke '{target}' due to an error on the server.") });
                                    let _ = sink.send(Message::Text(format!("{frame}{RS}").into())).await;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
    }
}
