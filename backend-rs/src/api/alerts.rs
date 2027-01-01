//! /api/v1/alerts

use std::collections::HashMap;

use axum::Router;
use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{get, post, put};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::api::{Body, Q, audit};
use crate::auth::{Admin, Viewer};
use crate::error::{ApiError, ApiResult, created, no_content, ok};
use crate::models::{ALERT_CHANNELS, ALERT_EVENT_TYPES, AlertRule, Ts, parse_enum};
use crate::services::alerts::{alert_settings, is_secret_key, moves_smtp_password, seal_setting};
use crate::services::{notify, settings};
use crate::state::AppCtx;

pub fn routes() -> Router<AppCtx> {
    Router::new()
        .route("/api/v1/alerts/rules", get(get_rules).post(create_rule))
        .route("/api/v1/alerts/rules/{id}", put(update_rule).delete(delete_rule))
        .route("/api/v1/alerts/settings", get(get_settings).put(update_settings))
        .route("/api/v1/alerts/notifications", get(notifications))
        .route("/api/v1/alerts/test", post(test_alert))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AlertRuleDto {
    id: Uuid,
    name: String,
    event_type: String,
    channel: String,
    threshold: Option<f64>,
    cooldown_minutes: i32,
    enabled: bool,
    created_at: Ts,
}

fn to_dto(r: AlertRule) -> AlertRuleDto {
    AlertRuleDto {
        id: r.id,
        name: r.name,
        event_type: r.event_type,
        channel: r.channel,
        threshold: r.threshold,
        cooldown_minutes: r.cooldown_minutes,
        enabled: r.enabled,
        created_at: r.created_at,
    }
}

fn err(msg: String) -> ApiError {
    ApiError::bad_request_json(json!({ "error": msg }))
}

async fn get_rules(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let rules = sqlx::query_as::<_, AlertRule>(r#"SELECT * FROM "AlertRules" ORDER BY "Name""#).fetch_all(&ctx.db).await?;
    ok(rules.into_iter().map(to_dto).collect::<Vec<_>>())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlertRuleCreateDto {
    #[serde(default)]
    name: String,
    #[serde(default)]
    event_type: String,
    #[serde(default)]
    channel: String,
    threshold: Option<f64>,
    cooldown_minutes: Option<i32>,
}

pub(super) fn checked_rule_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(err("Enter a name of up to 200 characters".into()));
    }
    Ok(name.to_string())
}

async fn create_rule(State(ctx): State<AppCtx>, Admin(user): Admin, Body(dto): Body<AlertRuleCreateDto>) -> ApiResult<Response> {
    let et = parse_enum(ALERT_EVENT_TYPES, &dto.event_type).ok_or_else(|| err(format!("Invalid event type: {}", dto.event_type)))?;
    let ch = parse_enum(ALERT_CHANNELS, &dto.channel).ok_or_else(|| err(format!("Invalid channel: {}", dto.channel)))?;
    let rule = AlertRule {
        id: Uuid::new_v4(),
        name: checked_rule_name(&dto.name)?,
        event_type: et.into(),
        channel: ch.into(),
        threshold: dto.threshold,
        cooldown_minutes: dto.cooldown_minutes.unwrap_or(5),
        enabled: true,
        created_at: Utc::now(),
    };
    sqlx::query(
        r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","Threshold","CooldownMinutes","Enabled","CreatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8)"#,
    )
    .bind(rule.id)
    .bind(&rule.name)
    .bind(&rule.event_type)
    .bind(&rule.channel)
    .bind(rule.threshold)
    .bind(rule.cooldown_minutes)
    .bind(rule.enabled)
    .bind(rule.created_at)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Create", "AlertRule", Some(rule.id.to_string()), Some(format!("Created alert rule '{}'", rule.name))).await?;
    created(to_dto(rule))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlertRuleUpdateDto {
    name: Option<String>,
    event_type: Option<String>,
    channel: Option<String>,
    threshold: Option<f64>,
    cooldown_minutes: Option<i32>,
    enabled: Option<bool>,
    #[serde(default)]
    clear_threshold: bool,
}

async fn update_rule(
    State(ctx): State<AppCtx>,
    Admin(user): Admin,
    Path(id): Path<Uuid>,
    Body(dto): Body<AlertRuleUpdateDto>,
) -> ApiResult<Response> {
    let Some(mut rule) = sqlx::query_as::<_, AlertRule>(r#"SELECT * FROM "AlertRules" WHERE "Id" = $1"#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Err(ApiError::NotFound);
    };
    let name = dto.name.as_deref().map(checked_rule_name).transpose()?;
    let et = match &dto.event_type {
        Some(e) => Some(parse_enum(ALERT_EVENT_TYPES, e).ok_or_else(|| err(format!("Invalid event type: {e}")))?),
        None => None,
    };
    let ch = match &dto.channel {
        Some(c) => Some(parse_enum(ALERT_CHANNELS, c).ok_or_else(|| err(format!("Invalid channel: {c}")))?),
        None => None,
    };
    if let Some(n) = name {
        rule.name = n;
    }
    if let Some(e) = et {
        rule.event_type = e.into();
    }
    if let Some(c) = ch {
        rule.channel = c.into();
    }
    if dto.clear_threshold {
        rule.threshold = None;
    } else if dto.threshold.is_some() {
        rule.threshold = dto.threshold;
    }
    if let Some(c) = dto.cooldown_minutes {
        rule.cooldown_minutes = c;
    }
    if let Some(e) = dto.enabled {
        rule.enabled = e;
    }
    sqlx::query(
        r#"UPDATE "AlertRules" SET "Name"=$2,"EventType"=$3,"Channel"=$4,"Threshold"=$5,"CooldownMinutes"=$6,"Enabled"=$7 WHERE "Id"=$1"#,
    )
    .bind(rule.id)
    .bind(&rule.name)
    .bind(&rule.event_type)
    .bind(&rule.channel)
    .bind(rule.threshold)
    .bind(rule.cooldown_minutes)
    .bind(rule.enabled)
    .execute(&ctx.db)
    .await?;
    audit(&ctx, &user, "Update", "AlertRule", Some(rule.id.to_string()), Some(format!("Updated alert rule '{}'", rule.name))).await?;
    ok(to_dto(rule))
}

async fn delete_rule(State(ctx): State<AppCtx>, Admin(user): Admin, Path(id): Path<Uuid>) -> ApiResult<Response> {
    // Nothing more should arrive from a deleted rule
    sqlx::query(r#"UPDATE "AlertNotifications" SET "NextAttemptAt" = NULL, "Payload" = NULL, "Error" = 'Alert rule deleted' WHERE "AlertRuleId" = $1 AND "NextAttemptAt" IS NOT NULL"#)
        .bind(id)
        .execute(&ctx.db)
        .await?;
    let Some(name) = sqlx::query_scalar::<_, String>(r#"DELETE FROM "AlertRules" WHERE "Id" = $1 RETURNING "Name""#)
        .bind(id)
        .fetch_optional(&ctx.db)
        .await?
    else {
        return Err(ApiError::NotFound);
    };
    audit(&ctx, &user, "Delete", "AlertRule", Some(id.to_string()), Some(format!("Deleted alert rule '{name}'"))).await?;
    no_content()
}

/// Shown instead of a stored secret; a form that sends it back keeps the secret.
const MASK: &str = "***";
const SMTP_PASSWORD: &str = "alert.smtp.password";

async fn get_settings(State(ctx): State<AppCtx>, _a: Admin) -> ApiResult<Response> {
    let s = alert_settings(&ctx.db, &ctx.creds).await?;
    let masked: serde_json::Map<String, serde_json::Value> = s
        .into_iter()
        .map(|(k, v)| {
            let val = if is_secret_key(&k) && !v.is_empty() { MASK.to_string() } else { v };
            (k, json!(val))
        })
        .collect();
    ok(masked)
}

/// What the channel form calls a setting; the others are marked in the form itself.
fn setting_label(key: &str) -> &str {
    match key {
        "alert.publicUrl" => "MikroNet address",
        "alert.smtp.host" => "SMTP host",
        "alert.smtp.port" => "SMTP port",
        "alert.smtp.username" => "SMTP username",
        SMTP_PASSWORD => "SMTP password",
        "alert.smtp.from" => "sender address",
        "alert.email.to" => "list of email recipients",
        "alert.webhook.url" => "webhook URL",
        "alert.telegram.botToken" => "Telegram bot token",
        "alert.telegram.chatId" => "Telegram chat ID",
        _ => "value",
    }
}

async fn update_settings(State(ctx): State<AppCtx>, Admin(user): Admin, Body(s): Body<HashMap<String, String>>) -> ApiResult<Response> {
    let changes: HashMap<String, String> = s.into_iter().filter(|(k, v)| k.starts_with("alert.") && v != MASK).collect();
    if let Err(e) = notify::validate(&changes) {
        return Err(ApiError::bad_request_json(json!({ "field": e.field, "message": e.message, "error": e.message })));
    }
    let old = alert_settings(&ctx.db, &ctx.creds).await?;
    let mut new = old.clone();
    new.extend(changes.clone());
    if !changes.contains_key(SMTP_PASSWORD) && moves_smtp_password(&old, &new) {
        let message = "Enter the SMTP password again. The saved one is only sent to the server and with the encryption it was saved for.";
        return Err(ApiError::bad_request_json(json!({ "field": SMTP_PASSWORD, "message": message, "error": message })));
    }
    if let Some(field) = notify::moved_secret(&old, &new, |k| changes.contains_key(k)) {
        let message = "You changed the server: enter this again. Saved tokens, passwords and topics are only sent to the server they were saved for.";
        return Err(ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message })));
    }
    let mut sealed = vec![];
    for (k, v) in changes {
        // Encrypted, a secret is longer than it was typed
        let v = seal_setting(&ctx.creds, &k, &v)?;
        if k.chars().count() > settings::MAX_KEY || v.chars().count() > settings::MAX_VALUE {
            // The form shows some of these messages away from their field
            let max = if is_secret_key(&k) { String::new() } else { format!(" Use at most {} characters.", settings::MAX_VALUE) };
            let message = format!("The {} is too long to be saved.{max}", setting_label(&k));
            return Err(ApiError::bad_request_json(json!({ "field": k, "message": message, "error": message })));
        }
        sealed.push((k, v));
    }
    let mut tx = ctx.db.begin().await?;
    let mut keys = vec![];
    for (k, v) in sealed {
        settings::upsert(&mut *tx, &k, &v).await?;
        keys.push(k);
    }
    tx.commit().await?;
    keys.sort();
    // Names only: the values include passwords and tokens
    audit(&ctx, &user, "Update", "AlertSettings", None, Some(format!("Updated {}", keys.join(", ")))).await?;
    no_content()
}

#[derive(Deserialize)]
struct LimitQuery {
    limit: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct AlertNotificationDto {
    id: i64,
    event_type: String,
    channel: String,
    message: String,
    delivered: bool,
    error: Option<String>,
    created_at: Ts,
    attempts: i32,
    /// Set while delivery is still being tried.
    next_attempt_at: Option<Ts>,
    delivered_at: Option<Ts>,
    /// Path of the page with the details; not known for alerts from before it was recorded.
    link: Option<String>,
}

async fn notifications(State(ctx): State<AppCtx>, _v: Viewer, Q(q): Q<LimitQuery>) -> ApiResult<Response> {
    let limit = q.limit.unwrap_or(50).clamp(0, 200);
    let rows = sqlx::query_as::<_, AlertNotificationDto>(
        r#"SELECT "Id","EventType","Channel","Message","Delivered","Error","CreatedAt","Attempts","NextAttemptAt","DeliveredAt","Link" FROM "AlertNotifications" ORDER BY "CreatedAt" DESC LIMIT $1"#,
    )
    .bind(limit)
    .fetch_all(&ctx.db)
    .await?;
    ok(rows)
}

#[derive(Deserialize)]
struct AlertTestDto {
    #[serde(default)]
    channel: String,
}

async fn test_alert(State(ctx): State<AppCtx>, _a: Admin, Body(dto): Body<AlertTestDto>) -> ApiResult<Response> {
    let ch = parse_enum(ALERT_CHANNELS, &dto.channel).ok_or_else(|| err(format!("Invalid channel: {}", dto.channel)))?;
    match ctx.alerts.send_test(ch).await {
        Ok(()) => ok(json!({ "message": format!("Test alert sent via {}", if ch == "Ntfy" { "ntfy" } else { ch }) })),
        Err(e) => Err(err(e.to_string())),
    }
}
