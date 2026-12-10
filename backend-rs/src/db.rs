//! Connection pool and the EF-compatible migrator.

use std::collections::HashSet;
use std::time::Duration;

use anyhow::Context;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{Connection, PgPool};

use crate::migrations_list::MIGRATIONS;

pub type Db = PgPool;

/// Parses an ADO.NET style connection string ("Host=..;Port=..;Database=..;Username=..;Password=..")
/// or a postgres:// URL.
pub fn connect_options(conn: &str) -> anyhow::Result<PgConnectOptions> {
    if conn.starts_with("postgres://") || conn.starts_with("postgresql://") {
        return Ok(conn.parse()?);
    }
    let mut o = PgConnectOptions::new();
    for part in conn.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "host" | "server" => o = o.host(v),
            "port" => o = o.port(v.parse().context("port")?),
            "database" | "db" => o = o.database(v),
            "username" | "user id" | "userid" | "user" => o = o.username(v),
            "password" | "pwd" => o = o.password(v),
            _ => {}
        }
    }
    Ok(o.application_name("mikrotik-network-rs"))
}

/// Retries `attempt` while the database is starting (30 tries, 2 s apart). A database container that
/// initialises on first start reports ready on its Unix socket before it accepts TCP connections.
async fn with_retry<T, F, Fut>(mut attempt: F) -> anyhow::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, sqlx::Error>>,
{
    let mut last = None;
    for _ in 0..30 {
        match attempt().await {
            Ok(v) => return Ok(v),
            Err(e) => {
                tracing::warn!("Database not reachable yet: {e}");
                last = Some(e);
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
    Err(last.map(anyhow::Error::from).unwrap_or_else(|| anyhow::anyhow!("database unreachable")))
}

pub async fn connect(conn: &str, max: u32) -> anyhow::Result<PgPool> {
    let opts = connect_options(conn)?;
    with_retry(|| {
        PgPoolOptions::new()
            .max_connections(max)
            .min_connections(1)
            .acquire_timeout(Duration::from_secs(30))
            .connect_with(opts.clone())
    })
    .await
}

/// Splits a script into statements on `;`, ignoring semicolons inside quotes, dollar-quoted
/// bodies and comments.
pub fn split_sql(sql: &str) -> Vec<String> {
    // EF executes every migration command on its own, so raw SQL commands may lack a trailing
    // semicolon; the lines EF itself emits between commands always start a new statement.
    let mut prepared = String::with_capacity(sql.len() + 64);
    for line in sql.lines() {
        if line.starts_with("INSERT INTO \"__EFMigrationsHistory\"") || line == "COMMIT;" || line == "START TRANSACTION;" {
            prepared.push_str(";\n");
        }
        prepared.push_str(line);
        prepared.push('\n');
    }
    let sql = prepared.as_str();
    let b = sql.as_bytes();
    let mut out = vec![];
    let mut start = 0;
    let mut i = 0;
    let mut dollar: Option<String> = None;
    while i < b.len() {
        if let Some(tag) = &dollar {
            if sql[i..].starts_with(tag.as_str()) {
                i += tag.len();
                dollar = None;
                continue;
            }
            i += 1;
            continue;
        }
        match b[i] {
            b'\'' => {
                i += 1;
                while i < b.len() {
                    if b[i] == b'\'' {
                        if i + 1 < b.len() && b[i + 1] == b'\'' {
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                i += 1;
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += 1;
                }
                i += 1;
            }
            b'-' if i + 1 < b.len() && b[i + 1] == b'-' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i += 2;
            }
            b'$' => {
                // $tag$ or $$
                let mut j = i + 1;
                while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
                    j += 1;
                }
                if j < b.len() && b[j] == b'$' {
                    dollar = Some(sql[i..=j].to_string());
                    i = j + 1;
                } else {
                    i += 1;
                }
            }
            b';' => {
                let stmt = sql[start..i].trim();
                if !stmt.is_empty() {
                    out.push(stmt.to_string());
                }
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    let tail = sql[start.min(sql.len())..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    out
}

const HISTORY_DDL: &str = r#"CREATE TABLE IF NOT EXISTS "__EFMigrationsHistory" (
    "MigrationId" character varying(150) NOT NULL,
    "ProductVersion" character varying(32) NOT NULL,
    CONSTRAINT "PK___EFMigrationsHistory" PRIMARY KEY ("MigrationId")
)"#;

/// Applies every embedded EF migration that `__EFMigrationsHistory` does not list yet, statement
/// by statement on one connection, so the scripts' own START TRANSACTION/COMMIT blocks and the
/// statements that must run outside a transaction behave exactly like `dotnet ef database update`.
pub async fn migrate(conn_str: &str) -> anyhow::Result<()> {
    let opts = connect_options(conn_str)?;
    // Startup runs this before connect(), so it needs the same patience with a starting database
    let mut conn = with_retry(|| sqlx::PgConnection::connect_with(&opts)).await?;
    // Same lock id is not shared with EF, but serializes concurrent Rust instances
    sqlx::raw_sql("SELECT pg_advisory_lock(7234001)").execute(&mut conn).await?;
    let result = async {
        sqlx::raw_sql(HISTORY_DDL).execute(&mut conn).await?;
        let applied: HashSet<String> =
            sqlx::query_scalar::<_, String>(r#"SELECT "MigrationId" FROM "__EFMigrationsHistory""#)
                .fetch_all(&mut conn)
                .await?
                .into_iter()
                .collect();
        let mut count = 0;
        for (id, script) in MIGRATIONS {
            if applied.contains(*id) {
                continue;
            }
            tracing::info!("Applying migration {id}");
            let stmts = split_sql(script);
            let record_at = record_position(&stmts);
            for (i, stmt) in stmts.iter().enumerate() {
                if record_at == Some(i)
                    && let Err(e) = record_migration(&mut conn, id).await
                {
                    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut conn).await;
                    return Err(e);
                }
                // The first script re-creates the history table inside a DO block; harmless
                if let Err(e) = sqlx::raw_sql(sqlx::AssertSqlSafe(stmt.as_str())).execute(&mut conn).await {
                    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut conn).await;
                    return Err(anyhow::anyhow!("migration {id} failed: {e}\nstatement: {stmt}"));
                }
            }
            if record_at == Some(stmts.len()) {
                record_migration(&mut conn, id).await?;
            }
            count += 1;
        }
        if count > 0 {
            tracing::info!("Applied {count} migration(s)");
        }
        anyhow::Ok(())
    }
    .await;
    let _ = sqlx::raw_sql("SELECT pg_advisory_unlock(7234001)").execute(&mut conn).await;
    let _ = conn.close().await;
    result
}

/// Where the runner records a script in the history table: `None` when the script records itself
/// (the EF-generated ones), otherwise just before its closing `COMMIT`, so the changes and the record
/// commit together, or after its last statement when it runs outside a transaction.
fn record_position(stmts: &[String]) -> Option<usize> {
    if stmts.iter().any(|s| s.starts_with("INSERT INTO \"__EFMigrationsHistory\"")) {
        return None;
    }
    match stmts.last() {
        Some(last) if last.eq_ignore_ascii_case("COMMIT") => Some(stmts.len() - 1),
        _ => Some(stmts.len()),
    }
}

async fn record_migration(conn: &mut sqlx::PgConnection, id: &str) -> anyhow::Result<()> {
    sqlx::query(r#"INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion") VALUES ($1, 'rust') ON CONFLICT DO NOTHING"#)
        .bind(id)
        .execute(&mut *conn)
        .await
        .map_err(|e| anyhow::anyhow!("recording migration {id} failed: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{record_position, split_sql};

    #[test]
    fn records_new_scripts_before_their_commit() {
        let own = split_sql("START TRANSACTION;\nCREATE TABLE a (x int);\nINSERT INTO \"__EFMigrationsHistory\" (\"MigrationId\", \"ProductVersion\")\nVALUES ('1_A', '11.0.0');\nCOMMIT;");
        assert_eq!(record_position(&own), None);
        let tx = split_sql("START TRANSACTION;\nCREATE TABLE a (x int);\nCOMMIT;");
        assert_eq!(record_position(&tx), Some(2));
        let bare = split_sql("CREATE MATERIALIZED VIEW v AS SELECT 1;");
        assert_eq!(record_position(&bare), Some(1));
    }

    #[test]
    fn splits_dollar_quotes() {
        let s = "DO $EF$ BEGIN SELECT 1; END $EF$;\nSTART TRANSACTION;\nINSERT INTO x VALUES ('a;b');\nCOMMIT;";
        let parts = split_sql(s);
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert!(parts[0].starts_with("DO $EF$"));
        assert_eq!(parts[2], "INSERT INTO x VALUES ('a;b')");
    }

    /// Every statement of every embedded migration must reach Postgres on its own: a command glued
    /// to the next one (missing `;` in the script) only fails on a fresh database. EF separates
    /// commands with a blank line, so a command keyword after a blank line starts a new one.
    #[test]
    fn migrations_split_into_single_commands() {
        const KEYWORDS: [&str; 9] = ["ALTER ", "CREATE ", "DELETE ", "DO ", "DROP ", "INSERT ", "SELECT ", "UPDATE ", "WITH "];
        for (id, script) in crate::migrations_list::MIGRATIONS {
            for stmt in split_sql(script) {
                let lines: Vec<&str> = stmt.lines().collect();
                let glued = lines
                    .windows(2)
                    .any(|w| w[0].trim().is_empty() && KEYWORDS.iter().any(|k| w[1].starts_with(k)));
                assert!(!glued, "{id}: statement continues with another command: {stmt}");
            }
        }
    }
}
