//! Data retention: the registry of retention settings, the hourly purge and the TimescaleDB
//! retention policy sync (DataRetentionService.cs).
//!
//! [`Retention`] is the single source for a setting's key, its default and what it purges; the
//! settings API, the manual purge and the hourly job all read from it.

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use anyhow::Context;
use chrono::{Duration, Utc};
use sqlx::PgPool;

use crate::models::Ts;
use crate::services::settings;
use crate::state::AppCtx;

/// Rows of `table` older than the retention window by `column` (plus an optional extra condition).
pub struct PurgeTarget {
    pub table: &'static str,
    pub column: &'static str,
    pub condition: &'static str,
}

/// A "keep N days" setting.
pub struct Retention {
    pub key: &'static str,
    pub default_days: i32,
    /// What expires; `None` when the setting governs an in-memory buffer or an expiry date.
    pub target: Option<PurgeTarget>,
    /// Continuous aggregates of `target` kept for the same time: they share the retention policy, and
    /// purges refresh them so purged rows leave them too (which works for buckets of up to one hour).
    pub rollups: &'static [&'static str],
    /// Continuous aggregate of `target` that outlives it under a retention policy of its own: only
    /// deleting everything empties it.
    pub long_term_rollup: Option<&'static str>,
}

const fn retention(key: &'static str, default_days: i32, table: &'static str, column: &'static str) -> Retention {
    Retention { key, default_days, target: Some(PurgeTarget { table, column, condition: "" }), rollups: &[], long_term_rollup: None }
}

// Defaults match the rows the migrations seed (20260425000000_AddRetentionSettings and later).
pub const DEVICE_METRICS: Retention = retention("retention.deviceMetrics.days", 30, "DeviceMetrics", "Timestamp");
pub const DEVICE_HEALTH: Retention = retention("retention.hardwareHealth.days", 30, "DeviceHealthReadings", "Timestamp");
pub const PORT_STATS: Retention = retention("retention.portStats.days", 14, "DevicePortSamples", "Timestamp");
pub const COUNTERS: Retention = retention("retention.counters.days", 14, "DeviceCounterSamples", "Timestamp");
pub const DEVICE_EVENTS: Retention = retention("retention.deviceEvents.days", 90, "DeviceEvents", "At");
pub const LATENCY: Retention = retention("retention.latency.days", 30, "LatencyMeasurements", "Timestamp");
pub const TRAFFIC: Retention = Retention {
    rollups: &["TrafficTalkers5Min", "TrafficDestinations1Hour"],
    long_term_rollup: Some("TrafficEntries1Min"),
    ..retention("retention.traffic.days", 14, "TrafficEntries", "Timestamp")
};
pub const GEO_TRAFFIC: Retention = retention("retention.geoTraffic.days", 30, "GeoTrafficSummaries", "BucketTime");
pub const ARP_ENTRIES: Retention = retention("retention.arpEntries.days", 7, "ArpEntries", "LastSeenAt");
/// By their end: an open session (NULL) never expires, or a device that is always on would seem to arrive anew.
pub const CLIENT_SESSIONS: Retention = retention("retention.clientSessions.days", 30, "ClientSessions", "DisconnectedAt");
pub const DNS_QUERIES: Retention = Retention { rollups: &["DnsQueries5Min"], ..retention("retention.dnsQueries.days", 30, "DnsQueries", "Timestamp") };
pub const WATCHDOG_CHECKS: Retention = retention("retention.watchdogChecks.days", 30, "WatchdogChecks", "Timestamp");
pub const WATCHDOG_EVENTS: Retention = retention("retention.watchdogEvents.days", 365, "WatchdogEvents", "Timestamp");
pub const IDS: Retention = Retention {
    key: "retention.ids.days",
    default_days: 90,
    target: Some(PurgeTarget { table: "IdsIncidents", column: "LastSeenAt", condition: r#""ResolvedAt" IS NOT NULL"# }),
    rollups: &[],
    long_term_rollup: None,
};
/// Follows the device events setting: problems are the same history, seen as whole problems.
pub const PROBLEMS: Retention = Retention {
    key: "retention.deviceEvents.days",
    default_days: 90,
    target: Some(PurgeTarget { table: "Incidents", column: "ResolvedAt", condition: "" }),
    rollups: &[],
    long_term_rollup: None,
};
pub const CONFIG_CHANGES: Retention = retention("retention.deviceEvents.days", 90, "DeviceConfigChanges", "DetectedAt");
/// Router log ring buffer (in memory).
pub const LOGS: Retention = Retention { key: "retention.logs.days", default_days: 30, target: None, rollups: &[], long_term_rollup: None };
/// Lifetime given to a fetched icon (rows expire by their own `ExpiresAt`).
pub const ICON_CACHE: Retention = Retention { key: "retention.iconCache.days", default_days: 30, target: None, rollups: &[], long_term_rollup: None };

/// TimescaleDB drops old chunks of these itself; the hourly job only keeps the policy in sync.
const HYPERTABLES: [&Retention; 7] = [&TRAFFIC, &DEVICE_METRICS, &DEVICE_HEALTH, &PORT_STATS, &COUNTERS, &LATENCY, &DNS_QUERIES];
/// Purged row by row every hour.
const HOURLY: [&Retention; 9] =
    [&GEO_TRAFFIC, &ARP_ENTRIES, &CLIENT_SESSIONS, &WATCHDOG_CHECKS, &WATCHDOG_EVENTS, &IDS, &DEVICE_EVENTS, &PROBLEMS, &CONFIG_CHANGES];

/// Every retention setting's key, once each (several entries share the device events key).
pub fn keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = HYPERTABLES.iter().chain(HOURLY.iter()).chain([&LOGS, &ICON_CACHE].iter()).map(|r| r.key).collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

impl Retention {
    /// Configured days from a settings map; missing, unparsable or non-positive values fall back to the default.
    pub fn days(&self, s: &HashMap<String, String>) -> i32 {
        parse_days(s.get(self.key).map(String::as_str)).unwrap_or(self.default_days)
    }

    pub async fn load_days(&self, db: &PgPool) -> i32 {
        settings::get(db, self.key).await.ok().flatten().and_then(|v| parse_days(Some(&v))).unwrap_or(self.default_days)
    }

    pub fn cutoff(&self, s: &HashMap<String, String>, now: Ts) -> Ts {
        now - Duration::days(self.days(s) as i64)
    }

    /// Deletes rows older than `cutoff` (all rows when `None`). Settings without a table delete nothing.
    pub async fn purge(&self, db: &PgPool, cutoff: Option<Ts>) -> anyhow::Result<u64> {
        let Some(t) = &self.target else { return Ok(0) };
        let mut conds: Vec<String> = vec![];
        if cutoff.is_some() {
            conds.push(format!(r#""{}" < $1"#, t.column));
            if !t.condition.is_empty() {
                conds.push(t.condition.to_string());
            }
        }
        let filter = if conds.is_empty() { String::new() } else { format!(" WHERE {}", conds.join(" AND ")) };
        let hypertable = HYPERTABLES.iter().any(|r| r.key == self.key);
        let mut n = 0;
        if hypertable {
            // Outside the transaction: the read locks would be in the way of dropping the chunks
            let count = format!(r#"SELECT count(*) FROM "{}"{filter}"#, t.table);
            let count = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(count));
            n = if let Some(c) = cutoff { count.bind(c) } else { count }.fetch_one(db).await? as u64;
        }
        let mut tx = db.begin().await?;
        if hypertable {
            // Whole chunks are dropped, which is quick at any size. Rows left in a compressed chunk that also
            // holds kept ones are deleted below, where TimescaleDB stops at 100,000 decompressed rows by default.
            sqlx::query(sqlx::AssertSqlSafe(format!(r#"SELECT drop_chunks('"{}"', older_than => $1::timestamptz)"#, t.table)))
                .bind(cutoff.unwrap_or_else(|| Utc::now() + Duration::days(3650)))
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL timescaledb.max_tuples_decompressed_per_dml_transaction = 0").execute(&mut *tx).await?;
        }
        let q = sqlx::query(sqlx::AssertSqlSafe(format!(r#"DELETE FROM "{}"{filter}"#, t.table)));
        let deleted = if let Some(c) = cutoff { q.bind(c) } else { q }.execute(&mut *tx).await?.rows_affected();
        tx.commit().await?;
        n = n.max(deleted);
        for rollup in self.rollups.iter().copied().chain(self.long_term_rollup.filter(|_| cutoff.is_none())) {
            // The policy only refreshes recent buckets, so deleted history would stay in the rollup.
            // A refresh rebuilds only whole buckets in its window: the end goes past the cutoff so the
            // bucket containing it is rebuilt too (rows after the cutoff were kept, so it stays exact).
            // A second refresh with an explicit start follows: after the open-start one alone, TimescaleDB
            // 2.28 was seen to keep the cutoff's bucket unrefreshed (its invalidation stayed in the log).
            // The policy never looks back that far, so the rollup kept the deleted rows' counts.
            let windows: &[&str] = if cutoff.is_some() {
                &["NULL", "$1::timestamptz - INTERVAL '1 hour'"]
            } else {
                &["NULL"]
            };
            for start in windows {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    r#"CALL refresh_continuous_aggregate('"{rollup}"', {start}, $1::timestamptz + INTERVAL '1 hour')"#
                )))
                .bind(cutoff)
                .execute(db)
                .await
                .with_context(|| format!("deleted {n} rows from {}, but refreshing {rollup} failed", t.table))?;
            }
        }
        Ok(n)
    }

    /// Purges by the configured window.
    pub async fn purge_expired(&self, db: &PgPool, s: &HashMap<String, String>, now: Ts) -> anyhow::Result<u64> {
        self.purge(db, Some(self.cutoff(s, now))).await
    }
}

fn parse_days(v: Option<&str>) -> Option<i32> {
    v.and_then(|v| v.trim().parse().ok()).filter(|d| *d > 0)
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(30)).await;
    loop {
        if let Err(e) = purge(&ctx).await {
            tracing::error!("Data retention purge failed: {e:#}");
        }
        tokio::time::sleep(StdDuration::from_secs(3600)).await;
    }
}

/// Sets the retention policy of a hypertable or continuous aggregate to `days`, if it differs.
pub async fn sync_policy(db: &PgPool, table: &str, days: i32) -> anyhow::Result<()> {
    let current: i32 = sqlx::query_scalar(
        r#"SELECT COALESCE((
                SELECT FLOOR(EXTRACT(EPOCH FROM (config->>'drop_after')::interval) / 86400)::int
                FROM timescaledb_information.jobs
                WHERE hypertable_name = $1 AND proc_name = 'policy_retention'
                ORDER BY job_id DESC LIMIT 1
            ), 0) AS "Value""#,
    )
    .bind(table)
    .fetch_one(db)
    .await?;
    if current == days {
        return Ok(());
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(r#"SELECT remove_retention_policy('"{table}"', if_exists => true);"#))).execute(db).await?;
    sqlx::query(sqlx::AssertSqlSafe(format!(r#"SELECT add_retention_policy('"{table}"', INTERVAL '{days} days', if_not_exists => true);"#))).execute(db).await?;
    tracing::info!("Updated retention policy for {table}: {current}d → {days}d");
    Ok(())
}

async fn purge(ctx: &AppCtx) -> anyhow::Result<()> {
    let s = settings::all(&ctx.db).await?;
    for r in HYPERTABLES {
        let Some(t) = &r.target else { continue };
        for table in std::iter::once(t.table).chain(r.rollups.iter().copied()) {
            if let Err(e) = sync_policy(&ctx.db, table, r.days(&s)).await {
                tracing::debug!("Could not sync retention policy for {table} — TimescaleDB may not be active: {e}");
            }
        }
    }
    let now = Utc::now();
    let mut deleted = vec![];
    for r in HOURLY {
        // One table that fails must not keep the others from being purged
        let n = r.purge_expired(&ctx.db, &s, now).await.unwrap_or_else(|e| {
            tracing::error!("Data retention purge of {} failed: {e:#}", r.target.as_ref().map_or(r.key, |t| t.table));
            0
        });
        if let (Some(t), true) = (&r.target, n > 0) {
            deleted.push(format!("{n} {}", t.table));
        }
    }
    // Derived from the traffic: kept no longer than the traffic, whether the traffic module is on or not
    match crate::services::network_alerts::upload::prune(&ctx.db, TRAFFIC.days(&s), now).await {
        Ok(n) if n > 0 => deleted.push(format!("{n} ClientUploadHours")),
        Ok(_) => {}
        Err(e) => tracing::error!("Data retention purge of ClientUploadHours failed: {e:#}"),
    }
    sqlx::query(r#"DELETE FROM "MaintenanceWindows" WHERE "EndsAt" < $1"#).bind(DEVICE_EVENTS.cutoff(&s, now)).execute(&ctx.db).await?;
    sqlx::query(r#"DELETE FROM "IdsSuppressions" WHERE "ExpiresAt" IS NOT NULL AND "ExpiresAt" < $1"#).bind(now).execute(&ctx.db).await?;
    let icons = sqlx::query(r#"DELETE FROM "IconCacheEntries" WHERE "ExpiresAt" < $1"#).bind(now).execute(&ctx.db).await?.rows_affected();
    if icons > 0 {
        deleted.push(format!("{icons} IconCacheEntries"));
    }
    if !deleted.is_empty() {
        tracing::info!("Data retention purge: deleted {}", deleted.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_falls_back_to_default_for_missing_or_invalid_values() {
        let s = HashMap::from([
            (TRAFFIC.key.to_string(), " 21 ".to_string()),
            (LATENCY.key.to_string(), "0".to_string()),
            (ARP_ENTRIES.key.to_string(), "abc".to_string()),
        ]);
        assert_eq!(TRAFFIC.days(&s), 21);
        assert_eq!(LATENCY.days(&s), 30);
        assert_eq!(ARP_ENTRIES.days(&s), 7);
        assert_eq!(GEO_TRAFFIC.days(&s), 30);
    }
}
