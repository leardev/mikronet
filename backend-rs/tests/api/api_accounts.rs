//! Local accounts: password and passkey sign-in, user management, API keys.

use axum::http::{Method, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::common::{As, TestApp};

const PASSWORD: &str = "correct horse battery";

async fn add_user(app: &TestApp, name: &str, role: &str) -> String {
    let r = app.post("/api/v1/users", json!({ "username": name, "password": PASSWORD, "role": role })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    r.json()["id"].as_str().unwrap().to_string()
}

async fn sign_in(app: &TestApp, name: &str, password: &str) -> crate::common::Resp {
    app.request_with(Method::POST, "/api/v1/auth/login", Some(json!({ "username": name, "password": password })), None).await
}

async fn session(app: &TestApp, name: &str) -> String {
    sign_in(app, name, PASSWORD).await.ok()["token"].as_str().unwrap().to_string()
}

async fn get_with(app: &TestApp, path: &str, token: &str) -> StatusCode {
    app.request_with(Method::GET, path, None, Some(token)).await.status
}

#[tokio::test]
async fn the_first_account_needs_the_setup_code_and_turns_sign_in_on() {
    let app = TestApp::with_config(|c| c.test_jwt_key = None).await;
    // Bootstrap mode: anyone is admin
    assert_eq!(app.get_as("/api/v1/settings", As::Anonymous).await.status, StatusCode::OK);
    let body = json!({ "username": "Admin", "password": PASSWORD, "role": "admin" });
    let r = app.request_with(Method::POST, "/api/v1/users", Some(body.clone()), None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["field"], "setupCode");
    // Nor an API key, which would outlast turning sign-in on
    let key = json!({ "name": "x", "role": "admin", "expiresInHours": 2160 });
    assert_eq!(app.request_with(Method::POST, "/api/v1/api-keys", Some(key), None).await.status, StatusCode::CONFLICT);
    assert_eq!(app.get_as("/api/v1/api-keys", As::Anonymous).await.status, StatusCode::CONFLICT);

    let mut body = body;
    body["setupCode"] = json!(app.ctx.ext.setup_code.as_str());
    assert_eq!(app.request_with(Method::POST, "/api/v1/users", Some(body), None).await.status, StatusCode::CREATED);

    // Now nobody gets in without signing in
    assert_eq!(app.get_as("/api/v1/settings", As::Anonymous).await.status, StatusCode::UNAUTHORIZED);
    let status = app.get_as("/api/v1/auth/status", As::Anonymous).await.ok();
    assert_eq!(status["authEnabled"], true);
    assert_eq!(status["localSignIn"], true);
    assert_eq!(status["authenticated"], false);

    // User names are case-insensitive
    let token = session(&app, "admin").await;
    // The last account stays: without it anyone on the network would be admin again
    let id = app.request_with(Method::GET, "/api/v1/users", None, Some(&token)).await.ok()[0]["id"].as_str().unwrap().to_string();
    let r = app.request_with(Method::DELETE, &format!("/api/v1/users/{id}"), None, Some(&token)).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(get_with(&app, "/api/v1/settings", &token).await, StatusCode::OK);
    let me = app.request_with(Method::GET, "/api/v1/auth/status", None, Some(&token)).await.ok();
    assert_eq!((me["username"].as_str(), me["role"].as_str(), me["account"].as_str()), (Some("Admin"), Some("admin"), Some("local")));

    // Signing out ends the session
    assert_eq!(app.request_with(Method::POST, "/api/v1/auth/logout", None, Some(&token)).await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_with(&app, "/api/v1/settings", &token).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn wrong_passwords_are_refused_and_then_throttled() {
    let app = TestApp::new().await;
    add_user(&app, "alice", "admin").await;
    for _ in 0..5 {
        let r = sign_in(&app, "alice", "wrong password").await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
        assert_eq!(r.json()["code"], "sign_in_failed");
    }
    // Even the right password waits now
    let r = sign_in(&app, "alice", PASSWORD).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    // Unknown names get the same answer as wrong passwords
    let r = sign_in(&app, "nobody", PASSWORD).await;
    assert_eq!(r.json()["code"], "sign_in_failed");
}

#[tokio::test]
async fn an_enabled_administrator_always_remains() {
    let app = TestApp::new().await;
    // The first account can't be a viewer: nobody could manage the others
    let r = app.post("/api/v1/users", json!({ "username": "v", "password": PASSWORD, "role": "viewer" })).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(app.count("Users").await, 0);

    let admin = add_user(&app, "root", "admin").await;
    for change in [json!({ "role": "viewer" }), json!({ "enabled": false })] {
        let r = app.put(&format!("/api/v1/users/{admin}"), change).await;
        assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
        assert_eq!(r.json()["code"], "last_admin");
    }
    // Nor by turning the identity provider off while only viewers have local accounts
    add_user(&app, "second", "admin").await;
    app.sql(r#"INSERT INTO "AppSettings" ("Key","Value") VALUES ('oidc.enabled','true'),('oidc.authority','https://idp.example'),('oidc.clientId','mn')"#).await;
    app.sql(r#"UPDATE "Users" SET "Role" = 'viewer'"#).await;
    let r = app.put("/api/v1/auth/oidc-config", json!({ "enabled": false })).await;
    assert_eq!(r.status, StatusCode::CONFLICT, "{}", r.text());
    app.sql(r#"UPDATE "Users" SET "Role" = 'admin'"#).await;

    // With a second administrator the first can go
    assert_eq!(app.delete(&format!("/api/v1/users/{admin}")).await.status, StatusCode::NO_CONTENT);
    let r = app.post("/api/v1/users", json!({ "username": "SECOND", "password": PASSWORD, "role": "admin" })).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.json()["field"], "username");
}

#[tokio::test]
async fn viewers_sign_in_and_changes_to_their_account_end_their_sessions() {
    let app = TestApp::new().await;
    add_user(&app, "root", "admin").await;
    let id = add_user(&app, "bob", "viewer").await;
    let laptop = session(&app, "bob").await;
    let phone = session(&app, "bob").await;
    assert_eq!(get_with(&app, "/api/v1/dashboard", &laptop).await, StatusCode::OK);
    assert_eq!(get_with(&app, "/api/v1/settings", &laptop).await, StatusCode::FORBIDDEN);
    assert_eq!(get_with(&app, "/api/v1/users", &laptop).await, StatusCode::FORBIDDEN);

    // A wrong current password changes nothing
    let change = |current: &str, new: &str| json!({ "currentPassword": current, "newPassword": new });
    let r = app.request_with(Method::PUT, "/api/v1/auth/me/password", Some(change("nope nope", "new password 1")), Some(&laptop)).await;
    assert_eq!((r.status, r.json()["field"].clone()), (StatusCode::BAD_REQUEST, json!("currentPassword")));
    let r = app.request_with(Method::PUT, "/api/v1/auth/me/password", Some(change(PASSWORD, "short")), Some(&laptop)).await;
    assert_eq!(r.json()["field"], "newPassword");
    // Changing it keeps this session and ends the others
    let r = app.request_with(Method::PUT, "/api/v1/auth/me/password", Some(change(PASSWORD, "new password 1")), Some(&laptop)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.text());
    assert_eq!(get_with(&app, "/api/v1/dashboard", &laptop).await, StatusCode::OK);
    assert_eq!(get_with(&app, "/api/v1/dashboard", &phone).await, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in(&app, "bob", PASSWORD).await.status, StatusCode::BAD_REQUEST);

    // Disabled: the session stops at once and signing in fails
    app.put(&format!("/api/v1/users/{id}"), json!({ "enabled": false })).await.ok();
    assert_eq!(get_with(&app, "/api/v1/dashboard", &laptop).await, StatusCode::UNAUTHORIZED);
    assert_eq!(sign_in(&app, "bob", "new password 1").await.status, StatusCode::BAD_REQUEST);

    // Re-enabled with a password reset by an administrator
    let user = app.put(&format!("/api/v1/users/{id}"), json!({ "enabled": true, "role": "admin", "password": "reset by admin" })).await.ok();
    assert_eq!((user["enabled"].as_bool(), user["role"].as_str()), (Some(true), Some("admin")));
    let t = session_with(&app, "bob", "reset by admin").await;
    assert_eq!(get_with(&app, "/api/v1/settings", &t).await, StatusCode::OK);
}

async fn session_with(app: &TestApp, name: &str, password: &str) -> String {
    sign_in(app, name, password).await.ok()["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn api_keys_carry_their_role_expire_and_cannot_manage_access() {
    let app = TestApp::new().await;
    let r = app.post("/api/v1/api-keys", json!({ "name": "AI analysis", "role": "viewer", "expiresInHours": 24 })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let created = r.json();
    let token = created["token"].as_str().unwrap().to_string();
    let id = created["apiKey"]["id"].as_str().unwrap().to_string();
    assert!(token.starts_with("mnk_"));
    // Only its hash is stored
    let stored: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "AuthTokens" WHERE "TokenHash" = $1"#)
        .bind(Sha256::digest(token.as_bytes()).to_vec())
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(stored, 1);

    assert_eq!(get_with(&app, "/api/v1/dashboard", &token).await, StatusCode::OK);
    assert_eq!(get_with(&app, "/api/v1/settings", &token).await, StatusCode::FORBIDDEN);
    let status = app.request_with(Method::GET, "/api/v1/auth/status", None, Some(&token)).await.ok();
    assert_eq!((status["account"].as_str(), status["username"].as_str()), (Some("apiKey"), Some("AI analysis (API key)")));
    let keys = app.get("/api/v1/api-keys").await.ok();
    assert!(keys[0]["lastUsedAt"].is_string());

    // An admin key can change settings, but not create keys or accounts
    let admin_key = app.post("/api/v1/api-keys", json!({ "name": "sync", "role": "admin", "expiresInHours": 1 })).await.json()["token"].as_str().unwrap().to_string();
    assert_eq!(get_with(&app, "/api/v1/settings", &admin_key).await, StatusCode::OK);
    for (method, path, body) in [
        (Method::POST, "/api/v1/api-keys", Some(json!({ "name": "more", "role": "admin", "expiresInHours": 1 }))),
        (Method::POST, "/api/v1/users", Some(json!({ "username": "x", "password": PASSWORD, "role": "admin" }))),
        (Method::GET, "/api/v1/users", None),
        (Method::PUT, "/api/v1/auth/oidc-config", Some(json!({}))),
        // A backup holds every secret and could point sign-in at another identity provider
        (Method::POST, "/api/v1/settings/export", Some(json!({ "password": "long enough password" }))),
        (Method::POST, "/api/v1/settings/import", Some(json!({ "password": "x", "file": "x" }))),
    ] {
        assert_eq!(app.request_with(method, path, body, Some(&admin_key)).await.status, StatusCode::FORBIDDEN, "{path}");
    }

    // Lifetimes are bounded, and only admins create keys
    for hours in [0, 24 * 91] {
        let r = app.post("/api/v1/api-keys", json!({ "name": "x", "role": "viewer", "expiresInHours": hours })).await;
        assert_eq!(r.json()["field"], "expiresInHours");
    }
    let r = app.request(Method::POST, "/api/v1/api-keys", Some(json!({ "name": "x", "role": "viewer", "expiresInHours": 1 })), As::Viewer).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // A key may have no expiry, but only from a local account: it ends with that account
    let r = app.post("/api/v1/api-keys", json!({ "name": "via sso", "role": "viewer", "expiresInHours": null })).await;
    assert_eq!(r.json()["field"], "expiresInHours", "{}", r.text());
    let local_admin = add_user(&app, "key-owner", "admin").await;
    let owner = session(&app, "key-owner").await;
    let create = |body: Value| app.request_with(Method::POST, "/api/v1/api-keys", Some(body), Some(&owner));
    // Leaving the lifetime out is a mistake, not a request for a key that never expires
    let r = create(json!({ "name": "no lifetime given", "role": "viewer" })).await;
    assert_eq!(r.json()["field"], "expiresInHours", "{}", r.text());
    for hours in [0, 24 * 90 + 1] {
        assert_eq!(create(json!({ "name": "x", "role": "viewer", "expiresInHours": hours })).await.json()["field"], "expiresInHours");
    }
    let r = create(json!({ "name": "home assistant", "role": "viewer", "expiresInHours": null })).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    let forever = r.json();
    assert!(forever["apiKey"]["expiresAt"].is_null());
    let forever_token = forever["token"].as_str().unwrap().to_string();
    assert_eq!(get_with(&app, "/api/v1/dashboard", &forever_token).await, StatusCode::OK);
    app.sql(r#"DELETE FROM "AuthTokens" WHERE "ExpiresAt" < now() - interval '30 days'"#).await;
    let keys = app.get("/api/v1/api-keys").await.ok();
    assert!(keys.as_array().unwrap().iter().any(|k| k["name"] == "home assistant" && k["expiresAt"].is_null()));
    assert_eq!(app.delete(&format!("/api/v1/api-keys/{}", forever["apiKey"]["id"].as_str().unwrap())).await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_with(&app, "/api/v1/dashboard", &forever_token).await, StatusCode::UNAUTHORIZED);
    // Sessions always expire
    let r = sqlx::query(r#"INSERT INTO "AuthTokens" ("Id","TokenHash","Kind","UserId","CreatedAt") VALUES (gen_random_uuid(), '\x00', 'session', $1, now())"#)
        .bind(local_admin.parse::<uuid::Uuid>().unwrap())
        .execute(&app.db)
        .await
        .unwrap_err();
    assert_eq!(r.as_database_error().and_then(|e| e.constraint()), Some("CK_AuthTokens_SessionExpires"));

    // Expired and revoked keys stop working
    app.sql(r#"UPDATE "AuthTokens" SET "ExpiresAt" = now() - interval '1 second' WHERE "Name" = 'sync'"#).await;
    assert_eq!(get_with(&app, "/api/v1/dashboard", &admin_key).await, StatusCode::UNAUTHORIZED);
    assert_eq!(app.delete(&format!("/api/v1/api-keys/{id}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(get_with(&app, "/api/v1/dashboard", &token).await, StatusCode::UNAUTHORIZED);
    assert_eq!(app.delete(&format!("/api/v1/api-keys/{id}")).await.status, StatusCode::NOT_FOUND);
}

/* ───────────── Passkeys ───────────── */

const ORIGIN: &str = "https://mikronet.test";
const RP_ID: &str = "mikronet.test";

struct Authenticator {
    pair: EcdsaKeyPair,
    credential_id: Vec<u8>,
}

impl Authenticator {
    fn new() -> Self {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        Authenticator { pair, credential_id: Sha256::digest(pkcs8.as_ref()).to_vec() }
    }

    fn spki(&self) -> Vec<u8> {
        let mut spki = hex::decode("3059301306072a8648ce3d020106082a8648ce3d030107034200").unwrap();
        spki.extend_from_slice(self.pair.public_key().as_ref());
        spki
    }

    fn client_data(kind: &str, options: &Value, origin: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": options["publicKey"]["challenge"], "origin": origin }).to_string().into_bytes()
    }

    fn auth_data(counter: u32) -> Vec<u8> {
        let mut d = Sha256::digest(RP_ID.as_bytes()).to_vec();
        d.push(0x05);
        d.extend_from_slice(&counter.to_be_bytes());
        d
    }

    fn assertion(&self, options: &Value, counter: u32, user_id: &str) -> Value {
        let cd = Self::client_data("webauthn.get", options, ORIGIN);
        let ad = Self::auth_data(counter);
        let mut message = ad.clone();
        message.extend_from_slice(&Sha256::digest(&cd));
        let sig = self.pair.sign(&SystemRandom::new(), &message).unwrap();
        json!({
            "challengeId": options["challengeId"],
            "credentialId": URL_SAFE_NO_PAD.encode(&self.credential_id),
            "clientDataJson": URL_SAFE_NO_PAD.encode(&cd),
            "authenticatorData": URL_SAFE_NO_PAD.encode(&ad),
            "signature": URL_SAFE_NO_PAD.encode(sig.as_ref()),
            "userHandle": URL_SAFE_NO_PAD.encode(uuid::Uuid::parse_str(user_id).unwrap().as_bytes()),
        })
    }
}

const BROWSER: [(&str, &str); 2] = [("origin", ORIGIN), ("sec-fetch-site", "same-origin")];

async fn options(app: &TestApp, path: &str, token: Option<&str>) -> crate::common::Resp {
    app.request_with_headers(Method::POST, path, None, token, &BROWSER).await
}

async fn register_options(app: &TestApp, token: &str, password: &str) -> crate::common::Resp {
    let body = json!({ "currentPassword": password });
    app.request_with_headers(Method::POST, "/api/v1/auth/me/passkeys/options", Some(body), Some(token), &BROWSER).await
}

fn registration(key: &Authenticator, opts: &Value) -> Value {
    json!({
        "challengeId": opts["challengeId"],
        "name": "YubiKey",
        "credentialId": URL_SAFE_NO_PAD.encode(&key.credential_id),
        "clientDataJson": URL_SAFE_NO_PAD.encode(Authenticator::client_data("webauthn.create", opts, ORIGIN)),
        "authenticatorData": URL_SAFE_NO_PAD.encode(Authenticator::auth_data(0)),
        "publicKey": URL_SAFE_NO_PAD.encode(key.spki()),
        "algorithm": -7,
    })
}

#[tokio::test]
async fn a_passkey_is_added_and_signs_in_once_per_challenge() {
    let app = TestApp::new().await;
    let user_id = add_user(&app, "carol", "admin").await;
    let token = session(&app, "carol").await;
    let key = Authenticator::new();

    // A session alone can't add a passkey: it would outlast a password change
    let r = register_options(&app, &token, "not my password").await;
    assert_eq!((r.status, r.json()["field"].clone()), (StatusCode::BAD_REQUEST, json!("currentPassword")));
    let opts = register_options(&app, &token, PASSWORD).await.ok();
    assert_eq!(opts["publicKey"]["rp"]["id"], RP_ID);
    assert_eq!(opts["publicKey"]["authenticatorSelection"]["userVerification"], "required");
    let mut register = registration(&key, &opts);
    register["name"] = json!(" My\tphone\n");
    let r = app.request_with(Method::POST, "/api/v1/auth/me/passkeys", Some(register.clone()), Some(&token)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());
    assert_eq!(r.json()["name"], "Myphone");
    assert_eq!(r.json()["host"], RP_ID);
    // The challenge was used up
    let r = app.request_with(Method::POST, "/api/v1/auth/me/passkeys", Some(register), Some(&token)).await;
    assert_eq!(r.json()["code"], "challenge_expired");

    // Sign-in without a user name
    let opts = options(&app, "/api/v1/auth/passkeys/options", None).await.ok();
    let assertion = key.assertion(&opts, 1, &user_id);
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(assertion.clone()), None).await;
    let passkey_session = r.ok()["token"].as_str().unwrap().to_string();
    assert_eq!(get_with(&app, "/api/v1/settings", &passkey_session).await, StatusCode::OK);
    // Replayed: the challenge is gone
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(assertion), None).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // A counter that didn't rise (a copied authenticator) or a signature for other data is refused
    let opts = options(&app, "/api/v1/auth/passkeys/options", None).await.ok();
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(key.assertion(&opts, 1, &user_id)), None).await;
    assert_eq!(r.json()["code"], "passkey_failed");
    let opts = options(&app, "/api/v1/auth/passkeys/options", None).await.ok();
    let mut forged = key.assertion(&opts, 2, &user_id);
    forged["authenticatorData"] = json!(URL_SAFE_NO_PAD.encode(Authenticator::auth_data(3)));
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(forged), None).await;
    assert_eq!(r.json()["code"], "passkey_failed");

    // Removed: it no longer signs in
    let list = app.request_with(Method::GET, "/api/v1/auth/me/passkeys", None, Some(&token)).await.ok();
    let id = list[0]["id"].as_str().unwrap();
    let path = format!("/api/v1/auth/me/passkeys/{id}");
    assert_eq!(app.request_with(Method::DELETE, &path, None, Some(&token)).await.status, StatusCode::NO_CONTENT);
    let opts = options(&app, "/api/v1/auth/passkeys/options", None).await.ok();
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(key.assertion(&opts, 5, &user_id)), None).await;
    assert_eq!(r.json()["code"], "passkey_failed");
}

#[tokio::test]
async fn passkeys_need_a_host_name_over_https_and_a_local_account() {
    let app = TestApp::new().await;
    for origin in ["http://mikronet.test", "https://192.168.1.10", "https://[fd00::1]"] {
        let r = app.request_with_headers(Method::POST, "/api/v1/auth/passkeys/options", None, None, &[("origin", origin), ("sec-fetch-site", "same-origin")]).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{origin}");
    }
    // localhost is a secure context without https
    let r = app.request_with_headers(Method::POST, "/api/v1/auth/passkeys/options", None, None, &[("origin", "http://localhost:5173"), ("sec-fetch-site", "same-origin")]).await;
    assert_eq!(r.ok()["publicKey"]["rpId"], "localhost");
    // Another site can't start a ceremony
    let r = app.request_with_headers(Method::POST, "/api/v1/auth/passkeys/options", None, None, &[("origin", "https://evil.example"), ("sec-fetch-site", "cross-site")]).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // People from the identity provider manage their sign-in there
    let r = app.request(Method::GET, "/api/v1/auth/me/passkeys", None, As::Admin).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_password_reset_by_an_administrator_removes_the_passkeys() {
    let app = TestApp::new().await;
    let user_id = add_user(&app, "dave", "admin").await;
    let token = session(&app, "dave").await;
    let key = Authenticator::new();
    let opts = register_options(&app, &token, PASSWORD).await.ok();
    let r = app.request_with(Method::POST, "/api/v1/auth/me/passkeys", Some(registration(&key, &opts)), Some(&token)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.text());

    // Someone with dave's session added it; the reset takes the account back
    app.put(&format!("/api/v1/users/{user_id}"), json!({ "password": "taken back 1" })).await.ok();
    assert_eq!(app.count("Passkeys").await, 0);
    let opts = options(&app, "/api/v1/auth/passkeys/options", None).await.ok();
    let r = app.request_with(Method::POST, "/api/v1/auth/passkeys/login", Some(key.assertion(&opts, 1, &user_id)), None).await;
    assert_eq!(r.json()["code"], "passkey_failed");
}

#[tokio::test]
async fn an_api_key_is_never_worth_more_than_the_account_that_made_it() {
    let app = TestApp::new().await;
    add_user(&app, "root", "admin").await;
    let eve = add_user(&app, "eve", "admin").await;
    let session = session(&app, "eve").await;
    let body = json!({ "name": "eve's script", "role": "admin", "expiresInHours": 24 });
    let r = app.request_with(Method::POST, "/api/v1/api-keys", Some(body), Some(&session)).await;
    let key = r.json()["token"].as_str().unwrap().to_string();
    assert_eq!(get_with(&app, "/api/v1/settings", &key).await, StatusCode::OK);

    // Demoted: the key reads, but no longer changes anything
    app.put(&format!("/api/v1/users/{eve}"), json!({ "role": "viewer" })).await.ok();
    assert_eq!(get_with(&app, "/api/v1/settings", &key).await, StatusCode::FORBIDDEN);
    assert_eq!(get_with(&app, "/api/v1/dashboard", &key).await, StatusCode::OK);
    // Disabled, then deleted: the key is dead
    app.put(&format!("/api/v1/users/{eve}"), json!({ "enabled": false })).await.ok();
    assert_eq!(get_with(&app, "/api/v1/dashboard", &key).await, StatusCode::UNAUTHORIZED);
    assert_eq!(app.delete(&format!("/api/v1/users/{eve}")).await.status, StatusCode::NO_CONTENT);
    assert_eq!(app.get("/api/v1/api-keys").await.ok().as_array().unwrap().len(), 0);
}
