//! DTOs shared by several controllers.

use serde::Serialize;
use uuid::Uuid;

use crate::models::{Device, Ts, WanInfo};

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
}

impl From<&Device> for DeviceDto {
    fn from(d: &Device) -> Self {
        DeviceDto {
            id: d.id,
            name: d.name.clone(),
            host: d.host.clone(),
            port: d.port,
            username: d.username.clone(),
            device_type: d.device_type.clone(),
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
            source: d.source_label().into(),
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
        }
    }
}

pub fn device_type_order(dt: &str) -> i32 {
    match dt {
        "RouterOsRouter" => 0,
        "RouterOsSwitch" => 1,
        "SwitchOsSwitch" => 2,
        _ => 3,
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
}
