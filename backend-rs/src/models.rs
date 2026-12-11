//! Row types for the EF-created schema (PascalCase quoted identifiers).

use chrono::{DateTime, Utc};
use sqlx::FromRow;
use uuid::Uuid;

pub type Ts = DateTime<Utc>;

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct Device {
    pub id: Uuid,
    pub name: String,
    pub host: String,
    pub port: i32,
    pub username: String,
    pub encrypted_password: String,
    pub device_type: DeviceType,
    pub status: String,
    pub model: Option<String>,
    pub firmware_version: Option<String>,
    pub mac_address: Option<String>,
    pub serial_number: Option<String>,
    pub lan_interface_list: Option<String>,
    pub wan_interface_list: Option<String>,
    pub polling_interval_seconds: i32,
    pub cpu_usage: Option<f64>,
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    pub uptime_seconds: Option<i64>,
    pub created_at: Ts,
    pub last_seen_at: Option<Ts>,
    /// Connect over `api-ssl` (TLS) instead of the plain API.
    pub use_tls: bool,
    /// "Pinned" (trust on first use) or "Ca" (verify against `tls_ca_certificate`).
    pub tls_verify_mode: String,
    /// SHA-256 (lowercase hex) of the trusted certificate in "Pinned" mode.
    pub tls_fingerprint: Option<String>,
    pub tls_pinned_at: Option<Ts>,
    /// "user" (confirmed in the UI) or "auto" (trusted on first use).
    pub tls_pinned_by: Option<String>,
    /// DER of the pinned certificate.
    pub tls_certificate: Option<Vec<u8>>,
    /// The certificate the device presented last, when it differs from the pinned one.
    pub tls_presented_fingerprint: Option<String>,
    pub tls_presented_certificate: Option<Vec<u8>>,
    pub tls_presented_at: Option<Ts>,
    /// Negotiated version of the last TLS connection ("TLS 1.3").
    pub tls_version: Option<String>,
    pub tls_ca_certificate: Option<String>,
    /// Why the last poll failed; cleared by a successful poll.
    pub last_error: Option<String>,
    /// Machine-readable [`last_error`]: see [`DeviceErrorKind`](crate::polling::service::DeviceErrorKind).
    pub last_error_kind: Option<String>,
}

pub const DEVICE_COLUMNS: &str = r#""Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","Model","FirmwareVersion","MacAddress","SerialNumber","LanInterfaceList","WanInterfaceList","PollingIntervalSeconds","CpuUsage","MemoryUsed","MemoryTotal","UptimeSeconds","CreatedAt","LastSeenAt","UseTls","TlsVerifyMode","TlsFingerprint","TlsPinnedAt","TlsPinnedBy","TlsCertificate","TlsPresentedFingerprint","TlsPresentedCertificate","TlsPresentedAt","TlsVersion","TlsCaCertificate","LastError","LastErrorKind""#;

/// A managed device's kind, stored by name in `Devices.DeviceType`. Every write goes through
/// [`DeviceType::parse`], so the column only holds these names; reading any other value fails the query
/// (with the value in the error) rather than polling a device of unknown kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceType {
    RouterOsRouter,
    RouterOsSwitch,
    TpLinkSwitch,
    SwitchOsSwitch,
}

impl DeviceType {
    /// In the order of the numeric values the API accepts (the .NET enum's).
    pub const ALL: [DeviceType; 4] = [Self::RouterOsRouter, Self::RouterOsSwitch, Self::TpLinkSwitch, Self::SwitchOsSwitch];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::RouterOsRouter => "RouterOsRouter",
            Self::RouterOsSwitch => "RouterOsSwitch",
            Self::TpLinkSwitch => "TpLinkSwitch",
            Self::SwitchOsSwitch => "SwitchOsSwitch",
        }
    }

    /// The name (any case) or the numeric value, like .NET's `Enum.TryParse(ignoreCase)`.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if let Ok(n) = s.parse::<usize>() {
            return Self::ALL.get(n).copied();
        }
        Self::ALL.into_iter().find(|t| t.as_str().eq_ignore_ascii_case(s))
    }

    /// Polled over the RouterOS API (and so has insights, config history and TLS).
    pub fn is_routeros(self) -> bool {
        matches!(self, Self::RouterOsRouter | Self::RouterOsSwitch)
    }

    /// A switch whose clients are learned from the router's ARP table rather than its own.
    pub fn is_switch_without_arp(self) -> bool {
        matches!(self, Self::RouterOsSwitch | Self::SwitchOsSwitch)
    }

    /// "Mikrotik", "TP-Link", ...
    pub fn source_label(self) -> &'static str {
        if self == Self::TpLinkSwitch { "TP-Link" } else { "Mikrotik" }
    }

    /// Lists show routers first, then switches.
    pub fn sort_rank(self) -> i32 {
        match self {
            Self::RouterOsRouter => 0,
            Self::RouterOsSwitch => 1,
            Self::SwitchOsSwitch => 2,
            Self::TpLinkSwitch => 3,
        }
    }
}

impl std::fmt::Display for DeviceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl sqlx::Type<sqlx::Postgres> for DeviceType {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <String as sqlx::Type<sqlx::Postgres>>::type_info()
    }
    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <String as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for DeviceType {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let s = <&str as sqlx::Decode<sqlx::Postgres>>::decode(value)?;
        Self::parse(s).ok_or_else(|| format!("unknown device type {s:?}").into())
    }
}

pub fn map_unifi_state(state: &str) -> String {
    match state.to_uppercase().as_str() {
        "ONLINE" => "Online".into(),
        "OFFLINE" => "Offline".into(),
        "UPDATING" => "Updating".into(),
        "PENDING_ADOPTION" | "ADOPTING" => "Pending".into(),
        _ => state.to_string(),
    }
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct MonitoredHost {
    pub id: Uuid,
    pub label: String,
    pub host: String,
    pub enabled: bool,
    pub sort_order: i32,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct ArpEntry {
    pub id: i64,
    pub device_id: Uuid,
    pub ip_address: String,
    pub mac_address: String,
    pub ipv6_address: Option<String>,
    pub link_local_ipv6: Option<String>,
    pub interface: Option<String>,
    pub hostname: Option<String>,
    pub is_complete: bool,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct WanInfo {
    pub id: Uuid,
    pub device_id: Uuid,
    pub ip_address: Option<String>,
    pub ipv6_address: Option<String>,
    pub gateway: Option<String>,
    pub ipv6_gateway: Option<String>,
    pub dns1: Option<String>,
    pub dns2: Option<String>,
    pub dns3: Option<String>,
    pub dns4: Option<String>,
    pub isp_name: Option<String>,
    pub interface: Option<String>,
    pub public_ipv4: Option<String>,
    pub public_ipv6: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub updated_at: Ts,
}

#[derive(Debug, Clone, FromRow, Default)]
#[sqlx(rename_all = "PascalCase")]
pub struct Client {
    pub id: i64,
    pub mac_address: String,
    pub ip_address: Option<String>,
    pub ipv6_address: Option<String>,
    pub link_local_ipv6: Option<String>,
    pub hostname: Option<String>,
    pub display_name: Option<String>,
    pub icon: String,
    pub mac_vendor: Option<String>,
    pub dhcp_vendor_class: Option<String>,
    pub source: String,
    pub interface: Option<String>,
    pub is_wired: Option<bool>,
    pub wifi_technology: Option<String>,
    pub wifi_channel: Option<i32>,
    pub link_speed_mbps: Option<i32>,
    pub rssi: Option<i32>,
    pub signal: Option<i32>,
    pub is_connected: bool,
    pub tx_rate: i64,
    pub rx_rate: i64,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
    pub prev_tx_bytes: i64,
    pub prev_rx_bytes: i64,
    pub uptime_seconds: Option<i64>,
    pub uplink_device_mac: Option<String>,
    pub first_seen_at: Ts,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow, Default)]
#[sqlx(rename_all = "PascalCase")]
pub struct ClientSession {
    pub id: i64,
    pub client_id: i64,
    pub connected_at: Ts,
    pub disconnected_at: Option<Ts>,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
    pub ip_address: Option<String>,
    pub interface: Option<String>,
    pub signal: Option<i32>,
    pub wifi_channel: Option<i32>,
    pub hostname: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct UnifiConfig {
    pub id: Uuid,
    pub api_host: String,
    pub encrypted_api_key: String,
    pub site_name: Option<String>,
    pub enabled: bool,
    pub trust_self_signed_cert: bool,
    /// SHA-256 of the pinned certificate when `trust_self_signed_cert` is on; `None` until the first connection.
    pub tls_fingerprint: Option<String>,
    pub polling_interval_seconds: i32,
    pub connection_status: String,
    pub created_at: Ts,
    pub last_polled_at: Option<Ts>,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct UnifiDevice {
    pub id: i64,
    pub unifi_config_id: Uuid,
    pub unifi_device_id: Option<String>,
    pub name: Option<String>,
    pub mac: String,
    pub model: Option<String>,
    pub firmware_version: Option<String>,
    pub status: String,
    pub ip: Option<String>,
    pub uptime_seconds: Option<i64>,
    pub device_type: Option<String>,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct UnifiClient {
    pub id: i64,
    pub unifi_config_id: Uuid,
    pub hostname: Option<String>,
    pub ip: Option<String>,
    pub mac: String,
    pub rssi: Option<i32>,
    pub signal: Option<i32>,
    pub uptime_seconds: Option<i64>,
    pub tx_bytes: Option<i64>,
    pub rx_bytes: Option<i64>,
    pub is_wired: bool,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct UnifiNetwork {
    pub id: i64,
    pub unifi_config_id: Uuid,
    pub name: String,
    pub subnet: Option<String>,
    pub vlan_id: Option<i32>,
    pub purpose: Option<String>,
    pub dhcp_enabled: bool,
    pub dhcp_range: Option<String>,
    pub last_updated_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct UnifiWifiBroadcast {
    pub id: i64,
    pub unifi_config_id: Uuid,
    pub broadcast_id: String,
    pub name: String,
    pub enabled: bool,
    pub hide_name: bool,
    pub security_type: Option<String>,
    pub wifi_type: Option<String>,
    pub broadcasting_frequencies: Option<String>,
    pub client_isolation_enabled: bool,
    pub broadcasting_device_filter_type: Option<String>,
    pub last_updated_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct AlertRule {
    pub id: Uuid,
    pub name: String,
    pub event_type: String,
    pub channel: String,
    pub threshold: Option<f64>,
    pub cooldown_minutes: i32,
    pub enabled: bool,
    pub created_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct AlertNotification {
    pub id: i64,
    pub alert_rule_id: Option<Uuid>,
    pub event_type: String,
    pub channel: String,
    pub message: String,
    pub delivered: bool,
    pub error: Option<String>,
    pub created_at: Ts,
}

pub const ALERT_EVENT_TYPES: &[&str] = &[
    "DeviceOffline",
    "DeviceOnline",
    "HighCpu",
    "HighMemory",
    "HighLatency",
    "LatencyTimeout",
    "NewClient",
    "FirmwareAvailable",
    "WatchdogDnsChanged",
    "WatchdogLatencyChanged",
    "WatchdogUnreachable",
    "WatchdogRecovered",
    "IdsIncident",
    "HardwareHealth",
    "PoeFault",
    "OpticsOutOfRange",
    "VpnPeerDown",
    "RoutingPeerDown",
    "TlsCertificateChanged",
    "InternetDown",
];
pub const ALERT_CHANNELS: &[&str] = &["Email", "Webhook", "Telegram"];

/// Enum.TryParse(value, ignoreCase: true) over a list of names (numeric values allowed).
pub fn parse_enum(names: &'static [&'static str], s: &str) -> Option<&'static str> {
    let t = s.trim();
    if let Ok(n) = t.parse::<usize>() {
        return names.get(n).copied();
    }
    names.iter().copied().find(|n| n.eq_ignore_ascii_case(t))
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct WatchdogTarget {
    pub id: Uuid,
    pub label: String,
    pub hostname: String,
    pub check_type: String,
    pub dns_server: Option<String>,
    pub check_interval_seconds: i32,
    pub enabled: bool,
    pub sort_order: i32,
    pub latency_window_minutes: i32,
    pub latency_change_percent: f64,
    pub last_value: Option<String>,
    pub last_latency_ms: Option<f64>,
    pub last_success: bool,
    pub last_error: Option<String>,
    pub last_checked_at: Option<Ts>,
    pub last_changed_at: Option<Ts>,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct WatchdogCheck {
    pub id: i64,
    pub watchdog_target_id: Uuid,
    pub timestamp: Ts,
    pub success: bool,
    pub latency_ms: Option<f64>,
    pub value: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct WatchdogEvent {
    pub id: i64,
    pub watchdog_target_id: Uuid,
    pub timestamp: Ts,
    pub check_type: String,
    pub kind: String,
    pub previous_value: Option<String>,
    pub current_value: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct AuditLogEntry {
    pub id: i64,
    pub username: Option<String>,
    pub action: String,
    pub entity_type: String,
    pub entity_id: Option<String>,
    pub details: Option<String>,
    pub ip_address: Option<String>,
    pub timestamp: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct FirmwareRelease {
    pub id: i64,
    pub channel: String,
    pub version: String,
    pub release_date: Option<Ts>,
    pub changelog_url: Option<String>,
    pub checked_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct TopologyLink {
    pub id: i64,
    pub device_id: Uuid,
    pub local_interface: String,
    pub remote_identity: Option<String>,
    pub remote_ip: Option<String>,
    pub remote_interface: Option<String>,
    pub remote_platform: Option<String>,
    pub remote_device_id: Option<Uuid>,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct BridgeHostEntry {
    pub id: i64,
    pub device_id: Uuid,
    pub mac_address: String,
    pub interface: String,
    pub vlan_id: Option<i32>,
    pub last_seen_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct DeviceVlan {
    pub id: i64,
    pub device_id: Uuid,
    pub vlan_id: i32,
    pub name: Option<String>,
    pub tagged_ports: String,
    pub untagged_ports: String,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct CloudflareConfig {
    pub id: Uuid,
    pub account_id: String,
    pub encrypted_api_token: String,
    pub enabled: bool,
    pub created_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct DomainCategoryCache {
    pub id: i64,
    pub domain: String,
    pub categories_json: String,
    pub risk_types_json: String,
    pub application: Option<String>,
    pub popularity_rank: Option<i32>,
    pub risk_score: Option<f64>,
    pub fetched_at: Ts,
    pub expires_at: Ts,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct NetworkReport {
    pub id: Uuid,
    pub device_id: Option<Uuid>,
    pub period_start: Ts,
    pub period_end: Ts,
    pub generated_at: Ts,
    pub data_json: String,
    pub emailed: bool,
    pub is_manual: bool,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct IdsIncident {
    pub id: i64,
    pub key: String,
    pub rule_id: String,
    pub severity: i32,
    pub title: String,
    pub detail: String,
    pub device_id: Option<Uuid>,
    pub client_key: Option<String>,
    pub client_ip: Option<String>,
    pub client_mac: Option<String>,
    pub peer_ip: Option<String>,
    pub peer_domain: Option<String>,
    pub port: Option<i32>,
    pub source_port: Option<i32>,
    pub protocol: Option<String>,
    pub inbound: Option<bool>,
    pub first_seen_at: Ts,
    pub last_seen_at: Ts,
    pub resolved_at: Option<Ts>,
    pub hit_count: i32,
    pub peak_metric: Option<f64>,
    pub evidence_json: Option<String>,
    pub acknowledged_at: Option<Ts>,
    pub acknowledged_by: Option<String>,
}

#[derive(Debug, Clone, FromRow)]
#[sqlx(rename_all = "PascalCase")]
pub struct IdsSuppression {
    pub id: Uuid,
    pub name: Option<String>,
    pub enabled: bool,
    pub rule_ids: Vec<String>,
    pub clients: Vec<String>,
    pub peer: Option<String>,
    pub ports: Option<String>,
    pub source_ports: Option<String>,
    pub protocol: Option<String>,
    pub direction: Option<String>,
    pub max_severity: Option<i32>,
    pub reason: Option<String>,
    pub created_by: Option<String>,
    pub created_at: Ts,
    pub expires_at: Option<Ts>,
}

#[cfg(test)]
mod tests {
    use super::DeviceType;

    #[test]
    fn device_type_parses_names_and_numbers() {
        assert_eq!(DeviceType::parse(" routerosswitch "), Some(DeviceType::RouterOsSwitch));
        assert_eq!(DeviceType::parse("2"), Some(DeviceType::TpLinkSwitch));
        assert_eq!(DeviceType::parse("3"), Some(DeviceType::SwitchOsSwitch));
        assert_eq!(DeviceType::parse("4"), None);
        assert_eq!(DeviceType::parse("SwitchOsLite"), None);
        for t in DeviceType::ALL {
            assert_eq!(DeviceType::parse(t.as_str()), Some(t));
        }
    }
}
