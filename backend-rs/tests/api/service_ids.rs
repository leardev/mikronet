use chrono::{DateTime, Duration, Utc};
use mikrotik_network::ids::models::{CRITICAL, INFO, IdsEvidence, IdsFinding, WARNING, rule_ids};
use mikrotik_network::polling::dto::ActiveConnectionDto;
use uuid::Uuid;

use crate::common::{TestApp, sink};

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

/// A finding of a connection rule about traffic from the internet.
fn visit(severity: i32, metric: f64, note: &str) -> IdsFinding {
    let mut f = finding("inbound-hog|AA|203.0.113.5", severity, metric, note);
    (f.rule_id, f.inbound) = ("inbound-hog".into(), Some(true));
    f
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
async fn an_incident_about_a_visitor_is_continued_when_it_comes_back() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    app.sql(
        r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt") VALUES (gen_random_uuid(),'a','IdsIncident','Webhook',0,true,now())"#,
    )
    .await;
    let alerts = async || {
        app.ctx.alerts.process_queue().await.unwrap();
        app.count("AlertNotifications").await
    };
    let past = Utc::now() - quiet_period() - Duration::minutes(5);
    ids.report(vec![visit(WARNING, 10.0, "a")], past);
    ids.flush(&app.ctx).await.unwrap();

    let all = incidents(&app).await;
    assert_eq!((all.len(), alerts().await), (1, 1));
    let resolved = all[0].resolved_at.expect("resolved");
    assert!((resolved - past).num_milliseconds().abs() < 1, "resolved at the last sighting");

    app.sql(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = now(), "AcknowledgedBy" = 'admin'"#).await;
    let acknowledged = async || {
        sqlx::query_scalar::<_, bool>(r#"SELECT "AcknowledgedAt" IS NOT NULL FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap()
    };

    ids.report(vec![visit(WARNING, 4.0, "again")], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    let all = incidents(&app).await;
    assert_eq!((all.len(), all[0].resolved_at, all[0].hit_count, all[0].peak_metric), (1, None, 2, Some(10.0)));
    assert!(all[0].evidence_json.as_deref().unwrap().contains(r#""note":"a""#), "the evidence of the peak is kept");
    assert_eq!((acknowledged().await, alerts().await), (vec![true], 1));

    // Worse than before: needs a fresh look
    ids.report(vec![visit(CRITICAL, 30.0, "worse")], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!((acknowledged().await, alerts().await), (vec![false], 2));
}

#[tokio::test]
async fn an_incident_that_comes_back_much_later_is_a_new_one() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    for (at, expected) in [(Utc::now() - Duration::hours(7), vec![(true, 1)]), (Utc::now(), vec![(true, 1), (false, 1)])] {
        ids.report(vec![visit(WARNING, 10.0, "a")], at);
        ids.flush(&app.ctx).await.unwrap();
        assert_eq!(incidents(&app).await.iter().map(|i| (i.resolved_at.is_some(), i.hit_count)).collect::<Vec<_>>(), expected);
    }
}

/// The key is the same for both directions: a client that contacts a blocklisted host, and the host connecting to it.
fn blocklisted(inbound: bool) -> IdsFinding {
    let mut f = finding("threat-intel|AA|8.8.8.8", if inbound { WARNING } else { CRITICAL }, 1.0, "c2");
    (f.rule_id, f.inbound) = ("threat-intel".into(), Some(inbound));
    f
}

/// Logins, configuration changes and what a client does itself are events of their own.
#[tokio::test]
async fn other_incidents_that_come_back_are_new_ones() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let change = |note: &str| {
        let mut f = finding("config|admin", WARNING, 1.0, note);
        (f.rule_id, f.metric, f.append_evidence) = (rule_ids::CONFIG_CHANGE.into(), None, true);
        f
    };
    for (at, note) in [(Utc::now() - Duration::hours(1), "first"), (Utc::now(), "second")] {
        ids.report(vec![change(note), blocklisted(false)], at);
        ids.flush(&app.ctx).await.unwrap();
    }
    let all = incidents(&app).await;
    assert_eq!(all.len(), 4);
    let evidence: Vec<_> = all.iter().filter(|i| i.key == "config|admin").map(|i| i.evidence_json.clone().unwrap()).collect();
    assert!(evidence[0].contains("first") && evidence[1].contains("second"), "{evidence:?}");
}

#[tokio::test]
async fn a_visit_does_not_continue_what_the_client_did_itself() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let ago = |minutes| Utc::now() - Duration::minutes(minutes);
    let acknowledged = async || {
        sqlx::query_as::<_, (i32, bool)>(r#"SELECT "Severity", "AcknowledgedAt" IS NOT NULL FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap()
    };
    ids.report(vec![blocklisted(false)], ago(60));
    ids.flush(&app.ctx).await.unwrap();
    app.sql(r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = now()"#).await;
    // The host connects to the client, and the client contacts it again
    ids.report(vec![blocklisted(true)], ago(5));
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(acknowledged().await, [(CRITICAL, true), (WARNING, false)]);
    ids.report(vec![blocklisted(false)], ago(4));
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(acknowledged().await, [(CRITICAL, true), (CRITICAL, false)]);
    let inbound: Vec<Option<bool>> = sqlx::query_scalar(r#"SELECT "Inbound" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(inbound, [Some(false), None], "one that saw both directions isn't continued either");
    ids.report(vec![blocklisted(true)], ago(3));
    ids.flush(&app.ctx).await.unwrap();
    let inbound: Vec<Option<bool>> = sqlx::query_scalar(r#"SELECT "Inbound" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(&app.db).await.unwrap();
    assert_eq!(inbound, [Some(false), None]);
}

#[tokio::test]
async fn text_the_database_refuses_does_not_hold_up_incidents() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let mut f = finding("dns|a\0b", WARNING, 1.0, "x\0y");
    (f.detail, f.peer_domain) = ("a\0b".into(), Some("a\0b.example.org".into()));
    ids.report(vec![f, scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.len(), 2);

    // Refused for another reason: given up after an hour, so the others get through
    let mut f = finding("k", WARNING, 1.0, "x");
    f.rule_id = "r".repeat(51);
    ids.report(vec![f], Utc::now() - Duration::hours(2));
    ids.report(vec![finding("other", WARNING, 1.0, "x")], Utc::now());
    assert!(ids.flush(&app.ctx).await.is_err());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.len(), 3);
}

#[tokio::test]
async fn a_failed_write_is_tried_again_and_still_alerts() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let mut events = app.ctx.hub.subscribe();
    ids.report(vec![visit(WARNING, 10.0, "a")], Utc::now() - Duration::hours(1));
    ids.flush(&app.ctx).await.unwrap();
    while events.try_recv().is_ok() {}

    // It comes back worse, next to another new one, while the table can't be written
    app.sql(r#"ALTER TABLE "IdsIncidents" ADD CONSTRAINT broken CHECK ("Severity" < 0) NOT VALID"#).await;
    ids.report(vec![visit(CRITICAL, 30.0, "worse"), scan()], Utc::now());
    assert!(ids.flush(&app.ctx).await.is_err());
    assert!(events.try_recv().is_err(), "nothing was stored");
    app.sql(r#"ALTER TABLE "IdsIncidents" DROP CONSTRAINT broken"#).await;
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.iter().map(|i| (i.severity, i.resolved_at.is_some())).collect::<Vec<_>>(), [(CRITICAL, false), (WARNING, false)]);
    let mut sent = 0;
    while let Ok(e) = events.try_recv() {
        sent += usize::from(e.starts_with("event: IdsIncident"));
    }
    assert_eq!(sent, 2);
}

#[tokio::test]
async fn traffic_from_the_internet_cannot_crowd_out_other_incidents() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let from_outside = |severity: i32| {
        move |i: usize| {
            let mut f = visit(severity, 1.0, "x");
            f.key = format!("{severity}|{i}");
            f
        }
    };
    ids.report((0..1_200).map(from_outside(INFO)).collect(), Utc::now());
    ids.report((0..3_000).map(from_outside(WARNING)).collect(), Utc::now());
    // A failed login from the internet is no exception; one from the LAN, and what else happens there, is
    let login = |key: &str, public: bool, severity| {
        let mut f = finding(key, severity, 1.0, "x");
        f.rule_id = rule_ids::LOGIN_FAILURE.into();
        f.peer_ip = public.then(|| "203.0.113.9".into());
        f
    };
    ids.report(vec![login("login-fail|out", true, WARNING), login("login-fail|lan", false, INFO), scan()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    let all = incidents(&app).await;
    let count = |of: i32| all.iter().filter(|i| i.severity == of).count();
    assert_eq!((count(INFO), count(WARNING)), (1_001, 1_501));
    assert!(all.iter().any(|i| i.key == "login-fail|lan") && !all.iter().any(|i| i.key == "login-fail|out"));
}

#[tokio::test]
async fn resolved_and_deleted_incidents_leave_room_for_new_ones() {
    let app = TestApp::new().await;
    let ids = &app.ctx.ext.ids;
    let visits = |of: &'static str| {
        (0..1_100).map(move |i| {
            let mut f = visit(INFO, 1.0, "x");
            f.key = format!("{of}|{i}");
            f
        })
    };
    // Not seen for so long that the first flush resolves them
    ids.report(visits("a").collect(), Utc::now() - Duration::minutes(11));
    ids.flush(&app.ctx).await.unwrap();
    ids.report(visits("b").collect(), Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.len(), 2_000);
    ids.purge(&app.ctx, false).await.unwrap();
    ids.report(visits("c").collect(), Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    assert_eq!(incidents(&app).await.len(), 1_000);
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

/// An unanswered connection of 192.168.1.10 to port `p` of 8.8.4.4.
fn flow(device: Uuid, p: i32) -> ActiveConnectionDto {
    ActiveConnectionDto {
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
    }
}

#[tokio::test]
async fn evaluate_connections_returns_flagged_flows_and_publishes_live_findings() {
    let app = TestApp::new().await;
    let device = Uuid::new_v4();
    let rows: Vec<ActiveConnectionDto> = (2000..2020).map(|p| flow(device, p)).collect();

    let flagged = app.ctx.ext.ids.evaluate_connections(&app.ctx, device, &rows, Utc::now());

    assert_eq!(flagged.len(), 20);
    assert!(app.ctx.ext.ids.live_findings().iter().any(|l| l.finding.rule_id == rule_ids::PORT_SCAN));
}

#[tokio::test]
async fn an_alert_links_to_the_incident_a_rule_recorded() {
    let app = TestApp::new().await;
    let hook = sink(200).await;
    app.sql(&format!(
        r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('alert.publicUrl','https://mikronet.example.org'), ('alert.webhook.url','{}/hook')"#,
        hook.url
    ))
    .await;
    app.sql(
        r#"INSERT INTO "AlertRules" ("Id","Name","EventType","Channel","CooldownMinutes","Enabled","CreatedAt")
           VALUES (gen_random_uuid(),'Security','IdsIncident','Webhook',0,TRUE,now())"#,
    )
    .await;
    let mut events = app.ctx.hub.subscribe();
    let ids = &app.ctx.ext.ids;
    let device = Uuid::new_v4();
    let rows: Vec<ActiveConnectionDto> = ["203.0.113.5", "2001:db8::5"]
        .into_iter()
        .map(|peer| ActiveConnectionDto { peer_ip: peer.into(), connection_count: 750, tcp_state: Some("established".into()), rx_bytes: 60, ..flow(device, 443) })
        .collect();
    ids.evaluate_connections(&app.ctx, device, &rows, Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    app.ctx.alerts.process_queue().await.unwrap();

    let id: i64 = sqlx::query_scalar(r#"SELECT "Id" FROM "IdsIncidents" WHERE "RuleId" = 'connection-flood'"#).fetch_one(&app.db).await.unwrap();
    let link = format!("/security?incident={id}");
    let sent: Vec<_> = hook.requests.lock().iter().map(|r| r.2.clone()).collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let message = sent[0]["message"].as_str().unwrap();
    assert!(message.ends_with("holds 1,500 tracked connections across 2 peers"), "{message}");
    assert_eq!(sent[0]["url"], format!("https://mikronet.example.org{link}"));
    // Chat tools show nothing but the text
    assert!(sent[0]["text"].as_str().unwrap().ends_with(&format!("\n\nDetails: https://mikronet.example.org{link}")), "{}", sent[0]["text"]);
    assert_eq!(app.get(&format!("/api/v1/ids/incidents/{id}")).await.ok()["incident"]["detail"], message);

    // Open pages and the history link to it too, also after delivery
    let mut live = vec![];
    while let Ok(e) = events.try_recv() {
        live.extend(e.starts_with("event: AlertTriggered").then_some(e));
    }
    assert!(live.len() == 1 && live[0].contains(&format!(r#""link":"{link}""#)), "{live:?}");
    let history = app.get("/api/v1/alerts/notifications").await.ok();
    assert_eq!((&history[0]["delivered"], &history[0]["link"]), (&true.into(), &link.as_str().into()));

    // An escalation is about the same incident
    let mut worse = finding("scan|AA|8.8.8.8", WARNING, 10.0, "a");
    ids.report(vec![worse.clone()], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    worse.severity = CRITICAL;
    ids.report(vec![worse], Utc::now());
    ids.flush(&app.ctx).await.unwrap();
    app.ctx.alerts.process_queue().await.unwrap();
    let urls: Vec<_> = hook.requests.lock()[1..].iter().map(|r| (r.2["title"].as_str().unwrap().to_string(), r.2["url"].clone())).collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls[1].0.starts_with("Escalated: ") && urls[0].1 == urls[1].1, "{urls:?}");
}
