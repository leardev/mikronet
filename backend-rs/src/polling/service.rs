//! DevicePollingService: polls every device, UniFi and latency targets every 5 s, keeps the live
//! connection/geo snapshots, writes traffic history and maintains the unified Client table.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, LazyLock};
use std::time::{Duration as StdDuration, Instant};

use arc_swap::ArcSwap;
use chrono::{DateTime, Duration, Timelike, Utc};
use dashmap::DashMap;
use regex::Regex;
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use super::dns_names::{CnameAliases, DnsName};
use super::dns_schedule::DnsCacheSchedule;
use super::dto::{ActiveConnectionDto, ActiveGeoCountryDto};
use super::routeros::{RouterOsPoller, can_poll as routeros_can_poll};
use super::routeros_client::{RouterOsClient, Row, read_age};
use super::routeros_tls::{CertificateChanged, TlsFailure, TlsHandshakeFailed, VERIFY_PINNED};
use super::tplink::TpLinkPoller;
use super::types::*;
use crate::models::{ArpEntry, Client, ClientSession, DEVICE_COLUMNS, Device, MonitoredHost, Ts};
use crate::services::classifier;
use crate::services::modules::ModuleState;
use crate::services::net::{PTR_LOOKUP_GATE, is_link_local_ip, resolve_cached};
use crate::services::session_tracker::{self, Change, Transition};
use crate::state::AppCtx;

const POLL_INTERVAL: StdDuration = StdDuration::from_secs(5);
const DEVICE_POLL_TIMEOUT: StdDuration = StdDuration::from_secs(120);
const MAX_PTR_LOOKUPS_PER_POLL: usize = 250;
const PTR_LOOKUP_TIMEOUT: StdDuration = StdDuration::from_secs(10);
const PING_MISSES_FOR_OFFLINE: i32 = 3;
const MAX_LIVE_CONNECTIONS: usize = 2000;
const MAX_FLAGGED_BEYOND_CAP: usize = 500;
const SYNTHETIC_MAC_PREFIX: &str = "02:00:";
const CONNECTION_PROPLIST: &str = "=.proplist=protocol,src-address,dst-address,src-port,dst-port,reply-src-address,orig-bytes,repl-bytes,orig-fasttrack-bytes,repl-fasttrack-bytes,tcp-state,timeout";
const DNS_PROPLIST: &str = "=.proplist=name,type,data,address,cname";

/// Why a device poll failed, stored in `Devices.LastErrorKind` for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceErrorKind {
    Timeout,
    Unreachable,
    AuthFailed,
    PermissionDenied,
    TlsCertificateChanged,
    Tls(TlsFailure),
    Other,
}

impl DeviceErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DeviceErrorKind::Timeout => "Timeout",
            DeviceErrorKind::Unreachable => "Unreachable",
            DeviceErrorKind::AuthFailed => "AuthFailed",
            DeviceErrorKind::PermissionDenied => "PermissionDenied",
            DeviceErrorKind::TlsCertificateChanged => "TlsCertificateChanged",
            DeviceErrorKind::Tls(f) => f.kind(),
            DeviceErrorKind::Other => "Other",
        }
    }

    /// Offline (the device may simply be down) or Error (it answers, but something needs fixing).
    pub fn status(self) -> &'static str {
        match self {
            DeviceErrorKind::Timeout | DeviceErrorKind::Unreachable => "Offline",
            _ => "Error",
        }
    }

    pub fn classify(e: &anyhow::Error) -> DeviceErrorKind {
        if e.downcast_ref::<CertificateChanged>().is_some() {
            return DeviceErrorKind::TlsCertificateChanged;
        }
        if let Some(h) = e.downcast_ref::<TlsHandshakeFailed>() {
            return DeviceErrorKind::Tls(h.failure);
        }
        let msg = e.to_string();
        if msg.contains("timed out") {
            DeviceErrorKind::Timeout
        } else if msg.starts_with("Login failed") {
            DeviceErrorKind::AuthFailed
        } else if msg.contains("not enough permissions") {
            DeviceErrorKind::PermissionDenied
        } else if e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some())
            || msg.contains("Connection refused")
            || msg.contains("Connection closed")
            || msg.contains("No route to host")
        {
            DeviceErrorKind::Unreachable
        } else {
            DeviceErrorKind::Other
        }
    }
}

static ASN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^AS?(\d+)\s*/\s*(.+)$").unwrap());

fn ptr_retry_after() -> Duration {
    Duration::minutes(30)
}
fn closed_connection_retention() -> Duration {
    Duration::minutes(5)
}
fn connection_snapshot_max_age() -> Duration {
    Duration::seconds(30)
}
fn address_list_poll_interval() -> Duration {
    Duration::seconds(60)
}
fn synthetic_client_lifetime() -> Duration {
    Duration::hours(24)
}

#[derive(Default)]
struct WanCache {
    last_lookup: Option<Instant>,
    asn: Option<String>,
    public_ipv4: Option<String>,
    public_ipv6: Option<String>,
    ipv6_unreachable: bool,
}

type Subnets = Vec<(Vec<u8>, u32)>;

#[derive(Default)]
pub struct PollingService {
    pub routeros: RouterOsPoller,
    tplink: TpLinkPoller,
    running: DashMap<Uuid, Instant>,
    last_poll_time: DashMap<Uuid, Instant>,
    last_poll_start: DashMap<Uuid, Instant>,
    prev_connection_bytes: DashMap<Uuid, HashMap<String, i64>>,
    pub dns_reverse_map: DashMap<String, DnsName>,
    cname_aliases: CnameAliases,
    ptr_attempted: DashMap<String, Ts>,
    last_ping_time: DashMap<String, Ts>,
    ping_misses: DashMap<String, i32>,
    active_geo: ArcSwap<Vec<ActiveGeoCountryDto>>,
    active_connections: DashMap<Uuid, (Ts, Arc<Vec<ActiveConnectionDto>>)>,
    conn_last_active: DashMap<Uuid, HashMap<String, Ts>>,
    closed_connections: DashMap<Uuid, HashMap<String, (Ts, ActiveConnectionDto)>>,
    last_address_list_poll: DashMap<Uuid, Ts>,
    dns_schedule: DnsCacheSchedule,
    unifi_connected_macs: ArcSwap<HashSet<String>>,
    wan_cache: tokio::sync::Mutex<WanCache>,
}

/// Per-client byte deltas for one poll, keyed by lower-cased IP.
type ClientBytes = HashMap<String, (i64, i64)>;

impl PollingService {
    pub fn active_geo_countries(&self) -> Arc<Vec<ActiveGeoCountryDto>> {
        self.active_geo.load_full()
    }

    /// Replaces a device's live connection snapshot (demo mode feeds this instead of a router).
    pub fn publish_connections(&self, device: Uuid, rows: Vec<ActiveConnectionDto>) {
        self.active_connections.insert(device, (Utc::now(), Arc::new(rows)));
    }

    pub fn active_connections(&self) -> Vec<ActiveConnectionDto> {
        let cutoff = Utc::now() - connection_snapshot_max_age();
        let mut all: Vec<ActiveConnectionDto> = self
            .active_connections
            .iter()
            .filter(|e| e.value().0 >= cutoff)
            .flat_map(|e| e.value().1.iter().cloned().collect::<Vec<_>>())
            .collect();
        all.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
        all
    }

    pub fn dns_name(&self, ip: &str) -> Option<DnsName> {
        self.dns_reverse_map.get(&ip.to_lowercase()).map(|d| d.clone())
    }

    pub fn invalidate_cache(&self, device: Option<Uuid>) {
        self.routeros.invalidate_cache(device);
    }

    pub fn read_insights_next_poll(&self, device: Uuid) {
        self.routeros.read_insights_next_poll(device);
    }

    /// Drops a device's open connection so the next poll reconnects with its current settings.
    pub fn disconnect(&self, device: Uuid) {
        self.routeros.dispose_connection(device);
        self.tplink.dispose_connection(device);
    }

    fn dispose_connection(&self, device: &Device) {
        self.routeros.dispose_connection(device.id);
        self.tplink.dispose_connection(device.id);
    }

    pub async fn run(ctx: AppCtx) {
        tokio::time::sleep(StdDuration::from_secs(5)).await;
        let mv = ctx.mac_vendor.clone();
        tokio::spawn(async move { mv.try_load_full_database().await });
        Self::close_sessions_left_open(&ctx).await;
        loop {
            if let Err(e) = Self::poll_all(&ctx).await {
                tracing::error!("Error during device polling cycle: {e:#}");
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    async fn close_sessions_left_open(ctx: &AppCtx) {
        let r: anyhow::Result<u64> = async {
            Ok(sqlx::query(
                r#"UPDATE "ClientSessions" s SET "DisconnectedAt" = GREATEST(c."LastSeenAt", s."ConnectedAt")
                   FROM "Clients" c WHERE c."Id" = s."ClientId" AND s."DisconnectedAt" IS NULL
                     AND c."LastSeenAt" < now() - interval '2 minutes'"#,
            )
            .execute(&ctx.db)
            .await?
            .rows_affected())
        }
        .await;
        match r {
            Ok(n) if n > 0 => tracing::info!("Closed {n} client sessions left open while the service was down"),
            Err(e) => tracing::warn!("Could not close client sessions left open by the previous run: {e}"),
            _ => {}
        }
    }

    async fn poll_all(ctx: &AppCtx) -> anyhow::Result<()> {
        let me = &ctx.ext.polling;
        let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices""#))).fetch_all(&ctx.db).await?;
        ctx.modules.get().await;
        me.prune_removed(ctx, &devices.iter().map(|d| d.id).collect());

        Self::poll_unifi(ctx).await;

        let mut handles = vec![];
        for d in devices {
            // Demo mode (E2E): devices keep their seeded state, there is no router behind them
            if ctx.config.seed_demo_data {
                continue;
            }
            if let Some(started) = me.running.get(&d.id).map(|s| *s) {
                if started.elapsed().as_secs() > 60 {
                    tracing::warn!("Device {}: poll task stuck for {:.0}s — will be cancelled at 120s", d.name, started.elapsed().as_secs_f64());
                }
                continue;
            }
            let interval = if d.polling_interval_seconds > 0 { d.polling_interval_seconds } else { 5 };
            if me.last_poll_start.get(&d.id).is_some_and(|s| s.elapsed().as_secs_f64() < interval as f64) {
                continue;
            }
            me.last_poll_start.insert(d.id, Instant::now());
            me.running.insert(d.id, Instant::now());
            let c = ctx.clone();
            handles.push(tokio::spawn(async move {
                let id = d.id;
                let name = d.name.clone();
                match tokio::time::timeout(DEVICE_POLL_TIMEOUT, Self::poll_device_own_scope(&c, id)).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!("Device {name}: poll task failed unexpectedly: {e:#}"),
                    Err(_) => {
                        c.ext.polling.routeros.dispose_connection(id);
                        tracing::warn!("Device {name}: poll timed out after 120s — connection disposed");
                    }
                }
                c.ext.polling.running.remove(&id);
            }));
        }
        let c = ctx.clone();
        handles.push(tokio::spawn(async move {
            if let Err(e) = Self::poll_latency(&c).await {
                tracing::debug!("Latency poll failed: {e}");
            }
        }));
        for h in handles {
            let _ = h.await;
        }
        Ok(())
    }

    fn prune_removed(&self, ctx: &AppCtx, known: &HashSet<Uuid>) {
        self.active_connections.retain(|k, _| known.contains(k));
        self.closed_connections.retain(|k, _| known.contains(k));
        self.conn_last_active.retain(|k, _| known.contains(k));
        self.prev_connection_bytes.retain(|k, _| known.contains(k));
        self.last_poll_time.retain(|k, _| known.contains(k));
        self.last_poll_start.retain(|k, _| known.contains(k));
        self.dns_schedule.retain_devices(known);
        let gone: Vec<Uuid> = self.last_address_list_poll.iter().map(|e| *e.key()).filter(|k| !known.contains(k)).collect();
        for id in gone {
            self.last_address_list_poll.remove(&id);
            ctx.ext.ids.forget_device(id);
        }
    }

    async fn poll_device_own_scope(ctx: &AppCtx, id: Uuid) -> anyhow::Result<()> {
        let Some(mut device) = crate::api::devices::load_device(ctx, id).await? else { return Ok(()) };
        let transitions = Self::poll_device(ctx, &mut device).await?;
        if !transitions.is_empty() {
            ctx.clients.invalidate();
        }
        for (change, mac, host, ip) in transitions {
            if change == Change::Disconnected {
                ctx.hub.client_disconnected(&mac, host.as_deref());
            } else {
                ctx.hub.client_connected(&mac, host.as_deref(), ip.as_deref());
            }
        }
        Ok(())
    }

    async fn save_device(ctx: &AppCtx, d: &Device) -> anyhow::Result<()> {
        sqlx::query(
            r#"UPDATE "Devices" SET "Status"=$2,"CpuUsage"=$3,"MemoryUsed"=$4,"MemoryTotal"=$5,"UptimeSeconds"=$6,"Model"=$7,
               "FirmwareVersion"=$8,"SerialNumber"=$9,"MacAddress"=$10,"LastSeenAt"=$11,"LastError"=$12,"LastErrorKind"=$13,
               "TlsPresentedFingerprint"=$14,"TlsPresentedCertificate"=$15,"TlsPresentedAt"=$16 WHERE "Id"=$1"#,
        )
        .bind(d.id)
        .bind(&d.status)
        .bind(d.cpu_usage)
        .bind(d.memory_used)
        .bind(d.memory_total)
        .bind(d.uptime_seconds)
        .bind(d.model.as_deref().map(|s| truncate(s, 100)))
        .bind(d.firmware_version.as_deref().map(|s| truncate(s, 50)))
        .bind(d.serial_number.as_deref().map(|s| truncate(s, 50)))
        .bind(d.mac_address.as_deref().map(|s| truncate(s, 17)))
        .bind(d.last_seen_at)
        .bind(&d.last_error)
        .bind(&d.last_error_kind)
        .bind(&d.tls_presented_fingerprint)
        .bind(&d.tls_presented_certificate)
        .bind(d.tls_presented_at)
        .execute(&ctx.db)
        .await?;
        Ok(())
    }

    /// Returns (change, mac, hostname, ip) for every client transition.
    async fn poll_device(ctx: &AppCtx, device: &mut Device) -> anyhow::Result<Vec<(Change, String, Option<String>, Option<String>)>> {
        let me = &ctx.ext.polling;
        let kind = device.device_type.clone();
        if !(routeros_can_poll(&kind) || kind == "TpLinkSwitch" || kind == "SwitchOsSwitch") {
            tracing::warn!("No poller registered for device {} (type {})", device.name, kind);
            device.status = "Error".into();
            Self::save_device(ctx, device).await?;
            return Ok(vec![]);
        }
        let prev_status = device.status.clone();
        let res = Self::poll_device_inner(ctx, device).await;
        match res {
            Ok(t) => Ok(t),
            Err(e) => {
                me.dispose_connection(device);
                let msg = e.to_string();
                let kind = DeviceErrorKind::classify(&e);
                let status = kind.status();
                let text = match kind {
                    DeviceErrorKind::Timeout => format!("Device '{}' timed out", device.name),
                    DeviceErrorKind::Unreachable => format!("Device '{}' is offline (socket error)", device.name),
                    _ => format!("Device '{}' error: {msg}", device.name),
                };
                device.status = status.into();
                device.last_error = Some(truncate(&msg, 500));
                device.last_error_kind = Some(kind.as_str().into());
                if let Some(cc) = e.downcast_ref::<CertificateChanged>() {
                    // Once per new presented certificate
                    if device.tls_presented_fingerprint.as_deref() != Some(cc.presented.as_str()) {
                        tracing::warn!("Device {} presented an untrusted TLS certificate {}", device.name, cc.presented);
                        device.tls_presented_at = Some(Utc::now());
                        device.tls_presented_certificate = Some(cc.certificate.clone());
                        ctx.alerts.enqueue(
                            "TlsCertificateChanged",
                            format!("Device '{}' presented a different TLS certificate; polling is stopped until an administrator reviews it", device.name),
                            Some(device.id.to_string()),
                            None,
                            Some(format!("TLS certificate changed: {}", device.name)),
                            Some(2.0),
                        );
                    }
                    device.tls_presented_fingerprint = Some(cc.presented.clone());
                }
                ctx.alerts.enqueue_simple("DeviceOffline", text, Some(device.id.to_string()));
                if prev_status != status {
                    ctx.hub.device_status_changed(device.id, &device.name, status);
                }
                if status == "Error" {
                    tracing::warn!("Error polling device {}: {e:#}", device.name);
                } else {
                    tracing::debug!("Device {} is offline: {e}", device.name);
                }
                Self::save_device(ctx, device).await?;
                Ok(vec![])
            }
        }
    }

    async fn poll_device_inner(ctx: &AppCtx, device: &mut Device) -> anyhow::Result<Vec<(Change, String, Option<String>, Option<String>)>> {
        let me = &ctx.ext.polling;
        let prev_status = device.status.clone();
        let now = Utc::now();
        let elapsed = me.last_poll_time.get(&device.id).map(|t| t.elapsed().as_secs_f64().max(1.0)).unwrap_or(POLL_INTERVAL.as_secs_f64());
        me.last_poll_time.insert(device.id, Instant::now());
        let password = ctx.creds.unprotect(&device.encrypted_password);
        let modules = ctx.modules.current();

        let mut known: Option<CiMap<KnownMacInfo>> = None;
        if device.device_type == "RouterOsSwitch" || device.device_type == "SwitchOsSwitch" {
            let rows: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
                r#"SELECT upper("MacAddress"), "IpAddress", "Ipv6Address", "Hostname" FROM "ArpEntries" WHERE "DeviceId" <> $1 AND "IpAddress" <> ''"#,
            )
            .bind(device.id)
            .fetch_all(&ctx.db)
            .await?;
            let mut m = CiMap::new();
            for (mac, ip, ip6, host) in rows {
                if !m.contains_key(&mac) {
                    m.insert(&mac, KnownMacInfo { ip4: ip, ip6, hostname: host });
                }
            }
            known = Some(m);
        }

        let snapshot = device.clone();
        let pctx = DevicePollContext { device: &snapshot, password: password.clone(), known_mac_ips: known.as_ref(), collect_topology: modules.topology() };
        let result = if routeros_can_poll(&device.device_type) {
            me.routeros.poll(&pctx).await?
        } else if device.device_type == "TpLinkSwitch" {
            me.tplink.poll(&pctx).await?
        } else {
            super::swos::poll(&pctx).await?
        };

        if let Some(v) = result.cpu_usage {
            device.cpu_usage = Some(v);
        }
        if result.memory_used.is_some() {
            device.memory_used = result.memory_used;
        }
        if result.memory_total.is_some() {
            device.memory_total = result.memory_total;
        }
        if result.uptime_seconds.is_some() {
            device.uptime_seconds = result.uptime_seconds;
        }
        if let Some(v) = &result.model {
            device.model = Some(v.clone());
        }
        if let Some(v) = &result.firmware_version {
            device.firmware_version = Some(v.clone());
        }
        if let Some(v) = &result.serial_number {
            device.serial_number = Some(v.clone());
        }
        if let Some(v) = &result.mac_address {
            device.mac_address = Some(v.clone());
        }

        if let Some(w) = &result.wan_info {
            me.persist_wan_info(ctx, device, w).await?;
        }
        if let Some(der) = &result.tls_certificate {
            trust_on_first_use(ctx, device, der, result.tls_version.as_deref()).await?;
        }
        crate::services::insights::persist(ctx, device, result.health.as_ref(), &result.insights).await;

        // ARP entries (load, merge, mark stale, write back)
        let mut arps = sqlx::query_as::<_, ArpEntry>(r#"SELECT * FROM "ArpEntries" WHERE "DeviceId" = $1"#).bind(device.id).fetch_all(&ctx.db).await?;
        let originals: HashMap<i64, ArpEntry> = arps.iter().map(|a| (a.id, a.clone())).collect();
        let secondary = persist_arp_entries(device, &mut arps, &result.arp_entries, now);

        if device.device_type == "RouterOsRouter" && modules.security() {
            ctx.ext.ids.observe_arp(ctx, device.id, &result.arp_entries, now);
        }

        for a in arps.iter_mut() {
            let mac = a.mac_address.to_uppercase();
            let hostname = match result.dhcp_hostnames.get(&mac) {
                Some(h) => Some(h.clone()),
                None if result.dhcp_bound_macs.contains(&mac) => None,
                None => a.hostname.clone(),
            };
            if a.hostname != hostname {
                a.hostname = hostname;
            }
        }
        save_arp_entries(ctx, device.id, &mut arps, &originals).await?;

        let mut ip_to_mac: CiMap<String> = CiMap::new();
        let mut ordered: Vec<&ArpEntry> = arps.iter().collect();
        ordered.sort_by(|a, b| b.is_complete.cmp(&a.is_complete).then(b.last_seen_at.cmp(&a.last_seen_at)));
        for a in ordered {
            if !a.ip_address.is_empty() && !ip_to_mac.contains_key(&a.ip_address) {
                ip_to_mac.insert(&a.ip_address, a.mac_address.to_uppercase());
            }
            if let Some(v6) = &a.ipv6_address {
                for ip in v6.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                    if !ip_to_mac.contains_key(ip) {
                        ip_to_mac.insert(ip, a.mac_address.to_uppercase());
                    }
                }
            }
        }
        for (mac, ips) in secondary.iter() {
            for ip in ips.iter() {
                if !ip_to_mac.contains_key(ip) {
                    ip_to_mac.insert(ip, mac.to_uppercase());
                }
            }
        }
        if let Some(m) = device.mac_address.as_ref().filter(|m| !m.is_empty()) {
            for ip in result.own_ip_addresses.iter() {
                if !ip_to_mac.contains_key(ip) {
                    ip_to_mac.insert(ip, m.to_uppercase());
                }
            }
        }

        let mut per_client: ClientBytes = HashMap::new();
        let mut subnets: Subnets = vec![];
        let mut router_own = (0i64, 0i64);
        let mut ros_client: Option<super::routeros::SharedClient> = None;
        if routeros_can_poll(&device.device_type) {
            let shared = me.routeros.connection(device, &password).await?;
            let dns_enrichment = crate::services::settings::get_bool(&ctx.db, crate::api::settings::DNS_ENRICHMENT_KEY, true).await?;
            let read_dns = dns_enrichment && (modules.needs_flow_details() || modules.clients());
            {
                let mut c = shared.lock().await;
                (per_client, subnets, router_own) =
                    me.poll_connections(ctx, &mut c, device, &result.lan_interfaces, &result.own_ip_addresses, &ip_to_mac, elapsed, &modules, read_dns).await;
                if device.device_type == "RouterOsRouter" && modules.security() {
                    me.poll_address_lists(ctx, &mut c, device).await;
                }
            }
            ros_client = Some(shared);
        }

        let transitions = me
            .sync_clients(ctx, device, &arps, &result, &per_client, &subnets, router_own, &secondary, elapsed, ros_client.as_ref(), modules.clients())
            .await;

        if modules.topology() {
            persist_topology(ctx, device, &result.neighbors).await?;
            persist_layer2(ctx, device, &result.bridge_hosts, &result.vlans).await?;
        }

        device.status = "Online".into();
        device.last_seen_at = Some(Utc::now());
        device.last_error = None;
        device.last_error_kind = None;
        device.tls_presented_fingerprint = None;
        device.tls_presented_certificate = None;
        device.tls_presented_at = None;
        if prev_status != "Online" {
            ctx.alerts.enqueue_simple("DeviceOnline", format!("Device '{}' is now online", device.name), Some(device.id.to_string()));
            ctx.hub.device_status_changed(device.id, &device.name, "Online");
        }
        if device.cpu_usage.is_some_and(|c| c > 90.0) {
            ctx.alerts.enqueue_simple(
                "HighCpu",
                format!("Device '{}' CPU at {:.0}%", device.name, device.cpu_usage.unwrap()),
                Some(device.id.to_string()),
            );
        }
        if let (Some(u), Some(t)) = (device.memory_used, device.memory_total)
            && t > 0
        {
            let pct = 100.0 * u as f64 / t as f64;
            if pct > 90.0 {
                ctx.alerts.enqueue_simple("HighMemory", format!("Device '{}' memory at {pct:.0}%", device.name), Some(device.id.to_string()));
            }
        }
        Self::save_device(ctx, device).await?;
        ctx.hub.metrics_updated();
        Ok(transitions)
    }

    async fn persist_wan_info(&self, ctx: &AppCtx, device: &Device, p: &PolledWanInfo) -> anyhow::Result<()> {
        let (asn, v4, v6) = {
            let mut cache = self.wan_cache.lock().await;
            if cache.last_lookup.is_none_or(|t| t.elapsed() > StdDuration::from_secs(300)) {
                fetch_external_wan_info(&mut cache, p.ip_address.as_deref()).await;
                cache.last_lookup = Some(Instant::now());
            }
            (cache.asn.clone(), cache.public_ipv4.clone(), cache.public_ipv6.clone())
        };
        sqlx::query(
            r#"INSERT INTO "WanInfos" ("Id","DeviceId","IpAddress","Ipv6Address","Gateway","Ipv6Gateway","Dns1","Dns2","Dns3","Dns4",
                 "Interface","UptimeSeconds","IspName","PublicIpv4","PublicIpv6","UpdatedAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)
               ON CONFLICT ("DeviceId") DO UPDATE SET "IpAddress"=EXCLUDED."IpAddress","Ipv6Address"=EXCLUDED."Ipv6Address",
                 "Gateway"=EXCLUDED."Gateway","Ipv6Gateway"=EXCLUDED."Ipv6Gateway","Dns1"=EXCLUDED."Dns1","Dns2"=EXCLUDED."Dns2",
                 "Dns3"=EXCLUDED."Dns3","Dns4"=EXCLUDED."Dns4","Interface"=EXCLUDED."Interface","UptimeSeconds"=EXCLUDED."UptimeSeconds",
                 "IspName"=EXCLUDED."IspName","PublicIpv4"=EXCLUDED."PublicIpv4","PublicIpv6"=EXCLUDED."PublicIpv6","UpdatedAt"=EXCLUDED."UpdatedAt""#,
        )
        .bind(Uuid::new_v4())
        .bind(device.id)
        .bind(&p.ip_address)
        .bind(&p.ipv6_address)
        .bind(&p.gateway)
        .bind(&p.ipv6_gateway)
        .bind(&p.dns1)
        .bind(&p.dns2)
        .bind(&p.dns3)
        .bind(&p.dns4)
        .bind(&p.interface)
        .bind(p.uptime_seconds)
        .bind(asn.as_deref().map(|s| truncate(s, 200)))
        .bind(v4)
        .bind(v6)
        .bind(Utc::now())
        .execute(&ctx.db)
        .await?;
        Ok(())
    }

    async fn poll_dns_cache(&self, c: &mut RouterOsClient) {
        // `cache/all` also lists the CNAME records; older RouterOS versions only have `cache`.
        let mut rows = match c.execute_words("/ip/dns/cache/all/print", &[DNS_PROPLIST]).await {
            Ok(r) => r,
            Err(err) => {
                tracing::debug!("Failed to poll DNS cache/all, falling back to cache (non-critical): {err}");
                c.execute_words("/ip/dns/cache/print", &[DNS_PROPLIST]).await.unwrap_or_else(|err| {
                    tracing::debug!("Failed to poll DNS cache (non-critical): {err}");
                    Vec::new()
                })
            }
        };
        match c.execute_words("/ip/dns/static/print", &[DNS_PROPLIST]).await {
            Ok(r) => rows.extend(r),
            Err(err) => tracing::debug!("Failed to poll DNS static (non-critical): {err}"),
        }
        for (ip, name) in self.cname_aliases.resolve_dump(&rows, Instant::now()) {
            self.dns_reverse_map.insert(ip, name);
        }
    }

    async fn poll_address_lists(&self, ctx: &AppCtx, c: &mut RouterOsClient, device: &Device) {
        let now = Utc::now();
        if self.last_address_list_poll.get(&device.id).is_some_and(|l| now - *l < address_list_poll_interval()) {
            return;
        }
        self.last_address_list_poll.insert(device.id, now);
        let words = ["?dynamic=true", "=.proplist=list,address,dynamic,timeout,comment"];
        let mut rows = match c.execute_words("/ip/firewall/address-list/print", &words).await {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!("Device {}: address-list poll failed: {e}", device.name);
                return;
            }
        };
        if let Ok(r6) = c.execute_words("/ipv6/firewall/address-list/print", &words).await {
            rows.extend(r6);
        }
        ctx.ext.ids.observe_address_lists(ctx, device.id, &rows, now);
        let mut tables: HashMap<String, Vec<Row>> = HashMap::new();
        for path in crate::ids::router_state::PATHS {
            if let Ok(t) = c.execute(path, &[]).await {
                tables.insert(path.to_string(), t);
            }
        }
        ctx.ext.ids.observe_router_config(device.id, &device.name, &tables, now);
    }

    #[allow(clippy::too_many_arguments)]
    async fn poll_connections(
        &self,
        ctx: &AppCtx,
        c: &mut RouterOsClient,
        device: &Device,
        lan: &CiSet,
        own: &CiSet,
        ip_to_mac: &CiMap<String>,
        elapsed: f64,
        modules: &ModuleState,
        read_dns: bool,
    ) -> (ClientBytes, Subnets, (i64, i64)) {
        let mut per_client: ClientBytes = HashMap::new();
        let mut router = (0i64, 0i64);
        if !modules.connections() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
        }
        if !modules.map() {
            self.active_geo.store(Arc::new(vec![]));
        }
        if device.device_type == "RouterOsSwitch" || !modules.needs_connection_table() {
            self.active_connections.remove(&device.id);
            self.closed_connections.remove(&device.id);
            self.conn_last_active.remove(&device.id);
            self.prev_connection_bytes.remove(&device.id);
            if read_dns && self.dns_schedule.should_dump(device.id, Utc::now(), std::iter::empty(), |_| true) {
                self.poll_dns_cache(c).await;
            }
            let subnets = fetch_local_subnets(c, lan).await;
            return (per_client, subnets, router);
        }
        let flow_details = modules.needs_flow_details();
        let write_traffic = modules.writes_traffic_entries();

        let r: anyhow::Result<Subnets> = async {
            let mut all = c.execute_words("/ip/firewall/connection/print", &[CONNECTION_PROPLIST]).await?;
            if let Ok(c6) = c.execute_words("/ipv6/firewall/connection/print", &[CONNECTION_PROPLIST]).await {
                all.extend(c6);
            }
            if read_dns {
                let dsts = connection_destination_ips(&all);
                if self.dns_schedule.should_dump(device.id, Utc::now(), dsts.iter().map(String::as_str), |ip| {
                    self.dns_reverse_map.contains_key(&ip.to_lowercase())
                }) {
                    self.poll_dns_cache(c).await;
                }
            }
            let subnets = fetch_local_subnets(c, lan).await;
            let now = Utc::now();
            let bucket = now.with_minute(0).and_then(|t| t.with_second(0)).and_then(|t| t.with_nanosecond(0)).unwrap_or(now);

            #[derive(Clone)]
            struct Agg {
                protocol: String,
                port: i32,
                src_port: i32,
                dst_ip: Option<String>,
                dst_domain: Option<String>,
                dst_asn: Option<String>,
                tx: i64,
                rx: i64,
                router_own: bool,
            }
            #[derive(Clone)]
            struct Live {
                mac: Option<String>,
                domain: Option<String>,
                cname_target: Option<String>,
                app: String,
                as_name: Option<String>,
                as_domain: Option<String>,
                country_code: Option<String>,
                country_name: Option<String>,
                tx: i64,
                rx: i64,
                dtx: i64,
                drx: i64,
                count: i32,
                tcp_state: Option<String>,
                router_own: bool,
                src_port: Option<i32>,
                has_new: bool,
                timeout: Option<f64>,
                inbound: bool,
            }
            let mut traffic: Vec<((String, Option<String>, Option<String>), Agg)> = vec![];
            let mut traffic_idx: HashMap<(String, Option<String>, Option<String>), usize> = HashMap::new();
            let mut geo_agg: Vec<(String, (Option<String>, i64, i64, i64))> = vec![];
            let mut live: Vec<((String, String, i32, String), Live)> = vec![];
            let mut live_idx: HashMap<(String, String, i32, String), usize> = HashMap::new();
            let mut active_keys: HashSet<String> = HashSet::with_capacity(all.len());
            let mut prev = self.prev_connection_bytes.entry(device.id).or_default();

            for conn in &all {
                let (Some(src_raw), Some(dst_raw)) = (conn.get("src-address"), conn.get("dst-address")) else { continue };
                let proto = conn.get("protocol").cloned().unwrap_or_else(|| "tcp".into());
                let Some(src_ip) = parse_address(src_raw).0 else { continue };
                if is_link_local_ip(&src_ip) {
                    continue;
                }
                let src_local = is_in_local_subnet(&src_ip, &subnets);
                let src_router = own.contains(&src_ip);
                let mut dstnat_local: Option<String> = None;
                if !src_local && !src_router
                    && let Some(r) = conn.get("reply-src-address")
                    && let Some(rip) = parse_address(r).0
                    && is_in_local_subnet(&rip, &subnets)
                {
                    dstnat_local = Some(rip);
                }
                if !src_local && !src_router && dstnat_local.is_none() {
                    continue;
                }
                let is_dstnat = dstnat_local.is_some();
                let p = |k: &str| conn.get(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                let (ob, rb, oft, rft) = (p("orig-bytes"), p("repl-bytes"), p("orig-fasttrack-bytes"), p("repl-fasttrack-bytes"));
                let mut total_tx = if oft <= ob { ob } else { ob + oft };
                let mut total_rx = if rft <= rb { rb } else { rb + rft };
                if is_dstnat {
                    std::mem::swap(&mut total_tx, &mut total_rx);
                }
                let dst_port_str = conn.get("dst-port");
                let src_port_str = conn.get("src-port");
                let mut dst_port = dst_port_str.and_then(|v| v.parse::<i32>().ok());
                let mut dst_ip = Some(dst_raw.clone());
                if dst_port.is_none() {
                    let (ip, pt) = parse_address(dst_raw);
                    dst_ip = ip;
                    dst_port = pt;
                }
                let Some(dst_ip) = dst_ip else { continue };
                let key = format!(
                    "{src_raw}:{}:{dst_raw}:{}:{proto}",
                    src_port_str.map(String::as_str).unwrap_or(""),
                    dst_port_str.map(String::as_str).unwrap_or("")
                );
                active_keys.insert(key.clone());
                let current = total_tx + total_rx;
                let prev_total = prev.insert(key, current);
                let is_new = prev_total.is_none();
                let delta = if is_new { 0 } else if current > prev_total.unwrap() { current - prev_total.unwrap() } else { 0 };
                let (mut dtx, mut drx) = (0i64, 0i64);
                if delta > 0 && current > 0 {
                    let ratio = total_tx as f64 / current as f64;
                    dtx = (delta as f64 * ratio) as i64;
                    drx = delta - dtx;
                }
                let client_ip = if is_dstnat { dstnat_local.clone().unwrap() } else { src_ip.clone() };
                let peer_ip = if is_dstnat { src_ip.clone() } else { dst_ip.clone() };
                let is_router_own = own.contains(&client_ip);

                let mut geo = None;
                let mut dst_domain: Option<String> = None;
                let mut app = String::new();
                let mut src_port: Option<i32> = None;
                if flow_details {
                    geo = ctx.geo.lookup(&peer_ip);
                    let dns = self.dns_name(&peer_ip);
                    dst_domain = dns.as_ref().map(|d| d.name.clone());
                    let cname_target = dns.as_ref().and_then(|d| d.cname_target.clone());
                    src_port = src_port_str.and_then(|v| v.parse().ok());
                    app = classifier::classify_named(
                        &proto,
                        dst_port,
                        geo.as_ref().and_then(|g| g.as_name.as_deref()),
                        geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                        dst_domain.as_deref(),
                        cname_target.as_deref(),
                        dns.as_ref().is_some_and(|d| d.from_ptr),
                        src_port,
                    );
                    let lkey = (client_ip.clone(), peer_ip.clone(), dst_port.unwrap_or(0), proto.to_uppercase());
                    let client_mac = ip_to_mac.get(&client_ip).cloned();
                    let timeout = conn.get("timeout").and_then(|t| parse_routeros_duration(Some(t)));
                    match live_idx.get(&lkey) {
                        Some(&i) => {
                            let lc = &mut live[i].1;
                            if lc.mac.is_none() {
                                lc.mac = client_mac;
                            }
                            if lc.domain.is_none() {
                                lc.domain = dst_domain.clone();
                                lc.cname_target = cname_target.clone();
                            }
                            if lc.as_name.is_none() {
                                lc.as_name = geo.as_ref().and_then(|g| g.as_name.clone());
                            }
                            if lc.as_domain.is_none() {
                                lc.as_domain = geo.as_ref().and_then(|g| g.as_domain.clone());
                            }
                            lc.tx += total_tx;
                            lc.rx += total_rx;
                            lc.dtx += dtx;
                            lc.drx += drx;
                            lc.count += 1;
                            if lc.tcp_state.is_none() {
                                lc.tcp_state = conn.get("tcp-state").cloned();
                            }
                            if lc.src_port != src_port {
                                lc.src_port = None;
                            }
                            lc.has_new |= is_new;
                            if lc.timeout.is_none() || timeout.zip(lc.timeout).is_some_and(|(a, b)| a > b) {
                                lc.timeout = timeout.or(lc.timeout);
                            }
                        }
                        None => {
                            live_idx.insert(lkey.clone(), live.len());
                            live.push((
                                lkey,
                                Live {
                                    mac: client_mac,
                                    domain: dst_domain.clone(),
                                    cname_target: cname_target.clone(),
                                    app: app.clone(),
                                    as_name: geo.as_ref().and_then(|g| g.as_name.clone()),
                                    as_domain: geo.as_ref().and_then(|g| g.as_domain.clone()),
                                    country_code: geo.as_ref().map(|g| g.country_code.clone()).filter(|c| c != "??"),
                                    country_name: geo.as_ref().and_then(|g| g.country_name.clone()),
                                    tx: total_tx,
                                    rx: total_rx,
                                    dtx,
                                    drx,
                                    count: 1,
                                    tcp_state: conn.get("tcp-state").cloned(),
                                    router_own: is_router_own,
                                    src_port,
                                    has_new: is_new,
                                    timeout,
                                    inbound: is_dstnat,
                                },
                            ));
                        }
                    }
                }
                let dst_asn = geo.as_ref().and_then(|g| g.as_name.clone());
                if dtx == 0 && drx == 0 {
                    continue;
                }
                if is_router_own {
                    router.0 += dtx;
                    router.1 += drx;
                } else {
                    let e = per_client.entry(client_ip.to_lowercase()).or_insert((0, 0));
                    e.0 += dtx;
                    e.1 += drx;
                }
                if write_traffic {
                    let k = (app.clone(), Some(client_ip.clone()), dst_domain.clone());
                    match traffic_idx.get(&k) {
                        Some(&i) => {
                            let a = &mut traffic[i].1;
                            if a.dst_asn.is_none() {
                                a.dst_asn = dst_asn.clone();
                            }
                            a.tx += dtx;
                            a.rx += drx;
                            a.router_own |= is_router_own;
                        }
                        None => {
                            traffic_idx.insert(k.clone(), traffic.len());
                            traffic.push((
                                k,
                                Agg {
                                    protocol: proto.to_uppercase(),
                                    port: dst_port.unwrap_or(0),
                                    src_port: src_port.unwrap_or(0),
                                    dst_ip: Some(peer_ip.clone()),
                                    dst_domain: dst_domain.clone(),
                                    dst_asn: dst_asn.clone(),
                                    tx: dtx,
                                    rx: drx,
                                    router_own: is_router_own,
                                },
                            ));
                        }
                    }
                }
                if modules.map() && !is_router_own
                    && let Some(g) = geo.as_ref().filter(|g| g.country_code != "??")
                {
                    match geo_agg.iter_mut().find(|(cc, _)| *cc == g.country_code) {
                        Some((_, e)) => {
                            e.1 += dtx;
                            e.2 += drx;
                            e.3 += 1;
                        }
                        None => geo_agg.push((g.country_code.clone(), (g.country_name.clone(), dtx, drx, 1))),
                    }
                }
            }
            prev.retain(|k, _| active_keys.contains(k));
            drop(prev);

            // Batched PTR resolution for unnamed peers, busiest first
            let cutoff = Utc::now() - ptr_retry_after();
            let mut peer_bytes: HashMap<String, (String, i64)> = HashMap::new();
            for ((_, peer, _, _), l) in &live {
                let k = peer.to_lowercase();
                if self.dns_reverse_map.contains_key(&k) {
                    continue;
                }
                if self.ptr_attempted.get(&k).is_some_and(|f| *f >= cutoff) {
                    continue;
                }
                peer_bytes.entry(k).or_insert((peer.clone(), 0)).1 += l.tx + l.rx;
            }
            let mut unmapped: Vec<(String, i64)> = peer_bytes.into_values().collect();
            unmapped.sort_by_key(|a| std::cmp::Reverse(a.1));
            unmapped.truncate(MAX_PTR_LOOKUPS_PER_POLL);
            if !unmapped.is_empty() {
                let resolver = &ctx.ext.resolver;
                let deadline = tokio::time::Instant::now() + PTR_LOOKUP_TIMEOUT;
                let futs = unmapped.into_iter().map(|(ip, _)| async move {
                    let key = ip.to_lowercase();
                    self.ptr_attempted.insert(key.clone(), Utc::now());
                    let Ok(addr) = ip.parse::<IpAddr>() else { return };
                    let r = tokio::time::timeout_at(deadline, async {
                        let _permit = PTR_LOOKUP_GATE.acquire().await.ok()?;
                        resolver.reverse_lookup(addr).await.ok()
                    })
                    .await;
                    match r {
                        Ok(Some(names)) => {
                            if let Some(n) = crate::services::net::first_ptr(&names) {
                                let name = n.to_utf8().trim_end_matches('.').to_lowercase();
                                if !name.is_empty() && name != key {
                                    self.dns_reverse_map.entry(key.clone()).or_insert(DnsName { name, cname_target: None, from_ptr: true });
                                    self.ptr_attempted.remove(&key);
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(_) => {
                            self.ptr_attempted.remove(&key);
                        }
                    }
                });
                futures::future::join_all(futs).await;
            }

            for ((_, peer, port, proto), lc) in live.iter_mut() {
                let Some(dns) = self.dns_name(peer) else { continue };
                if Some(&dns.name) == lc.domain.as_ref() && dns.cname_target == lc.cname_target {
                    continue;
                }
                let geo = ctx.geo.lookup(peer);
                lc.domain = Some(dns.name.clone());
                lc.cname_target = dns.cname_target.clone();
                lc.app = classifier::classify_named(
                    proto,
                    if *port == 0 { None } else { Some(*port) },
                    geo.as_ref().and_then(|g| g.as_name.as_deref()),
                    geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                    Some(&dns.name),
                    dns.cname_target.as_deref(),
                    dns.from_ptr,
                    lc.src_port,
                );
            }

            if modules.map() {
                let mut by_cc: Vec<(String, ActiveGeoCountryDto)> = vec![];
                for (_, l) in &live {
                    if l.router_own {
                        continue;
                    }
                    let Some(cc) = &l.country_code else { continue };
                    match by_cc.iter_mut().find(|(k, _)| k == cc) {
                        Some((_, e)) => {
                            if e.country_name.is_none() {
                                e.country_name = l.country_name.clone();
                            }
                            e.connection_count += l.count as i64;
                            e.tx_bytes += l.tx;
                            e.rx_bytes += l.rx;
                        }
                        None => by_cc.push((
                            cc.clone(),
                            ActiveGeoCountryDto {
                                country_code: cc.clone(),
                                country_name: l.country_name.clone(),
                                connection_count: l.count as i64,
                                tx_bytes: l.tx,
                                rx_bytes: l.rx,
                            },
                        )),
                    }
                }
                let mut v: Vec<ActiveGeoCountryDto> = by_cc.into_iter().map(|(_, d)| d).collect();
                v.sort_by_key(|a| std::cmp::Reverse(a.tx_bytes + a.rx_bytes));
                self.active_geo.store(Arc::new(v));
            }

            if modules.connections() || modules.security() {
                let snap = Utc::now();
                let mut last_active = self.conn_last_active.entry(device.id).or_default();
                let mut open: Vec<ActiveConnectionDto> = live
                    .iter()
                    .map(|((cip, pip, port, proto), l)| {
                        let key = format!("{cip}|{pip}|{port}|{proto}");
                        let active = l.dtx + l.drx > 0 || l.has_new;
                        if active || !last_active.contains_key(&key) {
                            last_active.insert(key.clone(), snap);
                        }
                        let idle = last_active.get(&key).map(|s| (snap - *s).num_milliseconds() as f64 / 1000.0);
                        ActiveConnectionDto {
                            id: format!("{}|{key}", device.id),
                            device_id: device.id,
                            device_name: device.name.clone(),
                            protocol: proto.clone(),
                            client_ip: cip.clone(),
                            client_mac: l.mac.clone(),
                            client_name: None,
                            client_icon: None,
                            client_id: None,
                            peer_ip: pip.clone(),
                            port: if *port == 0 { None } else { Some(*port) },
                            source_port: l.src_port,
                            domain: l.domain.clone(),
                            cname_target: l.cname_target.clone(),
                            application: l.app.clone(),
                            as_name: l.as_name.clone(),
                            as_domain: l.as_domain.clone(),
                            country_code: l.country_code.clone(),
                            country_name: l.country_name.clone(),
                            tx_bytes: l.tx,
                            rx_bytes: l.rx,
                            total_bytes: l.tx + l.rx,
                            tx_rate: (l.dtx as f64 / elapsed) as i64,
                            rx_rate: (l.drx as f64 / elapsed) as i64,
                            connection_count: l.count,
                            tcp_state: l.tcp_state.clone(),
                            is_router_originated: l.router_own,
                            is_active: active,
                            idle_seconds: idle,
                            is_open: true,
                            closed_seconds: None,
                            timeout_seconds: l.timeout,
                            is_inbound: l.inbound,
                        }
                    })
                    .collect();
                open.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
                let flagged: HashSet<String> =
                    if modules.security() { ctx.ext.ids.evaluate_connections(ctx, device.id, &open, snap) } else { HashSet::new() };
                if modules.connections() {
                    let published: Vec<ActiveConnectionDto> = if open.len() <= MAX_LIVE_CONNECTIONS {
                        open
                    } else {
                        let mut p: Vec<ActiveConnectionDto> = open[..MAX_LIVE_CONNECTIONS].to_vec();
                        p.extend(open[MAX_LIVE_CONNECTIONS..].iter().filter(|c| flagged.contains(&c.id)).take(MAX_FLAGGED_BEYOND_CAP).cloned());
                        p
                    };
                    let closed = self.track_closed(device.id, &published, snap);
                    let mut all_items = published;
                    all_items.extend(closed);
                    self.active_connections.insert(device.id, (snap, Arc::new(all_items)));
                }
                let live_keys: HashSet<String> = live.iter().map(|((a, b, c, d), _)| format!("{a}|{b}|{c}|{d}")).collect();
                last_active.retain(|k, _| live_keys.contains(k));
            }

            // Second-pass reclassification with the freshest names
            let mut reclassified: Vec<((String, Option<String>, Option<String>), Agg)> = vec![];
            let mut remove: HashSet<usize> = HashSet::new();
            for (i, ((app, src, domain), data)) in traffic.iter().enumerate() {
                let mut new_domain = None;
                let mut cname_target = None;
                let mut from_ptr = false;
                if let Some(d) = data.dst_ip.as_ref().and_then(|ip| self.dns_name(ip)) {
                    new_domain = Some(d.name);
                    cname_target = d.cname_target;
                    from_ptr = d.from_ptr;
                }
                let new_domain = new_domain.or(domain.clone());
                let Some(nd) = new_domain else { continue };
                let geo = data.dst_ip.as_ref().and_then(|ip| ctx.geo.lookup(ip));
                let fresh = classifier::classify_named(
                    &data.protocol,
                    Some(data.port),
                    geo.as_ref().and_then(|g| g.as_name.as_deref()),
                    geo.as_ref().and_then(|g| g.as_domain.as_deref()),
                    Some(&nd),
                    cname_target.as_deref(),
                    from_ptr,
                    Some(data.src_port),
                );
                if fresh == *app && Some(&nd) == domain.as_ref() {
                    continue;
                }
                remove.insert(i);
                let nk = (fresh, src.clone(), Some(nd.clone()));
                let mut nd_data = data.clone();
                nd_data.dst_domain = Some(nd);
                match reclassified.iter_mut().find(|(k, _)| *k == nk) {
                    Some((_, e)) => {
                        if e.dst_asn.is_none() {
                            e.dst_asn = nd_data.dst_asn.clone();
                        }
                        e.tx += nd_data.tx;
                        e.rx += nd_data.rx;
                        e.router_own |= nd_data.router_own;
                    }
                    None => reclassified.push((nk, nd_data)),
                }
            }
            let mut final_traffic: Vec<((String, Option<String>, Option<String>), Agg)> =
                traffic.into_iter().enumerate().filter(|(i, _)| !remove.contains(i)).map(|(_, t)| t).collect();
            for (k, v) in reclassified {
                match final_traffic.iter_mut().find(|(fk, _)| *fk == k) {
                    Some((_, e)) => *e = v,
                    None => final_traffic.push((k, v)),
                }
            }

            // Persist traffic rows in one batch
            let rows: Vec<_> = final_traffic.iter().filter(|(_, d)| d.tx != 0 || d.rx != 0).collect();
            if !rows.is_empty() {
                let mut geo_cache: HashMap<String, Option<String>> = HashMap::new();
                let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(
                    r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","Port","TxBytes","RxBytes","SourceIp","SourceMac","DestinationIp","DestinationDomain","DestinationAsn","DestinationCountry","IsRouterOriginated") "#,
                );
                qb.push_values(rows, |mut b, ((app, src, _), d)| {
                    let gk = d.dst_ip.clone().unwrap_or_default();
                    let cc = geo_cache.entry(gk.clone()).or_insert_with(|| ctx.geo.lookup(&gk).map(|g| g.country_code.clone())).clone();
                    b.push_bind(device.id)
                        .push_bind(now)
                        .push_bind(truncate(app, 100))
                        .push_bind(truncate(&d.protocol, 10))
                        .push_bind(d.port)
                        .push_bind(d.tx)
                        .push_bind(d.rx)
                        .push_bind(src.clone())
                        .push_bind(src.as_ref().and_then(|s| ip_to_mac.get(s).cloned()))
                        .push_bind(d.dst_ip.clone())
                        .push_bind(d.dst_domain.as_deref().map(|s| truncate(s, 255)))
                        .push_bind(d.dst_asn.as_deref().map(|s| truncate(s, 200)))
                        .push_bind(cc)
                        .push_bind(d.router_own);
                });
                qb.build().execute(&ctx.db).await?;
            }
            for (cc, (name, tx, rx, count)) in geo_agg {
                if tx == 0 && rx == 0 {
                    continue;
                }
                sqlx::query(
                    r#"INSERT INTO "GeoTrafficSummaries" ("BucketTime","CountryCode","CountryName","TxBytes","RxBytes","ConnectionCount")
                       VALUES ($1,$2,$3,$4,$5,$6)
                       ON CONFLICT ("BucketTime","CountryCode") DO UPDATE SET "TxBytes" = "GeoTrafficSummaries"."TxBytes" + EXCLUDED."TxBytes",
                         "RxBytes" = "GeoTrafficSummaries"."RxBytes" + EXCLUDED."RxBytes",
                         "ConnectionCount" = "GeoTrafficSummaries"."ConnectionCount" + EXCLUDED."ConnectionCount""#,
                )
                .bind(bucket)
                .bind(&cc)
                .bind(name)
                .bind(tx)
                .bind(rx)
                .bind(count)
                .execute(&ctx.db)
                .await?;
            }
            Ok(subnets)
        }
        .await;
        match r {
            Ok(s) => (per_client, s, router),
            Err(e) => {
                tracing::warn!("Failed to fetch connection tracking from {}: {e:#}", device.name);
                (per_client, vec![], router)
            }
        }
    }

    fn track_closed(&self, device: Uuid, open: &[ActiveConnectionDto], now: Ts) -> Vec<ActiveConnectionDto> {
        let open_ids: HashSet<&str> = open.iter().map(|c| c.id.as_str()).collect();
        let mut store = self.closed_connections.entry(device).or_default();
        if let Some(prev) = self.active_connections.get(&device) {
            for c in prev.1.iter() {
                if c.is_open && !open_ids.contains(c.id.as_str()) {
                    store.entry(c.id.clone()).or_insert((now, c.clone()));
                }
            }
        }
        store.retain(|id, (closed_at, _)| !open_ids.contains(id.as_str()) && now - *closed_at <= closed_connection_retention());
        let mut out: Vec<ActiveConnectionDto> = store
            .values()
            .map(|(at, d)| {
                let mut d = d.clone();
                d.is_open = false;
                d.is_active = false;
                d.tx_rate = 0;
                d.rx_rate = 0;
                d.closed_seconds = Some((now - *at).num_milliseconds() as f64 / 1000.0);
                d.timeout_seconds = None;
                d
            })
            .collect();
        out.sort_by_key(|a| std::cmp::Reverse(a.total_bytes));
        out
    }

    fn client_hostname(&self, lease: Option<&str>, ipv4: Option<&str>, ipv6s: &[&str]) -> Option<String> {
        if let Some(l) = lease {
            return Some(l.to_string());
        }
        if let Some(n) = ipv4.and_then(|ip| self.dns_name(ip)) {
            return Some(n.record_name());
        }
        for ip in ipv6s {
            if let Some(n) = self.dns_name(ip.trim()) {
                return Some(n.record_name());
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_clients(
        &self,
        ctx: &AppCtx,
        device: &Device,
        arps: &[ArpEntry],
        result: &DevicePollResult,
        per_client: &ClientBytes,
        subnets: &Subnets,
        router_own: (i64, i64),
        secondary: &CiMap<CiSet>,
        elapsed: f64,
        ros: Option<&super::routeros::SharedClient>,
        clients_module: bool,
    ) -> Vec<(Change, String, Option<String>, Option<String>)> {
        match self.sync_clients_inner(ctx, device, arps, result, per_client, subnets, router_own, secondary, elapsed, ros, clients_module).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("Failed to sync unified clients from {}: {e:#}", device.name);
                vec![]
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn sync_clients_inner(
        &self,
        ctx: &AppCtx,
        device: &Device,
        arps: &[ArpEntry],
        result: &DevicePollResult,
        per_client: &ClientBytes,
        subnets: &Subnets,
        router_own: (i64, i64),
        secondary: &CiMap<CiSet>,
        elapsed: f64,
        ros: Option<&super::routeros::SharedClient>,
        clients_module: bool,
    ) -> anyhow::Result<Vec<(Change, String, Option<String>, Option<String>)>> {
        let bytes_of = |ip: &str| per_client.get(&ip.to_lowercase()).copied();
        let arp_macs: HashSet<String> = arps.iter().filter(|a| a.is_complete).map(|a| a.mac_address.to_uppercase()).collect();
        let loaded = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients""#).fetch_all(&ctx.db).await?;
        let originals: HashMap<i64, Client> = loaded.iter().map(|c| (c.id, c.clone())).collect();
        // Insertion-ordered map by upper-case MAC
        let mut order: Vec<String> = vec![];
        let mut clients: HashMap<String, Client> = HashMap::new();
        for c in loaded {
            let k = c.mac_address.to_uppercase();
            if !clients.contains_key(&k) {
                order.push(k.clone());
            }
            clients.insert(k, c);
        }
        let mut deleted: Vec<i64> = vec![];
        let now = Utc::now();
        let remove = |clients: &mut HashMap<String, Client>, deleted: &mut Vec<i64>, mac: &str| {
            if let Some(c) = clients.remove(mac)
                && c.id != 0
            {
                deleted.push(c.id);
            }
        };

        for ip in result.unresolved_arp_ips.iter() {
            let ghost = synthetic_mac_from_ip(ip).to_uppercase();
            if clients.contains_key(&ghost) {
                remove(&mut clients, &mut deleted, &ghost);
            }
        }
        let expiry = now - synthetic_client_lifetime();
        for mac in order.clone() {
            let Some(c) = clients.get(&mac) else { continue };
            if !mac.starts_with(SYNTHETIC_MAC_PREFIX) {
                continue;
            }
            let Some(ip) = &c.ip_address else { continue };
            if !is_in_local_subnet(ip, subnets) || c.last_seen_at >= expiry {
                continue;
            }
            remove(&mut clients, &mut deleted, &mac);
        }
        for mac in order.clone() {
            let Some(c) = clients.get(&mac) else { continue };
            let Some(ip) = &c.ip_address else { continue };
            if !ip.contains(':') || !synthetic_mac_from_ip(ip).eq_ignore_ascii_case(&mac) {
                continue;
            }
            tracing::info!("Removed legacy IPv6 placeholder client {mac} ({ip})");
            remove(&mut clients, &mut deleted, &mac);
        }

        let mut arp_known: CiSet = result.unresolved_arp_ips.clone();
        for a in arps {
            arp_known.insert(&a.ip_address);
            if let Some(v6) = &a.ipv6_address {
                for ip in v6.split(',').filter(|x| !x.is_empty()) {
                    arp_known.insert(ip);
                }
            }
            if let Some(sec) = secondary.get(&a.mac_address.to_uppercase()) {
                arp_known.extend(sec.iter());
            }
        }

        for a in arps.iter().filter(|a| a.is_complete) {
            let mac = a.mac_address.to_uppercase();
            let lease_owns = result.dhcp_bound_macs.contains(&mac);
            let ip6s: Vec<&str> = a.ipv6_address.as_deref().map(|v| v.split(',').filter(|x| !x.is_empty()).collect()).unwrap_or_default();
            let ipv4 = if a.ip_address.is_empty() { None } else { Some(a.ip_address.as_str()) };
            let hostname = self.client_hostname(a.hostname.as_deref(), Some(a.ip_address.as_str()), &ip6s);
            arp_known.insert(&a.ip_address);
            for ip in &ip6s {
                arp_known.insert(ip);
            }
            let vendor = result.dhcp_vendor_classes.get(&mac).cloned();
            let sec = secondary.get(&mac);
            if let Some(s) = sec {
                arp_known.extend(s.iter());
            }
            let mut cb = bytes_of(&a.ip_address).unwrap_or((0, 0));
            for ip in &ip6s {
                if let Some(b) = bytes_of(ip) {
                    cb.0 += b.0;
                    cb.1 += b.1;
                }
            }
            if let Some(s) = sec {
                for ip in s.iter() {
                    if let Some(b) = bytes_of(ip) {
                        cb.0 += b.0;
                        cb.1 += b.1;
                    }
                }
            }
            let mut merge_ips: Vec<String> = vec![a.ip_address.clone()];
            if let Some(s) = sec {
                merge_ips.extend(s.iter().cloned());
            }
            for ip in merge_ips {
                let syn = synthetic_mac_from_ip(&ip).to_uppercase();
                if syn != mac
                    && let Some(s) = clients.get(&syn)
                {
                    cb.0 += s.tx_bytes;
                    cb.1 += s.rx_bytes;
                    remove(&mut clients, &mut deleted, &syn);
                }
            }
            match clients.get_mut(&mac) {
                Some(c) => {
                    if ipv4.is_some() {
                        c.ip_address = ipv4.map(str::to_string);
                    }
                    c.ipv6_address = a.ipv6_address.clone();
                    if a.link_local_ipv6.is_some() {
                        c.link_local_ipv6 = a.link_local_ipv6.clone();
                    }
                    if hostname.is_some() {
                        c.hostname = hostname.clone();
                    } else if lease_owns && c.source == "Mikrotik" {
                        c.hostname = None;
                    }
                    if vendor.is_some() {
                        c.dhcp_vendor_class = vendor.clone();
                    }
                    if device.device_type == "RouterOsRouter" || c.interface.is_none() {
                        c.interface = a.interface.clone();
                    }
                    if cb.0 > 0 || cb.1 > 0 || c.is_connected {
                        c.is_connected = true;
                        c.last_seen_at = now;
                    }
                    if cb.0 > 0 || cb.1 > 0 {
                        c.tx_rate = (cb.0 as f64 / elapsed) as i64;
                        c.rx_rate = (cb.1 as f64 / elapsed) as i64;
                        c.tx_bytes += cb.0;
                        c.rx_bytes += cb.1;
                    } else {
                        c.tx_rate = 0;
                        c.rx_rate = 0;
                    }
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                    if c.mac_vendor.is_none() {
                        c.mac_vendor = ctx.mac_vendor.lookup(Some(&a.mac_address));
                    }
                }
                None => {
                    let c = Client {
                        mac_address: a.mac_address.clone(),
                        ip_address: ipv4.map(str::to_string),
                        ipv6_address: a.ipv6_address.clone(),
                        link_local_ipv6: a.link_local_ipv6.clone(),
                        hostname: hostname.clone(),
                        dhcp_vendor_class: vendor.clone(),
                        interface: a.interface.clone(),
                        source: "Mikrotik".into(),
                        icon: "unknown".into(),
                        mac_vendor: ctx.mac_vendor.lookup(Some(&a.mac_address)),
                        is_connected: true,
                        tx_bytes: cb.0,
                        rx_bytes: cb.1,
                        prev_tx_bytes: cb.0,
                        prev_rx_bytes: cb.1,
                        first_seen_at: now,
                        last_seen_at: now,
                        ..Default::default()
                    };
                    order.push(mac.clone());
                    clients.insert(mac.clone(), c);
                }
            }
        }

        // Fallback: synthetic clients for connection-tracking IPs without an ARP entry
        let mut per_client_sorted: Vec<(&String, &(i64, i64))> = per_client.iter().collect();
        per_client_sorted.sort_by(|a, b| a.0.cmp(b.0));
        let synthetic_eligible =
            |ip: &str| is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) && !is_link_local_ip(ip);
        for (ip, (tx, rx)) in &per_client_sorted {
            if !synthetic_eligible(ip) {
                continue;
            }
            let syn = synthetic_mac_from_ip(ip);
            let mac = syn.to_uppercase();
            let hostname = self.dns_name(ip).map(DnsName::record_name);
            match clients.get_mut(&mac) {
                Some(c) => {
                    c.ip_address = Some((*ip).clone());
                    if hostname.is_some() {
                        c.hostname = hostname;
                    }
                    c.is_connected = true;
                    c.last_seen_at = now;
                    if *tx > 0 || *rx > 0 {
                        c.tx_rate = (*tx as f64 / elapsed) as i64;
                        c.rx_rate = (*rx as f64 / elapsed) as i64;
                        c.tx_bytes += tx;
                        c.rx_bytes += rx;
                    } else {
                        c.tx_rate = 0;
                        c.rx_rate = 0;
                    }
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                }
                None => {
                    order.push(mac.clone());
                    clients.insert(
                        mac,
                        Client {
                            mac_address: syn,
                            ip_address: Some((*ip).clone()),
                            hostname,
                            source: "Mikrotik".into(),
                            icon: "unknown".into(),
                            is_connected: true,
                            tx_bytes: *tx,
                            rx_bytes: *rx,
                            tx_rate: (*tx as f64 / elapsed) as i64,
                            rx_rate: (*rx as f64 / elapsed) as i64,
                            first_seen_at: now,
                            last_seen_at: now,
                            ..Default::default()
                        },
                    );
                }
            }
        }

        let router_mac = router_client_mac(device);
        if router_own.0 > 0 || router_own.1 > 0 {
            let mut ip4: Option<String> = None;
            let mut ip6s: Vec<String> = vec![];
            for ip in result.own_ip_addresses.iter() {
                match ip.parse::<IpAddr>() {
                    Ok(IpAddr::V4(_)) => {
                        if ip4.is_none() {
                            ip4 = Some(ip.clone());
                        }
                    }
                    Ok(IpAddr::V6(_)) => ip6s.push(ip.clone()),
                    Err(_) => {}
                }
            }
            let ip6 = if ip6s.is_empty() { None } else { Some(ip6s.join(",")) };
            match clients.get_mut(&router_mac) {
                Some(c) => {
                    c.hostname = Some(device.name.clone());
                    c.ip_address = ip4;
                    c.ipv6_address = ip6;
                    c.tx_rate = (router_own.0 as f64 / elapsed) as i64;
                    c.rx_rate = (router_own.1 as f64 / elapsed) as i64;
                    c.tx_bytes += router_own.0;
                    c.rx_bytes += router_own.1;
                    c.is_connected = true;
                    c.last_seen_at = now;
                    if c.source == "UniFi" {
                        c.source = "Multiple".into();
                    } else if c.source != "Multiple" {
                        c.source = "Mikrotik".into();
                    }
                }
                None => {
                    order.push(router_mac.clone());
                    clients.insert(
                        router_mac.clone(),
                        Client {
                            mac_address: device.mac_address.clone().unwrap_or_else(|| router_mac.clone()),
                            ip_address: ip4,
                            ipv6_address: ip6,
                            hostname: Some(device.name.clone()),
                            icon: "router".into(),
                            source: "Mikrotik".into(),
                            is_connected: true,
                            mac_vendor: ctx.mac_vendor.lookup(Some(device.mac_address.as_deref().unwrap_or(""))),
                            tx_bytes: router_own.0,
                            rx_bytes: router_own.1,
                            tx_rate: (router_own.0 as f64 / elapsed) as i64,
                            rx_rate: (router_own.1 as f64 / elapsed) as i64,
                            is_wired: Some(true),
                            first_seen_at: now,
                            last_seen_at: now,
                            ..Default::default()
                        },
                    );
                }
            }
        } else if let Some(c) = clients.get_mut(&router_mac) {
            c.tx_rate = 0;
            c.rx_rate = 0;
            c.is_connected = true;
            c.last_seen_at = now;
        }

        let mut handled: HashSet<String> = arp_macs.clone();
        for (ip, _) in &per_client_sorted {
            if is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) {
                handled.insert(synthetic_mac_from_ip(ip).to_uppercase());
            }
        }
        handled.insert(router_mac.clone());
        let mut device_known: HashSet<String> = arps.iter().map(|a| a.mac_address.to_uppercase()).collect();
        device_known.insert(router_mac.clone());
        for (ip, _) in &per_client_sorted {
            if is_synthetic_client_ip(ip) && !arp_known.contains(ip) && is_in_local_subnet(ip, subnets) {
                device_known.insert(synthetic_mac_from_ip(ip).to_uppercase());
            }
        }
        for (mac, c) in clients.iter() {
            if mac.starts_with(SYNTHETIC_MAC_PREFIX) && c.ip_address.as_ref().is_some_and(|ip| is_in_local_subnet(ip, subnets)) {
                device_known.insert(mac.clone());
            }
        }
        let unifi_macs = self.unifi_connected_macs.load();
        let grace = Utc::now() - Duration::minutes(30);
        for (mac, c) in clients.iter_mut() {
            if handled.contains(mac) || !device_known.contains(mac) {
                continue;
            }
            if c.source != "Mikrotik" && c.source != "Multiple" {
                continue;
            }
            if c.source == "Multiple" && unifi_macs.contains(mac) {
                continue;
            }
            if c.last_seen_at < grace {
                c.is_connected = false;
            }
            c.tx_rate = 0;
            c.rx_rate = 0;
        }

        // ARP-ping idle clients from the router to verify they are really still there
        if let (Some(ros), true, true) = (ros, device.device_type == "RouterOsRouter", clients_module) {
            let active_ips: HashSet<&String> = per_client.keys().collect();
            let mut port_to_bridge: CiMap<String> = CiMap::new();
            let mut rc = ros.lock().await;
            if let Ok(bp) = rc.execute_cached("/interface/bridge/port/print", read_age::CONFIG, &[]).await {
                for b in bp.iter() {
                    if let (Some(p), Some(br)) = (b.get("interface"), b.get("bridge")) {
                        port_to_bridge.insert(p, br.clone());
                    }
                }
            }
            let mut mac_iface: HashMap<String, String> = HashMap::new();
            for a in arps {
                if let Some(i) = &a.interface {
                    mac_iface.insert(a.mac_address.to_uppercase(), i.clone());
                }
            }
            let cooldown = Duration::seconds(60);
            let now2 = Utc::now();
            let mut candidates: Vec<(String, String, Option<String>)> = vec![];
            for mac in &order {
                let Some(c) = clients.get(mac) else { continue };
                if !c.is_connected || !arp_macs.contains(mac) {
                    continue;
                }
                let Some(ip) = &c.ip_address else { continue };
                if c.tx_rate > 0 || c.rx_rate > 0 || active_ips.contains(&ip.to_lowercase()) {
                    self.ping_misses.remove(&ip.to_lowercase());
                    continue;
                }
                if mac.eq_ignore_ascii_case(&router_mac) {
                    continue;
                }
                if self.last_ping_time.get(&ip.to_lowercase()).is_some_and(|l| now2 - *l < cooldown) {
                    continue;
                }
                candidates.push((mac.clone(), ip.clone(), mac_iface.get(mac).cloned()));
            }
            for (mac, ip, iface) in candidates {
                let key = ip.to_lowercase();
                self.last_ping_time.insert(key.clone(), Utc::now());
                let bridge = iface.as_ref().map(|i| port_to_bridge.get(i).cloned().unwrap_or_else(|| i.clone()));
                let res = match &bridge {
                    Some(b) => {
                        rc.execute("/ping", &[("address", &ip), ("arp-ping", "yes"), ("interface", b), ("count", "1"), ("interval", "1")]).await
                    }
                    None => rc.execute("/ping", &[("address", &ip), ("count", "1"), ("interval", "1")]).await,
                };
                match res {
                    Ok(rows) => {
                        let reachable = rows.iter().any(|r| r.contains_key("time") || r.get("received").is_some_and(|v| v != "0"));
                        if reachable {
                            self.ping_misses.remove(&key);
                            continue;
                        }
                        let misses = {
                            let mut e = self.ping_misses.entry(key.clone()).or_insert(0);
                            *e += 1;
                            *e
                        };
                        if misses < PING_MISSES_FOR_OFFLINE {
                            self.last_ping_time.insert(key, Utc::now() - cooldown + Duration::seconds(10));
                            continue;
                        }
                        self.ping_misses.remove(&key);
                        if let Some(c) = clients.get_mut(&mac) {
                            c.is_connected = false;
                        }
                    }
                    Err(e) => tracing::debug!("Ping verify failed for {ip}: {e}"),
                }
            }
        }

        // Merge leftover synthetic duplicates sharing an IP with a real client
        let mut by_ip: Vec<(String, Vec<String>)> = vec![];
        for mac in &order {
            let Some(c) = clients.get(mac) else { continue };
            let Some(ip) = &c.ip_address else { continue };
            match by_ip.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(ip)) {
                Some((_, v)) => v.push(mac.clone()),
                None => by_ip.push((ip.clone(), vec![mac.clone()])),
            }
        }
        for (_, macs) in by_ip {
            if macs.len() < 2 {
                continue;
            }
            let real = macs
                .iter()
                .find(|m| !clients[*m].mac_address.to_uppercase().starts_with(SYNTHETIC_MAC_PREFIX))
                .cloned()
                .unwrap_or_else(|| macs.iter().max_by_key(|m| clients[*m].last_seen_at).cloned().unwrap());
            let (mut tx, mut rx) = (0, 0);
            for m in macs.iter().filter(|m| **m != real) {
                tx += clients[m].tx_bytes;
                rx += clients[m].rx_bytes;
                remove(&mut clients, &mut deleted, m);
            }
            if let Some(r) = clients.get_mut(&real) {
                r.tx_bytes += tx;
                r.rx_bytes += rx;
            }
        }

        // Persist clients: deletes, updates (changed rows only), inserts
        let mut joined: Vec<Client> = vec![];
        let mut tx = ctx.db.begin().await?;
        if !deleted.is_empty() {
            sqlx::query(r#"DELETE FROM "Clients" WHERE "Id" = ANY($1)"#).bind(&deleted).execute(&mut *tx).await?;
        }
        for mac in &order {
            let Some(c) = clients.get_mut(mac) else { continue };
            if c.id == 0 {
                let (id, new) = insert_client(&mut tx, c).await?;
                c.id = id;
                if new && !mac.starts_with(SYNTHETIC_MAC_PREFIX) && *mac != router_mac {
                    joined.push(c.clone());
                }
            } else if originals.get(&c.id).is_some_and(|o| !client_eq(o, c)) {
                update_client(&mut tx, c).await?;
            }
        }
        tx.commit().await?;
        // A device's first poll, or the first after clients were reset, finds the whole network "new"
        if device.last_seen_at.is_some() && !originals.is_empty() {
            alert_new_clients(ctx, &joined);
        }

        if !clients_module {
            return Ok(vec![]);
        }

        // Sessions
        let open_rows = sqlx::query_as::<_, ClientSession>(r#"SELECT * FROM "ClientSessions" WHERE "DisconnectedAt" IS NULL"#).fetch_all(&ctx.db).await?;
        let mut open: HashMap<i64, ClientSession> = HashMap::new();
        for s in open_rows {
            match open.get(&s.client_id) {
                Some(e) if e.connected_at >= s.connected_at => {}
                _ => {
                    open.insert(s.client_id, s);
                }
            }
        }
        let grace_start = now - session_tracker::reconnect_grace();
        let closed_rows = sqlx::query_as::<_, ClientSession>(r#"SELECT * FROM "ClientSessions" WHERE "DisconnectedAt" IS NOT NULL AND "DisconnectedAt" >= $1"#)
            .bind(grace_start)
            .fetch_all(&ctx.db)
            .await?;
        let mut recent: HashMap<i64, ClientSession> = HashMap::new();
        for s in closed_rows.into_iter().filter(|s| !open.contains_key(&s.client_id)) {
            match recent.get(&s.client_id) {
                Some(e) if e.disconnected_at >= s.disconnected_at => {}
                _ => {
                    recent.insert(s.client_id, s);
                }
            }
        }
        let client_list: Vec<Client> = order.iter().filter_map(|m| clients.get(m).cloned()).collect();
        let changes = session_tracker::apply(
            &client_list,
            &mut open,
            &mut recent,
            |c| session_traffic(c, per_client, router_own, &router_mac),
            now,
        );
        let mut tx = ctx.db.begin().await?;
        let touched: HashSet<i64> = changes.touched.iter().copied().collect();
        for s in open.values().chain(recent.values()).filter(|s| touched.contains(&s.id)) {
            sqlx::query(r#"UPDATE "ClientSessions" SET "DisconnectedAt"=$2,"TxBytes"=$3,"RxBytes"=$4,"Hostname"=$5 WHERE "Id"=$1"#)
                .bind(s.id)
                .bind(s.disconnected_at)
                .bind(s.tx_bytes)
                .bind(s.rx_bytes)
                .bind(s.hostname.as_deref().map(|h| truncate(h, 200)))
                .execute(&mut *tx)
                .await?;
        }
        for s in &changes.new_sessions {
            sqlx::query(
                r#"INSERT INTO "ClientSessions" ("ClientId","ConnectedAt","DisconnectedAt","TxBytes","RxBytes","IpAddress","Interface","Signal","WifiChannel","Hostname")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)"#,
            )
            .bind(s.client_id)
            .bind(s.connected_at)
            .bind(s.disconnected_at)
            .bind(s.tx_bytes)
            .bind(s.rx_bytes)
            .bind(&s.ip_address)
            .bind(s.interface.as_deref().map(|h| truncate(h, 100)))
            .bind(s.signal)
            .bind(s.wifi_channel)
            .bind(s.hostname.as_deref().map(|h| truncate(h, 200)))
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(changes
            .transitions
            .into_iter()
            .map(|t: Transition| {
                let c = &client_list[t.client_index];
                if t.change == Change::IdentityChanged {
                    tracing::info!(
                        "Client {}: now {} (was {}) — new session",
                        c.mac_address,
                        c.hostname.as_deref().unwrap_or(""),
                        t.previous_hostname.as_deref().unwrap_or("")
                    );
                }
                (t.change, c.mac_address.clone(), c.hostname.clone(), c.ip_address.clone())
            })
            .collect())
    }

    // ========== UniFi ==========

    async fn poll_unifi(ctx: &AppCtx) {
        let cfg = match sqlx::query_as::<_, crate::models::UnifiConfig>(r#"SELECT * FROM "UnifiConfigs" LIMIT 1"#).fetch_optional(&ctx.db).await {
            Ok(Some(c)) => c,
            _ => return,
        };
        if !cfg.enabled || cfg.site_name.is_none() {
            return;
        }
        if let Err(e) = Self::poll_unifi_inner(ctx, &cfg).await {
            tracing::warn!("UniFi polling failed: {e:#}");
            let _ = sqlx::query(r#"UPDATE "UnifiConfigs" SET "ConnectionStatus" = 'Error' WHERE "Id" = $1"#).bind(cfg.id).execute(&ctx.db).await;
        }
    }

    async fn poll_unifi_inner(ctx: &AppCtx, cfg: &crate::models::UnifiConfig) -> anyhow::Result<()> {
        let api = &ctx.ext.unifi;
        let key = ctx.creds.unprotect(&cfg.encrypted_api_key);
        let site = cfg.site_name.clone().unwrap_or_default();
        let trust = cfg.trust_self_signed_cert;
        let host = &cfg.api_host;
        let devices = api.devices(host, &key, &site, trust).await?;
        let mut dev_rows = vec![];
        for d in &devices {
            let dtype = d.features.as_ref().filter(|f| !f.is_empty()).map(|f| {
                if f.iter().any(|x| x == "accessPoint") {
                    "AP".to_string()
                } else if f.iter().any(|x| x == "switching") {
                    "Switch".into()
                } else if f.iter().any(|x| x == "gateway") {
                    "Gateway".into()
                } else {
                    f[0].clone()
                }
            });
            let mut uptime = None;
            if let Some(id) = &d.id
                && let Ok(Some(s)) = api.device_stats(host, &key, &site, id, trust).await
            {
                uptime = s.uptime_sec;
            }
            dev_rows.push((d.clone(), dtype, uptime));
        }
        let api_clients = api.clients(host, &key, &site, trust).await?;
        let mut details = vec![];
        for c in &api_clients {
            let d = match &c.id {
                Some(id) => api.client_detail(host, &key, &site, id, trust).await.ok().flatten(),
                None => None,
            };
            details.push(d);
        }
        let networks = api.networks(host, &key, &site, trust).await?;

        let now = Utc::now();
        let mut tx = ctx.db.begin().await?;
        sqlx::query(r#"DELETE FROM "UnifiDevices" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        for (d, dtype, uptime) in &dev_rows {
            sqlx::query(
                r#"INSERT INTO "UnifiDevices" ("UnifiConfigId","UnifiDeviceId","Name","Mac","Model","FirmwareVersion","Status","Ip","UptimeSeconds","DeviceType","LastSeenAt")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(&d.id)
            .bind(&d.name)
            .bind(d.mac_address.clone().unwrap_or_default())
            .bind(&d.model)
            .bind(&d.firmware_version)
            .bind(d.state.clone().unwrap_or_else(|| "Unknown".into()))
            .bind(&d.ip_address)
            .bind(uptime)
            .bind(dtype)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(r#"DELETE FROM "UnifiClients" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        let loaded = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients""#).fetch_all(&mut *tx).await?;
        let originals: HashMap<i64, Client> = loaded.iter().map(|c| (c.id, c.clone())).collect();
        let mut order: Vec<String> = vec![];
        let mut unified: HashMap<String, Client> = HashMap::new();
        for c in loaded {
            let k = c.mac_address.to_uppercase();
            if !unified.contains_key(&k) {
                order.push(k.clone());
            }
            unified.insert(k, c);
        }
        let dev_id_to_mac: HashMap<String, String> = devices
            .iter()
            .filter_map(|d| Some((d.id.clone()?, d.mac_address.clone()?.to_uppercase())))
            .collect();
        for (c, detail) in api_clients.iter().zip(details.iter()) {
            let wired = c.type_.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("WIRED"));
            let mac = c.mac_address.clone().or(c.id.clone()).unwrap_or_default();
            sqlx::query(
                r#"INSERT INTO "UnifiClients" ("UnifiConfigId","Hostname","Ip","Mac","IsWired","LastSeenAt") VALUES ($1,$2,$3,$4,$5,$6)
                   ON CONFLICT ("UnifiConfigId","Mac") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(&c.name)
            .bind(&c.ip_address)
            .bind(&mac)
            .bind(wired)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            let mu = mac.to_uppercase();
            if mu.trim().is_empty() {
                continue;
            }
            match unified.get_mut(&mu) {
                Some(u) => {
                    if c.ip_address.is_some() {
                        u.ip_address = c.ip_address.clone();
                    }
                    if c.name.is_some() && (u.hostname.is_none() || u.source == "UniFi") {
                        u.hostname = c.name.clone();
                    }
                    u.is_wired = Some(wired);
                    if u.source == "UniFi" {
                        u.is_connected = true;
                        u.last_seen_at = now;
                    }
                    if u.source == "Mikrotik" {
                        u.source = "Multiple".into();
                    } else if u.source != "Multiple" {
                        u.source = "UniFi".into();
                    }
                    if u.mac_vendor.is_none() {
                        u.mac_vendor = ctx.mac_vendor.lookup(Some(&mac));
                    }
                    if let Some(d) = detail {
                        apply_unifi_detail(u, d, wired, &dev_id_to_mac);
                    }
                }
                None => {
                    let mut n = Client {
                        mac_address: mac.clone(),
                        ip_address: c.ip_address.clone(),
                        hostname: c.name.clone(),
                        source: "UniFi".into(),
                        icon: "unknown".into(),
                        is_wired: Some(wired),
                        is_connected: true,
                        mac_vendor: ctx.mac_vendor.lookup(Some(&mac)),
                        first_seen_at: now,
                        last_seen_at: now,
                        ..Default::default()
                    };
                    if let Some(d) = detail {
                        apply_unifi_detail(&mut n, d, wired, &dev_id_to_mac);
                    }
                    order.push(mu.clone());
                    unified.insert(mu, n);
                }
            }
        }
        for d in &devices {
            let m = d.mac_address.clone().unwrap_or_default().to_uppercase();
            if m.trim().is_empty() || d.name.is_none() {
                continue;
            }
            if let Some(u) = unified.get_mut(&m)
                && u.hostname.is_none()
            {
                u.hostname = d.name.clone();
            }
        }
        let current: HashSet<String> = api_clients
            .iter()
            .map(|c| c.mac_address.clone().or(c.id.clone()).unwrap_or_default().to_uppercase())
            .filter(|m| !m.trim().is_empty())
            .collect();
        for (m, u) in unified.iter_mut() {
            if current.contains(m) || u.source != "UniFi" {
                continue;
            }
            u.is_connected = false;
            u.tx_rate = 0;
            u.rx_rate = 0;
        }
        ctx.ext.polling.unifi_connected_macs.store(Arc::new(current));
        let mut joined: Vec<Client> = vec![];
        for m in &order {
            let Some(c) = unified.get_mut(m) else { continue };
            if c.id == 0 {
                let (id, new) = insert_client(&mut tx, c).await?;
                c.id = id;
                if new && !m.starts_with(SYNTHETIC_MAC_PREFIX) {
                    joined.push(c.clone());
                }
            } else if originals.get(&c.id).is_some_and(|o| !client_eq(o, c)) {
                update_client(&mut tx, c).await?;
            }
        }
        sqlx::query(r#"DELETE FROM "UnifiNetworks" WHERE "UnifiConfigId" = $1"#).bind(cfg.id).execute(&mut *tx).await?;
        for n in &networks {
            sqlx::query(
                r#"INSERT INTO "UnifiNetworks" ("UnifiConfigId","Name","VlanId","Purpose","DhcpEnabled","LastUpdatedAt") VALUES ($1,$2,$3,$4,$5,$6)
                   ON CONFLICT ("UnifiConfigId","Name") DO NOTHING"#,
            )
            .bind(cfg.id)
            .bind(n.name.clone().unwrap_or_default())
            .bind(n.vlan_id)
            .bind(&n.management)
            .bind(n.enabled.unwrap_or(false))
            .bind(Utc::now())
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(r#"UPDATE "UnifiConfigs" SET "LastPolledAt" = $2, "ConnectionStatus" = 'Connected' WHERE "Id" = $1"#)
            .bind(cfg.id)
            .bind(Utc::now())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if cfg.last_polled_at.is_some() && !originals.is_empty() {
            alert_new_clients(ctx, &joined);
        }
        Ok(())
    }

    // ========== Latency ==========

    async fn poll_latency(ctx: &AppCtx) -> anyhow::Result<()> {
        let hosts = sqlx::query_as::<_, MonitoredHost>(r#"SELECT * FROM "MonitoredHosts" WHERE "Enabled""#).fetch_all(&ctx.db).await?;
        if hosts.is_empty() {
            return Ok(());
        }
        let me = &ctx.ext.polling;
        let results = futures::future::join_all(hosts.iter().map(|h| me.ping_host(h))).await;
        let mut qb: QueryBuilder<Postgres> =
            QueryBuilder::new(r#"INSERT INTO "LatencyMeasurements" ("MonitoredHostId","Timestamp","LatencyMs","IsTimeout") "#);
        qb.push_values(results, |mut b, (id, ts, lat)| {
            b.push_bind(id).push_bind(ts).push_bind(lat).push_bind(lat.is_none());
        });
        qb.build().execute(&ctx.db).await?;
        Ok(())
    }

    async fn ping_host(&self, host: &MonitoredHost) -> (Uuid, Ts, Option<f64>) {
        let ts = Utc::now();
        let target: IpAddr = match host.host.parse() {
            Ok(ip) => ip,
            Err(_) => match resolve_cached(&host.host).await {
                Ok(a) if !a.is_empty() => a[0],
                _ => return (host.id, ts, None),
            },
        };
        match crate::services::ping::ping(target, StdDuration::from_secs(3)).await {
            Ok(ms) => (host.id, ts, Some(ms)),
            Err(e) => {
                crate::services::ping::report_failure(&host.host, target, &e);
                (host.id, ts, None)
            }
        }
    }
}

fn apply_unifi_detail(c: &mut Client, d: &crate::services::unifi_api::ClientDetailApi, wired: bool, dev: &HashMap<String, String>) {
    c.rssi = d.rssi;
    c.signal = d.signal;
    c.uptime_seconds = d.uptime;
    c.uplink_device_mac = d.uplink_device_id.as_ref().and_then(|id| dev.get(id).cloned());
    if wired {
        c.wifi_technology = None;
        c.wifi_channel = None;
        c.link_speed_mbps = d.wired_rate_mbps;
    } else {
        c.wifi_technology = d.wifi_technology.clone();
        c.wifi_channel = d.channel;
    }
    if let (Some(tx), Some(rx)) = (d.tx_bytes, d.rx_bytes) {
        let (ptx, prx) = (c.prev_tx_bytes, c.prev_rx_bytes);
        c.tx_bytes = tx;
        c.rx_bytes = rx;
        if ptx > 0 || prx > 0 {
            c.tx_rate = if tx > ptx { (tx - ptx) / 5 } else { 0 };
            c.rx_rate = if rx > prx { (rx - prx) / 5 } else { 0 };
        } else if let (Some(tr), Some(rr)) = (d.tx_rate, d.rx_rate) {
            c.tx_rate = tr;
            c.rx_rate = rr;
        }
        c.prev_tx_bytes = tx;
        c.prev_rx_bytes = rx;
    }
}

fn client_eq(a: &Client, b: &Client) -> bool {
    a.ip_address == b.ip_address
        && a.ipv6_address == b.ipv6_address
        && a.link_local_ipv6 == b.link_local_ipv6
        && a.hostname == b.hostname
        && a.display_name == b.display_name
        && a.icon == b.icon
        && a.mac_vendor == b.mac_vendor
        && a.dhcp_vendor_class == b.dhcp_vendor_class
        && a.source == b.source
        && a.interface == b.interface
        && a.is_wired == b.is_wired
        && a.wifi_technology == b.wifi_technology
        && a.wifi_channel == b.wifi_channel
        && a.link_speed_mbps == b.link_speed_mbps
        && a.rssi == b.rssi
        && a.signal == b.signal
        && a.is_connected == b.is_connected
        && a.tx_rate == b.tx_rate
        && a.rx_rate == b.rx_rate
        && a.tx_bytes == b.tx_bytes
        && a.rx_bytes == b.rx_bytes
        && a.prev_tx_bytes == b.prev_tx_bytes
        && a.prev_rx_bytes == b.prev_rx_bytes
        && a.uptime_seconds == b.uptime_seconds
        && a.uplink_device_mac == b.uplink_device_mac
        && a.last_seen_at == b.last_seen_at
}

pub fn alert_new_clients(ctx: &AppCtx, joined: &[Client]) {
    for c in joined {
        let name = c.hostname.as_deref().unwrap_or(&c.mac_address);
        let mut details = vec![format!("MAC: {}", c.mac_address)];
        if crate::services::net::is_randomized_mac(&c.mac_address) {
            details.push("Private address: may be a known device with a new random MAC".into());
        } else if let Some(v) = &c.mac_vendor {
            details.push(format!("Vendor: {v}"));
        }
        if let Some(i) = &c.interface {
            details.push(format!("Interface: {i}"));
        }
        let at = c.ip_address.as_deref().map(|ip| format!(" ({ip})")).unwrap_or_default();
        // A MAC can never parse as a device id, see AlertEvent::device_id
        ctx.alerts.enqueue("NewClient", format!("New client on the network: {name}{at}"), Some(format!("client:{}", c.mac_address)), Some(details.join("\n")), None, None);
    }
}

/// The client's id, and whether it was really new (another poller may have added it meanwhile).
async fn insert_client(tx: &mut sqlx::Transaction<'_, Postgres>, c: &Client) -> anyhow::Result<(i64, bool)> {
    Ok(sqlx::query_as(
        r#"INSERT INTO "Clients" ("MacAddress","IpAddress","Ipv6Address","LinkLocalIpv6","Hostname","DisplayName","Icon","MacVendor","DhcpVendorClass",
             "Source","Interface","IsWired","WifiTechnology","WifiChannel","LinkSpeedMbps","Rssi","Signal","IsConnected","TxRate","RxRate","TxBytes",
             "RxBytes","PrevTxBytes","PrevRxBytes","UptimeSeconds","UplinkDeviceMac","FirstSeenAt","LastSeenAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22,$23,$24,$25,$26,$27,$28)
           ON CONFLICT ("MacAddress") DO UPDATE SET "LastSeenAt" = EXCLUDED."LastSeenAt" RETURNING "Id", xmax = 0"#,
    )
    .bind(truncate(&c.mac_address, 17))
    .bind(&c.ip_address)
    .bind(&c.ipv6_address)
    .bind(&c.link_local_ipv6)
    .bind(c.hostname.as_deref().map(|s| truncate(s, 200)))
    .bind(&c.display_name)
    .bind(&c.icon)
    .bind(c.mac_vendor.as_deref().map(|s| truncate(s, 200)))
    .bind(c.dhcp_vendor_class.as_deref().map(|s| truncate(s, 100)))
    .bind(&c.source)
    .bind(c.interface.as_deref().map(|s| truncate(s, 50)))
    .bind(c.is_wired)
    .bind(&c.wifi_technology)
    .bind(c.wifi_channel)
    .bind(c.link_speed_mbps)
    .bind(c.rssi)
    .bind(c.signal)
    .bind(c.is_connected)
    .bind(c.tx_rate)
    .bind(c.rx_rate)
    .bind(c.tx_bytes)
    .bind(c.rx_bytes)
    .bind(c.prev_tx_bytes)
    .bind(c.prev_rx_bytes)
    .bind(c.uptime_seconds)
    .bind(&c.uplink_device_mac)
    .bind(c.first_seen_at)
    .bind(c.last_seen_at)
    .fetch_one(&mut **tx)
    .await?)
}

async fn update_client(tx: &mut sqlx::Transaction<'_, Postgres>, c: &Client) -> anyhow::Result<()> {
    sqlx::query(
        r#"UPDATE "Clients" SET "IpAddress"=$2,"Ipv6Address"=$3,"LinkLocalIpv6"=$4,"Hostname"=$5,"Icon"=$6,"MacVendor"=$7,"DhcpVendorClass"=$8,
             "Source"=$9,"Interface"=$10,"IsWired"=$11,"WifiTechnology"=$12,"WifiChannel"=$13,"LinkSpeedMbps"=$14,"Rssi"=$15,"Signal"=$16,
             "IsConnected"=$17,"TxRate"=$18,"RxRate"=$19,"TxBytes"=$20,"RxBytes"=$21,"PrevTxBytes"=$22,"PrevRxBytes"=$23,"UptimeSeconds"=$24,
             "UplinkDeviceMac"=$25,"LastSeenAt"=$26 WHERE "Id"=$1"#,
    )
    .bind(c.id)
    .bind(&c.ip_address)
    .bind(&c.ipv6_address)
    .bind(&c.link_local_ipv6)
    .bind(c.hostname.as_deref().map(|s| truncate(s, 200)))
    .bind(&c.icon)
    .bind(c.mac_vendor.as_deref().map(|s| truncate(s, 200)))
    .bind(c.dhcp_vendor_class.as_deref().map(|s| truncate(s, 100)))
    .bind(&c.source)
    .bind(c.interface.as_deref().map(|s| truncate(s, 50)))
    .bind(c.is_wired)
    .bind(&c.wifi_technology)
    .bind(c.wifi_channel)
    .bind(c.link_speed_mbps)
    .bind(c.rssi)
    .bind(c.signal)
    .bind(c.is_connected)
    .bind(c.tx_rate)
    .bind(c.rx_rate)
    .bind(c.tx_bytes)
    .bind(c.rx_bytes)
    .bind(c.prev_tx_bytes)
    .bind(c.prev_rx_bytes)
    .bind(c.uptime_seconds)
    .bind(&c.uplink_device_mac)
    .bind(c.last_seen_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { s.chars().take(max).collect() }
}

/// Merges polled entries into the device's ARP rows; returns secondary IPv4s per MAC.
fn persist_arp_entries(device: &Device, rows: &mut Vec<ArpEntry>, polled: &[PolledArpEntry], now: Ts) -> CiMap<CiSet> {
    let mut secondary: CiMap<CiSet> = CiMap::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        idx.insert(r.mac_address.to_uppercase(), i);
    }
    let mut seen: HashSet<String> = HashSet::new();
    for p in polled {
        let mac = p.mac_address.to_uppercase();
        seen.insert(mac.clone());
        if p.all_ipv4_addresses.len() > 1 {
            let mut sec = p.all_ipv4_addresses.clone();
            if let Some(ip) = &p.ip_address {
                sec.remove(ip);
            }
            if !sec.is_empty() {
                secondary.insert(&mac, sec);
            }
        }
        match idx.get(&mac) {
            Some(&i) => {
                let e = &mut rows[i];
                e.ip_address = p.ip_address.clone().unwrap_or_default();
                e.ipv6_address = p.ipv6_addresses.clone();
                if p.link_local_ipv6.is_some() {
                    e.link_local_ipv6 = p.link_local_ipv6.clone();
                }
                if device.device_type == "RouterOsRouter" || e.interface.is_none() {
                    e.interface = p.interface.clone();
                }
                e.is_complete = p.is_complete;
                e.last_seen_at = now;
                if p.hostname.is_some() {
                    e.hostname = p.hostname.clone();
                }
            }
            None => {
                idx.insert(mac, rows.len());
                rows.push(ArpEntry {
                    id: 0,
                    device_id: device.id,
                    ip_address: p.ip_address.clone().unwrap_or_default(),
                    mac_address: p.mac_address.clone(),
                    ipv6_address: p.ipv6_addresses.clone(),
                    link_local_ipv6: p.link_local_ipv6.clone(),
                    interface: p.interface.clone(),
                    hostname: p.hostname.clone(),
                    is_complete: p.is_complete,
                    last_seen_at: now,
                });
            }
        }
    }
    for r in rows.iter_mut() {
        if !seen.contains(&r.mac_address.to_uppercase()) {
            r.is_complete = false;
        }
    }
    secondary
}

async fn save_arp_entries(ctx: &AppCtx, device: Uuid, rows: &mut [ArpEntry], originals: &HashMap<i64, ArpEntry>) -> anyhow::Result<()> {
    let mut tx = ctx.db.begin().await?;
    for r in rows.iter_mut() {
        if r.id == 0 {
            r.id = sqlx::query_scalar(
                r#"INSERT INTO "ArpEntries" ("DeviceId","IpAddress","MacAddress","Ipv6Address","LinkLocalIpv6","Interface","Hostname","IsComplete","LastSeenAt")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) RETURNING "Id""#,
            )
            .bind(device)
            .bind(truncate(&r.ip_address, 45))
            .bind(truncate(&r.mac_address, 17))
            .bind(&r.ipv6_address)
            .bind(&r.link_local_ipv6)
            .bind(r.interface.as_deref().map(|s| truncate(s, 50)))
            .bind(r.hostname.as_deref().map(|s| truncate(s, 200)))
            .bind(r.is_complete)
            .bind(r.last_seen_at)
            .fetch_one(&mut *tx)
            .await?;
            continue;
        }
        let Some(o) = originals.get(&r.id) else { continue };
        if o.ip_address == r.ip_address
            && o.ipv6_address == r.ipv6_address
            && o.link_local_ipv6 == r.link_local_ipv6
            && o.interface == r.interface
            && o.hostname == r.hostname
            && o.is_complete == r.is_complete
            && o.last_seen_at == r.last_seen_at
        {
            continue;
        }
        sqlx::query(
            r#"UPDATE "ArpEntries" SET "IpAddress"=$2,"Ipv6Address"=$3,"LinkLocalIpv6"=$4,"Interface"=$5,"Hostname"=$6,"IsComplete"=$7,"LastSeenAt"=$8 WHERE "Id"=$1"#,
        )
        .bind(r.id)
        .bind(truncate(&r.ip_address, 45))
        .bind(&r.ipv6_address)
        .bind(&r.link_local_ipv6)
        .bind(r.interface.as_deref().map(|s| truncate(s, 50)))
        .bind(r.hostname.as_deref().map(|s| truncate(s, 200)))
        .bind(r.is_complete)
        .bind(r.last_seen_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn persist_topology(ctx: &AppCtx, device: &Device, neighbors: &[PolledNeighbor]) -> anyhow::Result<()> {
    if neighbors.is_empty() {
        return Ok(());
    }
    let others: Vec<(Uuid, String, Option<String>)> =
        sqlx::query_as(r#"SELECT "Id","Host","MacAddress" FROM "Devices" WHERE "Id" <> $1"#).bind(device.id).fetch_all(&ctx.db).await?;
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"DELETE FROM "TopologyLinks" WHERE "DeviceId" = $1"#).bind(device.id).execute(&mut *tx).await?;
    for n in neighbors {
        let remote = n
            .remote_ip
            .as_ref()
            .and_then(|ip| others.iter().find(|(_, h, _)| h == ip).map(|o| o.0))
            .or_else(|| {
                n.remote_mac.as_ref().and_then(|m| {
                    others.iter().find(|(_, _, mac)| mac.as_ref().is_some_and(|x| x.eq_ignore_ascii_case(m))).map(|o| o.0)
                })
            });
        sqlx::query(
            r#"INSERT INTO "TopologyLinks" ("DeviceId","LocalInterface","RemoteIdentity","RemoteIp","RemoteInterface","RemotePlatform","RemoteDeviceId","LastSeenAt")
               VALUES ($1,$2,$3,$4,$5,$6,$7,$8)"#,
        )
        .bind(device.id)
        .bind(truncate(&n.local_interface, 50))
        .bind(n.remote_identity.as_deref().map(|s| truncate(s, 200)))
        .bind(n.remote_ip.as_deref().map(|s| truncate(s, 45)))
        .bind(n.remote_interface.as_deref().map(|s| truncate(s, 50)))
        .bind(n.remote_platform.as_deref().map(|s| truncate(s, 50)))
        .bind(remote)
        .bind(Utc::now())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn persist_layer2(ctx: &AppCtx, device: &Device, hosts: &[PolledBridgeHost], vlans: &[PolledVlan]) -> anyhow::Result<()> {
    let now = Utc::now();
    let mut tx = ctx.db.begin().await?;
    sqlx::query(r#"DELETE FROM "BridgeHostEntries" WHERE "DeviceId" = $1"#).bind(device.id).execute(&mut *tx).await?;
    sqlx::query(r#"DELETE FROM "DeviceVlans" WHERE "DeviceId" = $1"#).bind(device.id).execute(&mut *tx).await?;
    if !hosts.is_empty() {
        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(r#"INSERT INTO "BridgeHostEntries" ("DeviceId","MacAddress","Interface","VlanId","LastSeenAt") "#);
        qb.push_values(hosts, |mut b, h| {
            b.push_bind(device.id).push_bind(&h.mac_address).push_bind(truncate(&h.interface, 50)).push_bind(h.vlan_id).push_bind(now);
        });
        qb.build().execute(&mut *tx).await?;
    }
    if !vlans.is_empty() {
        let mut qb: QueryBuilder<Postgres> = QueryBuilder::new(r#"INSERT INTO "DeviceVlans" ("DeviceId","VlanId","Name","TaggedPorts","UntaggedPorts") "#);
        qb.push_values(vlans, |mut b, v| {
            b.push_bind(device.id)
                .push_bind(v.vlan_id)
                .push_bind(v.name.as_deref().map(|s| truncate(s, 50)))
                .push_bind(truncate(&v.tagged_ports.join(","), 1000))
                .push_bind(truncate(&v.untagged_ports.join(","), 1000));
        });
        qb.build().execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn fetch_external_wan_info(cache: &mut WanCache, wan_ip: Option<&str>) {
    let client = reqwest::Client::builder().timeout(StdDuration::from_secs(10)).build().unwrap_or_default();
    if let Ok(r) = client.get("https://ip.leardev.de/as").send().await
        && let Ok(t) = r.text().await
    {
        let t = t.trim().to_string();
        cache.asn = Some(match ASN_RE.captures(&t) {
            Some(c) => c[2].trim().to_string(),
            None => t,
        });
    }
    if let Ok(r) = client.get("https://ip4.leardev.de/ip").send().await
        && let Ok(t) = r.text().await
    {
        cache.public_ipv4 = Some(t.trim().to_string());
    }
    if !cache.ipv6_unreachable {
        match client.get("https://ip6.leardev.de/ip").send().await {
            Ok(r) => {
                if let Ok(t) = r.text().await {
                    cache.public_ipv6 = Some(t.trim().to_string());
                }
            }
            Err(e) if e.is_connect() && format!("{e:?}").contains("NetworkUnreachable") => cache.ipv6_unreachable = true,
            Err(_) => {}
        }
    }
    if let (Some(w), Some(p)) = (wan_ip, cache.public_ipv4.as_deref())
        && w.eq_ignore_ascii_case(p) && !is_cgnat(w)
    {
        cache.public_ipv4 = None;
    }
}

fn is_cgnat(ip: &str) -> bool {
    matches!(ip.parse::<IpAddr>(), Ok(IpAddr::V4(v4)) if v4.octets()[0] == 100 && (64..=127).contains(&v4.octets()[1]))
}

fn router_client_mac(d: &Device) -> String {
    let id = d.id.to_string();
    d.mac_address.clone().unwrap_or_else(|| format!("02:FF:{}:{}:{}:{}", &id[..2], &id[2..4], &id[4..6], &id[6..8])).to_uppercase()
}

fn session_traffic(c: &Client, per: &ClientBytes, router: (i64, i64), router_mac: &str) -> (i64, i64) {
    let (mut tx, mut rx) = (0, 0);
    if let Some(b) = per.get(&c.ip_address.clone().unwrap_or_default().to_lowercase()) {
        tx += b.0;
        rx += b.1;
    }
    if let Some(v6) = c.ipv6_address.as_ref().filter(|v| !v.is_empty()) {
        for ip in v6.split(',').filter(|x| !x.is_empty()) {
            if let Some(b) = per.get(&ip.to_lowercase()) {
                tx += b.0;
                rx += b.1;
            }
        }
    }
    if c.mac_address.eq_ignore_ascii_case(router_mac) {
        tx += router.0;
        rx += router.1;
    }
    (tx, rx)
}

async fn fetch_local_subnets(c: &mut RouterOsClient, lan: &CiSet) -> Subnets {
    let mut out = vec![];
    for cmd in ["/ip/address/print", "/ipv6/address/print"] {
        if let Ok(rows) = c.execute_cached(cmd, read_age::DYNAMIC, &[]).await {
            for a in rows.iter() {
                if !lan.is_empty() && a.get("interface").is_some_and(|i| !lan.contains(i)) {
                    continue;
                }
                if let Some(s) = parse_subnet(a.get("address").map(String::as_str)) {
                    out.push(s);
                }
            }
        }
    }
    out
}

fn ip_bytes(ip: &IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(v) => v.octets().to_vec(),
        IpAddr::V6(v) => v.octets().to_vec(),
    }
}

fn mask_byte(prefix: u32, i: usize) -> u8 {
    let bits_left = (prefix as i64 - (i as i64) * 8).max(0);
    if bits_left >= 8 {
        0xFF
    } else if bits_left == 0 {
        0
    } else {
        ((0xFFu32 << (8 - bits_left)) & 0xFF) as u8
    }
}

pub fn parse_subnet(cidr: Option<&str>) -> Option<(Vec<u8>, u32)> {
    let cidr = cidr?;
    let (ip, prefix) = cidr.split_once('/')?;
    let prefix: u32 = prefix.parse().ok()?;
    let ip: IpAddr = ip.parse().ok()?;
    let mut b = ip_bytes(&ip);
    for (i, x) in b.iter_mut().enumerate() {
        *x &= mask_byte(prefix, i);
    }
    Some((b, prefix))
}

pub fn is_in_local_subnet(ip: &str, subnets: &Subnets) -> bool {
    let Ok(addr) = ip.parse::<IpAddr>() else { return false };
    let b = ip_bytes(&addr);
    subnets.iter().any(|(net, prefix)| {
        net.len() == b.len() && b.iter().enumerate().all(|(i, x)| (x & mask_byte(*prefix, i)) == (net[i] & mask_byte(*prefix, i)))
    })
}

fn is_synthetic_client_ip(ip: &str) -> bool {
    !ip.contains(':')
}

pub fn synthetic_mac_from_ip(ip: &str) -> String {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => {
            let b = v.octets();
            format!("{SYNTHETIC_MAC_PREFIX}{:02X}:{:02X}:{:02X}:{:02X}", b[0], b[1], b[2], b[3])
        }
        Ok(IpAddr::V6(v)) => {
            let b = v.octets();
            format!("02:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", b[0], b[1], b[2], b[3], b[4])
        }
        Err(_) => "02:00:00:00:00:00".into(),
    }
}

pub fn connection_destination_ips(conns: &[Row]) -> Vec<String> {
    conns
        .iter()
        .filter_map(|c| {
            let raw = c.get("dst-address")?;
            if c.contains_key("dst-port") { Some(raw.clone()) } else { parse_address(raw).0 }
        })
        .collect()
}

pub fn parse_address(raw: &str) -> (Option<String>, Option<i32>) {
    if let Some(rest) = raw.strip_prefix('[')
        && let Some(close) = rest.find(']')
    {
        let ip = &rest[..close];
        let after = &rest[close + 1..];
        if let Some(p) = after.strip_prefix(':').and_then(|p| p.parse().ok()) {
            return (Some(ip.to_string()), Some(p));
        }
        return (Some(ip.to_string()), None);
    }
    if raw.matches(':').count() > 1 {
        return (Some(raw.to_string()), None);
    }
    if let Some(i) = raw.rfind(':')
        && i > 0
        && let Ok(p) = raw[i + 1..].parse()
    {
        return (Some(raw[..i].to_string()), Some(p));
    }
    (Some(raw.to_string()), None)
}

pub fn parse_routeros_duration(v: Option<&str>) -> Option<f64> {
    let v = v.filter(|s| !s.trim().is_empty())?;
    let (mut total, mut cur) = (0f64, 0f64);
    let (mut saw_digit, mut saw_unit) = (false, false);
    for c in v.chars() {
        if c.is_ascii_digit() {
            cur = cur * 10.0 + (c as u8 - b'0') as f64;
            saw_digit = true;
            continue;
        }
        if !saw_digit {
            return None;
        }
        let m = match c {
            'w' => 604800.0,
            'd' => 86400.0,
            'h' => 3600.0,
            'm' => 60.0,
            's' => 1.0,
            _ => return None,
        };
        total += cur * m;
        cur = 0.0;
        saw_digit = false;
        saw_unit = true;
    }
    if saw_digit {
        total += cur;
    } else if !saw_unit {
        return None;
    }
    Some(total)
}

/// Pins the certificate of a device's first TLS connection (and keeps the negotiated version
/// current). Only an unpinned device in "Pinned" mode is pinned, so a fingerprint the user trusted in
/// the meantime is never overwritten.
async fn trust_on_first_use(ctx: &AppCtx, device: &mut Device, der: &[u8], version: Option<&str>) -> anyhow::Result<()> {
    if device.tls_version.as_deref() != version {
        sqlx::query(r#"UPDATE "Devices" SET "TlsVersion"=$2 WHERE "Id"=$1"#).bind(device.id).bind(version).execute(&ctx.db).await?;
        device.tls_version = version.map(str::to_string);
    }
    let fingerprint = super::routeros_tls::fingerprint(der);
    if device.tls_certificate.is_none() && device.tls_fingerprint.as_deref() == Some(fingerprint.as_str()) {
        // Pinned from a confirmed test: keep the certificate for its details
        sqlx::query(r#"UPDATE "Devices" SET "TlsCertificate"=$2 WHERE "Id"=$1"#).bind(device.id).bind(der).execute(&ctx.db).await?;
        device.tls_certificate = Some(der.to_vec());
    }
    if !device.use_tls || device.tls_verify_mode != VERIFY_PINNED || device.tls_fingerprint.is_some() {
        return Ok(());
    }
    let now = Utc::now();
    let pinned = sqlx::query(
        r#"UPDATE "Devices" SET "TlsFingerprint"=$2,"TlsPinnedAt"=$3,"TlsPinnedBy"='auto',"TlsCertificate"=$4
           WHERE "Id"=$1 AND "UseTls" AND "TlsVerifyMode"='Pinned' AND "TlsFingerprint" IS NULL"#,
    )
    .bind(device.id)
    .bind(&fingerprint)
    .bind(now)
    .bind(der)
    .execute(&ctx.db)
    .await?
    .rows_affected();
    if pinned > 0 {
        device.tls_fingerprint = Some(fingerprint.clone());
        device.tls_pinned_at = Some(now);
        device.tls_pinned_by = Some("auto".into());
        device.tls_certificate = Some(der.to_vec());
        tracing::info!("Trusted TLS certificate {fingerprint} of device {} on first use", device.name);
    }
    Ok(())
}

#[allow(dead_code)]
fn _assert_dt(_: DateTime<Utc>) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses() {
        assert_eq!(parse_address("1.2.3.4:443"), (Some("1.2.3.4".into()), Some(443)));
        assert_eq!(parse_address("[2001:db8::1]:443"), (Some("2001:db8::1".into()), Some(443)));
        assert_eq!(parse_address("2001:db8::1"), (Some("2001:db8::1".into()), None));
        assert_eq!(parse_routeros_duration(Some("13h41m34s")), Some(49294.0));
        assert_eq!(parse_routeros_duration(Some("")), None);
        assert_eq!(synthetic_mac_from_ip("10.0.0.5"), "02:00:0A:00:00:05");
        let s = vec![parse_subnet(Some("192.168.1.1/24")).unwrap()];
        assert!(is_in_local_subnet("192.168.1.77", &s));
        assert!(!is_in_local_subnet("192.168.2.1", &s));
    }

    #[test]
    fn routeros_duration_parses_seconds() {
        let cases = [
            ("13h41m34s", 49294.0), // idle TCP flow, counting down from tcp-established-timeout
            ("23h59m58s", 86398.0),
            ("1d2h", 93600.0),
            ("9m59s", 599.0),
            ("10s", 10.0),
            ("1w", 604800.0),
            ("0s", 0.0),
            ("30", 30.0), // some builds report bare seconds
        ];
        for (v, expected) in cases {
            assert_eq!(parse_routeros_duration(Some(v)), Some(expected), "{v}");
        }
    }

    #[test]
    fn routeros_duration_invalid_or_absent_is_none() {
        assert_eq!(parse_routeros_duration(None), None);
        for v in ["", "   ", "never", "h30m"] {
            assert_eq!(parse_routeros_duration(Some(v)), None, "{v:?}");
        }
    }

    #[test]
    fn connection_destination_ips_parse_every_address_format() {
        let row = |kv: &[(&str, &str)]| -> Row { kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() };
        let rows = vec![
            row(&[("dst-address", "142.250.185.78:443")]),                  // IPv4 with port
            row(&[("dst-address", "1.1.1.1"), ("dst-port", "53")]),         // separate port field
            row(&[("dst-address", "[2a00:1450:4001:80b::200e]:443")]),      // bracketed IPv6
            row(&[("dst-address", "2606:4700::1111"), ("dst-port", "443")]), // plain IPv6
            row(&[("src-address", "10.0.0.5:51000")]),                      // no destination
        ];
        assert_eq!(
            connection_destination_ips(&rows),
            ["142.250.185.78", "1.1.1.1", "2a00:1450:4001:80b::200e", "2606:4700::1111"]
        );
    }
}
