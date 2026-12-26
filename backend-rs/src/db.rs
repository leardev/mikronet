//! Connection pool and the migration runner.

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

const HISTORY_DDL: &str = r#"CREATE TABLE IF NOT EXISTS "SchemaMigrations" (
    "Id" character varying(150) NOT NULL,
    "AppliedAt" timestamp with time zone NOT NULL DEFAULT now(),
    CONSTRAINT "PK_SchemaMigrations" PRIMARY KEY ("Id")
)"#;

/// Last script of the migration chain that the initial script replaced (.NET EF Core era, history in
/// `__EFMigrationsHistory`): a database that ran it has exactly the initial script's schema.
pub const LEGACY_LAST: &str = "20261203120000_AddIncidentsMaintenanceAndConfigHistory";

/// A transaction with JIT off, for queries that add the newest raw rows to a rollup: the planner
/// overestimates those rows by orders of magnitude, and compiling the query then takes longer than running it.
pub async fn begin_without_jit(db: &PgPool) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET LOCAL jit = off").execute(&mut *tx).await?;
    Ok(tx)
}

/// Applies every embedded migration that `SchemaMigrations` does not list yet, statement by statement
/// on one connection, so a script's own START TRANSACTION/COMMIT blocks and the statements that must
/// run outside a transaction behave as written.
pub async fn migrate(conn_str: &str) -> anyhow::Result<()> {
    let opts = connect_options(conn_str)?;
    // Startup runs this before connect(), so it needs the same patience with a starting database
    let mut conn = with_retry(|| sqlx::PgConnection::connect_with(&opts)).await?;
    // Serializes concurrent instances
    sqlx::raw_sql("SELECT pg_advisory_lock(7234001)").execute(&mut conn).await?;
    let result = async {
        adopt_legacy(&mut conn).await?;
        sqlx::raw_sql(HISTORY_DDL).execute(&mut conn).await?;
        let applied: HashSet<String> = sqlx::query_scalar::<_, String>(r#"SELECT "Id" FROM "SchemaMigrations""#)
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
            let mut in_tx = false;
            for (i, stmt) in stmts.iter().enumerate() {
                if record_at == i
                    && let Err(e) = record_migration(&mut conn, id).await
                {
                    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut conn).await;
                    return Err(e);
                }
                let upper = stmt.to_ascii_uppercase();
                if upper.starts_with("START TRANSACTION") || upper == "BEGIN" {
                    in_tx = true;
                } else if upper == "COMMIT" || upper == "END" {
                    in_tx = false;
                }
                if let Err(e) = execute_when_unlocked(&mut conn, stmt, in_tx).await {
                    if in_tx {
                        let _ = sqlx::raw_sql("ROLLBACK").execute(&mut conn).await;
                    }
                    return Err(anyhow::anyhow!("migration {id} failed: {e}\nstatement: {stmt}"));
                }
            }
            if record_at == stmts.len() {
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

/// Runs one statement of a migration or of a startup task. Outside a transaction a statement that finds its lock taken
/// (SQLSTATE 55P03) is retried for up to two minutes: a continuous aggregate refresh fails that way
/// while another refresh of it runs, such as its policy job, which starts as soon as its migration commits.
pub async fn execute_when_unlocked(conn: &mut sqlx::PgConnection, stmt: &str, in_tx: bool) -> Result<(), sqlx::Error> {
    const ATTEMPTS: u32 = 60;
    let mut attempt = 1;
    loop {
        match sqlx::raw_sql(sqlx::AssertSqlSafe(stmt)).execute(&mut *conn).await {
            Err(sqlx::Error::Database(e)) if !in_tx && attempt < ATTEMPTS && e.code().as_deref() == Some("55P03") => {
                tracing::info!("Database statement waits for a lock held elsewhere ({e}); retrying");
                attempt += 1;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            result => return result.map(drop),
        }
    }
}

/// Takes over a database created by the former migration chain: when its history lists the chain's
/// last script, the schema equals the initial script's, so that script is recorded as applied and the
/// old history table dropped, in one transaction. A database stopped part-way through the old chain
/// cannot be brought forward any more and is refused unchanged. An old history table next to an
/// already taken-over history is left over from starting an older release (which recreates it empty
/// and then fails), and is dropped.
async fn adopt_legacy(conn: &mut sqlx::PgConnection) -> anyhow::Result<()> {
    let tables: (bool, bool) = sqlx::query_as(
        r#"SELECT to_regclass('"__EFMigrationsHistory"') IS NOT NULL, to_regclass('"SchemaMigrations"') IS NOT NULL"#,
    )
    .fetch_one(&mut *conn)
    .await?;
    let (legacy, current) = tables;
    if !legacy {
        return Ok(());
    }
    let adopted = current
        && sqlx::query_scalar::<_, bool>(r#"SELECT EXISTS (SELECT 1 FROM "SchemaMigrations" WHERE "Id" = $1)"#)
            .bind(MIGRATIONS[0].0)
            .fetch_one(&mut *conn)
            .await?;
    if !adopted {
        let complete: bool = sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "__EFMigrationsHistory" WHERE "MigrationId" = $1)"#)
            .bind(LEGACY_LAST)
            .fetch_one(&mut *conn)
            .await?;
        anyhow::ensure!(
            complete,
            "the database schema is older than this release supports: its last migration {LEGACY_LAST} is missing. \
             Start the previous release once to finish its migrations, then start this one"
        );
    }
    let mut tx = conn.begin().await?;
    sqlx::raw_sql(HISTORY_DDL).execute(&mut *tx).await?;
    sqlx::query(r#"INSERT INTO "SchemaMigrations" ("Id") VALUES ($1) ON CONFLICT DO NOTHING"#)
        .bind(MIGRATIONS[0].0)
        .execute(&mut *tx)
        .await?;
    sqlx::raw_sql(r#"DROP TABLE "__EFMigrationsHistory""#).execute(&mut *tx).await?;
    tx.commit().await?;
    if adopted {
        tracing::warn!("Dropped a leftover __EFMigrationsHistory table (an older release was started on this database)");
    } else {
        tracing::info!("Took over the schema of the former migration chain as {}", MIGRATIONS[0].0);
    }
    Ok(())
}

/// Where the runner records a script in the history table: just before its closing `COMMIT`, so the
/// changes and the record commit together, or after its last statement when it runs outside a transaction.
fn record_position(stmts: &[String]) -> usize {
    match stmts.last() {
        Some(last) if last.eq_ignore_ascii_case("COMMIT") => stmts.len() - 1,
        _ => stmts.len(),
    }
}

async fn record_migration(conn: &mut sqlx::PgConnection, id: &str) -> anyhow::Result<()> {
    sqlx::query(r#"INSERT INTO "SchemaMigrations" ("Id") VALUES ($1) ON CONFLICT DO NOTHING"#)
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
        let tx = split_sql("START TRANSACTION;\nCREATE TABLE a (x int);\nCOMMIT;");
        assert_eq!(record_position(&tx), 2);
        let bare = split_sql("CREATE MATERIALIZED VIEW v AS SELECT 1;");
        assert_eq!(record_position(&bare), 1);
    }

    #[test]
    fn splits_dollar_quotes() {
        let s = "DO $body$ BEGIN SELECT 1; END $body$;\nSTART TRANSACTION;\nINSERT INTO x VALUES ('a;b');\nCOMMIT;";
        let parts = split_sql(s);
        assert_eq!(parts.len(), 4, "{parts:?}");
        assert!(parts[0].starts_with("DO $body$"));
        assert_eq!(parts[2], "INSERT INTO x VALUES ('a;b')");
    }

    /// Whether a statement continues with another command: scripts separate commands with a blank
    /// line, so a command keyword after a blank line (past any leading comments) starts a new one.
    fn glued(stmt: &str) -> bool {
        const KEYWORDS: [&str; 9] = ["ALTER ", "CREATE ", "DELETE ", "DO ", "DROP ", "INSERT ", "SELECT ", "UPDATE ", "WITH "];
        let lines: Vec<&str> = stmt.lines().skip_while(|l| l.trim().is_empty() || l.starts_with("--")).collect();
        lines.windows(2).any(|w| w[0].trim().is_empty() && KEYWORDS.iter().any(|k| w[1].starts_with(k)))
    }

    #[test]
    fn detects_a_missing_semicolon() {
        let stmts = split_sql("-- note\n\nCREATE TABLE a (x int)\n\nCREATE TABLE b (y int);\n\n-- next\n\nCREATE TABLE c (z int);");
        assert_eq!(stmts.len(), 2);
        assert!(glued(&stmts[0]));
        assert!(!glued(&stmts[1]));
    }

    /// Every statement of every embedded migration must reach Postgres on its own: a command glued
    /// to the next one (missing `;` in the script) only fails on a fresh database.
    #[test]
    fn migrations_split_into_single_commands() {
        for (id, script) in crate::migrations_list::MIGRATIONS {
            for stmt in split_sql(script) {
                assert!(!glued(&stmt), "{id}: statement continues with another command: {stmt}");
            }
        }
    }
}
