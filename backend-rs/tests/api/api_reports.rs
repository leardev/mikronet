use axum::http::StatusCode;
use chrono::{DateTime, Duration, TimeZone, Utc};
use uuid::Uuid;

use crate::common::{TestApp, device};

async fn report(app: &TestApp, start: DateTime<Utc>, device_id: Option<Uuid>, is_manual: bool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "NetworkReports" ("Id","DeviceId","PeriodStart","PeriodEnd","GeneratedAt","DataJson","Emailed","IsManual")
           VALUES ($1,$2,$3,$4,now(),'{}',false,$5)"#,
    )
    .bind(id)
    .bind(device_id)
    .bind(start)
    .bind(start + Duration::days(7))
    .bind(is_manual)
    .execute(&app.db)
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn delete_removes_the_network_report_and_its_per_device_reports_only() {
    let app = TestApp::new().await;
    let gw = device(&app, "gw01").await;
    // The production duplicate: the same week, one anchored at midnight and one at 14:15:45
    let midnight = Utc.with_ymd_and_hms(2026, 8, 16, 0, 0, 0).unwrap();
    let drifted = Utc.with_ymd_and_hms(2026, 8, 16, 14, 15, 45).unwrap();
    let duplicate = report(&app, drifted, None, false).await;
    report(&app, drifted, Some(gw), false).await;
    report(&app, midnight, None, false).await;
    report(&app, midnight, Some(gw), false).await;

    assert_eq!(app.delete(&format!("/api/v1/reports/{duplicate}")).await.status, StatusCode::NO_CONTENT);

    let left: Vec<DateTime<Utc>> = sqlx::query_scalar(r#"SELECT "PeriodStart" FROM "NetworkReports""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(left, [midnight, midnight]);
    assert_eq!(app.count("AuditLogEntries").await, 1);
}

#[tokio::test]
async fn delete_unknown_report_is_not_found() {
    let app = TestApp::new().await;
    assert_eq!(app.delete(&format!("/api/v1/reports/{}", Uuid::new_v4())).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn list_exposes_the_manual_flag_newest_first() {
    let app = TestApp::new().await;
    report(&app, Utc.with_ymd_and_hms(2026, 10, 4, 0, 0, 0).unwrap(), None, false).await;
    report(&app, Utc.with_ymd_and_hms(2026, 10, 6, 9, 0, 0).unwrap(), None, true).await;
    let list = app.get("/api/v1/reports").await.ok();
    assert_eq!(list[0]["isManual"], true);
    assert_eq!(list[1]["isManual"], false);
}
