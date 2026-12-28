//! `UploadAnomaly`: a client that uploaded far more in the last hour than it usually does in an hour
//! (a backup gone wild, a compromised device sending data out, a camera streaming somewhere).
//!
//! Every [`CHECK_MINUTES`] minutes the job adds the upload per client and hour to `ClientUploadHours`
//! (from the newest traffic rows only, kept [`KEEP_DAYS`] days), then compares each client's last 60
//! minutes with the median of its hours with traffic over the past week, not counting the last two
//! hours. A client needs [`MIN_HOURS`] such hours before it is judged, and must upload at least
//! [`FACTOR`] times its median and [`FLOOR_BYTES`]. The rule's threshold (MB, default 1000) sets the
//! volume that is worth an alert. A client alerts once per hour of unusual upload; that is remembered in
//! memory only, so a restart can repeat an alert within the hour (the rule's cooldown still applies).
//!
//! What a server sends to the visitors of a service that is marked as public is no upload of its own
//! ([`VISIT_OF_PUBLIC_SERVICE`]). Of any other service it is: somebody may be taking data out through a port forward.
//!
//! The check runs only while the traffic module is on. The hourly totals are traffic data: they are kept
//! no longer than the traffic itself ([`prune`], also from the hourly retention job), and are deleted
//! when the traffic module is switched off or all data is purged ([`clear`]).

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};
use uuid::Uuid;

use crate::format::format_bytes;
use crate::models::Ts;
use crate::state::AppCtx;

pub const CHECK_MINUTES: i64 = 10;
pub const KEEP_DAYS: i64 = 8;
pub const BASELINE_DAYS: i64 = 7;
pub const MIN_HOURS: i64 = 24;
pub const FACTOR: f64 = 10.0;
/// Below this nothing is judged, whatever the rule's threshold.
pub const FLOOR_BYTES: i64 = 100 * MB;
pub const MB: i64 = 1024 * 1024;
/// Rule threshold when the rule has none (MB in the last hour).
pub const DEFAULT_THRESHOLD_MB: f64 = 1000.0;

/// Condition for `TrafficEntries` t. The small visitors the poller adds up have a port only if their service was marked
/// then, so the sums for other services count.
const VISIT_OF_PUBLIC_SERVICE: &str = r#"(t."IsInbound" IS TRUE AND EXISTS (
    SELECT 1 FROM "PublicServices" p WHERE p."ClientIp" = t."SourceIp" AND p."Protocol" = upper(t."Protocol") AND p."Port" = t."Port"))"#;

/// Whether `last_hour` bytes are unusual for a client whose hours with traffic have the median `median`
/// over `hours` hours.
pub fn is_anomaly(last_hour: i64, median: f64, hours: i64) -> bool {
    hours >= MIN_HOURS && last_hour >= FLOOR_BYTES && last_hour as f64 >= FACTOR * median.max(1.0)
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(90)).await;
    let mut alerted: HashMap<String, Ts> = HashMap::new();
    loop {
        if let Err(e) = check_if_enabled(&ctx, Utc::now(), &mut alerted).await {
            tracing::warn!("Checking clients for unusual upload failed: {e:#}");
        }
        tokio::time::sleep(StdDuration::from_secs(CHECK_MINUTES as u64 * 60)).await;
    }
}

/// [`check`] while the traffic module is on; `None` (nothing read or written) while it is off.
pub async fn check_if_enabled(ctx: &AppCtx, now: Ts, alerted: &mut HashMap<String, Ts>) -> anyhow::Result<Option<usize>> {
    if !ctx.modules.get().await.traffic() {
        return Ok(None);
    }
    check(ctx, now, alerted).await.map(Some)
}

/// One pass: updates the hourly totals and raises an alert per client with unusual upload. `alerted`
/// remembers when each client (upper-case MAC) last alerted. Returns the number of alerts.
pub async fn check(ctx: &AppCtx, now: Ts, alerted: &mut HashMap<String, Ts>) -> anyhow::Result<usize> {
    // The current and the previous hour: the previous one may still have grown since the last pass
    sqlx::query(sqlx::AssertSqlSafe(format!(
        r#"INSERT INTO "ClientUploadHours" ("MacAddress","Hour","TxBytes")
           SELECT upper("SourceMac"), date_trunc('hour', "Timestamp"), SUM("TxBytes")::bigint
           FROM "TrafficEntries" t
           WHERE "Timestamp" >= date_trunc('hour', $1::timestamptz) - interval '1 hour' AND "Timestamp" <= $1
             AND NOT "IsRouterOriginated" AND "SourceMac" IS NOT NULL AND NOT {VISIT_OF_PUBLIC_SERVICE}
           GROUP BY 1, 2
           ON CONFLICT ("MacAddress","Hour") DO UPDATE SET "TxBytes" = EXCLUDED."TxBytes""#
    )))
    .bind(now)
    .execute(&ctx.db)
    .await?;
    prune(&ctx.db, crate::services::retention::TRAFFIC.load_days(&ctx.db).await, now).await?;

    // Per client and router: the alert goes to the router that saw most of it (maintenance windows)
    let recent: Vec<(Uuid, String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT "DeviceId", upper("SourceMac"), SUM("TxBytes")::bigint
           FROM "TrafficEntries" t
           WHERE "Timestamp" > $1 - interval '1 hour' AND "Timestamp" <= $1 AND NOT "IsRouterOriginated" AND "SourceMac" IS NOT NULL
             AND NOT {VISIT_OF_PUBLIC_SERVICE}
           GROUP BY 1, 2"#
    )))
    .bind(now)
    .fetch_all(&ctx.db)
    .await?;
    let mut last_hour: HashMap<String, (Uuid, i64, i64)> = HashMap::new();
    for (device, mac, bytes) in recent {
        let e = last_hour.entry(mac).or_insert((device, 0, 0));
        e.1 += bytes;
        if bytes > e.2 {
            (e.0, e.2) = (device, bytes);
        }
    }
    alerted.retain(|_, at| now - *at < Duration::hours(1));
    last_hour.retain(|mac, (_, total, _)| *total >= FLOOR_BYTES && !alerted.contains_key(mac));
    if last_hour.is_empty() {
        return Ok(0);
    }

    let macs: Vec<String> = last_hour.keys().cloned().collect();
    let baselines: Vec<(String, f64, i64)> = sqlx::query_as(
        r#"SELECT "MacAddress", percentile_cont(0.5) WITHIN GROUP (ORDER BY "TxBytes"), count(*)
           FROM "ClientUploadHours"
           WHERE "MacAddress" = ANY($1) AND "Hour" >= $2 AND "Hour" < date_trunc('hour', $3::timestamptz) - interval '1 hour' AND "TxBytes" > 0
           GROUP BY 1"#,
    )
    .bind(&macs)
    .bind(now - Duration::days(BASELINE_DAYS))
    .bind(now)
    .fetch_all(&ctx.db)
    .await?;

    let directory = ctx.clients.get().await;
    let mut n = 0;
    for (mac, median, hours) in baselines {
        let Some(&(device, total, _)) = last_hour.get(&mac) else { continue };
        if !is_anomaly(total, median, hours) {
            continue;
        }
        let name = crate::services::insights::mac_label(ctx, &directory, &mac);
        let times = total as f64 / median.max(1.0);
        ctx.alerts.enqueue(
            "UploadAnomaly",
            format!("{name} uploaded {} in the last hour, {times:.0}× its usual {} per hour", format_bytes(total), format_bytes(median as i64)),
            Some(format!("{device}:upload:{mac}")),
            None,
            Some(format!("Unusual upload: {name}")),
            Some(total as f64 / MB as f64),
        );
        alerted.insert(mac, now);
        n += 1;
    }
    Ok(n)
}

/// Deletes the hours older than [`KEEP_DAYS`] days, or than the traffic retention when that is shorter.
pub async fn prune(db: &sqlx::PgPool, traffic_days: i32, now: Ts) -> anyhow::Result<u64> {
    let days = (traffic_days as i64).clamp(1, KEEP_DAYS);
    Ok(sqlx::query(r#"DELETE FROM "ClientUploadHours" WHERE "Hour" < $1"#).bind(now - Duration::days(days)).execute(db).await?.rows_affected())
}

/// Deletes every hour (traffic module off, all data purged).
pub async fn clear(db: &sqlx::PgPool) -> anyhow::Result<u64> {
    Ok(sqlx::query(r#"DELETE FROM "ClientUploadHours""#).execute(db).await?.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anomaly_needs_history_volume_and_factor() {
        let gb = 1024 * MB;
        assert!(is_anomaly(gb, 50.0 * MB as f64, 48));
        assert!(!is_anomaly(gb, 50.0 * MB as f64, MIN_HOURS - 1), "too little history");
        assert!(!is_anomaly(gb, 200.0 * MB as f64, 48), "only 5× the usual");
        assert!(!is_anomaly(50 * MB, 1.0 * MB as f64, 48), "below the floor");
        assert!(is_anomaly(FLOOR_BYTES, 0.0, 48), "a client that never uploads");
    }
}
