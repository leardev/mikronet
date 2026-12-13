//! Weekly network summary reports (NetworkReportService.cs).

use std::collections::HashMap;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::models::{DEVICE_COLUMNS, Device, Ts};
use crate::format::format_bytes;
use crate::services::alerts::html_escape;
use crate::state::AppCtx;

/// Stored in NetworkReports.DataJson with .NET's default (PascalCase) property names.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct ReportData {
    pub daily_volume: Vec<DailyVolume>,
    pub total_tx_bytes: i64,
    pub total_rx_bytes: i64,
    pub uptime_percent: Option<f64>,
    pub outage_count: i32,
    pub outage_minutes_total: f64,
    pub outages: Vec<Outage>,
    pub top_applications: Vec<TopApp>,
    pub top_clients: Vec<TopClient>,
    pub new_devices: Vec<NewDevice>,
    pub avg_cpu_usage: Option<f64>,
    pub peak_cpu_usage: Option<f64>,
    pub avg_memory_used_percent: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct DailyVolume {
    pub date: NaiveDate,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct Outage {
    pub started_at: Ts,
    pub ended_at: Ts,
    pub duration_minutes: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct TopApp {
    pub application: String,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct TopClient {
    pub mac_address: Option<String>,
    pub display_name: Option<String>,
    pub ip_address: Option<String>,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct NewDevice {
    pub mac_address: String,
    pub display_name: Option<String>,
    pub ip_address: Option<String>,
    pub first_seen_at: Ts,
}

/// JsonNamingPolicy.CamelCase applied recursively to a PascalCase value.
pub fn camelize(v: serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(m) => serde_json::Value::Object(
            m.into_iter()
                .map(|(k, v)| {
                    let mut c = k.chars();
                    let key = match c.next() {
                        Some(f) => f.to_lowercase().collect::<String>() + c.as_str(),
                        None => k,
                    };
                    (key, camelize(v))
                })
                .collect(),
        ),
        serde_json::Value::Array(a) => serde_json::Value::Array(a.into_iter().map(camelize).collect()),
        other => other,
    }
}

fn period() -> Duration {
    Duration::days(7)
}

fn midnight(t: Ts) -> Ts {
    t.date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc()
}

fn next_midnight(t: Ts) -> Ts {
    if t.num_seconds_from_midnight() == 0 && t.nanosecond() == 0 { t } else { midnight(t) + Duration::days(1) }
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(StdDuration::from_secs(120)).await;
    loop {
        if ctx.modules.get().await.reports()
            && let Err(e) = generate_due(&ctx, Utc::now()).await
        {
            tracing::error!("Weekly report generation failed: {e:#}");
        }
        tokio::time::sleep(StdDuration::from_secs(3600)).await;
    }
}

pub async fn generate_due(ctx: &AppCtx, now: Ts) -> anyhow::Result<()> {
    let today = midnight(now);
    loop {
        let last: Option<Ts> = sqlx::query_scalar(
            r#"SELECT "PeriodEnd" FROM "NetworkReports" WHERE "DeviceId" IS NULL AND NOT "IsManual" ORDER BY "PeriodEnd" DESC LIMIT 1"#,
        )
        .fetch_optional(&ctx.db)
        .await?;
        let start = match last {
            None => today - period(),
            Some(l) => next_midnight(l),
        };
        let end = start + period();
        if end > today {
            break;
        }
        generate_for_period(ctx, start, end, false).await?;
    }
    Ok(())
}

pub async fn generate_now(ctx: &AppCtx) -> anyhow::Result<Uuid> {
    let end = Utc::now();
    generate_for_period(ctx, end - period(), end, true).await
}

async fn generate_for_period(ctx: &AppCtx, start: Ts, end: Ts, manual: bool) -> anyhow::Result<Uuid> {
    let network = build(ctx, None, start, end).await?;
    let id = Uuid::new_v4();
    let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices""#))).fetch_all(&ctx.db).await?;
    let mut per_device = vec![];
    for d in &devices {
        per_device.push((d.clone(), build(ctx, Some(d), start, end).await?));
    }
    let mut tx = ctx.db.begin().await?;
    let insert = r#"INSERT INTO "NetworkReports" ("Id","DeviceId","PeriodStart","PeriodEnd","GeneratedAt","DataJson","Emailed","IsManual")
                    VALUES ($1,$2,$3,$4,$5,$6,false,$7)"#;
    sqlx::query(insert)
        .bind(id)
        .bind(None::<Uuid>)
        .bind(start)
        .bind(end)
        .bind(Utc::now())
        .bind(crate::json::to_string(&network)?)
        .bind(manual)
        .execute(&mut *tx)
        .await?;
    for (d, data) in &per_device {
        sqlx::query(insert)
            .bind(Uuid::new_v4())
            .bind(Some(d.id))
            .bind(start)
            .bind(end)
            .bind(Utc::now())
            .bind(crate::json::to_string(data)?)
            .bind(manual)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    if let Err(e) = maybe_email(ctx, &network, &per_device, start, end).await {
        tracing::warn!("Failed to email weekly network report: {e:#}");
    }
    Ok(id)
}

async fn build(ctx: &AppCtx, device: Option<&Device>, start: Ts, end: Ts) -> anyhow::Result<ReportData> {
    let device_id = device.map(|d| d.id);
    let db = &ctx.db;
    let grouped: Vec<(NaiveDate, i64, i64)> = sqlx::query_as(
        r#"SELECT (date_trunc('day', "Timestamp" AT TIME ZONE 'UTC'))::date, COALESCE(SUM("TxBytes"),0)::bigint, COALESCE(SUM("RxBytes"),0)::bigint
           FROM "TrafficEntries" WHERE "Timestamp" >= $1 AND "Timestamp" < $2 AND NOT "IsRouterOriginated" AND ($3::uuid IS NULL OR "DeviceId" = $3)
           GROUP BY 1"#,
    )
    .bind(start)
    .bind(end)
    .bind(device_id)
    .fetch_all(db)
    .await?;
    let by_date: HashMap<NaiveDate, (i64, i64)> = grouped.iter().map(|(d, t, r)| (*d, (*t, *r))).collect();
    let mut daily = vec![];
    let first = start.date_naive();
    let last = (midnight(end) - Duration::days(1)).date_naive();
    let mut d = first;
    while d <= last {
        let (t, r) = by_date.get(&d).copied().unwrap_or((0, 0));
        daily.push(DailyVolume { date: d, tx_bytes: t, rx_bytes: r });
        d = d.succ_opt().unwrap();
    }
    let total_tx = grouped.iter().map(|g| g.1).sum();
    let total_rx = grouped.iter().map(|g| g.2).sum();

    let mut apps: Vec<(String, i64, i64)> = sqlx::query_as(
        r#"SELECT "Application", COALESCE(SUM("TxBytes"),0)::bigint, COALESCE(SUM("RxBytes"),0)::bigint FROM "TrafficEntries"
           WHERE "Timestamp" >= $1 AND "Timestamp" < $2 AND NOT "IsRouterOriginated" AND ($3::uuid IS NULL OR "DeviceId" = $3) GROUP BY "Application""#,
    )
    .bind(start)
    .bind(end)
    .bind(device_id)
    .fetch_all(db)
    .await?;
    apps.sort_by_key(|a| std::cmp::Reverse(a.1 + a.2));
    apps.truncate(10);

    let mut clients: Vec<(String, i64, i64)> = sqlx::query_as(
        r#"SELECT "SourceMac", COALESCE(SUM("TxBytes"),0)::bigint, COALESCE(SUM("RxBytes"),0)::bigint FROM "TrafficEntries"
           WHERE "Timestamp" >= $1 AND "Timestamp" < $2 AND NOT "IsRouterOriginated" AND "SourceMac" IS NOT NULL
             AND ($3::uuid IS NULL OR "DeviceId" = $3) GROUP BY "SourceMac""#,
    )
    .bind(start)
    .bind(end)
    .bind(device_id)
    .fetch_all(db)
    .await?;
    clients.sort_by_key(|a| std::cmp::Reverse(a.1 + a.2));
    clients.truncate(10);
    let mut top_clients = vec![];
    if !clients.is_empty() {
        let macs: Vec<String> = clients.iter().map(|c| c.0.clone()).collect();
        let info: Vec<(String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
            r#"SELECT "MacAddress","DisplayName","Hostname","IpAddress" FROM "Clients" WHERE "MacAddress" = ANY($1)"#,
        )
        .bind(&macs)
        .fetch_all(db)
        .await?;
        let map: HashMap<String, (Option<String>, Option<String>, Option<String>)> =
            info.into_iter().map(|(m, d, h, i)| (m, (d, h, i))).collect();
        for (mac, tx, rx) in clients {
            let c = map.get(&mac);
            top_clients.push(TopClient {
                display_name: c.and_then(|c| c.0.clone().or(c.1.clone())),
                ip_address: c.and_then(|c| c.2.clone()),
                mac_address: Some(mac),
                tx_bytes: tx,
                rx_bytes: rx,
            });
        }
    }
    let (avg_cpu, peak_cpu): (Option<f64>, Option<f64>) = sqlx::query_as(
        r#"SELECT AVG("CpuUsage"), MAX("CpuUsage") FROM "DeviceMetrics" WHERE "Timestamp" >= $1 AND "Timestamp" < $2 AND "CpuUsage" IS NOT NULL
           AND ($3::uuid IS NULL OR "DeviceId" = $3)"#,
    )
    .bind(start)
    .bind(end)
    .bind(device_id)
    .fetch_one(db)
    .await?;

    let mut data = ReportData {
        daily_volume: daily,
        total_tx_bytes: total_tx,
        total_rx_bytes: total_rx,
        top_applications: apps.into_iter().map(|(a, t, r)| TopApp { application: a, tx_bytes: t, rx_bytes: r }).collect(),
        top_clients,
        avg_cpu_usage: avg_cpu,
        peak_cpu_usage: peak_cpu,
        ..Default::default()
    };
    let outages;
    match device {
        None => {
            let (u, o) = wan_uptime(ctx, start, end).await?;
            data.uptime_percent = u;
            outages = o;
            let nd: Vec<(String, Option<String>, Option<String>, Ts)> = sqlx::query_as(
                r#"SELECT "MacAddress", COALESCE("DisplayName","Hostname"), "IpAddress", "FirstSeenAt" FROM "Clients"
                   WHERE "FirstSeenAt" >= $1 AND "FirstSeenAt" < $2 ORDER BY "FirstSeenAt" LIMIT 50"#,
            )
            .bind(start)
            .bind(end)
            .fetch_all(db)
            .await?;
            data.new_devices =
                nd.into_iter().map(|(m, n, i, f)| NewDevice { mac_address: m, display_name: n, ip_address: i, first_seen_at: f }).collect();
        }
        Some(d) => {
            let (u, o) = device_uptime(ctx, d.id, start, end, d.polling_interval_seconds).await?;
            data.uptime_percent = u;
            outages = o;
            if let Some(total) = d.memory_total.filter(|t| *t != 0) {
                let avg: Option<f64> = sqlx::query_scalar(
                    r#"SELECT AVG("MemoryUsed"::float8) FROM "DeviceMetrics" WHERE "DeviceId" = $1 AND "Timestamp" >= $2 AND "Timestamp" < $3 AND "MemoryUsed" IS NOT NULL"#,
                )
                .bind(d.id)
                .bind(start)
                .bind(end)
                .fetch_one(db)
                .await?;
                let avg = avg.unwrap_or(0.0);
                data.avg_memory_used_percent = if avg > 0.0 { Some(100.0 * avg / total as f64) } else { None };
            }
        }
    }
    data.outage_count = outages.len() as i32;
    data.outage_minutes_total = outages.iter().map(|o| o.duration_minutes).sum();
    let mut sorted = outages;
    sorted.sort_by(|a, b| b.duration_minutes.partial_cmp(&a.duration_minutes).unwrap_or(std::cmp::Ordering::Equal));
    sorted.truncate(20);
    data.outages = sorted;
    Ok(data)
}

async fn wan_uptime(ctx: &AppCtx, start: Ts, end: Ts) -> anyhow::Result<(Option<f64>, Vec<Outage>)> {
    let hosts: Vec<Uuid> = sqlx::query_scalar(r#"SELECT "Id" FROM "MonitoredHosts" WHERE "Enabled""#).fetch_all(&ctx.db).await?;
    if hosts.is_empty() {
        return Ok((None, vec![]));
    }
    let samples: Vec<(Ts, bool)> = sqlx::query_as(
        r#"SELECT "Timestamp","IsTimeout" FROM "LatencyMeasurements" WHERE "MonitoredHostId" = ANY($1) AND "Timestamp" >= $2 AND "Timestamp" < $3"#,
    )
    .bind(&hosts)
    .bind(start)
    .bind(end)
    .fetch_all(&ctx.db)
    .await?;
    if samples.is_empty() {
        return Ok((None, vec![]));
    }
    let mut buckets: HashMap<i64, bool> = HashMap::new();
    for (t, timeout) in samples {
        let minute = t.timestamp() - t.timestamp().rem_euclid(60);
        let e = buckets.entry(minute).or_insert(false);
        *e |= !timeout;
    }
    let mut b: Vec<(i64, bool)> = buckets.into_iter().collect();
    b.sort_by_key(|x| x.0);
    let up = b.iter().filter(|x| x.1).count();
    let pct = 100.0 * up as f64 / b.len() as f64;
    let mut outages = vec![];
    let (mut start_m, mut last_down): (Option<i64>, Option<i64>) = (None, None);
    let mk = |s: i64, l: i64| {
        let e = l + 60;
        Outage {
            started_at: DateTime::from_timestamp(s, 0).unwrap(),
            ended_at: DateTime::from_timestamp(e, 0).unwrap(),
            duration_minutes: (e - s) as f64 / 60.0,
        }
    };
    for (m, upm) in b {
        if !upm {
            start_m.get_or_insert(m);
            last_down = Some(m);
        } else if let Some(s) = start_m.take() {
            outages.push(mk(s, last_down.unwrap()));
        }
    }
    if let Some(s) = start_m {
        outages.push(mk(s, last_down.unwrap()));
    }
    Ok((Some(pct), outages))
}

async fn device_uptime(ctx: &AppCtx, device: Uuid, start: Ts, end: Ts, interval: i32) -> anyhow::Result<(Option<f64>, Vec<Outage>)> {
    let ts: Vec<Ts> = sqlx::query_scalar(
        r#"SELECT "Timestamp" FROM "DeviceMetrics" WHERE "DeviceId" = $1 AND "Timestamp" >= $2 AND "Timestamp" < $3 ORDER BY "Timestamp""#,
    )
    .bind(device)
    .bind(start)
    .bind(end)
    .fetch_all(&ctx.db)
    .await?;
    let known_before: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "DeviceMetrics" WHERE "DeviceId" = $1 AND "Timestamp" < $2)"#)
        .bind(device)
        .bind(start)
        .fetch_one(&ctx.db)
        .await?;
    let end_capped = end.min(Utc::now());
    // A device added during the period is only judged from then on
    let start = match ts.first() {
        Some(first) if !known_before => *first,
        Some(_) => start,
        None if known_before => {
            let minutes = (end_capped - start).num_milliseconds() as f64 / 60_000.0;
            return Ok((Some(0.0), vec![Outage { started_at: start, ended_at: end_capped, duration_minutes: minutes }]));
        }
        None => return Ok((None, vec![])),
    };
    // Samples come with the first poll after a minute, so up to a poll later. One may be missing
    let every = crate::polling::service::METRIC_INTERVAL.as_secs() as i64 + (interval as i64).max(5) + 5;
    let gap = Duration::seconds(every * 5 / 2);
    let mut outages = vec![];
    let mut down = Duration::zero();
    let mins = |d: Duration| d.num_milliseconds() as f64 / 60_000.0;
    if ts[0] - start > gap {
        outages.push(Outage { started_at: start, ended_at: ts[0], duration_minutes: mins(ts[0] - start) });
        down += ts[0] - start;
    }
    for w in ts.windows(2) {
        let g = w[1] - w[0];
        if g > gap {
            outages.push(Outage { started_at: w[0], ended_at: w[1], duration_minutes: mins(g) });
            down += g;
        }
    }
    let last = *ts.last().unwrap();
    if end_capped - last > gap {
        outages.push(Outage { started_at: last, ended_at: end_capped, duration_minutes: mins(end_capped - last) });
        down += end_capped - last;
    }
    let total = end_capped - start;
    let pct = if total.num_milliseconds() > 0 { 100.0 * (1.0 - down.num_milliseconds() as f64 / total.num_milliseconds() as f64) } else { 0.0 };
    Ok((Some(pct.clamp(0.0, 100.0)), outages))
}

async fn maybe_email(ctx: &AppCtx, net: &ReportData, per: &[(Device, ReportData)], start: Ts, end: Ts) -> anyhow::Result<()> {
    let mut all = crate::services::settings::all(&ctx.db).await?;
    all.extend(crate::services::alerts::alert_settings(&ctx.db, &ctx.creds).await?);
    if all.get("reports.enabled").map(String::as_str) != Some("true") {
        return Ok(());
    }
    let Some(to) = all.get("reports.email.to").filter(|s| !s.trim().is_empty()) else { return Ok(()) };
    let (Some(host), Some(from)) =
        (all.get("alert.smtp.host").filter(|s| !s.trim().is_empty()), all.get("alert.smtp.from").filter(|s| !s.trim().is_empty()))
    else {
        return Ok(());
    };
    let row = |l: &str, v: &str| {
        format!("<tr><td style=\"padding:4px 8px;color:#666\">{l}</td><td style=\"padding:4px 8px;text-align:right;font-weight:600\">{v}</td></tr>")
    };
    let mut h = String::from("<div style=\"font-family:Segoe UI,Arial,sans-serif;color:#1a1a1a;max-width:640px\">");
    h.push_str("<h2 style=\"margin-bottom:0\">Weekly Network Report</h2>");
    h.push_str(&format!("<p style=\"color:#666;margin-top:4px\">{} &ndash; {}</p>", start.format("%b %-d, %Y"), end.format("%b %-d, %Y")));
    h.push_str("<h3>Network summary</h3><table style=\"border-collapse:collapse;width:100%\">");
    h.push_str(&row("Total data transferred", &format!("{} up / {} down", format_bytes(net.total_tx_bytes), format_bytes(net.total_rx_bytes))));
    if let Some(u) = net.uptime_percent {
        h.push_str(&row(
            "Internet uptime",
            &format!("{u:.2}% ({} interruption(s), {:.0} min total)", net.outage_count, net.outage_minutes_total),
        ));
    }
    h.push_str("</table><h3>Daily data volume</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
    h.push_str("<tr><th style=\"text-align:left;padding:4px 8px\">Day</th><th style=\"text-align:right;padding:4px 8px\">Up</th><th style=\"text-align:right;padding:4px 8px\">Down</th></tr>");
    for d in &net.daily_volume {
        h.push_str(&format!(
            "<tr><td style=\"padding:4px 8px\">{}</td><td style=\"text-align:right;padding:4px 8px\">{}</td><td style=\"text-align:right;padding:4px 8px\">{}</td></tr>",
            d.date.format("%a %b %-d"),
            format_bytes(d.tx_bytes),
            format_bytes(d.rx_bytes)
        ));
    }
    h.push_str("</table>");
    if !net.top_applications.is_empty() {
        h.push_str("<h3>Top applications</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
        for a in net.top_applications.iter().take(5) {
            h.push_str(&format!(
                "<tr><td style=\"padding:4px 8px\">{}</td><td style=\"text-align:right;padding:4px 8px\">{}</td></tr>",
                html_escape(&a.application),
                format_bytes(a.tx_bytes + a.rx_bytes)
            ));
        }
        h.push_str("</table>");
    }
    if !net.new_devices.is_empty() {
        h.push_str("<h3>New devices seen</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
        for n in net.new_devices.iter().take(10) {
            h.push_str(&format!(
                "<tr><td style=\"padding:4px 8px\">{}</td><td style=\"padding:4px 8px\">{}</td><td style=\"padding:4px 8px\">{}</td></tr>",
                // Often the DHCP host name, which any device on the network picks itself
                html_escape(n.display_name.as_deref().unwrap_or(&n.mac_address)),
                html_escape(n.ip_address.as_deref().unwrap_or_default()),
                n.first_seen_at.format("%b %-d, %H:%M")
            ));
        }
        h.push_str("</table>");
    }
    if !per.is_empty() {
        h.push_str("<h3>Per-device breakdown</h3><table style=\"border-collapse:collapse;width:100%;font-size:13px\">");
        h.push_str("<tr><th style=\"text-align:left;padding:4px 8px\">Device</th><th style=\"text-align:right;padding:4px 8px\">Data</th><th style=\"text-align:right;padding:4px 8px\">Uptime</th><th style=\"text-align:right;padding:4px 8px\">Avg CPU</th></tr>");
        for (d, data) in per {
            let up = data.uptime_percent.map(|u| format!("{u:.1}%")).unwrap_or_else(|| "-".into());
            let cpu = data.avg_cpu_usage.map(|c| format!("{c:.0}%")).unwrap_or_else(|| "-".into());
            h.push_str(&format!(
                "<tr><td style=\"padding:4px 8px\">{}</td><td style=\"text-align:right;padding:4px 8px\">{}</td><td style=\"text-align:right;padding:4px 8px\">{up}</td><td style=\"text-align:right;padding:4px 8px\">{cpu}</td></tr>",
                html_escape(&d.name),
                format_bytes(data.total_tx_bytes + data.total_rx_bytes)
            ));
        }
        h.push_str("</table>");
    }
    h.push_str("<p style=\"color:#999;font-size:12px;margin-top:24px\">Sent automatically by MikroNet.</p></div>");
    let subject = format!("[MikroNet] Weekly network report ({} - {})", start.format("%b %-d"), end.format("%b %-d"));
    crate::services::alerts::send_mail(&all, host, from, to, &subject, &h, true).await?;
    sqlx::query(r#"UPDATE "NetworkReports" SET "Emailed" = true WHERE "PeriodStart" = $1 AND "PeriodEnd" = $2"#)
        .bind(start)
        .bind(end)
        .execute(&ctx.db)
        .await?;
    Ok(())
}
