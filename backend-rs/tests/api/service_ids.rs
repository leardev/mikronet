use chrono::{DateTime, Duration, Utc};
use mikrotik_network::ids::models::{IdsEvidence, IdsFinding, WARNING, CRITICAL, rule_ids};
use mikrotik_network::polling::dto::ActiveConnectionDto;
use uuid::Uuid;

use crate::common::TestApp;

/// Incidents go quiet (and are resolved) after this long without a hit.
fn quiet_period() -> Duration {
    Duration::minutes(10)
}

fn finding(key: &str, severity: i32, metric: f64, note: &str) -> IdsFinding {
    let mut f = IdsFinding::new(key, rule_ids::PORT_SCAN, severity, "Possible port scan", format!("touched {metric} ports"));
    f.client_key = Some("AA:BB:CC:00:00:01".into());
    f.client_ip = Some("192.168.1.10".into());
    f.peer_ip = Some("8.8.8.8".into());
    f.metric = Some(metric);
    let mut ev = IdsEvidence::at(Utc::now());
    ev.note = Some(note.into());
    f.evidence = vec![ev];
    f
}

fn scan() -> IdsFinding {
    finding("scan|AA|8.8.8.8", WARNING, 10.0, "a")
}

#[derive(sqlx::FromRow, Debug)]
#[sqlx(rename_all = "PascalCase")]
struct Incident {
    key: String,
    rule_id: String,
    client_key: Option<String>,
    severity: i32,
    resolved_at: Option<DateTime<Utc>>,
    hit_count: i32,
    peak_metric: Option<f64>,
    evidence_json: Option<String>,
}

async fn incidents(app: &TestApp) -> Vec<Incident> {
    sqlx::query_as(
        r#"SELECT "Key","RuleId","ClientKey","Severity","ResolvedAt","HitCount","PeakMetric","EvidenceJson" FROM "IdsIncidents" ORDER BY "Id""#,
    )
    .fetch_all(&app.db)
    .await
    .unwrap()
}

#[tokio::test]
async fn report_then_flush_inserts_one_incident() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();

    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].rule_id, rule_ids::PORT_SCAN);
    assert_eq!(all[0].client_key.as_deref(), Some("AA:BB:CC:00:00:01"));
    assert_eq!(all[0].resolved_at, None);
    assert_eq!(all[0].hit_count, 1);
    assert!(all[0].evidence_json.as_deref().unwrap().contains(r#""note":"a""#), "{:?}", all[0].evidence_json);
}

#[tokio::test]
async fn repeated_findings_fold_into_one_incident_keeping_peak_evidence_and_worst_severity() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let now = Utc::now();
    ids.report(vec![finding("scan|AA|8.8.8.8", WARNING, 10.0, "first")], now);
    ids.flush(&app.ctx).await.unwrap();
    ids.report(vec![finding("scan|AA|8.8.8.8", CRITICAL, 30.0, "peak")], now + Duration::seconds(5));
    ids.report(vec![finding("scan|AA|8.8.8.8", WARNING, 12.0, "later")], now + Duration::seconds(10));
    ids.flush(&app.ctx).await.unwrap();

    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].hit_count, 3);
    assert_eq!(all[0].peak_metric, Some(30.0));
    assert_eq!(all[0].severity, CRITICAL);
    let evidence = all[0].evidence_json.as_deref().unwrap();
    assert!(evidence.contains("peak"), "{evidence}");
    assert!(!evidence.contains("later"), "{evidence}");
}

#[tokio::test]
async fn only_an_escalation_takes_back_an_acknowledgement() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let acknowledged = async || {
        sqlx::query_scalar::<_, bool>(r#"SELECT "AcknowledgedAt" IS NOT NULL AND "AcknowledgedBy" IS NOT NULL FROM "IdsIncidents""#)
            .fetch_one(&app.db)
            .await
            .unwrap()
    };
    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    app.sql(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = now(), "AcknowledgedBy" = 'admin'"#).await;

    ids.report(vec![finding("scan|AA|8.8.8.8", WARNING, 20.0, "more of the same")], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert!(acknowledged().await);

    ids.report(vec![finding("scan|AA|8.8.8.8", CRITICAL, 30.0, "worse")], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert!(!acknowledged().await);
}

#[tokio::test]
async fn quiet_incident_is_resolved_and_recurrence_opens_a_new_one() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let past = Utc::now() - quiet_period() - Duration::minutes(5);
    ids.report(vec![scan()], past);
    ids.flush(&app.ctx).await.unwrap();

    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    let resolved = all[0].resolved_at.expect("resolved");
    assert!((resolved - past).num_milliseconds().abs() < 1, "resolved at the last sighting");

    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.len(), 2);
}

async fn suppress(app: &TestApp, rule_ids: &[&str], clients: &[&str], peer: Option<&str>) {
    sqlx::query(
        r#"INSERT INTO "IdsSuppressions" ("Id","RuleIds","Clients","Peer","CreatedAt","Enabled") VALUES ($1,$2,$3,$4,now(),true)"#,
    )
    .bind(Uuid::new_v4())
    .bind(rule_ids.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    .bind(clients.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    .bind(peer)
    .execute(&app.db)
    .await
    .unwrap();
}

#[tokio::test]
async fn suppressed_findings_are_not_recorded() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    suppress(&app, &[rule_ids::PORT_SCAN], &["AA:BB:CC:00:00:01"], None).await;
    ids.reload_suppressions(&app.ctx).await.unwrap();

    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();

    assert!(incidents(&app).await.is_empty());
}

#[tokio::test]
async fn new_suppression_resolves_matching_open_incident() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();

    suppress(&app, &[], &[], Some("8.8.8.8")).await;
    ids.reload_suppressions(&app.ctx).await.unwrap();
    ids.flush(&app.ctx).await.unwrap();

    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    assert!(all[0].resolved_at.is_some());
}

#[tokio::test]
async fn live_only_findings_are_never_stored() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let mut f = scan();
    f.persist = false;
    ids.report(vec![f], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert!(incidents(&app).await.is_empty());
}

#[tokio::test]
async fn purge_resolved_only_keeps_active_incidents() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    ids.report(vec![finding("old", WARNING, 10.0, "a")], Utc::now() - quiet_period() - Duration::minutes(1));
    ids.report(vec![finding("active", WARNING, 10.0, "a")], Utc::now());
    ids.flush(&app.ctx).await.unwrap();

    assert_eq!(ids.purge(&app.ctx, true).await.unwrap(), 1);
    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].key, "active");
}

#[tokio::test]
async fn purge_all_clears_active_incidents_which_reopen_on_their_next_hit() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();

    assert_eq!(ids.purge(&app.ctx, false).await.unwrap(), 1);
    ids.flush(&app.ctx).await.unwrap();
    assert!(incidents(&app).await.is_empty());

    ids.report(vec![scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    let all = incidents(&app).await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].hit_count, 1);
}

#[tokio::test]
async fn evaluate_connections_returns_flagged_flows_and_publishes_live_findings() {
    let app = TestApp::new().await;
    let device = Uuid::new_v4();
    let rows: Vec<ActiveConnectionDto> = (2000..2020)
        .map(|p| ActiveConnectionDto {
            id: format!("{device}|192.168.1.10|8.8.4.4|{p}|TCP"),
            device_id: device,
            device_name: "router".into(),
            protocol: "TCP".into(),
            client_ip: "192.168.1.10".into(),
            client_mac: None,
            client_name: None,
            client_icon: None,
            client_id: None,
            peer_ip: "8.8.4.4".into(),
            port: Some(p),
            source_port: None,
            domain: None,
            cname_target: None,
            application: "HTTPS".into(),
            as_name: None,
            as_domain: None,
            country_code: None,
            country_name: None,
            tx_bytes: 60,
            rx_bytes: 0,
            total_bytes: 60,
            tx_rate: 0,
            rx_rate: 0,
            connection_count: 1,
            tcp_state: Some("syn-sent".into()),
            is_router_originated: false,
            is_active: true,
            idle_seconds: Some(0.0),
            is_open: true,
            closed_seconds: None,
            timeout_seconds: Some(5.0),
            is_inbound: false,
        })
        .collect();

    let flagged = app.ctx.ext.ids.evaluate_connections(&app.ctx, device, &rows, Utc::now());

    assert_eq!(flagged.len(), 20);
    assert!(app.ctx.ext.ids.live_findings().iter().any(|l| l.finding.rule_id == rule_ids::PORT_SCAN));
}
