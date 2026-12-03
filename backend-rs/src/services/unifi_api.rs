//! UniFi Network integration API client (/proxy/network/integration/v1).

use std::time::Duration;

use anyhow::bail;
use serde::Deserialize;
use serde::de::DeserializeOwned;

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

pub struct UnifiApi {
    client: reqwest::Client,
    insecure: reqwest::Client,
}

impl Default for UnifiApi {
    fn default() -> Self {
        Self::new()
    }
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

impl UnifiApi {
    pub fn new() -> Self {
        // reqwest drops Authorization when a redirect leaves the host, but not X-API-Key
        let same_host = || {
            reqwest::redirect::Policy::custom(|a| {
                let (to, from) = (a.url(), a.previous().last());
                let safe = from.is_some_and(|f| f.host_str() == to.host_str() && !(f.scheme() == "https" && to.scheme() != "https"));
                if a.previous().len() > 5 || !safe { a.stop() } else { a.follow() }
            })
        };
        let b = || reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(same_host());
        UnifiApi {
            client: b().build().unwrap_or_default(),
            insecure: b().danger_accept_invalid_certs(true).build().unwrap_or_default(),
        }
    }

    async fn get_raw(&self, host: &str, key: &str, path: &str, trust: bool) -> anyhow::Result<reqwest::Response> {
        let c = if trust { &self.insecure } else { &self.client };
        let url = format!("{}{API_PREFIX}{path}", host.trim_end_matches('/'));
        Ok(c.get(url).header("Accept", "application/json").header("X-API-Key", key).send().await?)
    }

    async fn get_list<T: DeserializeOwned>(&self, host: &str, key: &str, path: &str, trust: bool) -> anyhow::Result<Vec<T>> {
        let r = self.get_raw(host, key, path, trust).await?;
        let status = r.status();
        let body = r.text().await?;
        if !status.is_success() {
            bail!("Response status code does not indicate success: {} ({})", status.as_u16(), status.canonical_reason().unwrap_or(""));
        }
        let p: Paginated<T> = serde_json::from_str(&body)?;
        Ok(p.data.unwrap_or_default())
    }

    async fn get_opt<T: DeserializeOwned>(&self, host: &str, key: &str, path: &str, trust: bool) -> anyhow::Result<Option<T>> {
        let r = self.get_raw(host, key, path, trust).await?;
        if !r.status().is_success() {
            return Ok(None);
        }
        Ok(Some(r.json().await?))
    }

    pub async fn sites(&self, host: &str, key: &str, trust: bool) -> anyhow::Result<Vec<(String, String)>> {
        let s: Vec<SiteApi> = self.get_list(host, key, &format!("/v1/sites?limit={PAGE_LIMIT}"), trust).await?;
        Ok(s.into_iter()
            .map(|s| (s.id.unwrap_or_default(), s.name.or(s.internal_reference).unwrap_or_default()))
            .collect())
    }

    pub async fn devices(&self, host: &str, key: &str, site: &str, trust: bool) -> anyhow::Result<Vec<DeviceApi>> {
        self.get_list(host, key, &format!("/v1/sites/{}/devices?limit={PAGE_LIMIT}", enc(site)), trust).await
    }

    pub async fn device_stats(&self, host: &str, key: &str, site: &str, id: &str, trust: bool) -> anyhow::Result<Option<DeviceStatsApi>> {
        self.get_opt(host, key, &format!("/v1/sites/{}/devices/{}/statistics/latest", enc(site), enc(id)), trust).await
    }

    pub async fn clients(&self, host: &str, key: &str, site: &str, trust: bool) -> anyhow::Result<Vec<ClientApi>> {
        self.get_list(host, key, &format!("/v1/sites/{}/clients?limit={PAGE_LIMIT}", enc(site)), trust).await
    }

    pub async fn client_detail(&self, host: &str, key: &str, site: &str, id: &str, trust: bool) -> anyhow::Result<Option<ClientDetailApi>> {
        self.get_opt(host, key, &format!("/v1/sites/{}/clients/{}", enc(site), enc(id)), trust).await
    }

    pub async fn networks(&self, host: &str, key: &str, site: &str, trust: bool) -> anyhow::Result<Vec<NetworkApi>> {
        self.get_list(host, key, &format!("/v1/sites/{}/networks?limit={PAGE_LIMIT}", enc(site)), trust).await
    }

    pub async fn wifi_broadcasts(&self, host: &str, key: &str, site: &str, trust: bool) -> anyhow::Result<Vec<WifiBroadcastApi>> {
        self.get_list(host, key, &format!("/v1/sites/{}/wifi/broadcasts?limit={PAGE_LIMIT}", enc(site)), trust).await
    }

    pub async fn test_connection(&self, host: &str, key: &str, trust: bool) -> String {
        match self.sites(host, key, trust).await {
            Ok(s) if !s.is_empty() => "Connected".into(),
            Ok(_) => "Error".into(),
            Err(e) => {
                tracing::warn!("UniFi connection test failed for {host}: {e}");
                "Error".into()
            }
        }
    }
}
