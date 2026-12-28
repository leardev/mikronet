//! TLS for the RouterOS API (`api-ssl`, port 8729).
//!
//! RouterOS usually serves a self-signed certificate, so the default is trust on first use: the first
//! connection records the SHA-256 fingerprint of the router's certificate and later connections only
//! accept that exact certificate. Alternatively the certificate must chain to a CA the user supplies.

use std::sync::Arc;

use parking_lot::Mutex;
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use sha2::{Digest, Sha256};

pub const DEFAULT_TLS_PORT: u16 = 8729;

/// Verification modes as stored in `Devices.TlsVerifyMode`.
pub const VERIFY_PINNED: &str = "Pinned";
pub const VERIFY_CA: &str = "Ca";

/// How a connection to a device is secured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TlsSettings {
    /// Plain API (port 8728).
    Off,
    /// Trust on first use: accept any certificate when `None`, afterwards only this fingerprint.
    Pinned(Option<String>),
    /// The certificate must chain to this CA (PEM) and match the host name or IP.
    Ca(String),
}

impl TlsSettings {
    pub fn for_device(d: &crate::models::Device) -> TlsSettings {
        TlsSettings::new(d.use_tls, &d.tls_verify_mode, d.tls_fingerprint.as_deref(), d.tls_ca_certificate.as_deref())
    }

    /// For connections other than the poller's: those never pin a certificate themselves, so they
    /// refuse to connect until the poller has trusted one.
    pub fn for_device_pinned_only(d: &crate::models::Device) -> anyhow::Result<TlsSettings> {
        match TlsSettings::for_device(d) {
            TlsSettings::Pinned(None) => anyhow::bail!("Waiting for the first poll of '{}' to trust its TLS certificate", d.name),
            s => Ok(s),
        }
    }

    /// Whether a password saved for a connection with these settings may also be sent with `new` ones: not
    /// when that gives up encryption or the certificate check. A new pin was confirmed by an administrator.
    pub fn password_may_move_to(&self, new: &TlsSettings) -> bool {
        match (self, new) {
            (TlsSettings::Off, _) | (_, TlsSettings::Pinned(Some(_))) => true,
            (_, TlsSettings::Off) => false,
            (TlsSettings::Pinned(None), _) => true,
            (old, new) => old == new,
        }
    }

    pub fn new(use_tls: bool, verify_mode: &str, fingerprint: Option<&str>, ca_pem: Option<&str>) -> TlsSettings {
        if !use_tls {
            return TlsSettings::Off;
        }
        match (verify_mode, ca_pem.map(str::trim).filter(|p| !p.is_empty())) {
            (VERIFY_CA, Some(pem)) => TlsSettings::Ca(pem.to_string()),
            _ => TlsSettings::Pinned(fingerprint.map(normalize_fingerprint).filter(|f| !f.is_empty())),
        }
    }
}

/// The router presented a different certificate than the pinned one.
#[derive(Debug, thiserror::Error)]
#[error("TLS certificate changed: the device presented {presented}, but {expected} is trusted")]
pub struct CertificateChanged {
    pub expected: String,
    pub presented: String,
    /// DER of the presented certificate.
    pub certificate: Vec<u8>,
}

/// Why a TLS handshake failed (other than a changed pinned certificate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsFailure {
    /// The router refused the handshake before sending a certificate: `api-ssl` without one.
    NoCertificate,
    /// The connection closed without any TLS answer: probably the plain API port.
    NotTls,
    CaUntrusted,
    HostnameMismatch,
    Expired,
    Other,
}

impl TlsFailure {
    /// The machine-readable kind stored in `Devices.LastErrorKind` and sent to the UI.
    pub fn kind(self) -> &'static str {
        match self {
            TlsFailure::NoCertificate => "TlsNoCertificate",
            TlsFailure::NotTls => "TlsNotTls",
            TlsFailure::CaUntrusted => "TlsCaUntrusted",
            TlsFailure::HostnameMismatch => "TlsHostnameMismatch",
            TlsFailure::Expired => "TlsCertExpired",
            TlsFailure::Other => "TlsHandshakeFailed",
        }
    }
}

/// The TLS handshake failed for a reason other than a changed certificate.
#[derive(Debug, thiserror::Error)]
#[error("TLS handshake failed: {reason}")]
pub struct TlsHandshakeFailed {
    pub reason: String,
    pub failure: TlsFailure,
    /// The certificate the router presented, when the handshake got that far.
    pub certificate: Option<Vec<u8>>,
}

/// Lowercase hex SHA-256 of a DER certificate.
pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// Lowercase hex without separators, so "AB:CD…" and "abcd…" compare equal.
pub fn normalize_fingerprint(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_ascii_lowercase()
}

/// Parses every certificate in a PEM bundle; errors when there is none.
pub fn parse_ca_pem(pem: &str) -> anyhow::Result<Vec<CertificateDer<'static>>> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(pem.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| anyhow::anyhow!("Invalid CA certificate: {e:?}"))?;
    if certs.is_empty() {
        anyhow::bail!("Invalid CA certificate: no PEM certificate found");
    }
    Ok(certs)
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// The DER certificate a router presented during a handshake.
pub type PresentedSlot = Arc<Mutex<Option<Vec<u8>>>>;

/// A client config for `settings` (not `Off`) plus the slot the presented certificate is written to.
pub fn client_config(settings: &TlsSettings) -> anyhow::Result<(ClientConfig, PresentedSlot)> {
    let provider = provider();
    let check = match settings {
        TlsSettings::Off => anyhow::bail!("TLS is off"),
        TlsSettings::Pinned(fp) => Check::Pin(fp.clone()),
        TlsSettings::Ca(pem) => {
            let mut roots = RootCertStore::empty();
            for c in parse_ca_pem(pem)? {
                roots.add(c).map_err(|e| anyhow::anyhow!("Invalid CA certificate: {e}"))?;
            }
            let v = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider.clone()).build()?;
            Check::Ca(v)
        }
    };
    let presented = Arc::new(Mutex::new(None));
    let verifier = RecordingVerifier { check, presented: presented.clone(), provider: provider.clone() };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    Ok((config, presented))
}

/// The name to verify against: an IP address or a DNS name.
pub fn server_name(host: &str) -> anyhow::Result<ServerName<'static>> {
    ServerName::try_from(host.trim().to_string()).map_err(|_| anyhow::anyhow!("'{host}' is not a valid host name for TLS"))
}

/// Turns a failed handshake into [`CertificateChanged`] or [`TlsHandshakeFailed`].
pub fn handshake_error(settings: &TlsSettings, presented: Option<Vec<u8>>, err: std::io::Error) -> anyhow::Error {
    if let (TlsSettings::Pinned(Some(expected)), Some(der)) = (settings, presented.as_ref()) {
        let p = fingerprint(der);
        if p != *expected {
            return CertificateChanged { expected: expected.clone(), presented: p, certificate: der.clone() }.into();
        }
    }
    let (failure, reason) = match err.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
        // BadSignature: an issuer with the CA's name but another key
        Some(rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer | CertificateError::BadSignature)) => {
            (TlsFailure::CaUntrusted, "the certificate is not signed by the configured CA".to_string())
        }
        Some(rustls::Error::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
        )) => (TlsFailure::HostnameMismatch, "the certificate does not match the device's host name or IP".to_string()),
        Some(rustls::Error::InvalidCertificate(CertificateError::Expired | CertificateError::ExpiredContext { .. })) => {
            (TlsFailure::Expired, "the certificate has expired".to_string())
        }
        Some(e @ rustls::Error::AlertReceived(_)) if presented.is_none() => (TlsFailure::NoCertificate, e.to_string()),
        Some(e @ (rustls::Error::InvalidMessage(_) | rustls::Error::InappropriateHandshakeMessage { .. })) if presented.is_none() => {
            (TlsFailure::NotTls, e.to_string())
        }
        Some(e) => (TlsFailure::Other, e.to_string()),
        // EOF or reset before any TLS record: a server that does not speak TLS
        None if presented.is_none() => (TlsFailure::NotTls, err.to_string()),
        None => (TlsFailure::Other, err.to_string()),
    };
    TlsHandshakeFailed { reason, failure, certificate: presented }.into()
}

/// Human-readable details of a DER certificate.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateInfo {
    pub fingerprint_sha256: String,
    pub subject: String,
    pub issuer: String,
    pub self_signed: bool,
    pub not_before: Option<chrono::DateTime<chrono::Utc>>,
    pub not_after: Option<chrono::DateTime<chrono::Utc>>,
    pub sans: Vec<String>,
}

pub fn certificate_info(der: &[u8]) -> CertificateInfo {
    use x509_parser::prelude::*;
    let fp = fingerprint(der);
    match X509Certificate::from_der(der) {
        Ok((_, cert)) => {
            let subject = cert.subject().to_string();
            let issuer = cert.issuer().to_string();
            let ts = |t: ASN1Time| chrono::DateTime::from_timestamp(t.timestamp(), 0);
            let mut sans = vec![];
            if let Ok(Some(ext)) = cert.subject_alternative_name() {
                for n in &ext.value.general_names {
                    match n {
                        GeneralName::DNSName(d) => sans.push(format!("DNS:{d}")),
                        GeneralName::IPAddress(b) => {
                            let ip = match b.len() {
                                4 => Some(std::net::IpAddr::from(<[u8; 4]>::try_from(*b).unwrap())),
                                16 => Some(std::net::IpAddr::from(<[u8; 16]>::try_from(*b).unwrap())),
                                _ => None,
                            };
                            if let Some(ip) = ip {
                                sans.push(format!("IP:{ip}"));
                            }
                        }
                        _ => {}
                    }
                }
            }
            CertificateInfo {
                fingerprint_sha256: fp,
                // Same name and signed by its own key
                self_signed: subject == issuer && cert.verify_signature(None).is_ok(),
                subject,
                issuer,
                not_before: ts(cert.validity().not_before),
                not_after: ts(cert.validity().not_after),
                sans,
            }
        }
        Err(_) => CertificateInfo {
            fingerprint_sha256: fp,
            subject: String::new(),
            issuer: String::new(),
            self_signed: false,
            not_before: None,
            not_after: None,
            sans: vec![],
        },
    }
}

#[derive(Debug)]
enum Check {
    Pin(Option<String>),
    Ca(Arc<WebPkiServerVerifier>),
}

/// Records the presented certificate's fingerprint, then pins or verifies it against the CA.
#[derive(Debug)]
struct RecordingVerifier {
    check: Check,
    presented: PresentedSlot,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for RecordingVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let fp = fingerprint(end_entity);
        *self.presented.lock() = Some(end_entity.to_vec());
        match &self.check {
            Check::Pin(None) => Ok(ServerCertVerified::assertion()),
            Check::Pin(Some(expected)) if *expected == fp => Ok(ServerCertVerified::assertion()),
            Check::Pin(Some(_)) => Err(rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)),
            Check::Ca(v) => v.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn fingerprints_normalize_separators_and_case() {
        assert_eq!(normalize_fingerprint("AB:cd:01"), "abcd01");
        assert_eq!(normalize_fingerprint(" ab cd "), "abcd");
        assert_eq!(fingerprint(b"x").len(), 64);
    }

    #[test]
    fn settings_from_device_columns() {
        assert_eq!(TlsSettings::new(false, VERIFY_CA, Some("ab"), Some("pem")), TlsSettings::Off);
        assert_eq!(TlsSettings::new(true, VERIFY_PINNED, None, None), TlsSettings::Pinned(None));
        assert_eq!(TlsSettings::new(true, VERIFY_PINNED, Some("AB:CD"), None), TlsSettings::Pinned(Some("abcd".into())));
        assert_eq!(TlsSettings::new(true, VERIFY_CA, None, Some(" pem ")), TlsSettings::Ca("pem".into()));
        // CA mode without a CA falls back to pinning rather than trusting everything
        assert_eq!(TlsSettings::new(true, VERIFY_CA, None, Some("  ")), TlsSettings::Pinned(None));
    }

    #[test]
    fn ca_pem_without_certificate_is_rejected() {
        assert!(parse_ca_pem("not a certificate").is_err());
        assert!(client_config(&TlsSettings::Ca("garbage".into())).is_err());
    }

    #[test]
    fn server_names_accept_ips_and_dns_names() {
        assert!(server_name("192.168.88.1").is_ok());
        assert!(server_name("fe80::1").is_ok());
        assert!(server_name("router.lan").is_ok());
        assert!(server_name("bad host").is_err());
    }

    /// A CA and a leaf certificate for 127.0.0.1 signed by it, as (ca_pem, leaf_der, leaf_key_der).
    pub(crate) fn ca_and_leaf() -> (String, Vec<u8>, Vec<u8>) {
        use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
        let ca_key = KeyPair::generate().unwrap();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = ca_params.self_signed(&ca_key).unwrap();
        let leaf_key = KeyPair::generate().unwrap();
        let issuer = Issuer::from_params(&ca_params, &ca_key);
        let leaf = CertificateParams::new(vec!["127.0.0.1".to_string()]).unwrap().signed_by(&leaf_key, &issuer).unwrap();
        (ca.pem(), leaf.der().to_vec(), leaf_key.serialize_der())
    }

    /// A TLS acceptor with this certificate and a listener on a free local port.
    pub(crate) async fn tls_listener(cert: Vec<u8>, key: Vec<u8>) -> (tokio::net::TcpListener, tokio_rustls::TlsAcceptor) {
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
        let config = rustls::ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(cert)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))
            .unwrap();
        (tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap(), tokio_rustls::TlsAcceptor::from(Arc::new(config)))
    }

    /// TLS server answering every API sentence with `!done`; returns its port.
    async fn tls_router(cert: Vec<u8>, key: Vec<u8>) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (listener, acceptor) = tls_listener(cert, key).await;
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((tcp, _)) = listener.accept().await else { return };
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut s) = acceptor.accept(tcp).await else { return };
                    loop {
                        let mut words = 0;
                        loop {
                            let mut len = [0u8; 1];
                            if s.read_exact(&mut len).await.is_err() {
                                return;
                            }
                            if len[0] == 0 {
                                break;
                            }
                            let mut buf = vec![0u8; len[0] as usize];
                            if s.read_exact(&mut buf).await.is_err() {
                                return;
                            }
                            words += 1;
                        }
                        if words > 0 {
                            let _ = s.write_all(&crate::polling::routeros_client::encode_sentence(&["!done"])).await;
                            let _ = s.flush().await;
                        }
                    }
                });
            }
        });
        port
    }

    async fn connect(port: u16, tls: &TlsSettings) -> anyhow::Result<crate::polling::routeros_client::RouterOsClient> {
        let mut c = crate::polling::routeros_client::RouterOsClient::connect("127.0.0.1", port, std::time::Duration::from_secs(5), tls).await?;
        c.login("mikronet", "secret").await?;
        Ok(c)
    }

    #[tokio::test]
    async fn trust_on_first_use_then_pinned_then_changed() {
        let (_, leaf, key) = ca_and_leaf();
        let expected = fingerprint(&leaf);
        let port = tls_router(leaf, key).await;

        let first = connect(port, &TlsSettings::Pinned(None)).await.unwrap();
        assert_eq!(first.tls_certificate.as_deref().map(fingerprint).as_deref(), Some(expected.as_str()));
        assert!(first.tls_version.as_deref().is_some_and(|v| v.starts_with("TLS")));
        let info = certificate_info(first.tls_certificate.as_deref().unwrap());
        assert_eq!(info.fingerprint_sha256, expected);
        assert_eq!(info.sans, vec!["IP:127.0.0.1".to_string()]);
        assert!(!info.self_signed);

        assert!(connect(port, &TlsSettings::Pinned(Some(expected.clone()))).await.is_ok());

        let other = "ab".repeat(32);
        let err = connect(port, &TlsSettings::Pinned(Some(other.clone()))).await.err().unwrap();
        let changed = err.downcast_ref::<CertificateChanged>().expect("a CertificateChanged error");
        assert_eq!(changed.expected, other);
        assert_eq!(changed.presented, expected);
    }

    #[tokio::test]
    async fn ca_mode_accepts_its_leaf_and_rejects_a_foreign_ca() {
        let (ca_pem, leaf, key) = ca_and_leaf();
        let port = tls_router(leaf, key).await;
        assert!(connect(port, &TlsSettings::Ca(ca_pem)).await.is_ok());

        let (foreign_ca, _, _) = ca_and_leaf();
        let err = connect(port, &TlsSettings::Ca(foreign_ca)).await.err().unwrap();
        let failed = err.downcast_ref::<TlsHandshakeFailed>().expect("a TlsHandshakeFailed error");
        assert!(failed.reason.contains("not signed by the configured CA"), "{}", failed.reason);
        assert_eq!(failed.failure, TlsFailure::CaUntrusted);
        assert!(failed.certificate.is_some());
    }

    #[tokio::test]
    async fn plain_api_port_fails_as_not_tls() {
        // A plaintext listener that closes on the ClientHello, like api-ssl without a usable certificate
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                drop(s);
            }
        });
        let err = connect(port, &TlsSettings::Pinned(None)).await.err().unwrap();
        let failed = err.downcast_ref::<TlsHandshakeFailed>().expect("a TlsHandshakeFailed error");
        assert_eq!(failed.failure, TlsFailure::NotTls);
    }
}
