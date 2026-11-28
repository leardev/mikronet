//! Hourly data retention purge + TimescaleDB retention policy sync (DataRetentionService.cs).

use std::time::Duration as StdDuration;

use chrono::{Duration, Utc};

use crate::api::settings::parse_days;
use crate::state::AppCtx;

const HYPERTABLES: &[(&str, &str, i32)] = &[
    ("TrafficEntries", "retention.traffic.days", 14),
    ("DeviceMetrics", "retention.deviceMetrics.days", 30),
    ("LatencyMeasurements", "retention.latency.days", 30),
    ("DnsQueries", "retention.dnsQueries.days", 30),
];

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(30)).await;
    loop {
        if let Err(e) = purge(&ctx).await {
            tracing::error!("Data retention purge failed: {e:#}");
        }
        tokio::time::sleep(StdDuration::from_secs(3600)).await;
    }
}

async fn purge(ctx: &AppCtx) -> anyhow::Result<()> {
    let s = crate::api::all_settings(&ctx.db).await?;
    for (table, key, def) in HYPERTABLES {
        let days = parse_days(&s, key, *def);
        let r: anyhow::Result<()> = async {
            let current: i32 = sqlx::query_scalar(
                r#"SELECT COALESCE((
                        SELECT FLOOR(EXTRACT(EPOCH FROM (config->>'drop_after')::interval) / 86400)::int
                        FROM timescaledb_information.jobs
                        WHERE hypertable_name = $1 AND proc_name = 'policy_retention'
                        ORDER BY job_id DESC LIMIT 1
                    ), 0) AS "Value""#,
            )
            .bind(table)
            .fetch_one(&ctx.db)
            .await?;
            if current == days {
                return Ok(());
            }
            sqlx::query(&format!(r#"SELECT remove_retention_policy('"{table}"', if_exists => true);"#)).execute(&ctx.db).await?;
            sqlx::query(&format!(r#"SELECT add_retention_policy('"{table}"', INTERVAL '{days} days', if_not_exists => true);"#)).execute(&ctx.db).await?;
            tracing::info!("Updated retention policy for {table}: {current}d → {days}d");
            Ok(())
        }
        .await;
        if let Err(e) = r {
            tracing::debug!("Could not sync retention policy for {table} — TimescaleDB may not be active: {e}");
        }
    }
    let now = Utc::now();
    let c = |k: &str, d: i32| now - Duration::days(parse_days(&s, k, d) as i64);
    let del = |sql: &'static str, t: chrono::DateTime<Utc>| {
        let db = ctx.db.clone();
        async move { anyhow::Ok(sqlx::query(sql).bind(t).execute(&db).await?.rows_affected()) }
    };
    let g = del(r#"DELETE FROM "GeoTrafficSummaries" WHERE "BucketTime" < $1"#, c("retention.geoTraffic.days", 30)).await?;
    let a = del(r#"DELETE FROM "ArpEntries" WHERE "LastSeenAt" < $1"#, c("retention.arpEntries.days", 7)).await?;
    let wc = del(r#"DELETE FROM "WatchdogChecks" WHERE "Timestamp" < $1"#, c("retention.watchdogChecks.days", 30)).await?;
    let we = del(r#"DELETE FROM "WatchdogEvents" WHERE "Timestamp" < $1"#, c("retention.watchdogEvents.days", 365)).await?;
    let ids = del(r#"DELETE FROM "IdsIncidents" WHERE "LastSeenAt" < $1 AND "ResolvedAt" IS NOT NULL"#, c("retention.ids.days", 90)).await?;
    del(r#"DELETE FROM "IdsSuppressions" WHERE "ExpiresAt" IS NOT NULL AND "ExpiresAt" < $1"#, now).await?;
    let i = del(r#"DELETE FROM "IconCacheEntries" WHERE "ExpiresAt" < $1"#, now).await?;
    let total = g + a + i + wc + we + ids;
    if total > 0 {
        tracing::info!(
            "Data retention purge: deleted {g} geo, {a} ARP, {i} icon cache, {wc} watchdog checks, {we} watchdog events, {ids} IDS incidents ({total} total)"
        );
    }
    Ok(())
}
