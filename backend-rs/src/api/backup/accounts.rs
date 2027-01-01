//! MikroNet users with their passkeys, and API keys, in a settings backup. Passwords and keys are in the file only as
//! the hashes stored here; still, they are secrets and left out with the others.

use std::collections::HashMap;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use super::{file_error, reason};
use crate::api::accounts::{MAX_API_KEY_HOURS, MAX_API_KEYS, MAX_PASSKEYS, MAX_USERS, is_unique_violation, passkey_name};
use crate::auth::Principal;
use crate::error::ApiError;
use crate::services::local_auth::{check_role, check_username, is_usable_hash, lock_users};
use crate::services::passkeys::is_supported_key;

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Accounts {
    users: Vec<BackupUser>,
    api_keys: Vec<BackupApiKey>,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct BackupUser {
    /// Kept so importing into the same installation updates a user who was renamed since
    id: Uuid,
    username: String,
    password_hash: String,
    role: String,
    enabled: bool,
    created_at: DateTime<Utc>,
    #[serde(default)]
    #[sqlx(skip)]
    passkeys: Vec<BackupPasskey>,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct BackupPasskey {
    #[serde(skip)]
    user_id: Uuid,
    name: String,
    #[serde(with = "base64_bytes")]
    credential_id: Vec<u8>,
    #[serde(with = "base64_bytes")]
    public_key: Vec<u8>,
    algorithm: i32,
    rp_id: String,
    sign_count: i64,
    created_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct BackupApiKey {
    #[serde(with = "base64_bytes")]
    token_hash: Vec<u8>,
    name: String,
    role: String,
    created_by: Option<String>,
    /// The `id` of one of the file's users: the key is never worth more than that account is
    created_by_user_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    expires_at: Option<DateTime<Utc>>,
}

mod base64_bytes {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

pub(super) async fn load(db: &PgPool) -> anyhow::Result<Accounts> {
    let mut users: Vec<BackupUser> =
        sqlx::query_as(r#"SELECT "Id","Username","PasswordHash","Role","Enabled","CreatedAt" FROM "Users" ORDER BY lower("Username")"#).fetch_all(db).await?;
    let passkeys: Vec<BackupPasskey> = sqlx::query_as(
        r#"SELECT "UserId","Name","CredentialId","PublicKey","Algorithm","RpId","SignCount","CreatedAt" FROM "Passkeys" ORDER BY "CreatedAt""#,
    )
    .fetch_all(db)
    .await?;
    for mut p in passkeys {
        // Earlier versions took names an import refuses
        p.name = passkey_name(Some(&p.name));
        if let Some(u) = users.iter_mut().find(|u| u.id == p.user_id) {
            u.passkeys.push(p);
        }
    }
    let api_keys = sqlx::query_as(
        r#"SELECT "TokenHash","Name","Role","CreatedBy","CreatedByUserId","CreatedAt","ExpiresAt" FROM "AuthTokens"
           WHERE "Kind" = 'apikey' AND ("ExpiresAt" IS NULL OR "ExpiresAt" > now()) ORDER BY "CreatedAt""#,
    )
    .fetch_all(db)
    .await?;
    Ok(Accounts { users, api_keys })
}

/// What [`Accounts::save`] changed, for the audit log: by name, with roles and what else decides who gets in.
#[derive(Default)]
pub(super) struct Saved {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub api_keys: Vec<String>,
}

fn is_name(name: &str) -> bool {
    !name.trim().is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control)
}

impl Accounts {
    pub(super) fn is_empty(&self) -> bool {
        self.users.is_empty() && self.api_keys.is_empty()
    }

    pub(super) fn users(&self) -> usize {
        self.users.len()
    }

    pub(super) fn api_keys(&self) -> usize {
        self.api_keys.len()
    }

    /// The accounts, checked like the forms check them. API keys that expired since the export are dropped.
    pub(super) fn checked(mut self) -> Result<Accounts, ApiError> {
        if self.users.len() as i64 > MAX_USERS || self.api_keys.len() as i64 > MAX_API_KEYS {
            return Err(file_error("The backup holds more users or API keys than can be imported."));
        }
        for u in &mut self.users {
            let shown: String = u.username.trim().chars().take(64).collect();
            let bad = |why: &str| file_error(&format!("The user \"{shown}\" in the backup isn't valid. {why}"));
            u.username = check_username(&u.username).map_err(|e| bad(&reason(&e)))?;
            check_role(&u.role).map_err(|e| bad(&reason(&e)))?;
            if !is_usable_hash(&u.password_hash) {
                return Err(bad("The password can't be read."));
            }
            let usable = |p: &BackupPasskey| {
                is_name(&p.name)
                    && (16..=1023).contains(&p.credential_id.len())
                    && is_supported_key(p.algorithm, &p.public_key)
                    && (1..=253).contains(&p.rp_id.len())
                    && (0..=i64::from(u32::MAX)).contains(&p.sign_count)
            };
            if u.passkeys.len() as i64 > MAX_PASSKEYS {
                return Err(bad(&format!("A user can have up to {MAX_PASSKEYS} passkeys.")));
            }
            if !u.passkeys.iter().all(usable) {
                return Err(bad("A passkey can't be read."));
            }
        }
        let now = Utc::now();
        self.api_keys.retain(|k| k.expires_at.is_none_or(|t| t > now));
        for k in &mut self.api_keys {
            let shown: String = k.name.trim().chars().take(64).collect();
            let bad = |why: &str| file_error(&format!("The API key \"{shown}\" in the backup isn't valid. {why}"));
            check_role(&k.role).map_err(|e| bad(&reason(&e)))?;
            if !is_name(&k.name) || k.token_hash.len() != 32 {
                return Err(bad("It can't be read."));
            }
            if k.created_by_user_id.is_some_and(|id| !self.users.iter().any(|u| u.id == id)) {
                return Err(bad("The user who made it isn't in the backup."));
            }
            // As when a key is created: one without expiry ends with the account that made it. An hour more, as this
            // server's clock may be behind
            if k.expires_at.map_or(k.created_by_user_id.is_none(), |t| t > now + Duration::hours(MAX_API_KEY_HOURS + 1)) {
                return Err(bad("It would be valid for too long."));
            }
            k.created_by = k.created_by.take().map(|n| n.chars().take(100).collect());
        }
        Ok(self)
    }

    /// The caller checks that an administrator remains.
    pub(super) async fn save(&self, tx: &mut PgConnection, user: &Principal) -> Result<Saved, ApiError> {
        let mut saved = Saved::default();
        if self.is_empty() {
            return Ok(saved);
        }
        lock_users(tx).await?;
        // The file's user ids → the ids here
        let mut ids: HashMap<Uuid, Uuid> = HashMap::new();
        for u in &self.users {
            let here: Option<(Uuid, String, String, bool, String)> = sqlx::query_as(
                r#"SELECT "Id","PasswordHash","Role","Enabled","Username" FROM "Users" WHERE "Id" = $1 OR lower("Username") = lower($2) ORDER BY "Id" = $1 DESC LIMIT 1"#,
            )
            .bind(u.id)
            .bind(&u.username)
            .fetch_optional(&mut *tx)
            .await?;
            let id = here.as_ref().map_or(u.id, |(id, ..)| *id);
            let taken = || file_error(&format!("The backup has a user \"{}\", but someone else here has that name now. Rename that user first.", u.username));
            // The account with this name is another of the file's users, renamed since: one would overwrite the other
            if ids.values().any(|v| *v == id) || id != u.id && self.users.iter().any(|o| o.id == id) {
                return Err(taken());
            }
            let stored = sqlx::query(
                r#"INSERT INTO "Users" ("Id","Username","PasswordHash","Role","Enabled","CreatedAt") VALUES ($1,$2,$3,$4,$5,$6)
                   ON CONFLICT ("Id") DO UPDATE SET "Username"=EXCLUDED."Username","PasswordHash"=EXCLUDED."PasswordHash","Role"=EXCLUDED."Role","Enabled"=EXCLUDED."Enabled""#,
            )
            .bind(id)
            .bind(&u.username)
            .bind(&u.password_hash)
            .bind(&u.role)
            .bind(u.enabled)
            .bind(u.created_at)
            .execute(&mut *tx)
            .await;
            match stored {
                Err(e) if is_unique_violation(&e) => return Err(taken()),
                r => r?,
            };
            let new_password = here.as_ref().is_some_and(|(_, hash, ..)| *hash != u.password_hash);
            // As when an administrator sets a password or disables an account; whoever imports stays signed in
            if new_password || !u.enabled {
                sqlx::query(r#"DELETE FROM "AuthTokens" WHERE "UserId" = $1 AND "Id" IS DISTINCT FROM $2"#).bind(id).bind(user.token_id).execute(&mut *tx).await?;
            }
            if new_password {
                sqlx::query(r#"DELETE FROM "Passkeys" WHERE "UserId" = $1"#).bind(id).execute(&mut *tx).await?;
            }
            let mut passkeys_added = 0;
            for p in &u.passkeys {
                passkeys_added += sqlx::query(
                    r#"INSERT INTO "Passkeys" ("Id","UserId","Name","CredentialId","PublicKey","Algorithm","RpId","SignCount","CreatedAt")
                       VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT ("CredentialId") DO NOTHING"#,
                )
                .bind(Uuid::new_v4())
                .bind(id)
                .bind(&p.name)
                .bind(&p.credential_id)
                .bind(&p.public_key)
                .bind(p.algorithm)
                .bind(&p.rp_id)
                .bind(p.sign_count)
                .bind(p.created_at)
                .execute(&mut *tx)
                .await?
                .rows_affected();
            }
            let passkeys: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Passkeys" WHERE "UserId" = $1"#).bind(id).fetch_one(&mut *tx).await?;
            if passkeys > MAX_PASSKEYS {
                return Err(file_error(&format!("With this backup, the user \"{}\" would have more than {MAX_PASSKEYS} passkeys. Remove some of them first.", u.username)));
            }
            ids.insert(u.id, id);
            let (role_here, enabled_here) = here.as_ref().map_or((None, true), |(_, _, role, enabled, _)| (Some(role), *enabled));
            let mut changes = vec![];
            if let Some((.., name)) = here.as_ref().filter(|(.., name)| *name != u.username) {
                changes.push(format!("renamed from {name}"));
            }
            if role_here != Some(&u.role) {
                changes.push(format!("role {}", u.role));
            }
            if enabled_here != u.enabled {
                changes.push(if u.enabled { "enabled" } else { "disabled" }.to_string());
            }
            if new_password {
                changes.push("password changed".into());
            }
            if passkeys_added > 0 {
                changes.push(format!("passkeys added: {passkeys_added}"));
            }
            let entry = if changes.is_empty() { u.username.clone() } else { format!("{} ({})", u.username, changes.join(", ")) };
            if here.is_some() { &mut saved.updated } else { &mut saved.added }.push(entry);
        }
        // One change of the keys at a time, so the limit holds
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('mikronet.api-keys'))").execute(&mut *tx).await?;
        for k in &self.api_keys {
            let n = sqlx::query(
                r#"INSERT INTO "AuthTokens" ("Id","TokenHash","Kind","Name","Role","CreatedBy","CreatedByUserId","CreatedAt","ExpiresAt")
                   VALUES ($1,$2,'apikey',$3,$4,$5,$6,$7,$8) ON CONFLICT ("TokenHash") DO NOTHING"#,
            )
            .bind(Uuid::new_v4())
            .bind(&k.token_hash)
            .bind(&k.name)
            .bind(&k.role)
            .bind(&k.created_by)
            .bind(k.created_by_user_id.and_then(|u| ids.get(&u)))
            .bind(k.created_at)
            .bind(k.expires_at)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if n > 0 {
                saved.api_keys.push(format!("{} (role {})", k.name, k.role));
            }
        }
        let (users, keys): (i64, i64) =
            sqlx::query_as(r#"SELECT (SELECT COUNT(*) FROM "Users"), (SELECT COUNT(*) FROM "AuthTokens" WHERE "Kind" = 'apikey')"#).fetch_one(&mut *tx).await?;
        if users > MAX_USERS || keys > MAX_API_KEYS {
            return Err(file_error(&format!(
                "With this backup there would be more than {MAX_USERS} users or {MAX_API_KEYS} API keys. Delete ones you no longer need first."
            )));
        }
        Ok(saved)
    }
}
