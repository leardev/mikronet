//! Local sign-in: password hashing, session and API-key tokens, and the throttle against password guessing.

use std::sync::LazyLock;

use tokio::sync::Semaphore;
use std::time::{Duration, Instant};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, Utc};
use dashmap::DashMap;
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::auth::{ADMIN_ROLE, Principal, VIEWER_ROLE};
use crate::error::{ApiError, ApiResult};

const SESSION_PREFIX: &str = "mns_";
pub const API_KEY_PREFIX: &str = "mnk_";
pub const SESSION_LIFETIME: chrono::Duration = chrono::Duration::days(7);
pub const MIN_PASSWORD_LEN: usize = 8;
/// Argon2 takes any length; a cap keeps one request from costing much more than another.
const MAX_PASSWORD_LEN: usize = 256;

/// What is checked against a stored hash: longer input can't be anyone's password and isn't worth hashing.
pub fn password_for_check(given: &str) -> String {
    given.chars().take(MAX_PASSWORD_LEN + 1).collect()
}

/// Each Argon2 run takes about 19 MiB: a few at a time, so a burst of sign-ins can't exhaust memory.
static HASHING: LazyLock<Semaphore> =
    LazyLock::new(|| Semaphore::new(std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8)));

/// Whether a bearer token is one of ours rather than a JWT.
pub fn is_local_token(token: &str) -> bool {
    token.starts_with(SESSION_PREFIX) || token.starts_with(API_KEY_PREFIX)
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    SystemRandom::new().fill(&mut b).expect("the system random generator works");
    b
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// A new token (shown once) and the hash that is stored.
pub fn new_token(prefix: &str) -> (String, Vec<u8>) {
    let token = format!("{prefix}{}", URL_SAFE_NO_PAD.encode(random_bytes::<32>()));
    let hash = hash_token(&token);
    (token, hash)
}

pub fn role_set(role: &str) -> std::collections::HashSet<String> {
    match role {
        ADMIN_ROLE => [ADMIN_ROLE, VIEWER_ROLE].into_iter().map(String::from).collect(),
        VIEWER_ROLE => [VIEWER_ROLE.to_string()].into_iter().collect(),
        _ => Default::default(),
    }
}

pub fn check_role(role: &str) -> ApiResult<()> {
    if role == ADMIN_ROLE || role == VIEWER_ROLE {
        return Ok(());
    }
    Err(field_error("role", "Choose Admin or Viewer."))
}

pub fn field_error(field: &str, message: &str) -> ApiError {
    ApiError::bad_request_json(json!({ "field": field, "message": message, "error": message }))
}

pub fn check_password(password: &str, field: &str) -> ApiResult<()> {
    let n = password.chars().count();
    if n < MIN_PASSWORD_LEN {
        return Err(field_error(field, &format!("Use at least {MIN_PASSWORD_LEN} characters.")));
    }
    if n > MAX_PASSWORD_LEN {
        return Err(field_error(field, &format!("Use at most {MAX_PASSWORD_LEN} characters.")));
    }
    Ok(())
}

/// The trimmed user name, or why it can't be used.
pub fn check_username(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(field_error("username", "Enter a user name."));
    }
    if name.chars().count() > 64 {
        return Err(field_error("username", "Use at most 64 characters."));
    }
    if name.chars().any(char::is_control) {
        return Err(field_error("username", "Use letters, digits and punctuation only."));
    }
    Ok(name.to_string())
}

pub async fn hash_password(password: String) -> anyhow::Result<String> {
    let _permit = HASHING.acquire().await?;
    tokio::task::spawn_blocking(move || {
        Argon2::default().hash_password(password.as_bytes()).map(|h| h.to_string()).map_err(|e| anyhow::anyhow!("hashing a password: {e}"))
    })
    .await?
}

/// Whether a hash from a settings backup is one a sign-in can check, without costing far more than our own.
pub fn is_usable_hash(hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else { return false };
    let Ok(params) = argon2::Params::try_from(&parsed) else { return false };
    hash.len() <= 512 && parsed.algorithm.as_str() == "argon2id" && parsed.hash.is_some() && params.m_cost() <= 128 * 1024 && params.t_cost() <= 10 && params.p_cost() <= 8
}

/// Compared against when the user doesn't exist, so the time taken doesn't tell which names exist.
static DUMMY_HASH: LazyLock<String> = LazyLock::new(|| {
    Argon2::default().hash_password(b"not a password of anyone").map(|h| h.to_string()).unwrap_or_default()
});

pub async fn verify_password(password: String, hash: Option<String>) -> bool {
    let Ok(_permit) = HASHING.acquire().await else { return false };
    tokio::task::spawn_blocking(move || {
        let stored = hash.as_deref().unwrap_or(DUMMY_HASH.as_str());
        let Ok(parsed) = PasswordHash::new(stored) else { return false };
        Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok() && hash.is_some()
    })
    .await
    .unwrap_or(false)
}

/// Whether requests must carry a token: an identity provider is on, or local accounts exist.
pub async fn sign_in_required<'e, E: sqlx::PgExecutor<'e>>(db: E) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        r#"SELECT COALESCE((SELECT "Value" = 'true' FROM "AppSettings" WHERE "Key" = 'oidc.enabled'), false)
                  OR EXISTS (SELECT 1 FROM "Users")"#,
    )
    .fetch_one(db)
    .await?)
}

pub async fn local_users_exist(db: &sqlx::PgPool) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(r#"SELECT EXISTS (SELECT 1 FROM "Users")"#).fetch_one(db).await?)
}

/// Refuses a change that would leave local accounts without an enabled administrator while no identity
/// provider is on: nobody could manage MikroNet any more. Call inside the transaction, after the change.
pub async fn check_admin_remains(tx: &mut sqlx::PgConnection) -> ApiResult<()> {
    let (users, admins, oidc): (i64, i64, bool) = sqlx::query_as(
        r#"SELECT COUNT(*), COUNT(*) FILTER (WHERE "Role" = 'admin' AND "Enabled"),
                  COALESCE((SELECT "Value" = 'true' FROM "AppSettings" WHERE "Key" = 'oidc.enabled'), false)
           FROM "Users""#,
    )
    .fetch_one(tx)
    .await?;
    if users > 0 && admins == 0 && !oidc {
        let message = "Keep at least one enabled administrator. Without one, nobody could manage MikroNet.";
        return Err(ApiError::Conflict(json!({ "code": "last_admin", "message": message, "error": message })));
    }
    Ok(())
}

/// Serializes changes to accounts, so two of them can't each remove "the other" last administrator.
pub async fn lock_users(tx: &mut sqlx::PgConnection) -> anyhow::Result<()> {
    sqlx::query(r#"LOCK TABLE "Users" IN SHARE ROW EXCLUSIVE MODE"#).execute(tx).await?;
    Ok(())
}

/// Expired tokens are of no use to anyone; expired API keys stay listed for a month.
pub async fn purge_expired(tx: &mut sqlx::PgConnection) -> anyhow::Result<()> {
    sqlx::query(r#"DELETE FROM "AuthTokens" WHERE "ExpiresAt" < now() - interval '30 days'"#).execute(tx).await?;
    Ok(())
}

/// A new session for a user who just signed in.
pub async fn create_session(db: &sqlx::PgPool, user_id: Uuid) -> anyhow::Result<(String, DateTime<Utc>)> {
    let (token, hash) = new_token(SESSION_PREFIX);
    let now = Utc::now();
    let expires_at = now + SESSION_LIFETIME;
    let mut tx = db.begin().await?;
    purge_expired(&mut tx).await?;
    sqlx::query(r#"INSERT INTO "AuthTokens" ("Id","TokenHash","Kind","UserId","CreatedAt","ExpiresAt") VALUES ($1,$2,'session',$3,$4,$5)"#)
        .bind(Uuid::new_v4())
        .bind(hash)
        .bind(user_id)
        .bind(now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
    sqlx::query(r#"UPDATE "Users" SET "LastSignInAt" = $2 WHERE "Id" = $1"#).bind(user_id).bind(now).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok((token, expires_at))
}

/// The caller behind a session or API key; `None` when the token is unknown, expired, or its user is disabled.
/// API keys without an expiry work until they are revoked.
pub async fn principal_for_token(db: &sqlx::PgPool, token: &str) -> anyhow::Result<Option<Principal>> {
    let row: Option<(Uuid, String, Option<String>, Option<String>, Option<DateTime<Utc>>, Option<DateTime<Utc>>, Option<Uuid>, Option<String>, Option<String>)> =
        sqlx::query_as(
            // An API key made by a local admin is worth no more than that account is now: a viewer's at most,
            // nothing once it's disabled (deleting it deletes the key)
            r#"SELECT t."Id", t."Kind", t."Name",
                      CASE WHEN c."Role" = 'viewer' THEN 'viewer' ELSE t."Role" END,
                      t."ExpiresAt", t."LastUsedAt", u."Id", u."Username", u."Role"
               FROM "AuthTokens" t LEFT JOIN "Users" u ON u."Id" = t."UserId" LEFT JOIN "Users" c ON c."Id" = t."CreatedByUserId"
               WHERE t."TokenHash" = $1 AND (t."ExpiresAt" IS NULL OR t."ExpiresAt" > now()) AND (t."UserId" IS NULL OR u."Enabled")
                 AND (t."CreatedByUserId" IS NULL OR c."Enabled")"#,
        )
        .bind(hash_token(token))
        .fetch_optional(db)
        .await?;
    let Some((id, kind, key_name, key_role, expires_at, last_used, user_id, username, user_role)) = row else { return Ok(None) };
    // At most one write a minute per token, not one per request
    if last_used.is_none_or(|t| Utc::now() - t > chrono::Duration::minutes(1)) {
        sqlx::query(r#"UPDATE "AuthTokens" SET "LastUsedAt" = now() WHERE "Id" = $1"#).bind(id).execute(db).await?;
    }
    let api_key = kind == "apikey";
    let (name, subject, role) = if api_key {
        (key_name.map(|n| format!("{n} (API key)")), format!("apikey:{id}"), key_role)
    } else {
        (username, format!("local:{}", user_id.unwrap_or_default()), user_role)
    };
    Ok(Some(Principal {
        authenticated: true,
        name,
        subject: Some(subject),
        roles: role_set(role.as_deref().unwrap_or_default()),
        expires_at,
        api_key,
        user_id: if api_key { None } else { user_id },
        token_id: Some(id),
        ..Default::default()
    }))
}

/// Whether a session or API key still works: streams opened with it check this while they run.
pub async fn token_valid(db: &sqlx::PgPool, id: Uuid) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        r#"SELECT EXISTS (SELECT 1 FROM "AuthTokens" t LEFT JOIN "Users" u ON u."Id" = t."UserId" LEFT JOIN "Users" c ON c."Id" = t."CreatedByUserId"
           WHERE t."Id" = $1 AND (t."ExpiresAt" IS NULL OR t."ExpiresAt" > now()) AND (t."UserId" IS NULL OR u."Enabled") AND (t."CreatedByUserId" IS NULL OR c."Enabled"))"#,
    )
    .bind(id)
    .fetch_one(db)
    .await?)
}

/// Failed sign-ins per caller and account: after a few, further attempts are refused for a while.
#[derive(Default)]
pub struct SignInThrottle {
    failures: DashMap<String, (Instant, u32)>,
    /// Per user name: the client scopes that signed in as it recently. They skip the per-name limit, so
    /// nobody can lock an account out by guessing from many addresses.
    known: DashMap<String, Vec<(String, Instant)>>,
}

const THROTTLE_WINDOW: Duration = Duration::from_secs(15 * 60);
/// Per address and user name
const MAX_FAILURES_PER_ACCOUNT: u32 = 5;
/// Per address, over all user names
const MAX_FAILURES_PER_ADDRESS: u32 = 20;
/// Per user name, from all addresses together: changing address doesn't buy more guesses
const MAX_FAILURES_PER_NAME: u32 = 30;
/// Each entry is small and fixed in size; when this many are live, only known callers get through
const MAX_ENTRIES: usize = 50_000;
/// How long a successful sign-in keeps its scope known for the name, and how many scopes per name
const KNOWN_FOR: Duration = Duration::from_secs(30 * 24 * 3600);
const MAX_KNOWN_PER_NAME: usize = 8;

/// The caller's address as one party: a single IPv4 address, or the IPv6 /64 network a host can pick any
/// number of addresses from.
pub fn client_scope(ip: &str) -> String {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(v6)) => {
            let net = ipnet::Ipv6Net::new(v6, 64).map(|n| n.trunc().to_string());
            net.unwrap_or_else(|_| v6.to_string())
        }
        Ok(v4) => v4.to_string(),
        Err(_) => ip.chars().take(45).collect(),
    }
}

fn throttled() -> ApiError {
    let message = "Too many failed sign-ins. Wait 15 minutes, then try again.";
    ApiError::Status(axum::http::StatusCode::TOO_MANY_REQUESTS, json!({ "code": "throttled", "message": message, "error": message }))
}

fn name_key(username: &str) -> String {
    hex::encode(&Sha256::digest(username.trim().to_lowercase().as_bytes())[..16])
}

impl SignInThrottle {
    /// Keys of a fixed size, whatever was typed as the user name. The per-name key comes last.
    fn keys(ip: &str, username: &str) -> [(String, u32); 3] {
        let name = name_key(username);
        let scope = client_scope(ip);
        [
            (format!("{scope}|{name}"), MAX_FAILURES_PER_ACCOUNT),
            (scope, MAX_FAILURES_PER_ADDRESS),
            (format!("name|{name}"), MAX_FAILURES_PER_NAME),
        ]
    }

    fn is_known(&self, ip: &str, username: &str) -> bool {
        let scope = client_scope(ip);
        self.known.get(&name_key(username)).is_some_and(|k| k.iter().any(|(s, at)| *s == scope && at.elapsed() < KNOWN_FOR))
    }

    /// Counts an attempt as failed before the password is checked, so attempts sent at once count too;
    /// refused when a limit is reached. A correct password takes its own attempt back with [`Self::succeeded`].
    pub fn attempt(&self, ip: &str, username: &str) -> ApiResult<()> {
        let live = |e: &(Instant, u32)| e.0.elapsed() < THROTTLE_WINDOW;
        let known = self.is_known(ip, username);
        if self.failures.len() >= MAX_ENTRIES && !known {
            self.failures.retain(|_, e| live(e));
            if self.failures.len() >= MAX_ENTRIES {
                return Err(throttled());
            }
        }
        let keys = Self::keys(ip, username);
        let checked = if known { &keys[..2] } else { &keys[..] };
        // Count and compare under each entry's lock, so attempts sent at once can't all pass the check
        let mut counted = Vec::with_capacity(checked.len());
        for (key, max) in checked {
            let mut e = self.failures.entry(key.clone()).or_insert((Instant::now(), 0));
            if !live(&e) {
                *e = (Instant::now(), 0);
            }
            e.1 += 1;
            let over = e.1 > *max;
            drop(e);
            counted.push(key);
            if over {
                for key in counted {
                    if let Some(mut e) = self.failures.get_mut(key) {
                        e.1 = e.1.saturating_sub(1);
                    }
                }
                return Err(throttled());
            }
        }
        Ok(())
    }

    /// Clears this caller's failures for the account, and returns only this attempt to the counts it was
    /// added to: earlier failures (for other names, or from elsewhere) still count.
    pub fn succeeded(&self, ip: &str, username: &str) {
        // A known caller's attempt wasn't counted against the name (see `attempt`)
        let known = self.is_known(ip, username);
        let [(account, _), (address, _), (name, _)] = Self::keys(ip, username);
        self.failures.remove(&account);
        for key in std::iter::once(address).chain((!known).then_some(name)) {
            if let Some(mut e) = self.failures.get_mut(&key) {
                e.1 = e.1.saturating_sub(1);
            }
        }
        self.remember(ip, username);
    }

    /// Notes that this scope signed in as the name (also by passkey). Only real sign-ins get here, so the
    /// map stays as small as the number of accounts.
    pub fn remember(&self, ip: &str, username: &str) {
        let scope = client_scope(ip);
        let mut known = self.known.entry(name_key(username)).or_default();
        known.retain(|(s, at)| *s != scope && at.elapsed() < KNOWN_FOR);
        if known.len() >= MAX_KNOWN_PER_NAME {
            known.remove(0);
        }
        known.push((scope, Instant::now()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn passwords_verify_only_against_their_own_hash() {
        let hash = hash_password("correct horse".into()).await.unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse".into(), Some(hash.clone())).await);
        assert!(!verify_password("wrong horse".into(), Some(hash)).await);
        // An unknown user never signs in, whatever the password
        assert!(!verify_password("not a password of anyone".into(), None).await);
    }

    #[test]
    fn tokens_are_random_and_only_their_hash_is_kept() {
        let (a, ha) = new_token(SESSION_PREFIX);
        let (b, _) = new_token(API_KEY_PREFIX);
        assert!(is_local_token(&a) && is_local_token(&b) && !is_local_token("eyJhbGciOi.x.y"));
        assert_ne!(a[4..], b[4..]);
        assert_eq!(ha, hash_token(&a));
        assert_eq!(a.len(), 4 + 43);
    }

    #[test]
    fn the_throttle_stops_guessing_for_one_account_and_one_address() {
        let t = SignInThrottle::default();
        for _ in 0..MAX_FAILURES_PER_ACCOUNT {
            assert!(t.attempt("10.0.0.9", "Admin").is_ok());
        }
        assert!(t.attempt("10.0.0.9", "admin ").is_err());
        // Others aren't locked out by someone guessing
        assert!(t.attempt("10.0.0.8", "admin").is_ok());
        assert!(t.attempt("10.0.0.9", "viewer").is_ok());
        for i in 0..MAX_FAILURES_PER_ADDRESS {
            let _ = t.attempt("10.0.0.7", &format!("user{i}"));
        }
        assert!(t.attempt("10.0.0.7", "someone-else").is_err());
        // Changing the IPv6 address within its /64 doesn't help
        for i in 0..MAX_FAILURES_PER_ACCOUNT {
            let _ = t.attempt(&format!("2001:db8:1:2::{i:x}"), "admin");
        }
        assert!(t.attempt("2001:db8:1:2:ffff::1", "admin").is_err());
        assert!(t.attempt("2001:db8:1:3::1", "admin").is_ok());
        // Nor changing networks: one name gets a limited number of guesses from everywhere together
        let t = SignInThrottle::default();
        for i in 0..MAX_FAILURES_PER_NAME {
            let _ = t.attempt(&format!("10.1.{}.{}", i / 200, i % 200), "root");
        }
        assert!(t.attempt("10.9.9.9", "root").is_err());
        // Huge names take no more room than short ones
        let t = SignInThrottle::default();
        t.attempt("10.0.0.5", &"x".repeat(1_000_000)).unwrap();
        assert!(t.failures.iter().all(|e| e.key().len() < 64));
        // Guessing another name in between own sign-ins doesn't reset the address count
        let t = SignInThrottle::default();
        for i in 0..MAX_FAILURES_PER_ADDRESS - 1 {
            assert!(t.attempt("10.0.0.4", &format!("victim{}", i % 4)).is_ok(), "guess {i}");
            t.attempt("10.0.0.4", "me").unwrap();
            t.succeeded("10.0.0.4", "me");
        }
        assert!(t.attempt("10.0.0.4", "victim3").is_ok());
        assert!(t.attempt("10.0.0.4", "victim9").is_err());
        // A correct password takes its attempt back
        let t = SignInThrottle::default();
        for _ in 0..MAX_FAILURES_PER_ACCOUNT * 2 {
            t.attempt("10.0.0.6", "carol").unwrap();
            t.succeeded("10.0.0.6", "carol");
        }
    }

    #[test]
    fn guessing_from_many_addresses_doesnt_lock_out_a_known_caller() {
        let t = SignInThrottle::default();
        t.attempt("10.0.0.2", "admin").unwrap();
        t.succeeded("10.0.0.2", "admin");
        t.remember("2001:db8:5::1", "admin");
        for i in 0..MAX_FAILURES_PER_NAME {
            let _ = t.attempt(&format!("10.2.{}.{}", i / 200, i % 200), "admin");
        }
        assert!(t.attempt("10.3.0.1", "admin").is_err());
        // The admin's own address (and its IPv6 /64) still gets through, and still has its own limit
        assert!(t.attempt("10.0.0.2", "Admin").is_ok());
        assert!(t.attempt("2001:db8:5::9", "admin").is_ok());
        for _ in 1..MAX_FAILURES_PER_ACCOUNT {
            let _ = t.attempt("10.0.0.2", "admin");
        }
        assert!(t.attempt("10.0.0.2", "admin").is_err());
        // The known caller's sign-ins don't take back guesses others made against the name
        let name = format!("name|{}", name_key("admin"));
        let before = t.failures.get(&name).unwrap().1;
        t.attempt("2001:db8:5::2", "admin").unwrap();
        t.succeeded("2001:db8:5::2", "admin");
        assert_eq!(t.failures.get(&name).unwrap().1, before);
        // Refused attempts aren't counted, and each name keeps only a few scopes
        let t = SignInThrottle::default();
        for i in 0..20 {
            t.remember(&format!("10.4.0.{i}"), "bob");
        }
        assert_eq!(t.known.get(&name_key("bob")).unwrap().len(), MAX_KNOWN_PER_NAME);
        assert!(t.is_known("10.4.0.19", "bob") && !t.is_known("10.4.0.0", "bob"));
    }

    #[test]
    fn a_full_throttle_still_lets_known_callers_in() {
        let t = SignInThrottle::default();
        t.remember("10.0.0.2", "admin");
        for i in 0..MAX_ENTRIES {
            t.failures.insert(format!("filler{i}"), (Instant::now(), 1));
        }
        assert!(t.attempt("10.9.0.1", "admin").is_err());
        assert!(t.attempt("10.0.0.2", "admin").is_ok());
    }
}
