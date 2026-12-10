//! Wire-compatible implementation of ASP.NET Core Data Protection (AES-256-CBC + HMACSHA256,
//! SP800-108 CTR HMACSHA512 KDF), reading and writing the same XML key ring on disk, so values
//! protected by the .NET backend decrypt here and vice versa.

use std::path::{Path, PathBuf};

use aes::Aes256;
use anyhow::{Context, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use parking_lot::RwLock;
use rand::Rng;
use sha2::{Sha256, Sha512};
use uuid::Uuid;

const MAGIC_HEADER_V0: u32 = 0x09F0_C9F0;
const KEY_MODIFIER_SIZE: usize = 16;
const BLOCK_SIZE: usize = 16;
const ENC_KEY_SIZE: usize = 32;
const MAC_KEY_SIZE: usize = 32;
const MAC_SIZE: usize = 32;

type HmacSha512 = Hmac<Sha512>;
type HmacSha256 = Hmac<Sha256>;

#[derive(Clone)]
struct Key {
    id: Uuid,
    activation: DateTime<Utc>,
    expiration: DateTime<Utc>,
    master_key: Vec<u8>,
}

pub struct DataProtector {
    dir: PathBuf,
    purposes: Vec<String>,
    keys: RwLock<Vec<Key>>,
}

/// SP800-108 CTR mode with HMACSHA512 as PRF.
fn derive_keys(kdk: &[u8], label: &[u8], context: &[u8], out: &mut [u8]) {
    let mut input = Vec::with_capacity(4 + label.len() + 1 + context.len() + 4);
    input.extend_from_slice(&[0, 0, 0, 0]);
    input.extend_from_slice(label);
    input.push(0);
    input.extend_from_slice(context);
    input.extend_from_slice(&((out.len() as u32) * 8).to_be_bytes());
    let mut offset = 0;
    let mut i: u32 = 1;
    while offset < out.len() {
        input[..4].copy_from_slice(&i.to_be_bytes());
        let mut mac = <HmacSha512 as KeyInit>::new_from_slice(kdk).expect("hmac accepts any key length");
        mac.update(&input);
        let block = mac.finalize().into_bytes();
        let n = (out.len() - offset).min(block.len());
        out[offset..offset + n].copy_from_slice(&block[..n]);
        offset += n;
        i += 1;
    }
}

fn context_header() -> Vec<u8> {
    let mut h = Vec::new();
    h.push(0); // SP800-108 CTR KDF w/ HMACSHA512 PRF
    h.push(0); // CBC encryption + HMAC authentication
    h.extend_from_slice(&(ENC_KEY_SIZE as u32).to_be_bytes());
    h.extend_from_slice(&(BLOCK_SIZE as u32).to_be_bytes());
    h.extend_from_slice(&(MAC_KEY_SIZE as u32).to_be_bytes());
    h.extend_from_slice(&(MAC_SIZE as u32).to_be_bytes());
    let mut temp = [0u8; ENC_KEY_SIZE + MAC_KEY_SIZE];
    derive_keys(&[], &[], &[], &mut temp);
    let enc = cbc::Encryptor::<Aes256>::new_from_slices(&temp[..ENC_KEY_SIZE], &[0u8; BLOCK_SIZE])
        .expect("key sizes")
        .encrypt_padded_vec::<Pkcs7>(&[]);
    h.extend_from_slice(&enc);
    let mut mac = <HmacSha256 as KeyInit>::new_from_slice(&temp[ENC_KEY_SIZE..]).expect("hmac");
    mac.update(&[]);
    h.extend_from_slice(&mac.finalize().into_bytes());
    h
}

fn write_7bit(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn aad(key_id: &Uuid, purposes: &[String]) -> Vec<u8> {
    let mut a = Vec::with_capacity(64);
    a.extend_from_slice(&MAGIC_HEADER_V0.to_be_bytes());
    a.extend_from_slice(&key_id.to_bytes_le());
    a.extend_from_slice(&(purposes.len() as u32).to_be_bytes());
    for p in purposes {
        write_7bit(&mut a, p.len() as u32);
        a.extend_from_slice(p.as_bytes());
    }
    a
}

fn extract_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = xml.find(&open)? + open.len();
    let e = xml[s..].find(&close)? + s;
    Some(xml[s..e].trim())
}

fn parse_key_xml(xml: &str) -> anyhow::Result<Key> {
    let id_start = xml.find("<key id=\"").context("no key id")? + 9;
    let id_end = xml[id_start..].find('"').context("bad key id")? + id_start;
    let id = Uuid::parse_str(&xml[id_start..id_end])?;
    let activation = DateTime::parse_from_rfc3339(extract_tag(xml, "activationDate").context("activation")?)?.with_timezone(&Utc);
    let expiration = DateTime::parse_from_rfc3339(extract_tag(xml, "expirationDate").context("expiration")?)?.with_timezone(&Utc);
    if !xml.contains("AES_256_CBC") || !xml.contains("HMACSHA256") {
        bail!("unsupported algorithm in key {id}");
    }
    let value = extract_tag(xml, "value").context("no masterKey value")?;
    let master_key = STANDARD.decode(value)?;
    Ok(Key { id, activation, expiration, master_key })
}

fn dotnet_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%S%.6f0Z").to_string()
}

/// Writes a new file only its owner can read: the master key in it decrypts every stored credential.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(content.as_bytes())
}

impl DataProtector {
    /// `application` is the SetApplicationName discriminator, `purpose` the CreateProtector purpose.
    pub fn new(dir: impl AsRef<Path>, application: &str, purpose: &str) -> Self {
        let p = DataProtector {
            dir: dir.as_ref().to_path_buf(),
            purposes: vec![application.to_string(), purpose.to_string()],
            keys: RwLock::new(vec![]),
        };
        p.reload();
        p
    }

    fn reload(&self) {
        let mut keys = vec![];
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if !name.ends_with(".xml") {
                    continue;
                }
                let Ok(xml) = std::fs::read_to_string(e.path()) else { continue };
                // Revocation records only matter for choosing a key to protect with; an expired-key
                // fallback creates a fresh key anyway, so they are skipped.
                if xml.contains("<revocation") {
                    continue;
                }
                match parse_key_xml(&xml) {
                    Ok(k) => keys.push(k),
                    Err(err) => tracing::warn!("Skipping data protection key {name}: {err}"),
                }
            }
        }
        tracing::info!("Data protection: loaded {} key(s) from {}", keys.len(), self.dir.display());
        *self.keys.write() = keys;
    }

    fn default_key(&self) -> anyhow::Result<Key> {
        let now = Utc::now();
        {
            let keys = self.keys.read();
            if let Some(k) = keys
                .iter()
                .filter(|k| k.activation <= now && k.expiration > now + Duration::days(2))
                .max_by_key(|k| k.activation)
            {
                return Ok(k.clone());
            }
        }
        self.create_key(now)
    }

    fn create_key(&self, now: DateTime<Utc>) -> anyhow::Result<Key> {
        let mut master = vec![0u8; 64];
        rand::rng().fill_bytes(&mut master);
        let key = Key { id: Uuid::new_v4(), activation: now, expiration: now + Duration::days(90), master_key: master };
        let xml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<key id="{id}" version="1">
  <creationDate>{c}</creationDate>
  <activationDate>{c}</activationDate>
  <expirationDate>{e}</expirationDate>
  <descriptor deserializerType="Microsoft.AspNetCore.DataProtection.AuthenticatedEncryption.ConfigurationModel.AuthenticatedEncryptorDescriptorDeserializer, Microsoft.AspNetCore.DataProtection, Version=10.0.0.0, Culture=neutral, PublicKeyToken=adb9793829ddae60">
    <descriptor>
      <encryption algorithm="AES_256_CBC" />
      <validation algorithm="HMACSHA256" />
      <masterKey p4:requiresEncryption="true" xmlns:p4="http://schemas.asp.net/2015/03/dataProtection">
        <!-- Warning: the key below is in an unencrypted form. -->
        <value>{v}</value>
      </masterKey>
    </descriptor>
  </descriptor>
</key>"#,
            id = key.id,
            c = dotnet_time(now),
            e = dotnet_time(key.expiration),
            v = STANDARD.encode(&key.master_key)
        );
        std::fs::create_dir_all(&self.dir).ok();
        let path = self.dir.join(format!("key-{}.xml", key.id));
        write_private(&path, &xml).with_context(|| format!("writing {}", path.display()))?;
        tracing::info!("Data protection: created new key {} in {}", key.id, self.dir.display());
        self.keys.write().push(key.clone());
        Ok(key)
    }

    pub fn protect(&self, plaintext: &[u8]) -> anyhow::Result<String> {
        let key = self.default_key()?;
        let aad = aad(&key.id, &self.purposes);
        let mut key_modifier = [0u8; KEY_MODIFIER_SIZE];
        let mut iv = [0u8; BLOCK_SIZE];
        rand::rng().fill_bytes(&mut key_modifier);
        rand::rng().fill_bytes(&mut iv);
        let mut ctx = context_header();
        ctx.extend_from_slice(&key_modifier);
        let mut derived = [0u8; ENC_KEY_SIZE + MAC_KEY_SIZE];
        derive_keys(&key.master_key, &aad, &ctx, &mut derived);
        let ciphertext = cbc::Encryptor::<Aes256>::new_from_slices(&derived[..ENC_KEY_SIZE], &iv)
            .map_err(|e| anyhow!("{e}"))?
            .encrypt_padded_vec::<Pkcs7>(plaintext);
        let mut mac = <HmacSha256 as KeyInit>::new_from_slice(&derived[ENC_KEY_SIZE..]).expect("hmac");
        mac.update(&iv);
        mac.update(&ciphertext);
        let tag = mac.finalize().into_bytes();

        let mut out = Vec::with_capacity(20 + KEY_MODIFIER_SIZE + BLOCK_SIZE + ciphertext.len() + MAC_SIZE);
        out.extend_from_slice(&MAGIC_HEADER_V0.to_be_bytes());
        out.extend_from_slice(&key.id.to_bytes_le());
        out.extend_from_slice(&key_modifier);
        out.extend_from_slice(&iv);
        out.extend_from_slice(&ciphertext);
        out.extend_from_slice(&tag);
        Ok(URL_SAFE_NO_PAD.encode(out))
    }

    pub fn unprotect(&self, protected: &str) -> anyhow::Result<Vec<u8>> {
        let data = URL_SAFE_NO_PAD.decode(protected.trim_end_matches('=')).context("invalid base64url payload")?;
        if data.len() < 20 + KEY_MODIFIER_SIZE + BLOCK_SIZE + MAC_SIZE {
            bail!("payload too short");
        }
        if u32::from_be_bytes(data[0..4].try_into().unwrap()) != MAGIC_HEADER_V0 {
            bail!("invalid magic header");
        }
        let key_id = Uuid::from_bytes_le(data[4..20].try_into().unwrap());
        let key = {
            let found = self.keys.read().iter().find(|k| k.id == key_id).cloned();
            match found {
                Some(k) => k,
                None => {
                    self.reload();
                    self.keys.read().iter().find(|k| k.id == key_id).cloned().ok_or_else(|| anyhow!("key {key_id} not found in key ring"))?
                }
            }
        };
        let payload = &data[20..];
        let key_modifier = &payload[..KEY_MODIFIER_SIZE];
        let iv = &payload[KEY_MODIFIER_SIZE..KEY_MODIFIER_SIZE + BLOCK_SIZE];
        let ciphertext = &payload[KEY_MODIFIER_SIZE + BLOCK_SIZE..payload.len() - MAC_SIZE];
        let tag = &payload[payload.len() - MAC_SIZE..];

        let aad = aad(&key.id, &self.purposes);
        let mut ctx = context_header();
        ctx.extend_from_slice(key_modifier);
        let mut derived = [0u8; ENC_KEY_SIZE + MAC_KEY_SIZE];
        derive_keys(&key.master_key, &aad, &ctx, &mut derived);
        let mut mac = <HmacSha256 as KeyInit>::new_from_slice(&derived[ENC_KEY_SIZE..]).expect("hmac");
        mac.update(iv);
        mac.update(ciphertext);
        mac.verify_slice(tag).map_err(|_| anyhow!("the payload was invalid (MAC mismatch)"))?;
        let plain = cbc::Decryptor::<Aes256>::new_from_slices(&derived[..ENC_KEY_SIZE], iv)
            .map_err(|e| anyhow!("{e}"))?
            .decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| anyhow!("padding error"))?;
        Ok(plain)
    }
}

/// Encrypts and decrypts stored credentials ("DPAPI:" prefix, legacy Base64 fallback).
pub struct CredentialProtection {
    protector: DataProtector,
}

const PROTECTED_PREFIX: &str = "DPAPI:";

impl CredentialProtection {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        CredentialProtection { protector: DataProtector::new(dir, "MikrotikNetwork", "MikrotikNetwork.Credentials.v1") }
    }

    pub fn protect(&self, plaintext: &str) -> String {
        match self.protector.protect(plaintext.as_bytes()) {
            Ok(p) => format!("{PROTECTED_PREFIX}{p}"),
            Err(e) => {
                tracing::error!("Credential protection failed: {e}");
                String::new()
            }
        }
    }

    pub fn unprotect(&self, encrypted: &str) -> String {
        if let Some(rest) = encrypted.strip_prefix(PROTECTED_PREFIX) {
            return match self.protector.unprotect(rest) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(e) => {
                    tracing::warn!("Credential decryption failed: {e}");
                    String::new()
                }
            };
        }
        STANDARD.decode(encrypted).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    }

    /// Like [`Self::unprotect`], but `None` when the value can't be decrypted, so an empty password
    /// isn't mistaken for a lost key.
    pub fn try_unprotect(&self, encrypted: &str) -> Option<String> {
        match encrypted.strip_prefix(PROTECTED_PREFIX) {
            Some(rest) => self.protector.unprotect(rest).ok().map(|b| String::from_utf8_lossy(&b).into_owned()),
            None => STANDARD.decode(encrypted).ok().map(|b| String::from_utf8_lossy(&b).into_owned()),
        }
    }

    pub fn is_legacy(encrypted: &str) -> bool {
        !encrypted.starts_with(PROTECTED_PREFIX)
    }

    pub fn migrate_legacy(&self, legacy: &str) -> String {
        let p = self.unprotect(legacy);
        self.protect(&p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("dp-test-{}", Uuid::new_v4()));
        let c = CredentialProtection::new(&dir);
        let p = c.protect("hunter2");
        assert!(p.starts_with("DPAPI:CfDJ8"));
        assert_eq!(c.unprotect(&p), "hunter2");
        // A second instance reads the key written by the first
        let c2 = CredentialProtection::new(&dir);
        assert_eq!(c2.unprotect(&p), "hunter2");
        assert_eq!(c.unprotect(&STANDARD.encode("legacy")), "legacy");
        #[cfg(unix)]
        for f in std::fs::read_dir(&dir).unwrap() {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(f.unwrap().metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    struct TempKeys(std::path::PathBuf);
    impl Drop for TempKeys {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn service() -> (CredentialProtection, TempKeys) {
        let dir = std::env::temp_dir().join(format!("dp-test-{}", Uuid::new_v4()));
        (CredentialProtection::new(&dir), TempKeys(dir))
    }

    #[test]
    fn protect_adds_prefix_and_encrypts() {
        let (c, _keys) = service();
        let p = c.protect("mypassword");
        assert!(p.starts_with("DPAPI:"));
        assert_ne!(p, "DPAPI:mypassword");
        assert!(!p.contains("mypassword"));
    }

    #[test]
    fn unprotect_legacy_base64_and_invalid_data() {
        let (c, _keys) = service();
        assert_eq!(c.unprotect(&STANDARD.encode("oldpassword")), "oldpassword");
        assert_eq!(c.unprotect("!!!not-base64-or-dpapi!!!"), "");
    }

    #[test]
    fn unprotect_corrupted_protected_value_is_empty() {
        // The .NET service threw here; Rust logs the failure and treats the credential as unset
        let (c, _keys) = service();
        assert_eq!(c.unprotect("DPAPI:corrupted-data"), "");
    }

    #[test]
    fn try_unprotect_tells_an_empty_value_from_a_failure() {
        let (c, _keys) = service();
        assert_eq!(c.try_unprotect(&c.protect("")).as_deref(), Some(""));
        assert_eq!(c.try_unprotect(&c.protect("pw")).as_deref(), Some("pw"));
        assert_eq!(c.try_unprotect("DPAPI:corrupted-data"), None);
        assert_eq!(c.try_unprotect(""), Some(String::new()));
    }

    #[test]
    fn is_legacy_distinguishes_encodings() {
        let (c, _keys) = service();
        assert!(!CredentialProtection::is_legacy(&c.protect("test")));
        assert!(CredentialProtection::is_legacy(&STANDARD.encode("test")));
    }

    #[test]
    fn migrate_legacy_converts_base64_to_protected() {
        let (c, _keys) = service();
        let migrated = c.migrate_legacy(&STANDARD.encode("password123"));
        assert!(migrated.starts_with("DPAPI:"));
        assert_eq!(c.unprotect(&migrated), "password123");
    }

    #[test]
    fn ciphertexts_are_randomized() {
        let (c, _keys) = service();
        assert_ne!(c.protect("password1"), c.protect("password2"));
        let (a, b) = (c.protect("same"), c.protect("same"));
        assert_ne!(a, b);
        assert_eq!(c.unprotect(&a), "same");
        assert_eq!(c.unprotect(&b), "same");
    }

    #[test]
    fn round_trips_empty_special_and_unicode_values() {
        let (c, _keys) = service();
        for value in ["", "p@$$w0rd!#%^&*()_+={}<>?/\\|~`", "пароль密码パスワード"] {
            assert_eq!(c.unprotect(&c.protect(value)), value, "{value:?}");
        }
    }
}
