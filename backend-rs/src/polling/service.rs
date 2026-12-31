//! DevicePollingService: polls every device, UniFi and latency targets every 5 s, keeps the live
//! connection/geo snapshots, writes traffic history and maintains the unified Client table.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::{Duration as StdDuration, Instant};

use arc_swap::ArcSwap;
use chrono::{Duration, Timelike, Utc};
use dashmap::DashMap;
use futures::FutureExt;
use regex::Regex;
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;

use super::dns_names::{CnameAliases, DnsName};
use super::dns_schedule::DnsCacheSchedule;
use super::dto::{ActiveConnectionDto, ActiveGeoCountryDto};
use super::routeros::{RouterOsPoller, fetch_lan_side, interface_from_gateway};
use super::routeros_client::{RouterOsClient, Row, read_age};
use super::routeros_tls::{CertificateChanged, TlsFailure, TlsHandshakeFailed, VERIFY_PINNED};
use super::tplink::TpLinkPoller;
use super::types::*;
use crate::ids::services::{MAX_FORWARDS, NAT_PATHS, NAT_WORDS, PortForward};
use crate::models::{ArpEntry, Client, ClientSession, DEVICE_COLUMNS, Device, DeviceType, MonitoredHost, Ts};
use crate::services::classifier;
use crate::services::modules::ModuleState;
use crate::services::net::{PTR_LOOKUP_GATE, is_link_local_ip, resolve_cached};
use crate::services::session_tracker::{self, Change, Transition};
use crate::services::shared_addresses::SharedAddresses;
use crate::state::AppCtx;

mod clients;
mod connections;
mod unifi;

pub use clients::alert_new_clients;

const POLL_INTERVAL: StdDuration = StdDuration::from_secs(5);
/// How often a device's CPU and memory are stored for the weekly reports, which also take its uptime from them.
pub const METRIC_INTERVAL: StdDuration = StdDuration::from_secs(60);
/// After this long without an answer, what UniFi reported last no longer counts.
const UNIFI_MAX_AGE: StdDuration = StdDuration::from_secs(300);
const DEVICE_POLL_TIMEOUT: StdDuration = StdDuration::from_secs(120);
/// For one ping of an idle client through the router, and for all the router work of verifying them in one
/// poll, which the syncs of the other devices wait for.
const PING_TIMEOUT: StdDuration = StdDuration::from_secs(5);
const PING_BUDGET: StdDuration = StdDuration::from_secs(10);
const MAX_PTR_LOOKUPS_PER_BATCH: usize = 250;
/// With this many addresses looked up, new visitors stay without a name until older ones expire.
const MAX_PTR_REMEMBERED: usize = 50_000;
const PTR_LOOKUP_TIMEOUT: StdDuration = StdDuration::from_secs(5);
/// How long a poll waits for reverse lookups, so that most new peers have their name from the start.
/// The rest are looked up in the background: a server gets new visitors all the time, some with slow DNS.
const PTR_HEAD_START: StdDuration = StdDuration::from_secs(1);
const PING_MISSES_FOR_OFFLINE: i32 = 3;
const MAX_LIVE_CONNECTIONS: usize = 2000;
/// Of these places, so many go to flows with a detection first.
const LIVE_PLACES_FOR_FLAGGED: usize = 500;
/// Visitors of one service, while there are more flows than that.
const MAX_LIVE_PER_SERVICE: usize = 500;
const SYNTHETIC_MAC_PREFIX: &str = "02:00:";
const CONNECTION_PROPLIST: &str = "=.proplist=protocol,src-address,dst-address,src-port,dst-port,reply-src-address,reply-src-port,orig-bytes,repl-bytes,orig-fasttrack-bytes,repl-fasttrack-bytes,tcp-state,timeout,icmp-id";
/// A router lists its connections one by one and gives up when one closes in between.
const CONNECTION_READ_ATTEMPTS: usize = 3;
/// Visitors a poll stores in detail, busiest first. Anyone on the internet can open connections to a published
/// service, and every poll can bring new ones: at one poll per 5 s this is up to 860,000 rows a day, and
/// 350,000 more for the countries of the rest.
const MAX_INBOUND_ROWS_PER_POLL: usize = 50;
/// The same for clients' own connections to peers without a name. Those with a name are always stored.
const MAX_UNNAMED_ROWS_PER_POLL: usize = 500;
/// The application of the traffic beyond that, one row per client, protocol, country and direction.
/// Also named in `VISITS` (ids/services.rs).
const OTHER_CONNECTIONS: &str = "Other connections";
/// The largest of those rows, for visitors and for own connections. The rest are added up without their
/// country: spoofed senders can come from all of them at once.
const MAX_COUNTRY_ROWS_PER_POLL: usize = 20;
/// PostgreSQL takes 65,535 bind parameters per statement; a traffic row has 15.
const TRAFFIC_ROWS_PER_INSERT: usize = 4000;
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
/// How long a name from a reverse lookup is used before it is looked up again
fn ptr_name_lifetime() -> Duration {
    Duration::hours(6)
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

/// A router's open and recently closed flows.
struct LiveConnections {
    at: Ts,
    rows: Arc<Vec<ActiveConnectionDto>>,
    /// Open flows left out of `rows`, by client address, with its MAC.
    unlisted: HashMap<String, (Option<String>, usize)>,
}

/// Bytes of every entry of a router's connection tables when they were last read.
#[derive(Default)]
struct ConnectionBytes {
    by_key: HashMap<String, i64>,
    /// Whether the IPv6 table was ever read. IPv4 always was: without it nothing is remembered.
    ipv6_read: bool,
}

#[derive(Default)]
pub struct PollingService {
    pub routeros: RouterOsPoller,
    tplink: TpLinkPoller,
    running: DashMap<Uuid, Instant>,
    last_poll_time: DashMap<Uuid, Instant>,
    last_poll_start: DashMap<Uuid, Instant>,
    prev_connection_bytes: DashMap<Uuid, ConnectionBytes>,
    pub dns_reverse_map: DashMap<String, DnsName>,
    cname_aliases: CnameAliases,
    /// When an address was last looked up, whether or not it has a name
    ptr_attempted: DashMap<String, Ts>,
    /// Held while a batch of reverse lookups runs
    ptr_batch: Arc<tokio::sync::Mutex<()>>,
    last_ping_time: DashMap<String, Ts>,
    ping_misses: DashMap<String, i32>,
    /// Per device, with the time until which it counts as live
    active_geo: DashMap<Uuid, (Ts, Vec<ActiveGeoCountryDto>)>,
    last_metric: DashMap<Uuid, Instant>,
    active_connections: DashMap<Uuid, LiveConnections>,
    conn_last_active: DashMap<Uuid, HashMap<String, Ts>>,
    closed_connections: DashMap<Uuid, HashMap<String, (Ts, ActiveConnectionDto)>>,
    visited_services: DashMap<Uuid, connections::VisitedServices>,
    last_address_list_poll: DashMap<Uuid, Ts>,
    dns_schedule: DnsCacheSchedule,
    /// What UniFi last reported as connected, and when
    unifi_connected_macs: ArcSwap<Option<(Instant, HashSet<String>)>>,
    /// When a device poll last updated a client (upper-case MAC)
    client_polled: DashMap<String, Instant>,
    started: OnceLock<Instant>,
    wan_cache: tokio::sync::Mutex<WanCache>,
    /// Held while the `Clients` table is loaded, merged and written back.
    pub(crate) client_sync: tokio::sync::Mutex<()>,
    pub network_alerts: crate::services::network_alerts::NetworkAlertState,
}

/// Marks a device's poll as finished however it ends, so the next one can start.
struct RunningPoll(AppCtx, Uuid);

impl Drop for RunningPoll {
    fn drop(&mut self) {
        self.0.ext.polling.running.remove(&self.1);
    }
}

/// Per-client byte deltas for one poll, keyed by lower-cased IP.
type ClientBytes = HashMap<String, (i64, i64)>;

impl PollingService {
    /// Traffic per country of all devices whose last poll is recent.
    pub fn active_geo_countries(&self) -> Vec<ActiveGeoCountryDto> {
        let now = Utc::now();
        let mut all: Vec<ActiveGeoCountryDto> = vec![];
        for e in self.active_geo.iter().filter(|e| e.value().0 >= now) {
            for c in &e.value().1 {
                match all.iter_mut().find(|a| a.country_code == c.country_code) {
                    Some(a) => {
                        a.country_name = a.country_name.take().or_else(|| c.country_name.clone());
                        a.connection_count += c.connection_count;
                        a.tx_bytes += c.tx_bytes;
                        a.rx_bytes += c.rx_bytes;
                    }
                    None => all.push(c.clone()),
                }
            }
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.tx_bytes + a.rx_bytes));
        all
    }

    /// Replaces a device's countries on the live map; they expire when its next polls don't come.
    pub fn publish_geo(&self, device: &Device, countries: Vec<ActiveGeoCountryDto>) {
        let max_age = connection_snapshot_max_age().max(Duration::seconds(3 * device.polling_interval_seconds as i64));
        self.active_geo.insert(device.id, (Utc::now() + max_age, countries));
    }

    /// Replaces a device's live connection snapshot (demo mode feeds this instead of a router).
    pub fn publish_connections(&self, device: Uuid, rows: Vec<ActiveConnectionDto>) {
        self.active_connections.insert(device, LiveConnections { at: Utc::now(), rows: Arc::new(rows), unlisted: HashMap::new() });
    }

    /// The address and MAC of clients with open flows that [`Self::active_connections`] has no room for, and how many.
    pub fn unlisted_connections(&self) -> Vec<(String, Option<String>, usize)> {
        let cutoff = Utc::now() - connection_snapshot_max_age();
        let of_device = |l: &LiveConnections| l.unlisted.iter().map(|(ip, (mac, n))| (ip.clone(), mac.clone(), *n)).collect::<Vec<_>>();
        self.active_connections.iter().filter(|e| e.at >= cutoff).flat_map(|e| of_device(&e)).collect()
    }

    pub fn active_connections(&self) -> Vec<ActiveConnectionDto> {
        let cutoff = Utc::now() - connection_snapshot_max_age();
        let mut all: Vec<ActiveConnectionDto> = self
            .active_connections
            .iter()
            .filter(|e| e.at >= cutoff)
            .flat_map(|e| e.rows.iter().cloned().collect::<Vec<_>>())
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
        let started = *ctx.ext.polling.started.get_or_init(Instant::now);
        // Side by side: a slow UniFi console or latency target doesn't delay the devices
        tokio::join!(
            Self::repeat(&ctx, "UniFi", |c| async move {
                Self::poll_unifi(&c).await;
                Ok(())
            }),
            Self::repeat(&ctx, "stale client", move |c| async move { Self::expire_stale_clients(&c, started.elapsed()).await }),
            Self::repeat(&ctx, "latency", |c| async move { Self::poll_latency(&c).await }),
            Self::repeat(&ctx, "device", |c| async move { Self::start_device_polls(&c).await.map(drop) }),
        );
    }

    async fn repeat<F: Future<Output = anyhow::Result<()>> + Send + 'static>(ctx: &AppCtx, what: &str, poll: impl Fn(AppCtx) -> F) {
        loop {
            // A task of its own, so a panic ends only this round
            match tokio::spawn(poll(ctx.clone())).await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => tracing::error!("Error during {what} polling: {e:#}"),
                Err(e) => tracing::error!("{what} polling crashed: {e}"),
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

    /// Starts a poll of every device that is due and not being polled already, without waiting for them.
    pub async fn start_device_polls(ctx: &AppCtx) -> anyhow::Result<Vec<tokio::task::JoinHandle<()>>> {
        let me = &ctx.ext.polling;
        let devices = sqlx::query_as::<_, Device>(sqlx::AssertSqlSafe(format!(r#"SELECT {DEVICE_COLUMNS} FROM "Devices""#))).fetch_all(&ctx.db).await?;
        ctx.modules.get().await;
        me.prune_removed(ctx, &devices.iter().map(|d| d.id).collect());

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
            let running = RunningPoll(ctx.clone(), d.id);
            handles.push(tokio::spawn(async move {
                let ctx = &running.0;
                Self::supervise(ctx, d.id, DEVICE_POLL_TIMEOUT, Self::poll_device_own_scope(ctx, d.id)).await;
            }));
        }
        Ok(handles)
    }

    /// Runs a device's poll; one that hangs or panics is recorded on the device like any other failure.
    pub async fn supervise(ctx: &AppCtx, id: Uuid, limit: StdDuration, poll: impl Future<Output = anyhow::Result<()>>) {
        let failure = match std::panic::AssertUnwindSafe(tokio::time::timeout(limit, poll)).catch_unwind().await {
            Ok(Ok(Ok(()))) => return,
            // Failures of the device itself were recorded by then: this is the database
            Ok(Ok(Err(e))) => {
                tracing::warn!("Device {id}: poll task failed unexpectedly: {e:#}");
                return;
            }
            Ok(Err(_)) => anyhow::anyhow!("The poll timed out after {} seconds", limit.as_secs()),
            Err(_) => anyhow::anyhow!("The poll crashed; see the server log"),
        };
        tracing::warn!("Device {id}: {failure}");
        let recorded = async {
            match crate::api::devices::load_device(ctx, id).await? {
                Some(mut device) => Self::record_failure(ctx, &mut device, failure).await,
                None => Ok(()),
            }
        };
        if let Err(e) = recorded.await {
            tracing::warn!("Device {id}: could not save its state: {e:#}");
        }
    }

    fn prune_removed(&self, ctx: &AppCtx, known: &HashSet<Uuid>) {
        self.active_connections.retain(|k, _| known.contains(k));
        self.closed_connections.retain(|k, _| known.contains(k));
        self.conn_last_active.retain(|k, _| known.contains(k));
        self.visited_services.retain(|k, _| known.contains(k));
        self.prev_connection_bytes.retain(|k, _| known.contains(k));
        self.last_poll_time.retain(|k, _| known.contains(k));
        self.last_metric.retain(|k, _| known.contains(k));
        self.active_geo.retain(|k, _| known.contains(k));
        self.last_poll_start.retain(|k, _| known.contains(k));
        self.dns_schedule.retain_devices(known);
        self.network_alerts.retain_devices(known);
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
        match Self::poll_device_inner(ctx, device).await {
            Ok(t) => Ok(t),
            Err(e) => {
                Self::record_failure(ctx, device, e).await?;
                Ok(vec![])
            }
        }
    }

    /// Stores why a poll failed as the device's state, and alerts.
    async fn record_failure(ctx: &AppCtx, device: &mut Device, e: anyhow::Error) -> anyhow::Result<()> {
        let me = &ctx.ext.polling;
        let prev_status = device.status.clone();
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
        Self::save_device(ctx, device).await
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
        if device.device_type.is_switch_without_arp() {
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
        let result = match device.device_type {
            DeviceType::RouterOsRouter | DeviceType::RouterOsSwitch => me.routeros.poll(&pctx).await?,
            DeviceType::TpLinkSwitch => me.tplink.poll(&pctx).await?,
            DeviceType::SwitchOsSwitch => super::swos::poll(&pctx).await?,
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
        let secondary = persist_arp_entries(device, &mut arps, &result.arp_entries, &ctx.ext.shared_addresses, now);

        if device.device_type == DeviceType::RouterOsRouter && modules.security() {
            ctx.ext.ids.observe_arp(ctx, device.id, &result.arp_entries, &result.ipv6_neighbors, now);
        }
        if device.device_type == DeviceType::RouterOsRouter {
            ctx.ext.shared_addresses.observe(&result.arp_entries, now);
            crate::services::network_alerts::ip_conflict::evaluate(ctx, device, &result.arp_entries, now).await;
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
        if device.device_type.is_routeros() {
            let shared = me.routeros.connection(device, &password).await?;
            let dns_enrichment = crate::services::settings::get_bool(&ctx.db, crate::api::settings::DNS_ENRICHMENT_KEY, true).await?;
            let read_dns = dns_enrichment && (modules.needs_flow_details() || modules.clients());
            {
                let mut c = shared.lock().await;
                let read_security = device.device_type == DeviceType::RouterOsRouter && modules.security();
                // After a start, the port forwards come first: they tell late answers of a service from its own connections
                if read_security && !me.last_address_list_poll.contains_key(&device.id) {
                    me.poll_security_config(ctx, &mut c, device).await;
                    c.ensure_usable()?;
                }
                (per_client, subnets, router_own) =
                    me.poll_connections(ctx, &mut c, device, &result.lan_interfaces, &result.own_ip_addresses, &ip_to_mac, elapsed, &modules, read_dns).await;
                c.ensure_usable()?;
                if read_security {
                    me.poll_security_config(ctx, &mut c, device).await;
                    c.ensure_usable()?;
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
        // A device that is back gets one at once, so the report sees when
        if prev_status != "Online" || me.last_metric.get(&device.id).is_none_or(|t| t.elapsed() >= METRIC_INTERVAL) {
            sqlx::query(r#"INSERT INTO "DeviceMetrics" ("DeviceId","Timestamp","CpuUsage","MemoryUsed") VALUES ($1,now(),$2,$3)"#)
                .bind(device.id)
                .bind(result.cpu_usage)
                .bind(result.memory_used)
                .execute(&ctx.db)
                .await?;
            me.last_metric.insert(device.id, Instant::now());
        }
        ctx.hub.metrics_updated(device.id);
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
        let mut rows = match c.execute_optional("/ip/dns/cache/all/print", &[DNS_PROPLIST]).await {
            Ok(r) => r,
            Err(err) if !err.to_string().starts_with("Command error") => {
                tracing::debug!("Failed to poll DNS cache/all (non-critical): {err}");
                Vec::new()
            }
            Err(err) => {
                tracing::debug!("Failed to poll DNS cache/all, falling back to cache (non-critical): {err}");
                c.execute_optional("/ip/dns/cache/print", &[DNS_PROPLIST]).await.unwrap_or_else(|err| {
                    tracing::debug!("Failed to poll DNS cache (non-critical): {err}");
                    Vec::new()
                })
            }
        };
        match c.execute_optional("/ip/dns/static/print", &[DNS_PROPLIST]).await {
            Ok(r) => rows.extend(r),
            Err(err) => tracing::debug!("Failed to poll DNS static (non-critical): {err}"),
        }
        for (ip, name) in self.cname_aliases.resolve_dump(&rows, Instant::now()) {
            self.dns_reverse_map.insert(ip, name);
        }
    }

    async fn poll_security_config(&self, ctx: &AppCtx, c: &mut RouterOsClient, device: &Device) {
        let now = Utc::now();
        if self.last_address_list_poll.get(&device.id).is_some_and(|l| now - *l < address_list_poll_interval()) {
            return;
        }
        self.last_address_list_poll.insert(device.id, now);
        self.poll_port_forwards(ctx, c, device).await;
        self.poll_address_lists(ctx, c, device, now).await;
    }

    async fn poll_address_lists(&self, ctx: &AppCtx, c: &mut RouterOsClient, device: &Device, now: Ts) {
        let words = ["?dynamic=true", "=.proplist=list,address,dynamic,timeout,comment"];
        let mut rows = match c.execute_optional("/ip/firewall/address-list/print", &words).await {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!("Device {}: address-list poll failed: {e}", device.name);
                return;
            }
        };
        if let Ok(r6) = c.execute_optional("/ipv6/firewall/address-list/print", &words).await {
            rows.extend(r6);
        }
        ctx.ext.ids.observe_address_lists(ctx, device.id, &rows, now);
        let mut tables: HashMap<String, Vec<Row>> = HashMap::new();
        for path in crate::ids::router_state::PATHS {
            if let Ok(t) = c.execute_optional(path, &[]).await {
                tables.insert(path.to_string(), t);
            }
        }
        ctx.ext.ids.observe_router_config(device.id, &device.name, &tables, now);
    }

    async fn poll_port_forwards(&self, ctx: &AppCtx, c: &mut RouterOsClient, device: &Device) {
        let (mut rules, mut failed) = (vec![], false);
        for path in NAT_PATHS {
            match c.execute_optional(path, NAT_WORDS).await {
                Ok(r) => rules.extend(r),
                // A router without IPv6 has no such menu
                Err(e) if path.starts_with("/ipv6/") && e.to_string().starts_with("Command error") => {}
                Err(e) => {
                    tracing::debug!("Device {}: port forward poll failed: {e}", device.name);
                    failed = true;
                }
            }
        }
        if !failed {
            let lan = fetch_lan_side(c, device).await;
            let forwards = PortForward::parse(&rules, &lan.interfaces, &lan.lists, &lan.wan_lists);
            let at_limit = forwards.len() == MAX_FORWARDS;
            let before = ctx.ext.ids.observe_port_forwards(device.id, forwards);
            if at_limit && before.is_none_or(|b| b.len() < MAX_FORWARDS) {
                tracing::warn!("Device {}: only {MAX_FORWARDS} of its port forwards are kept", device.name);
            }
        }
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

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { s.chars().take(max).collect() }
}

/// Merges polled entries into the device's ARP rows; returns secondary IPv4s per MAC.
fn persist_arp_entries(device: &Device, rows: &mut Vec<ArpEntry>, polled: &[PolledArpEntry], shared: &SharedAddresses, now: Ts) -> CiMap<CiSet> {
    let mut secondary: CiMap<CiSet> = CiMap::new();
    let mut idx: HashMap<String, usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        idx.insert(r.mac_address.to_uppercase(), i);
    }
    let mut seen: HashSet<String> = HashSet::new();
    for p in polled {
        let mac = p.mac_address.to_uppercase();
        seen.insert(mac.clone());
        let is_taken = |ip: &str| polled.iter().any(|o| o.is_complete && !o.mac_address.eq_ignore_ascii_case(&mac) && o.all_ipv4_addresses.contains(ip));
        let ip_address = shared.own_address(p, idx.get(&mac).map(|&i| rows[i].ip_address.as_str()), is_taken).unwrap_or_default();
        let mut sec = p.all_ipv4_addresses.clone();
        sec.remove(&ip_address);
        if !sec.is_empty() {
            secondary.insert(&mac, sec);
        }
        match idx.get(&mac) {
            Some(&i) => {
                let e = &mut rows[i];
                e.ip_address = ip_address;
                e.ipv6_address = p.ipv6_addresses.clone();
                if p.link_local_ipv6.is_some() {
                    e.link_local_ipv6 = p.link_local_ipv6.clone();
                }
                if device.device_type == DeviceType::RouterOsRouter || e.interface.is_none() {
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
                    ip_address,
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
    let client = reqwest::Client::builder()
        .timeout(StdDuration::from_secs(10))
        .user_agent(crate::services::net::USER_AGENT.as_str())
        .build()
        .unwrap_or_default();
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

/// The networks behind the router's LAN interfaces: its own, and those that static routes lead to.
async fn fetch_local_subnets(c: &mut RouterOsClient, lan: &CiSet) -> Subnets {
    let mut out = vec![];
    for cmd in ["/ip/address/print", "/ipv6/address/print"] {
        if let Ok(rows) = c.execute_cached(cmd, read_age::DYNAMIC, &[]).await {
            for a in rows.iter() {
                if !lan.is_empty() && a.get("interface").is_some_and(|i| !lan.contains(i)) {
                    continue;
                }
                out.extend(address_subnets(a));
            }
        }
    }
    // Without knowing the LAN's interfaces, a route could as well lead to another site
    if !lan.is_empty() {
        for cmd in ["/ip/route/print", "/ipv6/route/print"] {
            if let Ok(rows) = c.execute_cached(cmd, read_age::DYNAMIC, STATIC_ROUTES).await {
                out.extend(rows.iter().filter_map(|r| routed_subnet(r, lan)));
            }
        }
    }
    out
}

/// Not all routes: a router can have the whole internet's from BGP.
const STATIC_ROUTES: &[&str] = &["?static=true", "?active=true", "=.proplist=dst-address,gateway,immediate-gw,gateway-status,active"];
/// Shorter ones are a way to the internet (`0.0.0.0/1`, `2000::/3`), not a network.
const MIN_ROUTED_PREFIX: u32 = 8;

/// The network an address of the router is in and, when it is a point-to-point one (`203.0.113.1/32 network=203.0.113.10`),
/// the host at the other end.
fn address_subnets(address: &Row) -> impl Iterator<Item = (Vec<u8>, u32)> {
    let off = |k: &str| address.get(k).is_some_and(|v| v == "true" || v == "yes");
    let own = if off("disabled") || off("invalid") { None } else { parse_subnet(address.get("address").map(String::as_str)) };
    let peer = own.as_ref().filter(|(net, prefix)| *prefix as usize == net.len() * 8).and_then(|_| address.get("network")?.parse::<IpAddr>().ok());
    own.into_iter().chain(peer.map(|ip| (ip_bytes(&ip), if ip.is_ipv4() { 32 } else { 128 })))
}

/// The network behind another router in the LAN.
fn routed_subnet(route: &Row, lan: &CiSet) -> Option<(Vec<u8>, u32)> {
    route.get("active").filter(|a| *a == "true" || *a == "yes")?;
    let get = |k: &str| route.get(k).filter(|v| !v.is_empty());
    // RouterOS 6 has `10.0.0.2 reachable via  bridge` instead of `10.0.0.2%bridge`
    let hops = get("immediate-gw").or_else(|| get("gateway-status")).or_else(|| get("gateway"))?;
    let in_lan = |hop: &str| {
        let interface = hop.split_once(" via ").map_or_else(|| interface_from_gateway(Some(&hop.to_string())), |(_, i)| Some(i.trim().to_string()));
        interface.is_some_and(|i| lan.contains(&i))
    };
    parse_subnet(get("dst-address").map(String::as_str)).filter(|(_, prefix)| *prefix >= MIN_ROUTED_PREFIX && hops.split(',').all(in_lan))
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

/// Reads a connection table, again when a connection that closed meanwhile ended the listing early.
async fn read_connections(c: &mut RouterOsClient, command: &str) -> anyhow::Result<Vec<Row>> {
    let mut attempt = 1;
    loop {
        match c.execute_words(command, &[CONNECTION_PROPLIST]).await {
            Err(e) if is_vanished_item(&e) && attempt < CONNECTION_READ_ATTEMPTS => attempt += 1,
            Err(e) => return Err(e),
            Ok(mut rows) => {
                // The API shortens this one state; everything after this uses the name in MikroTik's documentation
                for state in rows.iter_mut().filter_map(|r| r.get_mut("tcp-state")).filter(|s| *s == "syn-recv") {
                    *state = "syn-received".into();
                }
                return Ok(rows);
            }
        }
    }
}

fn is_vanished_item(e: &anyhow::Error) -> bool {
    e.to_string().contains("no such item")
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

    fn row(fields: &[(&str, &str)]) -> Row {
        fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn addresses_that_are_off_have_no_network_and_point_to_point_ones_have_a_peer() {
        let local = |fields: &[(&str, &str)], ip: &str| is_in_local_subnet(ip, &address_subnets(&row(fields)).collect());
        let host = [("address", "203.0.113.1/32"), ("network", "203.0.113.10")];
        assert!(local(&host, "203.0.113.10") && local(&host, "203.0.113.1") && !local(&host, "203.0.113.11"));
        assert!(local(&[("address", "2001:db8::1/128"), ("network", "2001:db8::10")], "2001:db8::10"));
        let network = [("address", "10.0.0.1/24"), ("network", "10.0.0.0"), ("disabled", "false"), ("invalid", "false")];
        assert!(local(&network, "10.0.0.7"));
        for off in ["disabled", "invalid"] {
            assert!(!local(&[("address", "10.0.0.1/24"), (off, "true")], "10.0.0.7"), "{off}");
            assert!(!local(&[host[0], host[1], (off, "true")], "203.0.113.10"), "{off}");
        }
    }

    #[test]
    fn networks_behind_a_router_in_the_lan_are_local() {
        let mut lan = CiSet::new();
        lan.insert("bridge");
        let is_local = |fields: &[(&str, &str)]| {
            let base = [("dst-address", "10.70.0.0/16"), ("gateway", "10.0.0.2"), ("active", "true")];
            routed_subnet(&row(&[&base[..], fields].concat()), &lan).is_some()
        };
        assert!(is_local(&[("immediate-gw", "10.0.0.2%bridge")]));
        assert!(is_local(&[("dst-address", "2001:db8:70::/64"), ("gateway", "fe80::2%bridge")]));
        // RouterOS 6
        assert!(is_local(&[("gateway-status", "10.0.0.2 reachable via  bridge")]));
        assert!(!is_local(&[("gateway-status", "10.0.0.2 reachable via  ether1")]));
        for (why, fields) in [
            ("another site", ("immediate-gw", "10.255.0.2%wireguard1")),
            ("one of two ways leads to another site", ("immediate-gw", "10.0.0.2%bridge,10.255.0.2%wireguard1")),
            ("no interface given", ("immediate-gw", "10.0.0.2")),
            ("not in use", ("active", "false")),
        ] {
            assert!(!is_local(&[("immediate-gw", "10.0.0.2%bridge"), fields]), "{why}");
        }
        for internet in ["0.0.0.0/0", "0.0.0.0/1", "::/0", "2000::/3"] {
            assert!(!is_local(&[("immediate-gw", "10.0.0.2%bridge"), ("dst-address", internet)]), "{internet}");
        }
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
