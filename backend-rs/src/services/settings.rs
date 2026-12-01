//! The `AppSettings` key/value table. Every read and write of it goes through here.

use std::collections::HashMap;

use sqlx::{PgExecutor, PgPool};

/// One setting's value, if the row exists.
pub async fn get(db: &PgPool, key: &str) -> anyhow::Result<Option<String>> {
    Ok(sqlx::query_scalar(r#"SELECT "Value" FROM "AppSettings" WHERE "Key" = $1"#).bind(key).fetch_optional(db).await?)
}

/// A boolean setting stored as "true"/"false"; a missing row is `default`.
pub async fn get_bool(db: &PgPool, key: &str, default: bool) -> anyhow::Result<bool> {
    Ok(get(db, key).await?.map_or(default, |v| v == "true"))
}

/// A comma-separated list setting; `None` when the row is missing or blank.
pub async fn get_list(db: &PgPool, key: &str) -> anyhow::Result<Option<Vec<String>>> {
    Ok(parse_list(get(db, key).await?.as_deref()))
}

/// Splits a comma-separated value into trimmed, non-empty items; `None` for a missing or blank value.
pub fn parse_list(v: Option<&str>) -> Option<Vec<String>> {
    v.filter(|v| !v.trim().is_empty()).map(|v| v.split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect())
}

/// All settings whose key starts with `prefix` (e.g. "alert.").
pub async fn with_prefix(db: &PgPool, prefix: &str) -> anyhow::Result<HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings" WHERE starts_with("Key", $1)"#)
        .bind(prefix)
        .fetch_all(db)
        .await?
        .into_iter()
        .collect())
}

pub async fn all(db: &PgPool) -> anyhow::Result<HashMap<String, String>> {
    Ok(sqlx::query_as::<_, (String, String)>(r#"SELECT "Key","Value" FROM "AppSettings""#).fetch_all(db).await?.into_iter().collect())
}

/// Inserts or replaces a setting (works inside a transaction too).
pub async fn upsert<'e, E: PgExecutor<'e>>(db: E, key: &str, value: &str) -> anyhow::Result<()> {
    sqlx::query(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ($1,$2) ON CONFLICT ("Key") DO UPDATE SET "Value" = EXCLUDED."Value""#)
        .bind(key)
        .bind(value)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn upsert_bool<'e, E: PgExecutor<'e>>(db: E, key: &str, value: bool) -> anyhow::Result<()> {
    upsert(db, key, if value { "true" } else { "false" }).await
}

pub async fn delete(db: &PgPool, key: &str) -> anyhow::Result<()> {
    sqlx::query(r#"DELETE FROM "AppSettings" WHERE "Key" = $1"#).bind(key).execute(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_list;

    #[test]
    fn parse_list_trims_and_drops_empty_items() {
        assert_eq!(parse_list(Some(" a, b ,,c ")), Some(vec!["a".into(), "b".into(), "c".into()]));
        assert_eq!(parse_list(Some("  ")), None);
        assert_eq!(parse_list(None), None);
    }
}
