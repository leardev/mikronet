//! Passkeys (WebAuthn): one-time challenges and the checks of what the browser's authenticator returns.
//!
//! Registration asks for no attestation, so the browser's own `getPublicKey()` (a DER SubjectPublicKeyInfo)
//! is stored as is; every sign-in is then a signature over the authenticator data and the hash of the
//! client data, checked here with ring.

use std::time::{Duration, Instant};

use dashmap::DashMap;
use ring::signature::{ECDSA_P256_SHA256_ASN1, ED25519, RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey, VerificationAlgorithm};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use x509_parser::prelude::FromDer;
use x509_parser::x509::SubjectPublicKeyInfo;

/// COSE algorithm ids, in order of preference
pub const ES256: i32 = -7;
pub const EDDSA: i32 = -8;
pub const RS256: i32 = -257;
pub const ALGORITHMS: [i32; 3] = [ES256, EDDSA, RS256];

const CHALLENGE_LIFETIME: Duration = Duration::from_secs(5 * 60);
const MAX_OPEN: usize = 10_000;
const MAX_OPEN_PER_ADDRESS: usize = 10;
pub const TIMEOUT_MS: u64 = 120_000;

/// Who asked for a challenge, and where: the answer must come from the same page.
#[derive(Clone)]
pub struct Challenge {
    pub bytes: [u8; 32],
    pub origin: String,
    pub rp_id: String,
    /// Set when registering a passkey for this user; `None` for a sign-in
    pub user: Option<Uuid>,
    /// Who asked: one address can't hold more than a few open challenges
    ip: String,
    created: Instant,
}

#[derive(Default)]
pub struct Challenges {
    open: DashMap<Uuid, Challenge>,
}

impl Challenges {
    /// `None` when this address already has too many open, or all addresses together (a flood): one caller
    /// can't use up everyone else's passkey sign-ins.
    pub fn issue(&self, ip: &str, origin: String, rp_id: String, user: Option<Uuid>) -> Option<(Uuid, Challenge)> {
        let live = |c: &Challenge| c.created.elapsed() < CHALLENGE_LIFETIME;
        if self.open.len() >= MAX_OPEN {
            self.open.retain(|_, c| live(c));
        }
        // One IPv4 address or IPv6 /64: a host can't get more by switching addresses
        let ip = super::local_auth::client_scope(ip);
        if self.open.len() >= MAX_OPEN || self.open.iter().filter(|c| c.ip == ip && live(c)).count() >= MAX_OPEN_PER_ADDRESS {
            return None;
        }
        let c = Challenge { bytes: super::local_auth::random_bytes(), origin, rp_id, user, ip, created: Instant::now() };
        let id = Uuid::new_v4();
        self.open.insert(id, c.clone());
        Some((id, c))
    }

    /// Each challenge is answered once at most.
    pub fn take(&self, id: Uuid) -> Option<Challenge> {
        self.open.remove(&id).map(|(_, c)| c).filter(|c| c.created.elapsed() < CHALLENGE_LIFETIME)
    }
}

#[derive(Deserialize)]
struct ClientData {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default, rename = "crossOrigin")]
    cross_origin: bool,
}

/// What the browser says it signed: the ceremony, our challenge, and the page it ran on.
pub fn check_client_data(json: &[u8], kind: &str, challenge: &Challenge) -> Result<(), &'static str> {
    use base64::Engine;
    let data: ClientData = serde_json::from_slice(json).map_err(|_| "the client data is not valid")?;
    if data.kind != kind {
        return Err("the client data is for another ceremony");
    }
    let given = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data.challenge.trim_end_matches('=')).map_err(|_| "the challenge is not valid")?;
    if given != challenge.bytes {
        return Err("the challenge doesn't match");
    }
    if data.origin != challenge.origin || data.cross_origin {
        return Err("the passkey was used on another page");
    }
    Ok(())
}

/// Checks the authenticator data for our host name and a verified user (PIN, fingerprint or face), and
/// returns its signature counter.
pub fn check_authenticator_data(data: &[u8], rp_id: &str) -> Result<u32, &'static str> {
    if data.len() < 37 {
        return Err("the authenticator data is too short");
    }
    if data[..32] != Sha256::digest(rp_id.as_bytes())[..] {
        return Err("the passkey belongs to another site");
    }
    let flags = data[32];
    // User present (0x01) and user verified (0x04)
    if flags & 0x05 != 0x05 {
        return Err("the authenticator didn't verify the user");
    }
    Ok(u32::from_be_bytes([data[33], data[34], data[35], data[36]]))
}

/// The raw key ring expects for a COSE algorithm, from the SubjectPublicKeyInfo; `None` when they don't fit.
fn ring_key(algorithm: i32, spki: &[u8]) -> Option<(&'static dyn VerificationAlgorithm, Vec<u8>)> {
    let (rest, info) = SubjectPublicKeyInfo::from_der(spki).ok()?;
    if !rest.is_empty() {
        return None;
    }
    let oid = info.algorithm.algorithm.to_id_string();
    let key = info.subject_public_key.data.to_vec();
    let alg: &'static dyn VerificationAlgorithm = match (algorithm, oid.as_str()) {
        // An uncompressed P-256 point
        (ES256, "1.2.840.10045.2.1") if key.len() == 65 && key[0] == 4 => &ECDSA_P256_SHA256_ASN1,
        (EDDSA, "1.3.101.112") if key.len() == 32 => &ED25519,
        (RS256, "1.2.840.113549.1.1.1") => &RSA_PKCS1_2048_8192_SHA256,
        _ => return None,
    };
    Some((alg, key))
}

pub fn is_supported_key(algorithm: i32, spki: &[u8]) -> bool {
    ring_key(algorithm, spki).is_some()
}

/// The assertion's signature, made over the authenticator data and the SHA-256 of the client data.
pub fn verify_signature(algorithm: i32, spki: &[u8], authenticator_data: &[u8], client_data_json: &[u8], signature: &[u8]) -> bool {
    let Some((alg, key)) = ring_key(algorithm, spki) else { return false };
    let mut message = authenticator_data.to_vec();
    message.extend_from_slice(&Sha256::digest(client_data_json));
    UnparsedPublicKey::new(alg, key).verify(&message, signature).is_ok()
}

/// A counter that didn't go up means a copied authenticator. Synced passkeys always report 0.
pub fn counter_ok(stored: u32, given: u32) -> bool {
    (stored == 0 && given == 0) || given > stored
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};

    /// A P-256 authenticator: its SubjectPublicKeyInfo and a signing function.
    fn p256() -> (Vec<u8>, impl Fn(&[u8]) -> Vec<u8>) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let mut spki = hex::decode("3059301306072a8648ce3d020106082a8648ce3d030107034200").unwrap();
        spki.extend_from_slice(pair.public_key().as_ref());
        (spki, move |m: &[u8]| pair.sign(&SystemRandom::new(), m).unwrap().as_ref().to_vec())
    }

    fn challenge() -> Challenge {
        Challenges::default().issue("10.0.0.1", "https://net.example".into(), "net.example".into(), None).unwrap().1
    }

    fn client_data(kind: &str, c: &Challenge, origin: &str) -> Vec<u8> {
        let ch = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(c.bytes);
        serde_json::json!({ "type": kind, "challenge": ch, "origin": origin }).to_string().into_bytes()
    }

    fn auth_data(rp_id: &str, flags: u8, counter: u32) -> Vec<u8> {
        let mut d = Sha256::digest(rp_id.as_bytes()).to_vec();
        d.push(flags);
        d.extend_from_slice(&counter.to_be_bytes());
        d
    }

    #[test]
    fn client_data_must_name_our_challenge_ceremony_and_page() {
        let c = challenge();
        assert!(check_client_data(&client_data("webauthn.get", &c, "https://net.example"), "webauthn.get", &c).is_ok());
        assert!(check_client_data(&client_data("webauthn.create", &c, "https://net.example"), "webauthn.get", &c).is_err());
        assert!(check_client_data(&client_data("webauthn.get", &c, "https://evil.example"), "webauthn.get", &c).is_err());
        assert!(check_client_data(&client_data("webauthn.get", &challenge(), "https://net.example"), "webauthn.get", &c).is_err());
        assert!(check_client_data(b"not json", "webauthn.get", &c).is_err());
    }

    #[test]
    fn authenticator_data_must_be_for_our_host_with_a_verified_user() {
        assert_eq!(check_authenticator_data(&auth_data("net.example", 0x05, 7), "net.example"), Ok(7));
        assert!(check_authenticator_data(&auth_data("evil.example", 0x05, 7), "net.example").is_err());
        // Present but not verified
        assert!(check_authenticator_data(&auth_data("net.example", 0x01, 7), "net.example").is_err());
        assert!(check_authenticator_data(&[0; 36], "net.example").is_err());
    }

    #[test]
    fn signatures_verify_only_for_the_signed_data_and_key() {
        let (spki, sign) = p256();
        assert!(is_supported_key(ES256, &spki));
        assert!(!is_supported_key(EDDSA, &spki));
        let (ad, cd) = (auth_data("net.example", 0x05, 1), b"{}".to_vec());
        let mut message = ad.clone();
        message.extend_from_slice(&Sha256::digest(&cd));
        let sig = sign(&message);
        assert!(verify_signature(ES256, &spki, &ad, &cd, &sig));
        assert!(!verify_signature(ES256, &spki, &auth_data("net.example", 0x05, 2), &cd, &sig));
        let (other, _) = p256();
        assert!(!verify_signature(ES256, &other, &ad, &cd, &sig));
        assert!(!verify_signature(ES256, b"garbage", &ad, &cd, &sig));
    }

    #[test]
    fn challenges_are_answered_once() {
        let store = Challenges::default();
        let (id, _) = store.issue("10.0.0.1", "https://a".into(), "a".into(), None).unwrap();
        assert!(store.take(id).is_some());
        assert!(store.take(id).is_none());
    }

    #[test]
    fn one_address_cannot_use_up_the_challenges() {
        let store = Challenges::default();
        for _ in 0..MAX_OPEN_PER_ADDRESS {
            assert!(store.issue("10.0.0.1", "https://a".into(), "a".into(), None).is_some());
        }
        assert!(store.issue("10.0.0.1", "https://a".into(), "a".into(), None).is_none());
        assert!(store.issue("2001:db8::1", "https://a".into(), "a".into(), None).is_some());
        for i in 2..=MAX_OPEN_PER_ADDRESS {
            let _ = store.issue(&format!("2001:db8::{i:x}"), "https://a".into(), "a".into(), None);
        }
        assert!(store.issue("2001:db8::ffff", "https://a".into(), "a".into(), None).is_none());
    }

    #[test]
    fn a_counter_that_does_not_rise_is_refused() {
        assert!(counter_ok(0, 0));
        assert!(counter_ok(4, 5));
        assert!(!counter_ok(5, 5));
        assert!(!counter_ok(5, 0));
    }
}
