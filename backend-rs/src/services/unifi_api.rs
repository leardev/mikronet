//! UniFi Network integration API client (/proxy/network/integration/v1).

use std::time::Duration;

use anyhow::bail;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::polling::routeros_tls::{PresentedSlot, TlsSettings, client_config, fingerprint, normalize_fingerprint};

const API_PREFIX: &str = "/proxy/network/integration";
const PAGE_LIMIT: u32 = 200;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paginated<T> {
    #[serde(default)]
    pub total_count: i64,
    #[serde(default = "none")]
    pub data: Option<Vec<T>>,
}

fn none<T>() -> Option<T> {
    None
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteApi {
    pub id: Option<String>,
    pub internal_reference: Option<String>,
    pub name: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceApi {
    pub id: Option<String>,
    pub mac_address: Option<String>,
    pub ip_address: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub state: Option<String>,
    pub firmware_version: Option<String>,
    pub features: Option<Vec<String>>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceStatsApi {
    pub uptime_sec: Option<i64>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct ClientApi {
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub connected_at: Option<String>,
    pub ip_address: Option<String>,
    pub mac_address: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct ClientDetailApi {
    pub uplink_device_id: Option<String>,
    pub wifi_technology: Option<String>,
    pub channel: Option<i32>,
    pub rssi: Option<i32>,
    pub signal: Option<i32>,
    pub tx_bytes: Option<i64>,
    pub rx_bytes: Option<i64>,
    pub tx_rate: Option<i64>,
    pub rx_rate: Option<i64>,
    pub wired_rate_mbps: Option<i32>,
    pub uptime: Option<i64>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkApi {
    pub management: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub vlan_id: Option<i32>,
    pub default: Option<bool>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct TypeOnly {
    #[serde(rename = "type")]
    pub type_: Option<String>,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct WifiBroadcastApi {
    pub id: Option<String>,
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub hide_name: Option<bool>,
    pub client_isolation_enabled: Option<bool>,
    pub security_configuration: Option<TypeOnly>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub broadcasting_device_filter: Option<TypeOnly>,
    #[serde(rename = "broadcastingFrequenciesGHz")]
    pub broadcasting_frequencies_ghz: Option<Vec<f64>>,
}

/// How the console's HTTPS certificate is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnifiTls {
    /// Against the system's trusted CAs and the host name.
    Verify,
    /// A self-signed certificate: trust on first use (`None`), afterwards only this SHA-256 fingerprint.
    Pinned(Option<String>),
}

impl UnifiTls {
    pub fn new(self_signed: bool, fingerprint: Option<&str>) -> UnifiTls {
        if !self_signed {
            return UnifiTls::Verify;
        }
        UnifiTls::Pinned(fingerprint.map(normalize_fingerprint).filter(|f| !f.is_empty()))
    }

    pub fn for_config(c: &crate::models::UnifiConfig) -> UnifiTls {
        UnifiTls::new(c.trust_self_signed_cert, c.tls_fingerprint.as_deref())
    }
}

/// The console presented another certificate than the pinned one.
#[derive(Debug, thiserror::Error)]
#[error("The console's TLS certificate changed: it presented {presented}, but {expected} is trusted")]
pub struct UnifiCertificateChanged {
    pub expected: String,
    pub presented: String,
}

/// Builds connections to a console.
pub struct UnifiApi {
    verifying: reqwest::Client,
}

impl Default for UnifiApi {
    fn default() -> Self {
        Self::new()
    }
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn builder() -> reqwest::ClientBuilder {
    // reqwest drops Authorization when a redirect leaves the host, but not X-API-Key
    let same_host = reqwest::redirect::Policy::custom(|a| {
        let (to, from) = (a.url(), a.previous().last());
        let safe = from.is_some_and(|f| f.host_str() == to.host_str() && !(f.scheme() == "https" && to.scheme() != "https"));
        if a.previous().len() > 5 || !safe { a.stop() } else { a.follow() }
    });
    reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(same_host)
}

impl UnifiApi {
    pub fn new() -> Self {
        UnifiApi { verifying: builder().build().unwrap_or_default() }
    }

    /// A connection to the console at `host`. In pinned mode it has its own TLS client, which records the
    /// certificate the console presents.
    pub fn connect(&self, host: &str, key: &str, tls: &UnifiTls) -> anyhow::Result<UnifiConn> {
        let (client, presented, expected) = match tls {
            UnifiTls::Verify => (self.verifying.clone(), None, None),
            UnifiTls::Pinned(fp) => {
                let (config, slot) = client_config(&TlsSettings::Pinned(fp.clone()))?;
                (builder().tls_backend_preconfigured(config).build()?, Some(slot), fp.clone())
            }
        };
        Ok(UnifiConn { client, host: host.trim_end_matches('/').to_string(), key: key.to_string(), presented, expected })
    }
}

/// One console, with the API key and the TLS check to use.
pub struct UnifiConn {
    client: reqwest::Client,
    host: String,
    key: String,
    presented: Option<PresentedSlot>,
    expected: Option<String>,
}

impl UnifiConn {
    /// Fingerprint of the certificate the console presented (pinned mode, after the first request).
    pub fn presented_fingerprint(&self) -> Option<String> {
        self.presented.as_ref()?.lock().as_deref().map(fingerprint)
    }

    /// Trust on first use: no certificate is pinned yet.
    pub fn pins_on_first_use(&self) -> bool {
        self.presented.is_some() && self.expected.is_none()
    }

    /// The fingerprint of the console's certificate, from a request without the API key: for checking a
    /// certificate before the saved key is sent under it. Pinned mode only.
    pub async fn probe_certificate(&self) -> anyhow::Result<String> {
        let sent = self.client.get(format!("{}/", self.host)).send().await;
        match (self.presented_fingerprint(), sent) {
            (Some(fp), _) => Ok(fp),
            (None, Err(e)) => Err(e.into()),
            (None, Ok(_)) => bail!("The console presented no certificate"),
        }
    }

    async fn get_raw(&self, path: &str) -> anyhow::Result<reqwest::Response> {
        let url = format!("{}{API_PREFIX}{path}", self.host);
        match self.client.get(url).header("Accept", "application/json").header("X-API-Key", &self.key).send().await {
            Ok(r) => Ok(r),
            Err(e) => {
                if let (Some(expected), Some(presented)) = (&self.expected, self.presented_fingerprint())
                    && *expected != presented
                {
                    return Err(UnifiCertificateChanged { expected: expected.clone(), presented }.into());
                }
                Err(e.into())
            }
        }
    }

    async fn get_list<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<Vec<T>> {
        let r = self.get_raw(path).await?;
        let status = r.status();
        let body = r.text().await?;
        if !status.is_success() {
            bail!("Response status code does not indicate success: {} ({})", status.as_u16(), status.canonical_reason().unwrap_or(""));
        }
        let p: Paginated<T> = serde_json::from_str(&body)?;
        Ok(p.data.unwrap_or_default())
    }

    async fn get_opt<T: DeserializeOwned>(&self, path: &str) -> anyhow::Result<Option<T>> {
        let r = self.get_raw(path).await?;
        if !r.status().is_success() {
            return Ok(None);
        }
        Ok(Some(r.json().await?))
    }

    pub async fn sites(&self) -> anyhow::Result<Vec<(String, String)>> {
        let s: Vec<SiteApi> = self.get_list(&format!("/v1/sites?limit={PAGE_LIMIT}")).await?;
        Ok(s.into_iter()
            .map(|s| (s.id.unwrap_or_default(), s.name.or(s.internal_reference).unwrap_or_default()))
            .collect())
    }

    pub async fn devices(&self, site: &str) -> anyhow::Result<Vec<DeviceApi>> {
        self.get_list(&format!("/v1/sites/{}/devices?limit={PAGE_LIMIT}", enc(site))).await
    }

    pub async fn device_stats(&self, site: &str, id: &str) -> anyhow::Result<Option<DeviceStatsApi>> {
        self.get_opt(&format!("/v1/sites/{}/devices/{}/statistics/latest", enc(site), enc(id))).await
    }

    pub async fn clients(&self, site: &str) -> anyhow::Result<Vec<ClientApi>> {
        self.get_list(&format!("/v1/sites/{}/clients?limit={PAGE_LIMIT}", enc(site))).await
    }

    pub async fn client_detail(&self, site: &str, id: &str) -> anyhow::Result<Option<ClientDetailApi>> {
        self.get_opt(&format!("/v1/sites/{}/clients/{}", enc(site), enc(id))).await
    }

    pub async fn networks(&self, site: &str) -> anyhow::Result<Vec<NetworkApi>> {
        self.get_list(&format!("/v1/sites/{}/networks?limit={PAGE_LIMIT}", enc(site))).await
    }

    pub async fn wifi_broadcasts(&self, site: &str) -> anyhow::Result<Vec<WifiBroadcastApi>> {
        self.get_list(&format!("/v1/sites/{}/wifi/broadcasts?limit={PAGE_LIMIT}", enc(site))).await
    }
}

/// The console's certificate failed the check against the trusted CAs.
pub fn untrusted_certificate(e: &anyhow::Error) -> bool {
    fn invalid(e: &(dyn std::error::Error + 'static)) -> bool {
        if let Some(io) = e.downcast_ref::<std::io::Error>() {
            // io::Error's source skips the error it wraps, and hyper wraps rustls' in two
            return io.get_ref().is_some_and(|inner| invalid(inner));
        }
        matches!(e.downcast_ref::<rustls::Error>(), Some(rustls::Error::InvalidCertificate(_)))
    }
    e.chain().any(invalid)
}

/// The connection status stored for a failed request.
pub fn error_status(e: &anyhow::Error) -> &'static str {
    if e.downcast_ref::<UnifiCertificateChanged>().is_some() { "CertificateChanged" } else { "Error" }
}

/// After a successful request in trust-on-first-use mode, pins the certificate the console presented.
/// Only fills an empty pin of the same console, so a concurrent change of the settings is never overwritten.
pub async fn pin_first_certificate(db: &sqlx::PgPool, id: uuid::Uuid, conn: &UnifiConn) -> anyhow::Result<()> {
    if !conn.pins_on_first_use() {
        return Ok(());
    }
    if let Some(fp) = conn.presented_fingerprint() {
        sqlx::query(r#"UPDATE "UnifiConfigs" SET "TlsFingerprint" = $2 WHERE "Id" = $1 AND "TrustSelfSignedCert" AND "TlsFingerprint" IS NULL AND "ApiHost" = $3"#)
            .bind(id)
            .bind(fp)
            .bind(&conn.host)
            .execute(db)
            .await?;
    }
    Ok(())
}

/// Tests the connection with the console's sites, pins a first certificate, and returns the status to store.
pub async fn test_connection(db: &sqlx::PgPool, id: uuid::Uuid, conn: &UnifiConn) -> &'static str {
    match conn.sites().await {
        Ok(s) if !s.is_empty() => match pin_first_certificate(db, id, conn).await {
            Ok(()) => "Connected",
            Err(e) => {
                tracing::warn!("Could not pin the UniFi console's certificate: {e}");
                "Error"
            }
        },
        Ok(_) => "Error",
        Err(e) => {
            tracing::warn!("UniFi connection test failed for {}: {e:#}", conn.host);
            error_status(&e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::polling::routeros_tls::tests::{ca_and_leaf, tls_listener};

    type Requests = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// An HTTPS console that answers every request with one site, and records the requests' heads.
    async fn console(cert: Vec<u8>, key: Vec<u8>) -> (String, Requests) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (listener, acceptor) = tls_listener(cert, key).await;
        let url = format!("https://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let requests = Requests::default();
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (acceptor, seen) = (acceptor.clone(), seen.clone());
                tokio::spawn(async move {
                    let Ok(mut s) = acceptor.accept(tcp).await else { return };
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => req.extend_from_slice(&buf[..n]),
                        }
                    }
                    seen.lock().unwrap().push(String::from_utf8_lossy(&req).to_ascii_lowercase());
                    let body = r#"{"totalCount":1,"data":[{"id":"s1","name":"Default"}]}"#;
                    let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    let _ = s.write_all(resp.as_bytes()).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        (url, requests)
    }

    #[tokio::test]
    async fn self_signed_console_is_pinned_then_a_changed_certificate_is_refused() {
        // The server installs this at startup; reqwest needs it for the verifying client
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let (_, leaf, key) = ca_and_leaf();
        let expected = fingerprint(&leaf);
        let (url, requests) = console(leaf, key).await;
        let api = UnifiApi::new();

        // The default check refuses the certificate: it chains to no trusted CA
        let untrusted = api.connect(&url, "k", &UnifiTls::Verify).unwrap().sites().await.unwrap_err();
        assert!(untrusted_certificate(&untrusted), "{untrusted:#}");

        // A probe reports the certificate without sending the key
        let probe = api.connect(&url, "secret-key", &UnifiTls::Pinned(None)).unwrap();
        assert_eq!(probe.probe_certificate().await.unwrap(), expected);
        assert!(requests.lock().unwrap().iter().all(|r| !r.contains("x-api-key") && !r.contains("secret-key")));

        // Trust on first use records the certificate
        let first = api.connect(&url, "k", &UnifiTls::Pinned(None)).unwrap();
        assert_eq!(first.sites().await.unwrap(), vec![("s1".to_string(), "Default".to_string())]);
        assert!(first.pins_on_first_use());
        assert_eq!(first.presented_fingerprint().as_deref(), Some(expected.as_str()));

        // The pinned certificate is accepted, any other one is refused as changed
        let pinned = api.connect(&url, "k", &UnifiTls::new(true, Some(&expected.to_uppercase()))).unwrap();
        assert!(pinned.sites().await.is_ok());
        assert!(!pinned.pins_on_first_use());
        let other = "ab".repeat(32);
        let err = api.connect(&url, "k", &UnifiTls::Pinned(Some(other.clone()))).unwrap().sites().await.unwrap_err();
        let changed = err.downcast_ref::<UnifiCertificateChanged>().expect("a certificate change");
        assert_eq!((changed.expected.as_str(), changed.presented.as_str()), (other.as_str(), expected.as_str()));
        assert_eq!(error_status(&err), "CertificateChanged");
    }

    #[test]
    fn tls_mode_from_settings() {
        assert_eq!(UnifiTls::new(false, Some("ab")), UnifiTls::Verify);
        assert_eq!(UnifiTls::new(true, None), UnifiTls::Pinned(None));
        assert_eq!(UnifiTls::new(true, Some(" ")), UnifiTls::Pinned(None));
        assert_eq!(UnifiTls::new(true, Some("AB:CD")), UnifiTls::Pinned(Some("abcd".into())));
    }
}
