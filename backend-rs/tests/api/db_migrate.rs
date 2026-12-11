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
