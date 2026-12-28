//! The migration runner: fresh installs, and databases created by the former (EF Core) migration chain.

use mikrotik_network::db::{LEGACY_LAST, migrate};
use mikrotik_network::migrations_list::MIGRATIONS;
use sqlx::PgPool;

use crate::common::TestDb;

async fn exists(db: &PgPool, table: &str) -> bool {
    sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL").bind(format!("\"{table}\"")).fetch_one(db).await.unwrap()
}

async fn applied(db: &PgPool) -> Vec<String> {
    sqlx::query_scalar(r#"SELECT "Id" FROM "SchemaMigrations" ORDER BY "Id""#).fetch_all(db).await.unwrap()
}

/// A database whose former history table lists the given scripts (schema itself left out).
async fn legacy(ids: &[&str]) -> TestDb {
    let db = TestDb::empty().await;
    sqlx::raw_sql(
        r#"CREATE TABLE "__EFMigrationsHistory" ("MigrationId" character varying(150) PRIMARY KEY, "ProductVersion" character varying(32) NOT NULL)"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    for id in ids {
        sqlx::query(r#"INSERT INTO "__EFMigrationsHistory" VALUES ($1, '9.0.0')"#).bind(id).execute(db.pool()).await.unwrap();
    }
    db
}

#[tokio::test]
async fn fresh_database_gets_every_migration_and_no_legacy_table() {
    let db = TestDb::new().await;
    let ids: Vec<String> = MIGRATIONS.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(applied(db.pool()).await, ids);
    assert!(!exists(db.pool(), "__EFMigrationsHistory").await);
    // Seed data of the initial script
    let retention: String =
        sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = 'retention.dnsQueries.days'"#).fetch_one(db.pool()).await.unwrap();
    assert_eq!(retention, "30");
    // Running again changes nothing
    migrate(&db.conn_str()).await.unwrap();
    assert_eq!(applied(db.pool()).await, ids);
}

#[tokio::test]
async fn complete_legacy_database_is_taken_over_without_rerunning_the_initial_script() {
    let db = legacy(&["20260421220146_InitialCreate", LEGACY_LAST]).await;
    // The former chain's last script left the same schema as the initial one; the scripts after the
    // initial one need it
    sqlx::raw_sql(sqlx::AssertSqlSafe(MIGRATIONS[0].1)).execute(db.pool()).await.unwrap();
    // Would fail if the initial script ran again: its tables exist
    migrate(&db.conn_str()).await.unwrap();
    let ids: Vec<String> = MIGRATIONS.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(applied(db.pool()).await, ids);
    assert!(!exists(db.pool(), "__EFMigrationsHistory").await);
    migrate(&db.conn_str()).await.unwrap();
}

#[tokio::test]
async fn incomplete_legacy_database_is_refused_unchanged() {
    let db = legacy(&["20260421220146_InitialCreate"]).await;
    let err = migrate(&db.conn_str()).await.unwrap_err().to_string();
    assert!(err.contains(LEGACY_LAST) && err.contains("previous release"), "{err}");
    assert!(exists(db.pool(), "__EFMigrationsHistory").await);
    assert!(!exists(db.pool(), "SchemaMigrations").await);
    assert!(!exists(db.pool(), "Devices").await);
}

/// Starting an older release on a taken-over database recreates an empty old history table before its
/// first script fails; this release still starts afterwards.
#[tokio::test]
async fn leftover_legacy_table_after_a_downgrade_attempt_is_dropped() {
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"CREATE TABLE "__EFMigrationsHistory" ("MigrationId" character varying(150) PRIMARY KEY, "ProductVersion" character varying(32) NOT NULL)"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    migrate(&db.conn_str()).await.unwrap();
    assert!(!exists(db.pool(), "__EFMigrationsHistory").await);
    let ids: Vec<String> = MIGRATIONS.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(applied(db.pool()).await, ids);
}

/// The DNS rollup's policy job starts refreshing as soon as the migration that creates it commits, so
/// the next migration's full refresh can find a refresh in progress (SQLSTATE 55P03); the runner waits
/// for it instead of failing startup.
#[tokio::test]
async fn fill_migration_waits_for_a_concurrent_rollup_refresh() {
    const FILL: &str = "20261211130001_FillDnsRollup";
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"INSERT INTO "DnsQueries" ("Timestamp", "ClientIp", "Domain", "QueryType") VALUES (now() - INTERVAL '3 days', '2001:db8::1', 'example.org', 'AAAA');"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(r#"DELETE FROM "SchemaMigrations" WHERE "Id" = $1"#).bind(FILL).execute(db.pool()).await.unwrap();
    let mat: String = sqlx::query_scalar(
        "SELECT format('%I.%I', materialization_hypertable_schema, materialization_hypertable_name) \
         FROM timescaledb_information.continuous_aggregates WHERE view_name = 'DnsQueries5Min'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    // A refresh that has claimed its window but cannot write yet stands in for the policy job
    let mut blocker = db.pool().begin().await.unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("LOCK TABLE {mat} IN ACCESS EXCLUSIVE MODE"))).execute(&mut *blocker).await.unwrap();
    let pool = db.pool().clone();
    let other = tokio::spawn(async move {
        sqlx::raw_sql(r#"CALL refresh_continuous_aggregate('"DnsQueries5Min"', NULL, NULL)"#).execute(&pool).await
    });
    // Internal TimescaleDB catalog (checked on 2.28) where a refresh claims its window before writing
    const RANGES: &str = "_timescaledb_catalog.continuous_aggs_jobs_refresh_ranges";
    let catalog: bool = sqlx::query_scalar("SELECT to_regclass($1) IS NOT NULL").bind(RANGES).fetch_one(db.pool()).await.unwrap();
    assert!(catalog, "TimescaleDB catalog changed: {RANGES} is gone, so this test cannot see a refresh claim its window");
    let mut claimed = false;
    for _ in 0..100 {
        claimed = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT EXISTS (SELECT 1 FROM {RANGES})")))
            .fetch_one(db.pool())
            .await
            .unwrap();
        if claimed {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(claimed, "the concurrent refresh never claimed its window");
    let conn_str = db.conn_str();
    let migration = tokio::spawn(async move { migrate(&conn_str).await });
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert!(!migration.is_finished(), "the fill migration did not meet the concurrent refresh");
    blocker.commit().await.unwrap();
    migration.await.unwrap().unwrap();
    other.await.unwrap().unwrap();
    assert!(applied(db.pool()).await.iter().any(|id| id == FILL));
    // Filled by either refresh; the wait above and the migration's success are what prove the retry
    let buckets: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "DnsQueries5Min""#).fetch_one(db.pool()).await.unwrap();
    assert_eq!(buckets, 1);
}

#[tokio::test]
async fn open_port_forward_incidents_keep_their_acknowledgement() {
    const ID: &str = "20261227190000_PublicServices";
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"DROP TABLE "PublicServices";
           INSERT INTO "IdsIncidents" ("Key", "RuleId", "Severity", "Title", "Detail", "Protocol", "FirstSeenAt", "LastSeenAt", "ResolvedAt", "HitCount")
           VALUES ('port-forward|AA:BB:CC:00:00:07|443', 'port-forward', 1, 't', '', 'TCP', now(), now(), NULL, 1),
                  ('port-forward|2001:db8::7|53', 'port-forward', 1, 't', '', 'UDP', now(), now(), NULL, 1),
                  ('port-forward|10.0.0.7|80', 'port-forward', 1, 't', '', NULL, now(), now(), NULL, 1),
                  ('port-forward|10.0.0.7|81', 'port-forward', 1, 't', '', 'TCP', now(), now(), now(), 1),
                  ('risky-port|10.0.0.7|22', 'risky-port', 1, 't', '', 'TCP', now(), now(), NULL, 1);"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(r#"DELETE FROM "SchemaMigrations" WHERE "Id" = $1"#).bind(ID).execute(db.pool()).await.unwrap();
    migrate(&db.conn_str()).await.unwrap();
    let keys: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(db.pool()).await.unwrap();
    assert_eq!(
        keys,
        ["port-forward|AA:BB:CC:00:00:07|TCP|443", "port-forward|2001:db8::7|UDP|53", "port-forward|10.0.0.7|80", "port-forward|10.0.0.7|81", "risky-port|10.0.0.7|22"]
    );
}

#[tokio::test]
async fn services_marked_by_mac_keep_their_mark_and_their_incidents() {
    const ID: &str = "20261228120000_ServicesByAddress";
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"ALTER TABLE "PublicServices" RENAME COLUMN "ClientIp" TO "ClientKey";
           INSERT INTO "Clients" ("MacAddress", "IpAddress", "Icon", "Source", "TxRate", "RxRate", "TxBytes", "RxBytes", "PrevTxBytes", "PrevRxBytes", "FirstSeenAt", "LastSeenAt")
           VALUES ('AA:BB:CC:00:00:07', '10.0.0.7', '', 'ARP', 0, 0, 0, 0, 0, 0, now(), now()), ('AA:BB:CC:00:00:08', NULL, '', 'ARP', 0, 0, 0, 0, 0, 0, now(), now());
           INSERT INTO "PublicServices" ("ClientKey", "Protocol", "Port", "MarkedBy", "MarkedAt")
           VALUES ('AA:BB:CC:00:00:07', 'TCP', 443, 'me', now()), ('AA:BB:CC:00:00:07', 'TCP', 80, 'me', now()), ('10.0.0.7', 'TCP', 80, 'you', now()),
                  ('AA:BB:CC:00:00:08', 'TCP', 443, 'me', now()), ('2001:db8::7', 'UDP', 443, 'me', now());
           INSERT INTO "IdsIncidents" ("Key", "RuleId", "Severity", "Title", "Detail", "ClientKey", "ClientIp", "Protocol", "Port", "FirstSeenAt", "LastSeenAt", "ResolvedAt", "HitCount")
           VALUES ('port-forward|AA:BB:CC:00:00:07|TCP|443', 'port-forward', 1, 't', '', 'AA:BB:CC:00:00:07', '10.0.0.7', 'tcp', 443, now(), now(), NULL, 1),
                  ('port-forward|AA:BB:CC:00:00:07|TCP|80', 'port-forward', 1, 't', '', 'AA:BB:CC:00:00:07', '10.0.0.7', 'TCP', 80, now(), now(), now(), 1),
                  ('port-forward|AA:BB:CC:00:00:07|TCP|81', 'port-forward', 1, 't', '', 'AA:BB:CC:00:00:07', NULL, 'TCP', 81, now(), now(), NULL, 1),
                  ('risky-port|AA:BB:CC:00:00:07|203.0.113.5|22|inbound', 'risky-port', 1, 't', '', 'AA:BB:CC:00:00:07', '10.0.0.7', 'TCP', 22, now(), now(), NULL, 1),
                  ('inbound-transfer|AA:BB:CC:00:00:07|2001:db8::9|TCP|443', 'inbound-transfer', 1, 't', '', 'AA:BB:CC:00:00:07', '2001:db8::7', 'TCP', 443, now(), now(), NULL, 1),
                  ('port-forward|10.0.0.9|TCP|443', 'port-forward', 1, 't', '', '10.0.0.9', '10.0.0.9', 'TCP', 443, now(), now(), NULL, 1),
                  ('threat-intel|AA:BB:CC:00:00:07|203.0.113.5|inbound', 'threat-intel', 1, 't', '', 'AA:BB:CC:00:00:07', '10.0.0.7', 'TCP', 443, now(), now(), NULL, 1);"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(r#"DELETE FROM "SchemaMigrations" WHERE "Id" = $1"#).bind(ID).execute(db.pool()).await.unwrap();
    migrate(&db.conn_str()).await.unwrap();
    let marks: Vec<(String, i32, String)> = sqlx::query_as(r#"SELECT "ClientIp", "Port", "MarkedBy" FROM "PublicServices" ORDER BY 1, 2"#).fetch_all(db.pool()).await.unwrap();
    assert_eq!(marks, [("10.0.0.7".into(), 80, "you".into()), ("10.0.0.7".into(), 443, "me".into()), ("2001:db8::7".into(), 443, "me".into())]);
    let keys: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(db.pool()).await.unwrap();
    assert_eq!(
        keys,
        [
            "port-forward|10.0.0.7|TCP|443",
            "port-forward|10.0.0.7|TCP|80",
            "port-forward|AA:BB:CC:00:00:07|TCP|81",
            "risky-port|10.0.0.7|203.0.113.5|22|inbound",
            "inbound-transfer|2001:db8::7|2001:db8::9|TCP|443",
            "port-forward|10.0.0.9|TCP|443",
            "threat-intel|AA:BB:CC:00:00:07|203.0.113.5|inbound"
        ]
    );
}

#[tokio::test]
async fn all_port_forward_incidents_get_their_protocol_in_the_key() {
    const ID: &str = "20261228200000_ServiceIncidentProtocol";
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"INSERT INTO "IdsIncidents" ("Key", "RuleId", "Severity", "Title", "Detail", "Protocol", "EvidenceJson", "FirstSeenAt", "LastSeenAt", "ResolvedAt", "HitCount")
           VALUES ('port-forward|10.0.0.7|443', 'port-forward', 1, 't', '', 'tcp', NULL, now(), now(), now(), 1),
                  ('port-forward|2001:db8::7|443', 'port-forward', 1, 't', '', NULL, '[{"peerIp":"203.0.113.5","protocol":"UDP"},{"protocol":"TCP"}]', now(), now(), NULL, 1),
                  ('port-forward|AA:BB:CC:00:00:07|80', 'port-forward', 1, 't', '', NULL, 'cut off "protocol":"TCP","por', now(), now(), now(), 1),
                  ('port-forward|10.0.0.7|81', 'port-forward', 1, 't', '', NULL, NULL, now(), now(), now(), 1),
                  ('port-forward|10.0.0.7|UDP|53', 'port-forward', 1, 't', '', 'UDP', NULL, now(), now(), NULL, 1),
                  ('port-scan|10.0.0.7|203.0.113.5', 'port-scan', 1, 't', '', 'TCP', NULL, now(), now(), NULL, 1);"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(r#"DELETE FROM "SchemaMigrations" WHERE "Id" = $1"#).bind(ID).execute(db.pool()).await.unwrap();
    migrate(&db.conn_str()).await.unwrap();
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(r#"SELECT "Key", "Protocol" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(db.pool()).await.unwrap();
    let of = |key: &str, protocol: Option<&str>| (key.to_string(), protocol.map(str::to_string));
    assert_eq!(
        rows,
        [
            of("port-forward|10.0.0.7|TCP|443", Some("TCP")),
            of("port-forward|2001:db8::7|UDP|443", Some("UDP")),
            of("port-forward|AA:BB:CC:00:00:07|TCP|80", Some("TCP")),
            of("port-forward|10.0.0.7|81", None),
            of("port-forward|10.0.0.7|UDP|53", Some("UDP")),
            of("port-scan|10.0.0.7|203.0.113.5", Some("TCP")),
        ]
    );
}

#[tokio::test]
async fn incidents_get_their_direction_in_the_key() {
    const ID: &str = "20261227200000_IncidentDirection";
    let db = TestDb::new().await;
    sqlx::raw_sql(
        r#"INSERT INTO "IdsIncidents" ("Key", "RuleId", "Severity", "Title", "Detail", "Inbound", "FirstSeenAt", "LastSeenAt", "HitCount")
           VALUES ('threat-intel|AA:BB:CC:00:00:07|2001:db8::7', 'threat-intel', 2, 't', '', true, now(), now(), 1),
                  ('threat-intel|10.0.0.7|203.0.113.5', 'threat-intel', 3, 't', '', false, now(), now(), 1),
                  ('risky-port|10.0.0.7|203.0.113.5|3389', 'risky-port', 2, 't', '', true, now(), now(), 1),
                  ('threat-intel|10.0.0.7|203.0.113.6', 'threat-intel', 3, 't', '', NULL, now(), now(), 1),
                  ('port-scan|10.0.0.7|203.0.113.5', 'port-scan', 2, 't', '', false, now(), now(), 1);"#,
    )
    .execute(db.pool())
    .await
    .unwrap();
    sqlx::query(r#"DELETE FROM "SchemaMigrations" WHERE "Id" = $1"#).bind(ID).execute(db.pool()).await.unwrap();
    migrate(&db.conn_str()).await.unwrap();
    let keys: Vec<String> = sqlx::query_scalar(r#"SELECT "Key" FROM "IdsIncidents" ORDER BY "Id""#).fetch_all(db.pool()).await.unwrap();
    assert_eq!(
        keys,
        [
            "threat-intel|AA:BB:CC:00:00:07|2001:db8::7|inbound",
            "threat-intel|10.0.0.7|203.0.113.5|outbound",
            "risky-port|10.0.0.7|203.0.113.5|3389|inbound",
            "threat-intel|10.0.0.7|203.0.113.6",
            "port-scan|10.0.0.7|203.0.113.5"
        ]
    );
}
