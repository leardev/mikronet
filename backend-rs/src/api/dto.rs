//! DTOs shared by several controllers.

use serde::Serialize;
use uuid::Uuid;

use crate::models::{Device, DeviceType, Ts, WanInfo};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub port: i32,
    pub username: String,
    pub device_type: String,
    pub status: String,
    pub model: Option<String>,
    pub firmware_version: Option<String>,
    pub mac_address: Option<String>,
    pub serial_number: Option<String>,
    pub cpu_usage: Option<f64>,
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    pub uptime_seconds: Option<i64>,
    pub created_at: Ts,
    pub last_seen_at: Option<Ts>,
    pub lan_interface_list: Option<String>,
    pub wan_interface_list: Option<String>,
    pub polling_interval_seconds: i32,
    pub source: String,
    pub use_tls: bool,
    pub tls_verify_mode: String,
    pub tls_fingerprint: Option<String>,
    pub tls_pinned_at: Option<Ts>,
    /// The untrusted certificate a pinned device presented instead (polling stops until it is trusted).
    pub tls_presented_fingerprint: Option<String>,
    pub tls_ca_certificate: Option<String>,
    /// "user" | "auto"
    pub tls_pinned_by: Option<String>,
    pub tls_version: Option<String>,
    /// Details of the pinned certificate, when known.
    pub tls_certificate: Option<crate::polling::routeros_tls::CertificateInfo>,
    pub last_error: Option<String>,
    pub last_error_kind: Option<String>,
    pub issues: IssueSummary,
    /// "ok" | "stale" | "waiting" | "unsupported"
    pub insights_state: String,
    /// Tab availability: health, ports, vpn, routing, queues, firewall →
    /// "available" | "not_configured" | "not_collected" | "unsupported" | "unavailable" | "waiting"
    pub areas: std::collections::BTreeMap<String, String>,
    /// Items per tab (interfaces, sensors, peers + sessions, sessions + neighbors, queues, rules)
    pub area_counts: std::collections::BTreeMap<String, i64>,
    /// Newest reading per tab
    pub area_updated_at: std::collections::BTreeMap<String, Ts>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct IssueSummary {
    /// "critical" | "warning" | null
    pub worst: Option<String>,
    pub count: usize,
    pub top: Option<IssueTop>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct IssueTop {
    pub area: String,
    pub title: String,
}

pub const INSIGHT_TABS: [&str; 6] = ["health", "ports", "vpn", "routing", "queues", "firewall"];

/// Tab availability before any data is known: by device type only.
pub fn default_areas(device_type: Option<DeviceType>) -> std::collections::BTreeMap<String, String> {
    INSIGHT_TABS
        .iter()
        .map(|t| {
            let v = match device_type {
                Some(DeviceType::RouterOsRouter) => "waiting",
                Some(DeviceType::RouterOsSwitch) if matches!(*t, "health" | "ports") => "waiting",
                Some(DeviceType::RouterOsSwitch) => "not_collected",
                _ => "unsupported",
            };
            (t.to_string(), v.to_string())
        })
        .collect()
}

impl From<&Device> for DeviceDto {
    fn from(d: &Device) -> Self {
        DeviceDto {
            id: d.id,
            name: d.name.clone(),
            host: d.host.clone(),
            port: d.port,
            username: d.username.clone(),
            device_type: d.device_type.as_str().into(),
            status: d.status.clone(),
            model: d.model.clone(),
            firmware_version: d.firmware_version.clone(),
            mac_address: d.mac_address.clone(),
            serial_number: d.serial_number.clone(),
            cpu_usage: d.cpu_usage,
            memory_used: d.memory_used,
            memory_total: d.memory_total,
            uptime_seconds: d.uptime_seconds,
            created_at: d.created_at,
            last_seen_at: d.last_seen_at,
            lan_interface_list: d.lan_interface_list.clone(),
            wan_interface_list: d.wan_interface_list.clone(),
            polling_interval_seconds: d.polling_interval_seconds,
            source: d.device_type.source_label().into(),
            use_tls: d.use_tls,
            tls_verify_mode: d.tls_verify_mode.clone(),
            tls_fingerprint: d.tls_fingerprint.clone(),
            tls_pinned_at: d.tls_pinned_at,
            tls_presented_fingerprint: d.tls_presented_fingerprint.clone(),
            tls_ca_certificate: d.tls_ca_certificate.clone(),
            tls_pinned_by: d.tls_pinned_by.clone(),
            tls_version: d.tls_version.clone(),
            tls_certificate: d.tls_certificate.as_deref().map(crate::polling::routeros_tls::certificate_info),
            last_error: d.last_error.clone(),
            last_error_kind: d.last_error_kind.clone(),
            issues: IssueSummary::default(),
            insights_state: if d.device_type.is_routeros() { "waiting" } else { "unsupported" }.into(),
            areas: default_areas(Some(d.device_type)),
            area_counts: Default::default(),
            area_updated_at: Default::default(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct WanInfoDto {
    pub ip_address: Option<String>,
    pub gateway: Option<String>,
    pub dns1: Option<String>,
    pub dns2: Option<String>,
    pub dns3: Option<String>,
    pub dns4: Option<String>,
    pub isp_name: Option<String>,
    pub interface: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub public_ipv4: Option<String>,
    pub public_ipv6: Option<String>,
    pub ipv6_address: Option<String>,
    pub ipv6_gateway: Option<String>,
    /// Where the internet connection is, by GeoIP; filled in by the handler
    pub country_code: Option<String>,
}

impl From<WanInfo> for WanInfoDto {
    fn from(w: WanInfo) -> Self {
        WanInfoDto {
            ip_address: w.ip_address,
            gateway: w.gateway,
            dns1: w.dns1,
            dns2: w.dns2,
            dns3: w.dns3,
            dns4: w.dns4,
            isp_name: w.isp_name,
            interface: w.interface,
            uptime_seconds: w.uptime_seconds,
            public_ipv4: w.public_ipv4,
            public_ipv6: w.public_ipv6,
            ipv6_address: w.ipv6_address,
            ipv6_gateway: w.ipv6_gateway,
            country_code: None,
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TrafficDestinationDto {
    pub domain: Option<String>,
    pub ip: Option<String>,
    pub asn: Option<String>,
    pub port: Option<i32>,
    pub protocol: Option<String>,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
    pub total_bytes: i64,
    pub country_code: Option<String>,
    /// A visitor of one of our own services instead of a destination. None where the lists don't tell them apart.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_inbound: Option<bool>,
}
