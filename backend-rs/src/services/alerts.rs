//! Alert events → rule evaluation → email / webhook / Telegram notifications.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::anyhow;
use chrono::Utc;
use dashmap::DashMap;
use parking_lot::Mutex;
use serde_json::json;
use sqlx::PgPool;

use crate::hub::Hub;
use crate::ids::models::severity_name;
use crate::models::{ALERT_EVENT_TYPES, AlertRule, Ts};
use crate::services::dataprotection::CredentialProtection;
use crate::services::notify::details_url;

#[derive(Debug, Clone)]
pub struct AlertEvent {
    pub event_type: &'static str,
    pub message: String,
    pub target_id: Option<String>,
    pub timestamp: Ts,
    pub details: Option<String>,
    pub title: Option<String>,
    pub level: Option<f64>,
    /// Where MikroNet shows the details, when the target alone does not tell (an IDS incident's id).
    pub link: Option<String>,
}

impl AlertEvent {
    /// The device the event is about: targets are "<device id>" or "<device id>:<area>:<item>". The ids of
    /// watchdog targets look the same but never equal a device's.
    pub fn device_id(&self) -> Option<uuid::Uuid> {
        self.target_id.as_deref()?.split(':').next()?.parse().ok()
    }

    /// The page of MikroNet's web interface with this event's details. Problems are found by their key and the
    /// event's time when the link is opened, because an alert can be sent before its problem is recorded.
    pub fn path(&self) -> String {
        if let Some(link) = &self.link {
            return link.clone();
        }
        let target = self.target_id.as_deref().unwrap_or_default();
        let target = target.strip_suffix(":recovery").unwrap_or(target);
        let enc = |v: &str| urlencoding::encode(v).into_owned();
        let problem = |key: &str| format!("/problems?key={}&at={}", enc(key), self.timestamp.timestamp());
        match self.event_type {
            "FirmwareAvailable" => "/devices".into(),
            "AppUpdateAvailable" => "/settings".into(),
            // Without a target (a test message) there is nothing to look up
            _ if target.is_empty() => "/problems".into(),
            "IdsIncident" => "/security".into(),
            "NewClient" => format!("/clients?q={}", enc(target.trim_start_matches("client:"))),
            // "<device id>:upload:<MAC>"
            "UploadAnomaly" => target.splitn(3, ':').nth(2).map_or_else(|| "/clients".into(), |mac| format!("/clients?q={}", enc(mac))),
            // The device page shows the load and the certificate to review
            "HighCpu" | "HighMemory" | "TlsCertificateChanged" => self.device_id().map_or_else(|| "/devices".into(), |d| format!("/devices/{d}")),
            "HighLatency" => "/".into(),
            // The target's changes, in a time range that reaches back to this one
            "WatchdogDnsChanged" | "WatchdogLatencyChanged" => format!("/watchdog?target={}&at={}", enc(target), self.timestamp.timestamp()),
            "DeviceOffline" | "DeviceOnline" => problem(&format!("device:{target}")),
            "WatchdogUnreachable" | "WatchdogRecovered" => problem(&format!("watchdog:{target}")),
            // The target is the problem's key: "latency:<id>", "internet" or "<device id>:<area>:<item>"
            "LatencyTimeout" | "InternetDown" | "HardwareHealth" | "PoeFault" | "OpticsOutOfRange" | "VpnPeerDown" | "RoutingPeerDown"
            | "InterfaceErrors" | "LinkFlap" | "DuplicateIp" | "RogueDhcp" | "LinkSpeedDrop"
                if target == crate::services::problems::INTERNET || target.contains(':') =>
            {
                problem(target)
            }
            _ => "/problems".into(),
        }
    }

    pub fn display_title(&self) -> String {
        self.title.clone().unwrap_or_else(|| humanize(self.event_type))
    }

    /// "success" | "info" | "warning" | "critical", ranked like the problems they report.
    pub fn severity(&self) -> &'static str {
        // Recoveries share the event type of the problem and differ in their target
        if self.target_id.as_deref().is_some_and(|t| t.ends_with(":recovery")) {
            return "success";
        }
        match self.event_type {
            "DeviceOnline" | "WatchdogRecovered" => "success",
            "NewClient" | "FirmwareAvailable" | "AppUpdateAvailable" => "info",
            "DeviceOffline" | "InternetDown" => "critical",
            "IdsIncident" => severity_name(self.level.unwrap_or_default() as i32),
            // Device insights: warning = 1, critical = 2. Other events' levels are measurements (ms, %).
            "HardwareHealth" | "PoeFault" | "OpticsOutOfRange" | "VpnPeerDown" | "RoutingPeerDown" | "TlsCertificateChanged"
            | "InterfaceErrors" | "LinkFlap" | "DuplicateIp" | "RogueDhcp"
                if self.level.is_some_and(|l| l >= 2.0) =>
            {
                "critical"
            }
            _ => "warning",
        }
    }
}

pub struct AlertService {
    db: PgPool,
    http: reqwest::Client,
    hub: Hub,
    creds: Arc<CredentialProtection>,
    queue: Mutex<Vec<AlertEvent>>,
    cooldowns: DashMap<String, Ts>,
    /// Channels that just failed, and when to try them again.
    paused: DashMap<String, Ts>,
    telegram_api: String,
    pushover_api: String,
}

/// Retried failures are given up after this long.
const RETRY_FOR_HOURS: i64 = 24;
const CHANNEL_PAUSE_SECS: i64 = 15;
/// Events kept in memory while the database is unavailable.
const MAX_QUEUED: usize = 5000;
/// A delivery this much later than the event says when the event happened.
const LATE_AFTER_SECS: i64 = 120;

/// Wait before the next try after `attempts` earlier ones: 30 s, 1 min, 2 min, then every 5 min.
fn retry_delay(attempts: i32) -> chrono::Duration {
    chrono::Duration::seconds([30, 60, 120].get(attempts.max(0) as usize).copied().unwrap_or(300))
}

/// Minimum level of rules saved without a threshold.
pub fn default_threshold(event_type: &str) -> Option<f64> {
    match event_type {
        // ms
        "HighLatency" => Some(100.0),
        // MB uploaded in the last hour
        "UploadAnomaly" => Some(crate::services::network_alerts::upload::DEFAULT_THRESHOLD_MB),
        _ => None,
    }
}

/// A failure that trying again cannot fix (missing settings, rejected request).
#[derive(Debug)]
struct Permanent(String);

impl std::fmt::Display for Permanent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Permanent {}

pub(crate) fn permanent(msg: impl Into<String>) -> anyhow::Error {
    Permanent(msg.into()).into()
}

/// An HTTP error response; only timeouts, rate limits and server errors are worth retrying.
pub(crate) fn http_failure(status: reqwest::StatusCode, msg: String) -> anyhow::Error {
    if status.is_server_error() || matches!(status.as_u16(), 408 | 429) { anyhow!(msg) } else { permanent(msg) }
}

/// A saved notification waiting for delivery.
#[derive(sqlx::FromRow)]
#[sqlx(rename_all = "PascalCase")]
struct PendingNotification {
    id: i64,
    event_type: String,
    channel: String,
    message: String,
    created_at: Ts,
    payload: Option<serde_json::Value>,
    attempts: i32,
}

impl PendingNotification {
    fn event(&self) -> Option<AlertEvent> {
        let text = |k: &str| self.payload.as_ref().and_then(|p| p[k].as_str()).map(str::to_string);
        let mut details = text("details");
        if Utc::now() - self.created_at > chrono::Duration::seconds(LATE_AFTER_SECS) {
            let late = format!("Delayed alert: this happened at {}.", self.created_at.format("%Y-%m-%d %H:%M:%SZ"));
            details = Some(match details.filter(|d| !d.trim().is_empty()) {
                Some(d) => format!("{late}\n{d}"),
                None => late,
            });
        }
        Some(AlertEvent {
            event_type: ALERT_EVENT_TYPES.iter().find(|t| **t == self.event_type)?,
            message: text("message").unwrap_or_else(|| self.message.clone()),
            // Kept for the severity: a recovery, an IDS incident's level
            target_id: text("targetId"),
            timestamp: self.created_at,
            details,
            title: text("title"),
            level: self.payload.as_ref().and_then(|p| p["level"].as_f64()),
            link: text("link"),
        })
    }
}

/// Alert settings that hold a password, a token or a URL with a secret in it: encrypted in the database,
/// masked in the settings API and left out of exports without sign-in.
pub fn is_secret_key(k: &str) -> bool {
    k.starts_with("alert.")
        && (k.contains("password") || k.contains("token") || k.contains("Token") || k == "alert.pushover.userKey" || k == "alert.webhook.url" || k == "alert.ntfy.topic")
}

const SEALED_PREFIX: &str = "enc:";

/// The encrypted part of a stored secret; `None` for one in plain text, which may start with the prefix too.
fn sealed_part(stored: &str) -> Option<&str> {
    stored.strip_prefix(SEALED_PREFIX).filter(|s| !CredentialProtection::is_legacy(s))
}

/// A setting's value as it is stored: secrets encrypted, others (and empty ones) as they are.
pub fn seal_setting(creds: &CredentialProtection, key: &str, value: &str) -> anyhow::Result<String> {
    if !is_secret_key(key) || value.is_empty() {
        return Ok(value.to_string());
    }
    let sealed = creds.protect(value);
    anyhow::ensure!(!sealed.is_empty(), "{key} could not be encrypted");
    Ok(format!("{SEALED_PREFIX}{sealed}"))
}

/// The value of a stored setting. Secrets saved before they were encrypted are returned as they are; one that
/// can't be decrypted (a lost key ring) counts as empty.
pub fn open_setting(creds: &CredentialProtection, key: &str, stored: String) -> String {
    match sealed_part(&stored) {
        Some(sealed) if is_secret_key(key) => creds.unprotect(sealed),
        _ => stored,
    }
}

/// Encrypts the secrets that earlier versions stored in plain text.
pub async fn seal_stored_secrets(db: &PgPool, creds: &CredentialProtection) -> anyhow::Result<usize> {
    let mut n = 0;
    for (k, v) in crate::services::settings::with_prefix(db, "alert.").await? {
        if is_secret_key(&k) && !v.is_empty() && sealed_part(&v).is_none() {
            crate::services::settings::upsert(db, &k, &seal_setting(creds, &k, &v)?).await?;
            n += 1;
        }
    }
    Ok(n)
}

pub async fn alert_settings(db: &PgPool, creds: &CredentialProtection) -> anyhow::Result<HashMap<String, String>> {
    let stored = crate::services::settings::with_prefix(db, "alert.").await?;
    Ok(stored.into_iter().map(|(k, v)| (k.clone(), open_setting(creds, &k, v))).collect())
}

/// Whether going from the settings `old` to `new` would send the stored SMTP password somewhere it wasn't
/// entered for: to another server, or unencrypted. Without encryption nothing proves that the server is the
/// same one, so another port counts as another server then.
pub fn moves_smtp_password(old: &HashMap<String, String>, new: &HashMap<String, String>) -> bool {
    let get = |s: &HashMap<String, String>, k: &str| s.get(k).map(|v| v.trim().to_ascii_lowercase()).unwrap_or_default();
    let plain_port = |s: &HashMap<String, String>| match smtp_connection(s) {
        Ok((SmtpEncryption::None, port)) => Some(port),
        _ => None,
    };
    !get(old, "alert.smtp.password").is_empty()
        && (get(old, "alert.smtp.host") != get(new, "alert.smtp.host") || plain_port(new).is_some_and(|p| plain_port(old) != Some(p)))
}

impl AlertService {
    pub fn new(db: PgPool, http: reqwest::Client, hub: Hub, creds: Arc<CredentialProtection>) -> Arc<Self> {
        Self::with_telegram_api(db, http, hub, creds, "https://api.telegram.org")
    }

    /// Like [`AlertService::new`], sending Telegram messages to another Bot API base URL.
    pub fn with_telegram_api(
        db: PgPool,
        http: reqwest::Client,
        hub: Hub,
        creds: Arc<CredentialProtection>,
        telegram_api: impl Into<String>,
    ) -> Arc<Self> {
        Self::with_api_bases(db, http, hub, creds, telegram_api.into(), crate::services::notify::PUSHOVER_API.into())
    }

    /// Like [`AlertService::new`], sending Telegram and Pushover messages to other API base URLs.
    pub fn with_api_bases(
        db: PgPool,
        http: reqwest::Client,
        hub: Hub,
        creds: Arc<CredentialProtection>,
        telegram_api: String,
        pushover_api: String,
    ) -> Arc<Self> {
        Arc::new(AlertService {
            db,
            http,
            hub,
            creds,
            queue: Mutex::new(vec![]),
            cooldowns: DashMap::new(),
            paused: DashMap::new(),
            telegram_api,
            pushover_api,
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
        self.enqueue_event(AlertEvent {
            event_type,
            message: message.into(),
            target_id,
            timestamp: Utc::now(),
            details,
            title,
            level,
            link: None,
        });
    }

    pub fn enqueue_event(&self, evt: AlertEvent) {
        self.queue.lock().push(evt);
    }

    pub fn enqueue_simple(&self, event_type: &'static str, message: impl Into<String>, target_id: Option<String>) {
        self.enqueue(event_type, message, target_id, None, None, None);
    }

    pub async fn send_test(&self, channel: &str) -> anyhow::Result<()> {
        let settings = alert_settings(&self.db, &self.creds).await?;
        let evt = AlertEvent {
            event_type: "DeviceOnline",
            message: format!("Test alert from MikroNet at {}", Utc::now().format("%Y-%m-%d %H:%M:%SZ")),
            target_id: None,
            timestamp: Utc::now(),
            details: None,
            title: Some("Test Alert".into()),
            level: None,
            link: None,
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

    /// One pass of [`AlertService::run`]: matches queued events against the rules, saves a notification
    /// for each match, then delivers everything that is due (new ones and retries).
    pub async fn process_queue(&self) -> anyhow::Result<()> {
        let mut events = std::mem::take(&mut *self.queue.lock()).into_iter();
        let accepted = async {
            if events.len() == 0 {
                return Ok(());
            }
            let rules = sqlx::query_as::<_, AlertRule>(r#"SELECT * FROM "AlertRules" WHERE "Enabled""#).fetch_all(&self.db).await?;
            let maintenance = crate::services::maintenance::active(&self.db, Utc::now()).await?;
            while let Some(evt) = events.as_slice().first() {
                if !maintenance.silences(evt) {
                    self.accept(evt, &rules).await?;
                }
                events.next();
            }
            Ok(())
        }
        .await;
        if accepted.is_err() {
            // The database is unavailable: keep what was not saved, in order, for the next pass
            let mut q = self.queue.lock();
            let newer = std::mem::take(&mut *q);
            q.extend(events);
            q.extend(newer);
            let excess = q.len().saturating_sub(MAX_QUEUED);
            q.drain(..excess);
        }
        accepted.and(self.deliver_due().await)
    }

    /// Saves a notification for every rule the event matches. The cooldown starts here rather than on
    /// delivery, so a problem that persists while the channel is unreachable is queued once.
    async fn accept(&self, evt: &AlertEvent, rules: &[AlertRule]) -> anyhow::Result<()> {
        let mut keys = vec![];
        let mut tx = self.db.begin().await?;
        for rule in rules.iter().filter(|r| r.event_type == evt.event_type) {
            if let (Some(level), Some(min)) = (evt.level, rule.threshold.or(default_threshold(evt.event_type)))
                && level < min
            {
                continue;
            }
            let key = format!("{}:{}", rule.id, evt.target_id.as_deref().unwrap_or("global"));
            if let Some(last) = self.cooldowns.get(&key)
                && Utc::now() - *last < chrono::Duration::minutes(rule.cooldown_minutes as i64)
            {
                continue;
            }
            // Found again by every check until the update is installed, also after a restart: once per release
            if evt.event_type == "AppUpdateAvailable"
                && sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "AlertNotifications" WHERE "AlertRuleId" = $1 AND "EventType" = $2 AND "Message" = $3)"#)
                    .bind(rule.id)
                    .bind(evt.event_type)
                    .bind(&evt.message)
                    .fetch_one(&mut *tx)
                    .await?
            {
                continue;
            }
            sqlx::query(
                r#"INSERT INTO "AlertNotifications" ("AlertRuleId","EventType","Channel","Message","Delivered","CreatedAt","Payload","NextAttemptAt","Link")
                   VALUES ($1,$2,$3,$4,FALSE,$5,$6,$5,$7)"#,
            )
            .bind(rule.id)
            .bind(evt.event_type)
            .bind(&rule.channel)
            .bind(evt.message.chars().take(500).collect::<String>())
            .bind(evt.timestamp)
            .bind(json!({ "message": evt.message, "details": evt.details, "title": evt.title, "targetId": evt.target_id, "level": evt.level, "link": evt.link }))
            .bind(evt.path())
            .execute(&mut *tx)
            .await?;
            keys.push(key);
        }
        tx.commit().await?;
        for key in keys {
            self.cooldowns.insert(key, Utc::now());
            self.hub.alert_triggered(evt.event_type, evt.severity(), &evt.message, &evt.path());
        }
        Ok(())
    }

    async fn deliver_due(&self) -> anyhow::Result<()> {
        let now = Utc::now();
        let paused: Vec<String> = self.paused.iter().filter(|p| now < *p.value()).map(|p| p.key().clone()).collect();
        // Fewest attempts first, so one message a server keeps rejecting cannot hold up the others
        let due = sqlx::query_as::<_, PendingNotification>(
            r#"SELECT "Id","EventType","Channel","Message","CreatedAt","Payload","Attempts" FROM "AlertNotifications"
               WHERE "NextAttemptAt" <= $1 AND "Channel" <> ALL($2) ORDER BY "Attempts", "Id" LIMIT 100"#,
        )
        .bind(now)
        .bind(paused)
        .fetch_all(&self.db)
        .await?;
        if due.is_empty() {
            return Ok(());
        }
        let settings = alert_settings(&self.db, &self.creds).await?;
        let mut channels: HashMap<&str, Vec<&PendingNotification>> = HashMap::new();
        for n in &due {
            channels.entry(n.channel.as_str()).or_default().push(n);
        }
        // Channels are independent: a mail server that times out must not delay Telegram
        let results = futures::future::join_all(channels.into_iter().map(|(c, list)| self.deliver_channel(c, list, &settings))).await;
        results.into_iter().collect()
    }

    async fn deliver_channel(&self, channel: &str, list: Vec<&PendingNotification>, settings: &HashMap<String, String>) -> anyhow::Result<()> {
        for n in list {
            let Some(evt) = n.event() else {
                self.finish(n.id, Some("Unknown event type")).await?;
                continue;
            };
            let Err(e) = self.dispatch(channel, &evt, settings).await else {
                self.finish(n.id, None).await?;
                if n.attempts > 0 {
                    // The channel is back: do not make the rest of the backlog wait out its backoff
                    sqlx::query(r#"UPDATE "AlertNotifications" SET "NextAttemptAt" = $2 WHERE "Channel" = $1 AND "NextAttemptAt" > $2"#)
                        .bind(channel)
                        .bind(Utc::now())
                        .execute(&self.db)
                        .await?;
                }
                continue;
            };
            tracing::warn!("Failed to deliver alert via {channel}: {e:#}");
            let text: String = e.to_string().chars().take(500).collect();
            let give_up = e.downcast_ref::<Permanent>().is_some() || Utc::now() - n.created_at > chrono::Duration::hours(RETRY_FOR_HOURS);
            if give_up {
                self.finish(n.id, Some(&text)).await?;
                continue;
            }
            let now = Utc::now();
            sqlx::query(r#"UPDATE "AlertNotifications" SET "Attempts" = "Attempts" + 1, "Error" = $2, "NextAttemptAt" = $3 WHERE "Id" = $1"#)
                .bind(n.id)
                .bind(text)
                .bind(now + retry_delay(n.attempts))
                .execute(&self.db)
                .await?;
            // Probably unreachable for every message: give the channel a break instead of timing out on each
            self.paused.insert(channel.to_string(), now + chrono::Duration::seconds(CHANNEL_PAUSE_SECS));
            break;
        }
        Ok(())
    }

    /// Ends a notification: delivered, or failed for good with `error`.
    async fn finish(&self, id: i64, error: Option<&str>) -> anyhow::Result<()> {
        sqlx::query(
            r#"UPDATE "AlertNotifications" SET "Attempts" = "Attempts" + 1, "Delivered" = $2, "Error" = $3, "NextAttemptAt" = NULL,
               "Payload" = NULL, "DeliveredAt" = CASE WHEN $2 THEN $4 END WHERE "Id" = $1"#,
        )
        .bind(id)
        .bind(error.is_none())
        .bind(error)
        .bind(Utc::now())
        .execute(&self.db)
        .await?;
        Ok(())
    }

    async fn dispatch(&self, channel: &str, evt: &AlertEvent, settings: &HashMap<String, String>) -> anyhow::Result<()> {
        match channel {
            "Email" => self.send_email(evt, settings).await,
            "Webhook" => self.send_webhook(evt, settings).await,
            "Telegram" => self.send_telegram(evt, settings).await,
            "Ntfy" | "Gotify" | "Pushover" => crate::services::notify::send(channel, evt, settings, &self.pushover_api).await,
            _ => Ok(()),
        }
    }

    async fn send_email(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let host = s.get("alert.smtp.host").ok_or_else(|| permanent("SMTP host not configured"))?;
        let from = s.get("alert.smtp.from").ok_or_else(|| permanent("SMTP from address not configured"))?;
        let to = s.get("alert.email.to").ok_or_else(|| permanent("Email recipient not configured"))?;
        send_mail(s, host, from, to, &format!("[MikroNet] {}", evt.display_title()), &body_with_link(evt, s), false).await
    }

    async fn send_webhook(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let url = s.get("alert.webhook.url").ok_or_else(|| permanent("Webhook URL not configured"))?;
        let payload = json!({
            // Chat tools read only this field, so the link is part of it
            "text": body_with_link(evt, s),
            "title": evt.display_title(),
            "eventType": evt.event_type,
            "message": evt.message,
            "details": evt.details,
            "source": "MikroNet",
            "url": details_url(evt, s),
            "timestamp": Utc::now(),
        });
        // Webhook URLs carry their secret, and the error is shown to viewers
        let resp = self.http.post(url).json(&payload).send().await.map_err(reqwest::Error::without_url)?;
        if !resp.status().is_success() {
            return Err(http_failure(resp.status(), format!("Response status code does not indicate success: {}", resp.status())));
        }
        Ok(())
    }

    async fn send_telegram(&self, evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<()> {
        let token = s.get("alert.telegram.botToken").ok_or_else(|| permanent("Telegram bot token not configured"))?;
        let chat = s.get("alert.telegram.chatId").ok_or_else(|| permanent("Telegram chat ID not configured"))?;
        let mut text = format!("{} <b>{}</b>\n{}", emoji_for(evt.event_type), html_escape(&evt.display_title()), html_escape(&evt.message));
        if let Some(d) = evt.details.as_ref().filter(|d| !d.trim().is_empty()) {
            text.push_str(&format!("\n<pre>{}</pre>", html_escape(d)));
        }
        if let Some(url) = details_url(evt, s) {
            text.push_str(&format!("\n<a href=\"{}\">Show details in MikroNet</a>", html_escape(&url)));
        }
        let resp = self
            .http
            .post(format!("{}/bot{token}/sendMessage", self.telegram_api))
            .json(&json!({ "chat_id": chat, "text": text, "parse_mode": "HTML" }))
            .send()
            .await
            // The URL contains the bot token, and the error is shown to viewers
            .map_err(reqwest::Error::without_url)?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(http_failure(status, format!("Telegram API error ({}): {body}", status.as_u16())));
        }
        Ok(())
    }
}

/// How the connection to the SMTP server is encrypted (`alert.smtp.encryption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpEncryption {
    /// Upgrade a plain connection with STARTTLS (usually port 587); fails if the server can't.
    StartTls,
    /// TLS from the first byte (usually port 465).
    Tls,
    /// No encryption: mail and password travel in plain text.
    None,
}

/// The encryption and port from the settings. Before `alert.smtp.encryption` existed, `alert.smtp.ssl`
/// chose between STARTTLS ("true", the default) and none; an empty port means the encryption's usual one.
pub fn smtp_connection(s: &HashMap<String, String>) -> anyhow::Result<(SmtpEncryption, u16)> {
    let encryption = match s.get("alert.smtp.encryption").map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("tls") => SmtpEncryption::Tls,
        Some("none") => SmtpEncryption::None,
        Some("starttls") => SmtpEncryption::StartTls,
        Some("") | None => match s.get("alert.smtp.ssl").map(String::as_str) {
            Some("false") => SmtpEncryption::None,
            _ => SmtpEncryption::StartTls,
        },
        Some(other) => return Err(permanent(format!("Unknown SMTP encryption '{other}'"))),
    };
    let port = match s.get("alert.smtp.port").map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => p.parse().map_err(|_| permanent("invalid SMTP port"))?,
        None if encryption == SmtpEncryption::Tls => 465,
        None => 587,
    };
    Ok((encryption, port))
}

/// Sends a mail with the alert.smtp.* settings.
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

    let (encryption, port) = smtp_connection(s)?;
    let username = s.get("alert.smtp.username").cloned().unwrap_or_default();
    let password = s.get("alert.smtp.password").cloned().unwrap_or_default();

    let mut b = Message::builder().from(from.parse().map_err(|e| permanent(format!("Invalid sender address: {e}")))?).subject(subject);
    for r in to.split([',', ';']).map(str::trim).filter(|r| !r.is_empty()) {
        b = b.to(r.parse().map_err(|e| permanent(format!("Invalid recipient address {r}: {e}")))?);
    }
    let msg = b
        .header(if html { ContentType::TEXT_HTML } else { ContentType::TEXT_PLAIN })
        .body(body.to_string())?;

    let mut t = match encryption {
        SmtpEncryption::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host)?,
        SmtpEncryption::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host)?,
        SmtpEncryption::None => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host),
    }
    .port(port)
    .timeout(Some(Duration::from_secs(100)));
    if !username.is_empty() {
        t = t.credentials(Credentials::new(username, password));
    }
    t.build().send(msg).await.map_err(|e| if e.is_permanent() { permanent(e.to_string()) } else { e.into() })?;
    Ok(())
}

pub(crate) fn build_plain_body(evt: &AlertEvent) -> String {
    match evt.details.as_ref().filter(|d| !d.trim().is_empty()) {
        Some(d) => format!("{}\n\n{}", evt.message, d),
        None => evt.message.clone(),
    }
}

/// The plain body followed by the link to the details, for channels that show nothing but the text.
fn body_with_link(evt: &AlertEvent, s: &HashMap<String, String>) -> String {
    let mut body = build_plain_body(evt);
    if let Some(url) = details_url(evt, s) {
        body.push_str(&format!("\n\nDetails: {url}"));
    }
    body
}

pub fn html_escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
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
        "FirmwareAvailable" | "AppUpdateAvailable" => "⬆️",
        "WatchdogDnsChanged" => "🌐",
        "WatchdogLatencyChanged" => "📈",
        "WatchdogUnreachable" => "🚫",
        "WatchdogRecovered" => "✅",
        "IdsIncident" => "🛡",
        "HardwareHealth" => "🌡",
        "TlsCertificateChanged" => "🔐",
        "InternetDown" => "🌍",
        "InterfaceErrors" => "⚠️",
        "LinkFlap" => "🔌",
        "DuplicateIp" => "👥",
        "RogueDhcp" => "🚨",
        "UploadAnomaly" => "📤",
        "LinkSpeedDrop" => "🐢",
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

    #[test]
    fn severity() {
        let of = |event_type, target: &str, level| {
            super::AlertEvent {
                event_type,
                message: String::new(),
                target_id: Some(target.into()),
                timestamp: chrono::Utc::now(),
                details: None,
                title: None,
                level,
                link: None,
            }
            .severity()
        };
        assert_eq!(of("DeviceOffline", "d", None), "critical");
        assert_eq!(of("DeviceOnline", "d", None), "success");
        assert_eq!(of("InternetDown", "internet", None), "critical");
        assert_eq!(of("InternetDown", "internet:recovery", None), "success");
        assert_eq!(of("HardwareHealth", "d:hardware:fan", Some(1.0)), "warning");
        assert_eq!(of("HardwareHealth", "d:hardware:fan", Some(2.0)), "critical");
        assert_eq!(of("IdsIncident", "k", Some(1.0)), "info");
        assert_eq!(of("IdsIncident", "k", Some(2.0)), "warning");
        assert_eq!(of("IdsIncident", "k", Some(3.0)), "critical");
        // The level is in ms
        assert_eq!(of("HighLatency", "latency:1", Some(250.0)), "warning");
        assert_eq!(of("NewClient", "client:1", None), "info");
        assert_eq!(of("RogueDhcp", "d:dhcp:bridge|AA", Some(2.0)), "critical");
        assert_eq!(of("DuplicateIp", "d:ip_conflict:10.0.0.5", Some(1.0)), "warning");
        assert_eq!(of("LinkFlap", "d:link_flap:ether1:recovery", None), "success");
        // The level is in MB
        assert_eq!(of("UploadAnomaly", "d:upload:AA", Some(5000.0)), "warning");
        assert_eq!(of("LinkSpeedDrop", "d:link_speed:ether1", Some(1.0)), "warning");
    }
}

#[cfg(test)]
mod path_tests {
    use super::AlertEvent;

    fn path(event_type: &'static str, target: Option<&str>) -> String {
        let evt = AlertEvent {
            event_type,
            message: String::new(),
            target_id: target.map(str::to_string),
            timestamp: chrono::DateTime::from_timestamp(1_766_224_800, 0).unwrap(),
            details: None,
            title: None,
            level: None,
            link: None,
        };
        evt.path()
    }

    #[test]
    fn problems_are_found_by_key_and_time() {
        let d = "6f1c2d4e-0000-4000-8000-000000000001";
        let at = "&at=1766224800";
        assert_eq!(path("DeviceOffline", Some(d)), format!("/problems?key=device%3A{d}{at}"));
        assert_eq!(path("DeviceOnline", Some(d)), format!("/problems?key=device%3A{d}{at}"));
        // Recoveries open the problem they end; item names are encoded
        assert_eq!(path("VpnPeerDown", Some(&format!("{d}:vpn:wg home:recovery"))), format!("/problems?key={d}%3Avpn%3Awg%20home{at}"));
        assert_eq!(path("DuplicateIp", Some(&format!("{d}:ip_conflict:fe80::1"))), format!("/problems?key={d}%3Aip_conflict%3Afe80%3A%3A1{at}"));
        assert_eq!(path("InternetDown", Some("internet:recovery")), format!("/problems?key=internet{at}"));
        assert_eq!(path("WatchdogUnreachable", Some(d)), format!("/problems?key=watchdog%3A{d}{at}"));
        assert_eq!(path("LatencyTimeout", Some("latency:7")), format!("/problems?key=latency%3A7{at}"));
        assert_eq!(path("RogueDhcp", Some(&format!("{d}:dhcp:bridge|AA"))), format!("/problems?key={d}%3Adhcp%3Abridge%7CAA{at}"));
        assert_eq!(path("LinkFlap", Some(&format!("{d}:link_flap:ether1"))), format!("/problems?key={d}%3Alink_flap%3Aether1{at}"));
    }

    #[test]
    fn a_target_that_is_no_problem_key_never_becomes_one() {
        // Problem keys: "device:<id>", "watchdog:<id>", "latency:<id>", "internet" or "<device id>:<area>:<item>"
        let d = "6f1c2d4e-0000-4000-8000-000000000001";
        for event_type in crate::models::ALERT_EVENT_TYPES {
            let p = path(event_type, Some(d));
            if let Some(key) = p.strip_prefix("/problems?key=") {
                assert!(!key.starts_with(&format!("{d}&")), "{event_type} links to the bare device id: {p}");
            }
        }
    }

    #[test]
    fn other_events_open_their_page() {
        let d = "6f1c2d4e-0000-4000-8000-000000000001";
        assert_eq!(path("HighCpu", Some(d)), format!("/devices/{d}"));
        assert_eq!(path("TlsCertificateChanged", Some(d)), format!("/devices/{d}"));
        assert_eq!(path("NewClient", Some("client:AA:BB:CC:DD:EE:FF")), "/clients?q=AA%3ABB%3ACC%3ADD%3AEE%3AFF");
        assert_eq!(path("UploadAnomaly", Some(&format!("{d}:upload:AA:BB:CC:DD:EE:FF"))), "/clients?q=AA%3ABB%3ACC%3ADD%3AEE%3AFF");
        assert_eq!(path("UploadAnomaly", Some(d)), "/clients");
        assert_eq!(path("WatchdogDnsChanged", Some(d)), format!("/watchdog?target={d}&at=1766224800"));
        assert_eq!(path("HighLatency", Some("latency:1")), "/");
        assert_eq!(path("IdsIncident", Some("rule|client")), "/security");
        assert_eq!(path("FirmwareAvailable", None), "/devices");
        assert_eq!(path("AppUpdateAvailable", Some("1.2.0")), "/settings");
        assert_eq!(path("DeviceOnline", None), "/problems");
    }
}

#[cfg(test)]
mod smtp_tests {
    use super::*;

    fn conn(pairs: &[(&str, &str)]) -> anyhow::Result<(SmtpEncryption, u16)> {
        smtp_connection(&pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())
    }

    #[test]
    fn encryption_and_default_ports() {
        assert_eq!(conn(&[]).unwrap(), (SmtpEncryption::StartTls, 587));
        assert_eq!(conn(&[("alert.smtp.encryption", "tls")]).unwrap(), (SmtpEncryption::Tls, 465));
        assert_eq!(conn(&[("alert.smtp.encryption", "none"), ("alert.smtp.port", "25")]).unwrap(), (SmtpEncryption::None, 25));
        assert_eq!(conn(&[("alert.smtp.encryption", "STARTTLS"), ("alert.smtp.port", "2525")]).unwrap(), (SmtpEncryption::StartTls, 2525));
    }

    #[test]
    fn older_ssl_setting_still_applies() {
        assert_eq!(conn(&[("alert.smtp.ssl", "false")]).unwrap(), (SmtpEncryption::None, 587));
        assert_eq!(conn(&[("alert.smtp.ssl", "true")]).unwrap(), (SmtpEncryption::StartTls, 587));
        // The new setting wins over the old one
        assert_eq!(conn(&[("alert.smtp.ssl", "false"), ("alert.smtp.encryption", "tls")]).unwrap().0, SmtpEncryption::Tls);
    }

    #[test]
    fn a_cleared_port_falls_back_and_garbage_is_refused() {
        assert_eq!(conn(&[("alert.smtp.port", "  ")]).unwrap().1, 587);
        assert!(conn(&[("alert.smtp.port", "abc")]).is_err());
        assert!(conn(&[("alert.smtp.encryption", "ssl3")]).is_err());
    }
}
