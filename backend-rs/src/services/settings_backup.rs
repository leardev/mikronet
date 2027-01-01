//! Password-encrypted settings backups. The file has to open on another installation, whose credential
//! key ring differs, so its key comes from a password the admin chooses: PBKDF2-HMAC-SHA256 derives an
//! AES-256-CBC key and an HMAC-SHA256 key (encrypt-then-MAC over the header and the ciphertext).

use aes::Aes256;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use hmac::{Hmac, KeyInit, Mac};
use rand::Rng;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub const FORMAT: &str = "mikronet-settings-backup";
const VERSION: u32 = 1;
const KDF: &str = "PBKDF2-HMAC-SHA256";
/// OWASP's recommendation for PBKDF2-HMAC-SHA256.
pub const ITERATIONS: u32 = 600_000;
/// Bounds accepted when opening a file: fewer is too weak to trust, more is a CPU sink.
pub const MIN_ITERATIONS: u32 = 100_000;
const MAX_ITERATIONS: u32 = 5_000_000;
const SALT_LEN: usize = 16;
const IV_LEN: usize = 16;

/// The file as written to disk; everything but the format fields is base64.
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub format: String,
    pub version: u32,
    pub kdf: String,
    pub iterations: u32,
    pub salt: String,
    pub iv: String,
    pub data: String,
    pub mac: String,
}

/// Why a file didn't open; the API words each one for the admin.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("not a settings backup")]
    NotABackup,
    #[error("wrong password or damaged file")]
    WrongPassword,
}

fn keys(password: &str, salt: &[u8], iterations: u32) -> ([u8; 32], [u8; 32]) {
    let mut out = [0u8; 64];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, iterations, &mut out);
    let (enc, mac) = out.split_at(32);
    (enc.try_into().unwrap(), mac.try_into().unwrap())
}

fn tag(mac_key: &[u8], iterations: u32, salt: &[u8], iv: &[u8], data: &[u8]) -> Hmac<Sha256> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(mac_key).expect("hmac accepts any key length");
    m.update(FORMAT.as_bytes());
    m.update(&VERSION.to_be_bytes());
    m.update(&iterations.to_be_bytes());
    m.update(salt);
    m.update(iv);
    m.update(data);
    m
}

pub fn seal(password: &str, plaintext: &[u8]) -> Envelope {
    seal_with(password, plaintext, ITERATIONS)
}

/// [`seal`] with another number of iterations; fewer make tests faster.
pub fn seal_with(password: &str, plaintext: &[u8], iterations: u32) -> Envelope {
    let mut salt = [0u8; SALT_LEN];
    let mut iv = [0u8; IV_LEN];
    rand::rng().fill_bytes(&mut salt);
    rand::rng().fill_bytes(&mut iv);
    let (enc_key, mac_key) = keys(password, &salt, iterations);
    let data = cbc::Encryptor::<Aes256>::new_from_slices(&enc_key, &iv).expect("key sizes").encrypt_padded_vec::<Pkcs7>(plaintext);
    let mac = tag(&mac_key, iterations, &salt, &iv, &data).finalize().into_bytes();
    Envelope {
        format: FORMAT.into(),
        version: VERSION,
        kdf: KDF.into(),
        iterations,
        salt: STANDARD.encode(salt),
        iv: STANDARD.encode(iv),
        data: STANDARD.encode(&data),
        mac: STANDARD.encode(mac),
    }
}

pub fn open(password: &str, e: &Envelope) -> Result<Vec<u8>, OpenError> {
    if e.format != FORMAT || e.version != VERSION || e.kdf != KDF || !(MIN_ITERATIONS..=MAX_ITERATIONS).contains(&e.iterations) {
        return Err(OpenError::NotABackup);
    }
    let decode = |s: &str| STANDARD.decode(s).map_err(|_| OpenError::NotABackup);
    let (salt, iv, data, mac) = (decode(&e.salt)?, decode(&e.iv)?, decode(&e.data)?, decode(&e.mac)?);
    if salt.len() != SALT_LEN || iv.len() != IV_LEN {
        return Err(OpenError::NotABackup);
    }
    let (enc_key, mac_key) = keys(password, &salt, e.iterations);
    tag(&mac_key, e.iterations, &salt, &iv, &data).verify_slice(&mac).map_err(|_| OpenError::WrongPassword)?;
    cbc::Decryptor::<Aes256>::new_from_slices(&enc_key, &iv)
        .expect("key sizes")
        .decrypt_padded_vec::<Pkcs7>(&data)
        .map_err(|_| OpenError::WrongPassword)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: u32 = MIN_ITERATIONS;

    #[test]
    fn pbkdf2_matches_the_rfc_7914_vector() {
        let mut out = [0u8; 64];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"passwd", b"salt", 1, &mut out);
        assert_eq!(
            hex::encode(out),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
    }

    #[test]
    fn round_trips_and_randomizes() {
        let a = seal_with("correct horse", b"{\"devices\":[]}", FAST);
        let b = seal_with("correct horse", b"{\"devices\":[]}", FAST);
        assert_ne!(a.data, b.data);
        assert_ne!(a.salt, b.salt);
        assert_eq!(open("correct horse", &a).unwrap(), b"{\"devices\":[]}");
        assert!(!a.data.contains("devices"));
    }

    #[test]
    fn wrong_password_and_tampering_fail() {
        let e = seal_with("correct horse", b"secret", FAST);
        assert!(matches!(open("wrong", &e), Err(OpenError::WrongPassword)));
        let mut flipped = STANDARD.decode(&e.data).unwrap();
        flipped[0] ^= 1;
        let tampered = Envelope { data: STANDARD.encode(flipped), ..e.clone() };
        assert!(matches!(open("correct horse", &tampered), Err(OpenError::WrongPassword)));
        // The iteration count is authenticated too
        let fewer = Envelope { iterations: FAST + 1, ..e.clone() };
        assert!(matches!(open("correct horse", &fewer), Err(OpenError::WrongPassword)));
    }

    #[test]
    fn rejects_foreign_or_unsafe_headers() {
        let e = seal_with("pw", b"x", FAST);
        for bad in [
            Envelope { format: "other".into(), ..e.clone() },
            Envelope { version: 2, ..e.clone() },
            Envelope { iterations: 1, ..e.clone() },
            Envelope { iterations: u32::MAX, ..e.clone() },
            Envelope { salt: "!!".into(), ..e.clone() },
            Envelope { iv: STANDARD.encode([0u8; 4]), ..e.clone() },
        ] {
            assert!(matches!(open("pw", &bad), Err(OpenError::NotABackup)), "{bad:?}");
        }
    }
}
