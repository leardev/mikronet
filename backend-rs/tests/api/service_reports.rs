use chrono::{DateTime, Duration, TimeZone, Utc};
use mikrotik_network::services::reports::{self, ReportData};
use uuid::Uuid;

use crate::common::{NewClient, TestApp, Traffic, client, device, traffic};

#[derive(sqlx::FromRow, Debug)]
#[sqlx(rename_all = "PascalCase")]
struct Report {
    id: Uuid,
    device_id: Option<Uuid>,
    period_start: DateTime<Utc>,
    period_end: DateTime<Utc>,
    data_json: String,
    is_manual: bool,
}

impl Report {
    fn data(&self) -> ReportData {
        serde_json::from_str(&self.data_json).unwrap()
    }
}

async fn reports(app: &TestApp) -> Vec<Report> {
    sqlx::query_as(r#"SELECT "Id","DeviceId","PeriodStart","PeriodEnd","DataJson","IsManual" FROM "NetworkReports" ORDER BY "PeriodStart""#)
        .fetch_all(&app.db)
        .await
        .unwrap()
}

async fn network_wide(app: &TestApp) -> Vec<Report> {
    reports(app).await.into_iter().filter(|r| r.device_id.is_none()).collect()
}

async fn scheduled_report(app: &TestApp, start: DateTime<Utc>, end: DateTime<Utc>) {
    sqlx::query(
        r#"INSERT INTO "NetworkReports" ("Id","PeriodStart","PeriodEnd","GeneratedAt","DataJson","Emailed","IsManual")
           VALUES (gen_random_uuid(),$1,$2,now(),'{}',false,false)"#,
    )
    .bind(start)
    .bind(end)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn generate_now_creates_network_wide_and_per_device_reports() {
    let app = TestApp::new().await;
    let router = device(&app, "Router1").await;
    traffic(&app, Traffic { minutes_ago: 24 * 60, source_mac: Some("aa:bb:cc:dd:ee:01"), ..Traffic::new(router, "Netflix", 1000, 50000) }).await;
    traffic(&app, Traffic { minutes_ago: 48 * 60, source_mac: Some("aa:bb:cc:dd:ee:02"), ..Traffic::new(router, "Steam", 500, 20000) }).await;
    client(&app, NewClient { ip: Some("10.0.0.50"), display_name: Some("New Laptop"), first_seen_days_ago: 1, ..NewClient::new("aa:bb:cc:dd:ee:03") }).await;

    let report_id = reports::generate_now(&app.ctx).await.unwrap();

    let all = reports(&app).await;
    assert_eq!(all.len(), 2, "one network-wide report and one per device");
    let network = all.iter().find(|r| r.device_id.is_none()).unwrap();
    assert_eq!(network.id, report_id);
    assert!(network.is_manual);
    let data = network.data();
    assert_eq!(data.total_tx_bytes, 1500);
    assert_eq!(data.total_rx_bytes, 70000);
    assert_eq!(data.top_applications.len(), 2);
    assert_eq!(data.top_applications[0].application, "Netflix"); // more bytes
    assert_eq!(data.new_devices.len(), 1);
    assert_eq!(data.new_devices[0].display_name.as_deref(), Some("New Laptop"));

    let per_device = all.iter().find(|r| r.device_id == Some(router)).unwrap().data();
    assert_eq!(per_device.total_tx_bytes, 1500);
    assert!(per_device.new_devices.is_empty(), "new-device detection is network-wide only");
}

#[tokio::test]
async fn generate_now_computes_wan_uptime_from_latency_measurements() {
    let app = TestApp::new().await;
    let host = Uuid::new_v4();
    app.sql(&format!(
        r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ('{host}','Test Host','9.9.9.9',true,0)"#
    ))
    .await;
    // 8 successful minutes, then 2 minutes where every sample times out (an outage)
    for i in 0..8 {
        app.sql(&format!(
            r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
               VALUES ('{host}', now() - interval '{} minutes', 10, false)"#,
            i + 3
        ))
        .await;
    }
    for i in 0..2 {
        app.sql(&format!(
            r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout")
               VALUES ('{host}', now() - interval '{} minutes', NULL, true)"#,
            i + 1
        ))
        .await;
    }

    reports::generate_now(&app.ctx).await.unwrap();

    let data = network_wide(&app).await[0].data();
    let uptime = data.uptime_percent.expect("uptime");
    assert!(uptime < 100.0, "{uptime}");
    assert_eq!(data.outage_count, 1);
}

#[tokio::test]
async fn a_devices_uptime_counts_from_when_it_was_added() {
    let app = TestApp::new().await;
    let router = device(&app, "Router1").await;
    let sample = async |minutes: std::ops::RangeInclusive<i32>| {
        for m in minutes {
            app.sql(&format!(r#"INSERT INTO "DeviceMetrics" ("DeviceId","Timestamp","CpuUsage") VALUES ('{router}', now() - interval '{m} minutes', 20)"#)).await;
        }
    };
    let report = async || {
        app.sql(r#"DELETE FROM "NetworkReports""#).await;
        reports::generate_now(&app.ctx).await.unwrap();
        reports(&app).await.into_iter().find(|r| r.device_id == Some(router)).unwrap().data()
    };
    // Added 100 minutes ago, offline for 20 of them; the six days before say nothing about it
    sample(0..=40).await;
    sample(60..=100).await;
    let data = report().await;
    assert_eq!(data.avg_cpu_usage, Some(20.0));
    assert_eq!(data.outage_count, 1);
    let uptime = data.uptime_percent.unwrap();
    assert!((79.0..81.0).contains(&uptime), "{uptime}");

    // Known before the period and silent all week
    app.sql(r#"DELETE FROM "DeviceMetrics""#).await;
    sample(8 * 24 * 60..=8 * 24 * 60).await;
    let data = report().await;
    assert_eq!((data.uptime_percent, data.outage_count), (Some(0.0), 1));
}

#[tokio::test]
async fn manual_report_does_not_shift_the_weekly_schedule() {
    let app = TestApp::new().await;
    let aug16 = Utc.with_ymd_and_hms(2026, 8, 16, 0, 0, 0).unwrap();
    scheduled_report(&app, aug16 - Duration::days(7), aug16).await;

    // A manual run mid-afternoon used to become the anchor for every later scheduled period
    reports::generate_now(&app.ctx).await.unwrap();
    reports::generate_due(&app.ctx, aug16 + Duration::days(7) + Duration::hours(1)).await.unwrap();

    let all = network_wide(&app).await;
    assert_eq!(all.iter().filter(|r| r.is_manual).count(), 1);
    let scheduled: Vec<&Report> = all.iter().filter(|r| !r.is_manual).collect();
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[1].period_start, aug16);
    assert_eq!(scheduled[1].period_end, aug16 + Duration::days(7));
}

#[tokio::test]
async fn generate_due_realigns_a_drifted_schedule_to_midnight() {
    let app = TestApp::new().await;
    // The production chain drifted to 14:15:45 after a manual run that predates the IsManual flag
    let drifted_end = Utc.with_ymd_and_hms(2026, 10, 11, 14, 15, 45).unwrap();
    scheduled_report(&app, drifted_end - Duration::days(7), drifted_end).await;

    reports::generate_due(&app.ctx, Utc.with_ymd_and_hms(2026, 10, 19, 3, 0, 0).unwrap()).await.unwrap();

    let all = network_wide(&app).await;
    let next = all.last().unwrap();
    assert_eq!(next.period_start, Utc.with_ymd_and_hms(2026, 10, 12, 0, 0, 0).unwrap());
    assert_eq!(next.period_end, Utc.with_ymd_and_hms(2026, 10, 19, 0, 0, 0).unwrap());
}

#[tokio::test]
async fn generate_due_does_nothing_before_the_period_ends() {
    let app = TestApp::new().await;
    let end = Utc.with_ymd_and_hms(2026, 10, 12, 0, 0, 0).unwrap();
    scheduled_report(&app, end - Duration::days(7), end).await;

    reports::generate_due(&app.ctx, end + Duration::days(6) + Duration::hours(23)).await.unwrap();

    assert_eq!(network_wide(&app).await.len(), 1);
}
