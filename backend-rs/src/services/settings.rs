//! The `AppSettings` key/value table. Every read and write of it goes through here.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgExecutor, PgPool};

use crate::services::dataprotection::CredentialProtection;

/// The longest key and value the table holds, in characters.
pub const MAX_KEY: usize = 100;
pub const MAX_VALUE: usize = 500;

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

/// Where the token of an outside service comes from. One set in the server environment wins, so the
/// web UI can't change it; otherwise an admin saves it in Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenSource {
    Env,
    Settings,
    None,
}

impl TokenSource {
    pub fn of(env: Option<&str>, saved: bool) -> Self {
        match (env, saved) {
            (Some(_), _) => TokenSource::Env,
            (None, true) => TokenSource::Settings,
            (None, false) => TokenSource::None,
        }
    }
}

/// The token from the environment, else the one saved encrypted under `key`.
pub async fn token(db: &PgPool, creds: &CredentialProtection, env: Option<&str>, key: &str) -> anyhow::Result<Option<String>> {
    if let Some(t) = env {
        return Ok(Some(t.to_string()));
    }
    Ok(get(db, key).await?.map(|v| creds.unprotect(&v)).filter(|t| !t.is_empty()))
}

/// Saves a token encrypted, or removes it when empty.
pub async fn save_token(db: &PgPool, creds: &CredentialProtection, key: &str, token: &str) -> anyhow::Result<()> {
    if token.is_empty() { delete(db, key).await } else { upsert(db, key, &creds.protect(token)).await }
}

/// Tokens go into download URLs, so only letters and digits are accepted.
pub fn is_valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= 200 && t.chars().all(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::{TokenSource, is_valid_token, parse_list};

    #[test]
    fn the_environment_wins_over_a_saved_token() {
        assert_eq!(TokenSource::of(Some("x"), true), TokenSource::Env);
        assert_eq!(TokenSource::of(None, true), TokenSource::Settings);
        assert_eq!(TokenSource::of(None, false), TokenSource::None);
    }

    #[test]
    fn tokens_are_letters_and_digits() {
        assert!(is_valid_token("a1B2c3"));
        for bad in ["", "a b", "a&b=c", "tok/../x", "ä", &"a".repeat(201)] {
            assert!(!is_valid_token(bad), "{bad}");
        }
    }

    #[test]
    fn parse_list_trims_and_drops_empty_items() {
        assert_eq!(parse_list(Some(" a, b ,,c ")), Some(vec!["a".into(), "b".into(), "c".into()]));
        assert_eq!(parse_list(Some("  ")), None);
        assert_eq!(parse_list(None), None);
    }
}
