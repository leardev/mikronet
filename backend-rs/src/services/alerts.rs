//! Alert events → rule evaluation → email / webhook / Telegram notifications.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use chrono::Utc;
use dashmap::DashMap;
use parking_lot::Mutex;
use serde_json::json;
use sqlx::PgPool;

use crate::hub::Hub;
use crate::models::{AlertRule, Ts};

#[derive(Debug, Clone)]
pub struct AlertEvent {
    pub event_type: &'static str,
    pub message: String,
    pub target_id: Option<String>,
    pub timestamp: Ts,
    pub details: Option<String>,
    pub title: Option<String>,
    pub level: Option<f64>,
}

impl AlertEvent {
    pub fn display_title(&self) -> String {
        self.title.clone().unwrap_or_else(|| humanize(self.event_type))
    }
}

pub struct AlertService {
    db: PgPool,
    http: reqwest::Client,
    hub: Hub,
    queue: Mutex<Vec<AlertEvent>>,
    cooldowns: DashMap<String, Ts>,
    telegram_api: String,
}

pub async fn alert_settings(db: &PgPool) -> anyhow::Result<HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings" WHERE "Key" LIKE 'alert.%'"#)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

impl AlertService {
    pub fn new(db: PgPool, http: reqwest::Client, hub: Hub) -> Arc<Self> {
        Self::with_telegram_api(db, http, hub, "https://api.telegram.org")
    }

    /// Like [`AlertService::new`], sending Telegram messages to another Bot API base URL.
    pub fn with_telegram_api(db: PgPool, http: reqwest::Client, hub: Hub, telegram_api: impl Into<String>) -> Arc<Self> {
        Arc::new(AlertService {
            db,
            http,
            hub,
            queue: Mutex::new(vec![]),
            cooldowns: DashMap::new(),
            telegram_api: telegram_api.into(),
        })
    }

    pub fn enqueue(
        &self,
        event_type: &'static str,
        message: impl Into<String>,
        target_id: Option<String>,
        details: Option<String>,
        title: Option<String>,
        level: Option<f64>,
    ) {
        self.queue.lock().push(AlertEvent {
            event_type,
            message: message.into(),
            target_id,
            timestamp: Utc::now(),
            details,
            title,
            level,
        });
    }

    pub fn enqueue_simple(&self, event_type: &'static str, message: impl Into<String>, target_id: Option<String>) {
        self.enqueue(event_type, message, target_id, None, None, None);
    }

    pub async fn send_test(&self, channel: &str) -> anyhow::Result<()> {
        let settings = alert_settings(&self.db).await?;
        let evt = AlertEvent {
            event_type: "DeviceOnline",
            message: format!("Test alert from MikroNet at {}", Utc::now().format("%Y-%m-%d %H:%M:%SZ")),
            target_id: None,
            timestamp: Utc::now(),
            details: None,
            title: Some("Test Alert".into()),
            level: None,
        };
        self.dispatch(channel, &evt, &settings).await
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            if let Err(e) = self.process_queue().await {
                tracing::error!("Error processing alert queue: {e:#}");
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    /// Evaluates and dispatches everything queued so far (one pass of [`AlertService::run`]).
    pub async fn process_queue(&self) -> anyhow::Result<()> {
        let events: Vec<AlertEvent> = std::mem::take(&mut *self.queue.lock());
        if events.is_empty() {
            return Ok(());
        }
        let rules = sqlx::query_as::<_, AlertRule>(r#"SELECT * FROM "AlertRules" WHERE "Enabled""#).fetch_all(&self.db).await?;
        let settings = alert_settings(&self.db).await?;
        for evt in &events {
            for rule in rules.iter().filter(|r| r.event_type == evt.event_type) {
                if let (Some(level), Some(min)) = (evt.level, rule.threshold) {
                    if level < min {
                        continue;
                    }
                }
                let key = format!("{}:{}", rule.id, evt.target_id.as_deref().unwrap_or("global"));
                if let Some(last) = self.cooldowns.get(&key) {
                    if Utc::now() - *last < chrono::Duration::minutes(rule.cooldown_minutes as i64) {
                        continue;
                    }
                }
                let (delivered, error) = match self.dispatch(&rule.channel, evt, &settings).await {
                    Ok(()) => {
                        self.cooldowns.insert(key, Utc::now());
                        (true, None)
                    }
                    Err(e) => {
                        tracing::warn!("Failed to deliver alert via {}: {e:#}", rule.channel);
                        let m = e.to_string();
                        (false, Some(m.chars().take(500).collect::<String>()))
                    }
                };
                sqlx::query(
                    r#"INSERT INTO "AlertNotifications" ("AlertRuleId","EventType","Channel","Message","Delivered","Error","CreatedAt")
                       VALUES ($1,$2,$3,$4,$5,$6,$7)"#,
                )
                .bind(rule.id)
                .bind(evt.event_type)
                .bind(&rule.channel)
                .bind(evt.message.chars().take(500).collect::<String>())
                .bind(delivered)
                .bind(error)
                .bind(Utc::now())
                .execute(&self.db)
                .await?;
                self.hub.alert_triggered(evt.event_type, &evt.message);
            }
        }
        Ok(())
    }

    async fn dispatch(&self, channel: &str, evt: &AlertEvent, settings: &HashMap<String, String>) -> anyhow::Result<()> {
        match channel {
            "Email" => self.send_email(evt, settings).await,
            "Webhook" => self.send_webhook(evt, settings).await,
            "Telegram" => self.send_telegram(evt, settings).await,
            _ => Ok(()),
        }
    }

    async fn send_email(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let host = s.get("alert.smtp.host").ok_or_else(|| anyhow!("SMTP host not configured"))?;
        let from = s.get("alert.smtp.from").ok_or_else(|| anyhow!("SMTP from address not configured"))?;
        let to = s.get("alert.email.to").ok_or_else(|| anyhow!("Email recipient not configured"))?;
        send_mail(s, host, from, to, &format!("[MikroNet] {}", evt.display_title()), &build_plain_body(evt), false).await
    }

    async fn send_webhook(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let url = s.get("alert.webhook.url").ok_or_else(|| anyhow!("Webhook URL not configured"))?;
        let payload = json!({
            "text": build_plain_body(evt),
            "title": evt.display_title(),
            "eventType": evt.event_type,
            "message": evt.message,
            "details": evt.details,
            "source": "MikroNet",
            "timestamp": Utc::now(),
        });
        let resp = self.http.post(url).json(&payload).send().await?;
        if !resp.status().is_success() {
            bail!("Response status code does not indicate success: {}", resp.status());
        }
        Ok(())
    }

    async fn send_telegram(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let token = s.get("alert.telegram.botToken").ok_or_else(|| anyhow!("Telegram bot token not configured"))?;
        let chat = s.get("alert.telegram.chatId").ok_or_else(|| anyhow!("Telegram chat ID not configured"))?;
        let mut text = format!("{} <b>{}</b>\n{}", emoji_for(evt.event_type), html_escape(&evt.display_title()), html_escape(&evt.message));
        if let Some(d) = evt.details.as_ref().filter(|d| !d.trim().is_empty()) {
            text.push_str(&format!("\n<pre>{}</pre>", html_escape(d)));
        }
        let resp = self
            .http
            .post(format!("{}/bot{token}/sendMessage", self.telegram_api))
            .json(&json!({ "chat_id": chat, "text": text, "parse_mode": "HTML" }))
            .send()
            .await?;
        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            bail!("Telegram API error ({code}): {body}");
        }
        Ok(())
    }
}

/// Sends a mail with the alert.smtp.* settings (STARTTLS when alert.smtp.ssl is true).
pub async fn send_mail(
    s: &HashMap<String, String>,
    host: &str,
    from: &str,
    to: &str,
    subject: &str,
    body: &str,
    html: bool,
) -> anyhow::Result<()> {
    use lettre::message::header::ContentType;
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

    let port: u16 = s.get("alert.smtp.port").map(String::as_str).unwrap_or("587").parse().context("invalid SMTP port")?;
    let username = s.get("alert.smtp.username").cloned().unwrap_or_default();
    let password = s.get("alert.smtp.password").cloned().unwrap_or_default();
    let ssl = s.get("alert.smtp.ssl").map(String::as_str).unwrap_or("true") == "true";
    let mut b = Message::builder().from(from.parse()?).subject(subject);
    for r in to.split([',', ';']).map(str::trim).filter(|r| !r.is_empty()) {
        b = b.to(r.parse()?);
    }
    let msg = b
        .header(if html { ContentType::TEXT_HTML } else { ContentType::TEXT_PLAIN })
        .body(body.to_string())?;
    let mut t = if ssl {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
    }
    .port(port)
    .timeout(Some(Duration::from_secs(100)));
    if !username.is_empty() {
        t = t.credentials(Credentials::new(username, password));
    }
    t.build().send(msg).await?;
    Ok(())
}

fn build_plain_body(evt: &AlertEvent) -> String {
    match evt.details.as_ref().filter(|d| !d.trim().is_empty()) {
        Some(d) => format!("{}\n\n{}", evt.message, d),
        None => evt.message.clone(),
    }
}

pub fn html_escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "WatchdogDnsChanged" → "Watchdog DNS Changed"
pub fn humanize(event_type: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = event_type.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && c.is_ascii_uppercase() && chars[i - 1].is_ascii_lowercase() {
            out.push(' ');
        }
        out.push(*c);
    }
    out.replace("Dns", "DNS").replace("Cpu", "CPU").replace("Ids ", "IDS ")
}

fn emoji_for(t: &str) -> &'static str {
    match t {
        "DeviceOffline" => "🔴",
        "DeviceOnline" => "🟢",
        "HighCpu" => "🔥",
        "HighMemory" => "🧠",
        "HighLatency" => "🐢",
        "LatencyTimeout" => "⏱",
        "NewClient" => "📱",
        "FirmwareAvailable" => "⬆️",
        "WatchdogDnsChanged" => "🌐",
        "WatchdogLatencyChanged" => "📈",
        "WatchdogUnreachable" => "🚫",
        "WatchdogRecovered" => "✅",
        "IdsIncident" => "🛡",
        _ => "🔔",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn humanize() {
        assert_eq!(super::humanize("WatchdogDnsChanged"), "Watchdog DNS Changed");
        assert_eq!(super::humanize("HighCpu"), "High CPU");
        assert_eq!(super::humanize("IdsIncident"), "IDS Incident");
    }

    #[test]
    fn humanize_splits_enum_names() {
        assert_eq!(super::humanize("DeviceOffline"), "Device Offline");
    }
}
