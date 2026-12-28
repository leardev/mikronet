//! Live snapshot DTOs published by the polling service.

use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ActiveGeoCountryDto {
    pub country_code: String,
    pub country_name: Option<String>,
    pub connection_count: i64,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ActiveConnectionDto {
    pub id: String,
    pub device_id: Uuid,
    pub device_name: String,
    pub protocol: String,
    pub client_ip: String,
    pub client_mac: Option<String>,
    pub client_name: Option<String>,
    pub client_icon: Option<String>,
    pub client_id: Option<i64>,
    pub peer_ip: String,
    pub port: Option<i32>,
    pub source_port: Option<i32>,
    pub domain: Option<String>,
    /// The address record's name when `domain` reached it through CNAME records (often a CDN).
    pub cname_target: Option<String>,
    pub application: String,
    pub as_name: Option<String>,
    pub as_domain: Option<String>,
    pub country_code: Option<String>,
    pub country_name: Option<String>,
    pub tx_bytes: i64,
    pub rx_bytes: i64,
    pub total_bytes: i64,
    pub tx_rate: i64,
    pub rx_rate: i64,
    pub connection_count: i32,
    pub tcp_state: Option<String>,
    pub is_router_originated: bool,
    pub is_active: bool,
    pub idle_seconds: Option<f64>,
    pub is_open: bool,
    pub closed_seconds: Option<f64>,
    pub timeout_seconds: Option<f64>,
    pub is_inbound: bool,
}
