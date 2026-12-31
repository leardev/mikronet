//! Intrusion detection: connection rules, DNS/log/ARP detectors, threat intel and incidents.

use std::collections::{HashMap, HashSet};
use std::collections::hash_map::Entry;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use arc_swap::ArcSwap;
use chrono::{Duration, Utc};
use parking_lot::Mutex;
use serde_json::json;
use uuid::Uuid;

pub mod analyzers;
pub mod models;
pub mod rules;
pub mod services;
pub mod threat_intel;

use analyzers::{ArpAnalyzer, ClientRef, DnsAnalyzer, RouterLogAnalyzer};
use models::*;
use rules::{EvalCtx, FlowFacts, IdsRuleSet, IdsRuleStore, client_key_of};
use services::{PortForward, PublicServices};
use threat_intel::{ThreatIntel, ThreatLookup};

use crate::models::{IdsIncident, IdsSuppression, Ts};

/// Comma-separated RouterOS address-list name patterns the IDS watches (overrides the rule default).
pub const ADDRESS_LISTS_SETTING: &str = "ids.addressLists";
use crate::polling::dto::ActiveConnectionDto;
use crate::polling::routeros_client::Row;
use crate::polling::types::{Ipv6Neighbors, PolledArpEntry};
use crate::services::alerts::AlertEvent;
use crate::services::router_logs::RouterLogEntry;
use crate::state::AppCtx;

pub mod router_state {
    pub const PATHS: &[&str] = &["/ip/service/print", "/ip/socks/print", "/ip/proxy/print", "/tool/bandwidth-server/print", "/ip/upnp/print", "/user/print"];
}

const MAX_EVIDENCE: usize = 50;
/// How many incidents can be open before new ones of severity info, warning and critical are dropped, so that the less
/// severe ones can't crowd out the others. Critical ones need a limit, too: a client can raise one for every domain on a
/// blocklist.
const MAX_OPEN: [usize; 3] = [4000, 5000, 7500];
/// The same for those caused from the internet, which are counted on their own: hosts there choose the addresses and
/// ports their connections use, so they can raise any number of incidents.
const MAX_OPEN_FROM_OUTSIDE: [usize; 3] = [1000, 2500, 5000];

fn is_from_outside(rule_id: &str, inbound: Option<bool>, peer_ip: &Option<String>) -> bool {
    // Failed logins name a peer only when they come from the internet
    inbound == Some(true) || (rule_id == rule_ids::LOGIN_FAILURE && peer_ip.is_some())
}

fn quiet_period() -> Duration {
    Duration::minutes(10)
}

/// How long after its last sighting an incident about traffic from the internet is continued instead of recorded
/// again. Visitors of a quiet service come every now and then; each would be an incident of its own.
fn reopen_period() -> Duration {
    Duration::hours(6)
}

/// How long after its last sighting a new incident that can't be stored is kept.
fn unsaved_period() -> Duration {
    Duration::hours(1)
}

#[derive(Clone)]
struct OpenIncident {
    db_id: i64,
    key: String,
    rule_id: String,
    severity: i32,
    notified_severity: i32,
    title: String,
    detail: String,
    device_id: Option<Uuid>,
    client_key: Option<String>,
    client_ip: Option<String>,
    client_mac: Option<String>,
    peer_ip: Option<String>,
    peer_domain: Option<String>,
    protocol: Option<String>,
    port: Option<i32>,
    source_port: Option<i32>,
    inbound: Option<bool>,
    first_seen: Ts,
    last_seen: Ts,
    last_written: Ts,
    hits: i32,
    peak: Option<f64>,
    evidence: Vec<IdsEvidence>,
    dirty: bool,
    significant: bool,
    suppressed: bool,
}

impl OpenIncident {
    /// Continues an incident that was resolved a while ago.
    fn resume(&mut self, old: &IdsIncident) {
        self.db_id = old.id;
        self.first_seen = old.first_seen_at;
        self.hits = self.hits.saturating_add(old.hit_count);
        if old.severity > self.severity {
            self.severity = old.severity;
            self.title = old.title.clone();
            self.detail = old.detail.clone();
        }
        if old.peak_metric > self.peak {
            self.peak = old.peak_metric;
            self.evidence = deserialize_evidence(old.evidence_json.as_deref());
        }
    }
}

/// An incident that is due to be stored.
struct Write {
    inc: OpenIncident,
    resolve: bool,
    /// The severity the last alert was about.
    notified: i32,
    resumed: bool,
}

#[derive(Default)]
struct Roster {
    service_accounts: HashSet<String>,
    infrastructure_ips: HashSet<String>,
    address_list_patterns: Option<Vec<String>>,
}

#[derive(Default)]
struct Inner {
    open: HashMap<String, OpenIncident>,
    live: HashMap<Uuid, (Ts, Arc<Vec<IdsFinding>>)>,
    flow_first_seen: HashMap<Uuid, HashMap<String, Ts>>,
    /// How many of the open incidents were caused from the internet. None: to be counted, as some were removed or loaded.
    open_from_outside: Option<usize>,
    /// The highest limit of open incidents that was logged as reached: the network's own, and from the internet.
    cap_warned: [usize; 2],
}

pub struct IdsService {
    pub rules: IdsRuleStore,
    pub intel: ThreatIntel,
    dns: DnsAnalyzer,
    log: RouterLogAnalyzer,
    arp: ArpAnalyzer,
    inner: Mutex<Inner>,
    write_gate: tokio::sync::Mutex<()>,
    suppressions: ArcSwap<Vec<IdsMute>>,
    public_services: ArcSwap<PublicServices>,
    /// Per router, as last read; none until that worked
    port_forwards: Mutex<HashMap<Uuid, Arc<Vec<PortForward>>>>,
    roster: ArcSwap<Roster>,
    loaded: std::sync::atomic::AtomicBool,
}

pub struct LiveFinding {
    pub finding: IdsFinding,
    pub incident_id: Option<i64>,
}

pub fn deserialize_evidence(json: Option<&str>) -> Vec<IdsEvidence> {
    json.filter(|j| !j.is_empty()).and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default()
}

fn clip(s: &Option<String>, max: usize) -> Option<String> {
    s.as_ref().map(|v| v.chars().filter(|c| *c != '\0').take(max).collect())
}

impl IdsService {
    pub fn new(rules_file: Option<String>, geoip_path: Option<&str>) -> Self {
        IdsService {
            rules: IdsRuleStore::new(rules_file),
            intel: ThreatIntel::new(geoip_path),
            dns: DnsAnalyzer::default(),
            log: RouterLogAnalyzer::default(),
            arp: ArpAnalyzer::default(),
            inner: Mutex::new(Inner::default()),
            write_gate: tokio::sync::Mutex::new(()),
            suppressions: ArcSwap::from_pointee(vec![]),
            public_services: ArcSwap::from_pointee(PublicServices::new()),
            port_forwards: Mutex::default(),
            roster: ArcSwap::from_pointee(Roster::default()),
            loaded: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn address_list_patterns(&self) -> Vec<String> {
        self.roster
            .load()
            .address_list_patterns
            .clone()
            .unwrap_or_else(|| self.rules.current().params(rule_ids::ADDRESS_LIST).strings("patterns").to_vec())
    }

    pub fn resolve_ip(ctx: &AppCtx, ip: &str) -> ClientRef {
        match ctx.clients.current().find_ip(Some(ip)) {
            Some(c) => ClientRef { key: c.mac.clone(), mac: Some(c.mac.clone()), label: c.name.clone() },
            None => ClientRef { key: ip.to_string(), mac: None, label: ip.to_string() },
        }
    }

    pub fn resolve_mac(ctx: &AppCtx, mac: &str) -> ClientRef {
        let mac = mac.to_uppercase();
        let label = ctx.clients.current().find_mac(Some(&mac)).map(|c| c.name.clone()).unwrap_or_else(|| mac.clone());
        ClientRef { key: mac.clone(), mac: Some(mac), label }
    }

    pub fn client_name(ctx: &AppCtx, mac_or_key: Option<&str>, ip: Option<&str>) -> Option<String> {
        ctx.clients.current().resolve(mac_or_key, ip).map(|c| c.name.clone())
    }

    // ── sources ──

    pub fn evaluate_connections(&self, ctx: &AppCtx, device: Uuid, rows: &[ActiveConnectionDto], now: Ts) -> HashSet<String> {
        let first_seen: HashMap<String, Ts> = {
            let mut g = self.inner.lock();
            let prev = g.flow_first_seen.remove(&device).unwrap_or_default();
            let fs: HashMap<String, Ts> = rows.iter().map(|c| (c.id.clone(), prev.get(&c.id).copied().unwrap_or(now))).collect();
            g.flow_first_seen.insert(device, fs.clone());
            fs
        };
        let set = self.rules.current();
        let dir = ctx.clients.current();
        let label_of = |c: &ActiveConnectionDto| {
            c.client_name
                .clone()
                .or_else(|| dir.resolve(c.client_mac.as_deref(), Some(&c.client_ip)).map(|x| x.name.clone()))
                .unwrap_or_else(|| c.client_ip.clone())
        };
        let first_seen_of = |id: &str| first_seen.get(id).copied();
        let findings = Arc::new(evaluate_connection_rules(&set, &self.intel, &self.public_services.load(), rows, now, &label_of, &first_seen_of));
        self.inner.lock().live.insert(device, (now, findings.clone()));
        let mut flagged = HashSet::new();
        for f in findings.iter() {
            if self.is_suppressed(f, now) {
                continue;
            }
            flagged.extend(f.flow_ids.iter().cloned());
            if f.persist {
                let mut g = self.inner.lock();
                Self::fold(&mut g, f, now);
            }
        }
        flagged
    }

    pub fn observe_dns_query(&self, ctx: &AppCtx, ip: &str, domain: &str, qtype: &str) {
        let now = Utc::now();
        let set = self.rules.current();
        let f = self.dns.observe(&set, &self.intel, &|ip| Self::resolve_ip(ctx, ip), ip, domain, qtype, now);
        self.report(f, now);
    }

    pub fn observe_router_log(&self, ctx: &AppCtx, e: &RouterLogEntry) {
        let set = self.rules.current();
        let roster = self.roster.load();
        let f = self.log.observe(&set, &|ip| Self::resolve_ip(ctx, ip), &|u| roster.service_accounts.contains(&u.to_lowercase()), e);
        self.report(f, e.timestamp);
    }

    pub fn observe_arp(&self, ctx: &AppCtx, device: Uuid, entries: &[PolledArpEntry], neighbors: &Ipv6Neighbors, now: Ts) {
        let set = self.rules.current();
        let roster = self.roster.load();
        let severity = set.severity_of(rule_ids::ARP_MULTI_IP, WARNING);
        let is_shared = |ip: &str| ctx.ext.shared_addresses.contains(ip);
        let is_expected = |ip: &str| is_shared(ip) || self.is_address_muted(rule_ids::ARP_MULTI_IP, severity, ip, now);
        let mut f = self.arp.observe(&set, device, entries, &roster.infrastructure_ips, &|m| Self::resolve_mac(ctx, m), &is_expected, now);
        f.extend(self.arp.observe_ipv6(&set, device, neighbors, &roster.infrastructure_ips, &|m| Self::resolve_mac(ctx, m), now));
        // The address of a managed device in a network or range that is too large must not go unnoticed
        let may_move = |ip: &str| is_shared(ip) && (!roster.infrastructure_ips.contains(&ip.to_lowercase()) || ctx.ext.shared_addresses.is_listed_alone(ip));
        f.retain(|f| f.rule_id != rule_ids::ARP_CONFLICT || !f.client_ip.as_deref().is_some_and(may_move));
        self.report(f, now);
    }

    /// Whether a mute covers what this rule finds about a client address, whichever host has it.
    fn is_address_muted(&self, rule: &str, severity: i32, ip: &str, now: Ts) -> bool {
        let mut f = IdsFinding::new(String::new(), rule, severity, "", "");
        f.client_ip = Some(ip.to_string());
        self.is_suppressed(&f, now)
    }

    pub fn observe_address_lists(&self, ctx: &AppCtx, device: Uuid, rows: &[Row], now: Ts) {
        let f = analyzers::address_lists(device, rows, &self.address_list_patterns(), &|ip| Self::resolve_ip(ctx, ip), now);
        self.report(f, now);
    }

    pub fn observe_router_config(&self, device: Uuid, name: &str, tables: &HashMap<String, Vec<Row>>, now: Ts) {
        let set = self.rules.current();
        let p = set.params(rule_ids::ROUTER_HARDENING);
        let f = analyzers::router_hardening(device, name, tables, &|c| p.set_contains("ignoreChecks", c), now);
        self.report(f, now);
    }

    pub fn forget_device(&self, device: Uuid) {
        {
            let mut g = self.inner.lock();
            g.live.remove(&device);
            g.flow_first_seen.remove(&device);
        }
        self.port_forwards.lock().remove(&device);
        self.arp.forget(device);
    }

    /// Returns the ones known before.
    pub fn observe_port_forwards(&self, device: Uuid, forwards: Vec<PortForward>) -> Option<Arc<Vec<PortForward>>> {
        self.port_forwards.lock().insert(device, Arc::new(forwards))
    }

    pub fn port_forwards(&self) -> Vec<(Uuid, Arc<Vec<PortForward>>)> {
        self.port_forwards.lock().iter().map(|(d, f)| (*d, f.clone())).collect()
    }

    pub fn public_services(&self) -> Arc<PublicServices> {
        self.public_services.load_full()
    }

    pub async fn reload_public_services(&self, db: &sqlx::PgPool) -> anyhow::Result<()> {
        self.public_services.store(Arc::new(services::load_public(db).await?));
        Ok(())
    }

    fn is_answered(&self, i: &OpenIncident) -> bool {
        services::ANSWERED_RULES.contains(&i.rule_id.as_str()) && self.uses_public_service(i.inbound, &i.client_ip, &i.protocol, i.port)
    }

    pub fn is_public_service(&self, i: &IdsIncident) -> bool {
        self.uses_public_service(i.inbound, &i.client_ip, &i.protocol, i.port)
    }

    fn uses_public_service(&self, inbound: Option<bool>, client_ip: &Option<String>, protocol: &Option<String>, port: Option<i32>) -> bool {
        let (Some(true), Some(ip), Some(protocol), Some(port)) = (inbound, client_ip, protocol, port) else { return false };
        self.is_marked_public(ip, protocol, port)
    }

    pub fn is_marked_public(&self, client_ip: &str, protocol: &str, port: i32) -> bool {
        self.public_services.load().contains(&(client_ip.to_string(), protocol.to_uppercase(), port))
    }

    pub fn live_findings(&self) -> Vec<LiveFinding> {
        let now = Utc::now();
        let g = self.inner.lock();
        let mut out = vec![];
        for (at, findings) in g.live.values() {
            if now - *at > Duration::seconds(30) {
                continue;
            }
            for f in findings.iter() {
                if self.is_suppressed(f, now) {
                    continue;
                }
                let id = g.open.get(&f.key).filter(|i| i.db_id > 0).map(|i| i.db_id);
                out.push(LiveFinding { finding: f.clone(), incident_id: id });
            }
        }
        out
    }

    pub fn get_live_flow_ids(&self) -> HashSet<String> {
        self.live_findings().into_iter().flat_map(|l| l.finding.flow_ids).collect()
    }

    pub fn report(&self, findings: Vec<IdsFinding>, now: Ts) {
        let set = self.rules.current();
        for f in findings {
            if !f.persist || !set.is_enabled(&f.rule_id) || self.is_suppressed(&f, now) {
                continue;
            }
            let mut g = self.inner.lock();
            Self::fold(&mut g, &f, now);
        }
    }

    fn fold(g: &mut Inner, f: &IdsFinding, now: Ts) {
        let Some(inc) = g.open.get_mut(&f.key) else {
            let from_outside = is_from_outside(&f.rule_id, f.inbound, &f.peer_ip);
            let open_from_outside =
                *g.open_from_outside.get_or_insert_with(|| g.open.values().filter(|i| is_from_outside(&i.rule_id, i.inbound, &i.peer_ip)).count());
            let (open, limits, origin) =
                if from_outside { (open_from_outside, MAX_OPEN_FROM_OUTSIDE, "from the internet") } else { (g.open.len() - open_from_outside, MAX_OPEN, "of the network itself") };
            let limit = limits[match f.severity {
                models::INFO => 0,
                models::CRITICAL => 2,
                _ => 1,
            }];
            if open >= limit {
                let warned = &mut g.cap_warned[usize::from(from_outside)];
                if *warned < limit {
                    *warned = limit;
                    tracing::warn!("IDS has {limit} open incidents {origin}; new ones that aren't more severe are dropped until some resolve");
                }
                return;
            }
            g.open_from_outside = Some(open_from_outside + usize::from(from_outside));
            let ev = f.evidence.iter().rev().take(MAX_EVIDENCE).rev().cloned().collect();
            g.open.insert(
                f.key.clone(),
                OpenIncident {
                    db_id: 0,
                    key: f.key.clone(),
                    rule_id: f.rule_id.clone(),
                    severity: f.severity,
                    notified_severity: 0,
                    title: f.title.clone(),
                    detail: f.detail.clone(),
                    device_id: f.device_id,
                    client_key: f.client_key.clone(),
                    client_ip: f.client_ip.clone(),
                    client_mac: f.client_mac.clone(),
                    peer_ip: f.peer_ip.clone(),
                    peer_domain: f.peer_domain.clone(),
                    protocol: f.protocol.clone(),
                    port: f.port,
                    source_port: f.source_port,
                    inbound: f.inbound,
                    first_seen: now,
                    last_seen: now,
                    last_written: chrono::DateTime::<Utc>::MIN_UTC,
                    hits: 1,
                    peak: f.metric,
                    evidence: ev,
                    dirty: true,
                    significant: true,
                    suppressed: false,
                },
            );
            return;
        };
        if now > inc.last_seen {
            inc.last_seen = now;
        }
        inc.hits += 1;
        inc.dirty = true;
        if f.severity > inc.severity {
            inc.severity = f.severity;
            inc.significant = true;
        }
        if f.severity >= inc.severity && (f.title != inc.title || f.detail != inc.detail) {
            inc.title = f.title.clone();
            inc.detail = f.detail.clone();
        }
        macro_rules! fill {
            ($a:ident) => {
                if inc.$a.is_none() {
                    inc.$a = f.$a.clone();
                }
            };
        }
        fill!(client_key);
        fill!(client_ip);
        fill!(client_mac);
        fill!(peer_ip);
        fill!(peer_domain);
        fill!(port);
        fill!(source_port);
        fill!(device_id);
        // Both directions: not just a visitor any more
        if f.inbound != inc.inbound {
            inc.inbound = None;
        }
        let is_peak = f.metric.is_some_and(|m| inc.peak.is_none_or(|p| m > p));
        if is_peak {
            inc.peak = f.metric;
            inc.significant = true;
        }
        if f.append_evidence {
            inc.evidence.extend(f.evidence.iter().cloned());
            if inc.evidence.len() > MAX_EVIDENCE {
                let drop = inc.evidence.len() - MAX_EVIDENCE;
                inc.evidence.drain(..drop);
            }
            inc.significant = true;
        } else if is_peak || inc.evidence.is_empty() {
            inc.evidence = f.evidence.iter().take(MAX_EVIDENCE).cloned().collect();
        }
    }

    fn target_of(i: &OpenIncident) -> MuteTarget {
        MuteTarget {
            rule_id: i.rule_id.clone(),
            severity: i.severity,
            client_key: i.client_key.clone(),
            client_ip: i.client_ip.clone(),
            client_mac: i.client_mac.clone(),
            peer_ip: i.peer_ip.clone(),
            peer_domain: i.peer_domain.clone(),
            port: i.port,
            source_port: i.source_port,
            protocol: i.protocol.clone(),
            inbound: i.inbound,
        }
    }

    fn is_suppressed(&self, f: &IdsFinding, now: Ts) -> bool {
        let list = self.suppressions.load();
        if list.is_empty() {
            return false;
        }
        let t = MuteTarget::of_finding(f);
        list.iter().any(|m| m.matches(&t, now))
    }

    pub async fn reload_suppressions(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let now = Utc::now();
        let rows = sqlx::query_as::<_, IdsSuppression>(
            r#"SELECT * FROM "IdsSuppressions" WHERE "Enabled" AND ("ExpiresAt" IS NULL OR "ExpiresAt" > $1)"#,
        )
        .bind(now)
        .fetch_all(&ctx.db)
        .await?;
        let mutes: Vec<IdsMute> = rows.into_iter().map(IdsMute::compile).collect();
        let set = self.rules.current();
        {
            let mut g = self.inner.lock();
            for inc in g.open.values_mut() {
                let t = Self::target_of(inc);
                inc.suppressed = !set.is_enabled(&inc.rule_id) || mutes.iter().any(|m| m.matches(&t, now)) || self.is_answered(inc);
            }
        }
        self.suppressions.store(Arc::new(mutes));
        Ok(())
    }

    fn resolve_disabled_rules(&self) {
        let set = self.rules.current();
        let mut g = self.inner.lock();
        for inc in g.open.values_mut() {
            if !set.is_enabled(&inc.rule_id) {
                inc.suppressed = true;
            }
        }
    }

    // ── loop ──

    pub async fn run(ctx: AppCtx) {
        tokio::time::sleep(StdDuration::from_secs(5)).await;
        let me = &ctx.ext.ids;
        let mut last_roster = chrono::DateTime::<Utc>::MIN_UTC;
        loop {
            let r: anyhow::Result<()> = async {
                if !ctx.modules.get().await.security() {
                    if me.loaded.load(std::sync::atomic::Ordering::Acquire) {
                        me.flush(&ctx).await?;
                    }
                    return Ok(());
                }
                if !me.loaded.load(std::sync::atomic::Ordering::Acquire) {
                    me.reload_public_services(&ctx.db).await?;
                    me.load_open(&ctx).await?;
                }
                if me.rules.reload_if_changed() {
                    me.resolve_disabled_rules();
                }
                ctx.clients.get().await;
                let now = Utc::now();
                if now - last_roster > Duration::seconds(60) {
                    me.refresh_roster(&ctx).await?;
                    me.reload_public_services(&ctx.db).await?;
                    me.reload_suppressions(&ctx).await?;
                    last_roster = now;
                    let set = me.rules.current();
                    me.dns.prune(&set, now);
                    me.log.prune(&set, now);
                }
                me.flush(&ctx).await
            }
            .await;
            if let Err(e) = r {
                tracing::warn!("IDS flush failed: {e:#}");
            }
            tokio::time::sleep(StdDuration::from_secs(10)).await;
        }
    }

    async fn load_open(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let open = sqlx::query_as::<_, IdsIncident>(r#"SELECT * FROM "IdsIncidents" WHERE "ResolvedAt" IS NULL"#).fetch_all(&ctx.db).await?;
        let mut kept: HashMap<String, i64> = HashMap::new();
        {
            let mut g = self.inner.lock();
            g.open_from_outside = None;
            for i in &open {
                if g.open.get(&i.key).is_some_and(|e| e.db_id > i.id) {
                    continue;
                }
                kept.insert(i.key.clone(), i.id);
                g.open.insert(
                    i.key.clone(),
                    OpenIncident {
                        db_id: i.id,
                        key: i.key.clone(),
                        rule_id: i.rule_id.clone(),
                        severity: i.severity,
                        notified_severity: i.severity,
                        title: i.title.clone(),
                        detail: i.detail.clone(),
                        device_id: i.device_id,
                        client_key: i.client_key.clone(),
                        client_ip: i.client_ip.clone(),
                        client_mac: i.client_mac.clone(),
                        peer_ip: i.peer_ip.clone(),
                        peer_domain: i.peer_domain.clone(),
                        protocol: i.protocol.clone(),
                        port: i.port,
                        source_port: i.source_port,
                        inbound: i.inbound,
                        first_seen: i.first_seen_at,
                        last_seen: i.last_seen_at,
                        last_written: i.last_seen_at,
                        hits: i.hit_count,
                        peak: i.peak_metric,
                        evidence: deserialize_evidence(i.evidence_json.as_deref()),
                        dirty: false,
                        significant: false,
                        suppressed: false,
                    },
                );
            }
        }
        let stale: Vec<i64> = open.iter().filter(|i| kept.get(&i.key) != Some(&i.id)).map(|i| i.id).collect();
        if !stale.is_empty() {
            sqlx::query(r#"UPDATE "IdsIncidents" SET "ResolvedAt" = "LastSeenAt" WHERE "Id" = ANY($1)"#).bind(&stale).execute(&ctx.db).await?;
        }
        self.loaded.store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    pub async fn refresh_roster(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let devices: Vec<(String, String)> = sqlx::query_as(r#"SELECT "Username","Host" FROM "Devices""#).fetch_all(&ctx.db).await?;
        let address_list_patterns = crate::services::settings::get_list(&ctx.db, ADDRESS_LISTS_SETTING).await?;
        self.roster.store(Arc::new(Roster {
            service_accounts: devices.iter().map(|d| d.0.to_lowercase()).filter(|u| !u.is_empty()).collect(),
            // An IPv6 address can be written in several ways
            infrastructure_ips: devices.iter().map(|d| d.1.parse::<std::net::IpAddr>().map_or_else(|_| d.1.to_lowercase(), |ip| ip.to_string())).collect(),
            address_list_patterns,
        }));
        Ok(())
    }

    pub async fn flush(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let _g = self.write_gate.lock().await;
        self.flush_core(ctx).await
    }

    pub async fn purge(&self, ctx: &AppCtx, resolved_only: bool) -> anyhow::Result<u64> {
        let _g = self.write_gate.lock().await;
        if resolved_only {
            return Ok(sqlx::query(r#"DELETE FROM "IdsIncidents" WHERE "ResolvedAt" IS NOT NULL"#).execute(&ctx.db).await?.rows_affected());
        }
        {
            let mut g = self.inner.lock();
            g.open.clear();
            g.open_from_outside = None;
            g.cap_warned = [0; 2];
        }
        Ok(sqlx::query(r#"DELETE FROM "IdsIncidents""#).execute(&ctx.db).await?.rows_affected())
    }

    async fn flush_core(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let now = Utc::now();
        let mut writes: Vec<Write> = vec![];
        {
            let mut g = self.inner.lock();
            g.open_from_outside = None;
            let keys: Vec<String> = g.open.keys().cloned().collect();
            for k in keys {
                let resolve = {
                    let inc = &g.open[&k];
                    inc.suppressed || now - inc.last_seen > quiet_period()
                };
                let mut inc = if resolve { g.open.remove(&k).unwrap() } else { g.open[&k].clone() };
                if inc.db_id == 0 {
                    if inc.suppressed {
                        continue;
                    }
                } else if !(resolve || inc.significant || (inc.dirty && now - inc.last_written > Duration::seconds(60))) {
                    continue;
                }
                let notified = inc.notified_severity;
                inc.dirty = false;
                inc.significant = false;
                inc.last_written = now;
                inc.notified_severity = inc.severity;
                if !resolve {
                    g.open.insert(k, inc.clone());
                }
                writes.push(Write { inc, resolve, notified, resumed: false });
            }
        }
        if writes.is_empty() {
            return Ok(());
        }
        let new_ids = match self.store(ctx, &mut writes, now).await {
            Ok(ids) => ids,
            Err(e) => {
                self.keep_unsaved(writes, now);
                return Err(e);
            }
        };
        {
            let mut g = self.inner.lock();
            for (key, id) in &new_ids {
                if let Some(o) = g.open.get_mut(key) {
                    o.db_id = *id;
                }
            }
        }
        for w in &writes {
            let mut s = snapshot(&w.inc, w.resolve);
            if let Some(id) = new_ids.get(&w.inc.key) {
                s.id = *id;
                self.notify(ctx, &s, true);
            } else if w.inc.severity > w.notified && !w.resolve {
                self.notify(ctx, &s, false);
            } else if w.resumed {
                self.broadcast(ctx, &s);
            }
        }
        Ok(())
    }

    /// Writes all or nothing. Returns the ids of the new incidents by key.
    async fn store(&self, ctx: &AppCtx, writes: &mut [Write], now: Ts) -> anyhow::Result<HashMap<String, i64>> {
        self.resume_recent(ctx, writes, now).await?;
        let mut new_ids = HashMap::new();
        let mut tx = ctx.db.begin().await?;
        for w in writes.iter() {
            let s = snapshot(&w.inc, w.resolve);
            if s.id == 0 {
                let id: i64 = sqlx::query_scalar(
                    r#"INSERT INTO "IdsIncidents" ("Key","RuleId","Severity","Title","Detail","DeviceId","ClientKey","ClientIp","ClientMac","PeerIp","PeerDomain",
                         "Port","SourcePort","Protocol","Inbound","FirstSeenAt","LastSeenAt","ResolvedAt","HitCount","PeakMetric","EvidenceJson")
                       VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21) RETURNING "Id""#,
                )
                .bind(&s.key)
                .bind(&s.rule_id)
                .bind(s.severity)
                .bind(&s.title)
                .bind(&s.detail)
                .bind(s.device_id)
                .bind(&s.client_key)
                .bind(&s.client_ip)
                .bind(&s.client_mac)
                .bind(&s.peer_ip)
                .bind(&s.peer_domain)
                .bind(s.port)
                .bind(s.source_port)
                .bind(&s.protocol)
                .bind(s.inbound)
                .bind(s.first_seen_at)
                .bind(s.last_seen_at)
                .bind(s.resolved_at)
                .bind(s.hit_count)
                .bind(s.peak_metric)
                .bind(&s.evidence_json)
                .fetch_one(&mut *tx)
                .await?;
                new_ids.insert(w.inc.key.clone(), id);
                continue;
            }
            // An escalation needs a fresh look, so it takes back the acknowledgement (SET reads the old severity)
            sqlx::query(
                r#"UPDATE "IdsIncidents" SET "AcknowledgedAt"=CASE WHEN "Severity" < $2 THEN NULL ELSE "AcknowledgedAt" END,
                     "AcknowledgedBy"=CASE WHEN "Severity" < $2 THEN NULL ELSE "AcknowledgedBy" END,
                     "Severity"=$2,"Title"=$3,"Detail"=$4,"ClientKey"=$5,"ClientIp"=$6,"ClientMac"=$7,"PeerIp"=$8,"PeerDomain"=$9,
                     "Port"=$10,"SourcePort"=$11,"Inbound"=$12,"LastSeenAt"=$13,"HitCount"=$14,"PeakMetric"=$15,"EvidenceJson"=$16,"ResolvedAt"=$17 WHERE "Id"=$1"#,
            )
            .bind(s.id)
            .bind(s.severity)
            .bind(&s.title)
            .bind(&s.detail)
            .bind(&s.client_key)
            .bind(&s.client_ip)
            .bind(&s.client_mac)
            .bind(&s.peer_ip)
            .bind(&s.peer_domain)
            .bind(s.port)
            .bind(s.source_port)
            .bind(s.inbound)
            .bind(s.last_seen_at)
            .bind(s.hit_count)
            .bind(s.peak_metric)
            .bind(&s.evidence_json)
            .bind(s.resolved_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(new_ids)
    }

    /// The next flush tries again, and still sends the alerts. A new incident the database keeps refusing would hold up
    /// all others, so it is given up after a while.
    fn keep_unsaved(&self, writes: Vec<Write>, now: Ts) {
        let mut g = self.inner.lock();
        g.open_from_outside = None;
        for w in writes {
            if w.inc.db_id == 0 && now - w.inc.last_seen > unsaved_period() {
                tracing::warn!(key = ?w.inc.key, "IDS incident could not be stored and is dropped");
                continue;
            }
            let o = match g.open.entry(w.inc.key.clone()) {
                Entry::Vacant(e) => e.insert(w.inc),
                Entry::Occupied(e) => {
                    let o = e.into_mut();
                    // It was resolving, and came back in the meantime
                    if w.resolve && o.db_id == 0 {
                        o.resume(&snapshot(&w.inc, true));
                    }
                    o
                }
            };
            o.significant = true;
            o.notified_severity = w.notified;
        }
    }

    /// Lets new incidents about traffic from the internet continue the ones they repeat. Everything else is a new
    /// event each time: another login, or a client that contacts a blocklisted host again.
    async fn resume_recent(&self, ctx: &AppCtx, writes: &mut [Write], now: Ts) -> anyhow::Result<()> {
        let set = self.rules.current();
        let repeats = |i: &OpenIncident| i.db_id == 0 && i.inbound == Some(true) && set.find(&i.rule_id).is_some_and(|r| r.connection.is_some());
        let keys: Vec<String> = writes.iter().filter(|w| repeats(&w.inc)).map(|w| truncate(&w.inc.key, 300)).collect();
        if keys.is_empty() {
            return Ok(());
        }
        let recent: HashMap<String, IdsIncident> = sqlx::query_as::<_, IdsIncident>(
            r#"SELECT DISTINCT ON ("Key") * FROM "IdsIncidents" WHERE "Key" = ANY($1) AND "Inbound" AND "LastSeenAt" >= $2 AND "ResolvedAt" IS NOT NULL ORDER BY "Key", "LastSeenAt" DESC"#,
        )
        .bind(keys)
        .bind(now - reopen_period())
        .fetch_all(&ctx.db)
        .await?
        .into_iter()
        .map(|i| (i.key.clone(), i))
        .collect();
        let mut g = self.inner.lock();
        for w in writes.iter_mut().filter(|w| repeats(&w.inc)) {
            let Some(old) = recent.get(&truncate(&w.inc.key, 300)) else { continue };
            w.inc.resume(old);
            w.notified = old.severity;
            w.resumed = true;
            // Findings may have come in since it was copied
            if let Some(o) = g.open.get_mut(&w.inc.key) {
                o.resume(old);
                o.notified_severity = w.inc.severity;
            }
        }
        Ok(())
    }

    fn notify(&self, ctx: &AppCtx, i: &IdsIncident, is_new: bool) {
        let client = i.client_ip.clone().or(i.client_key.clone());
        let set = self.rules.current();
        let mut lines = vec![
            format!("Severity: {}", severity_enum_name(i.severity)),
            format!("Rule: {}", set.find(&i.rule_id).map(|r| r.title.clone()).unwrap_or_else(|| i.rule_id.clone())),
        ];
        if let Some(c) = client {
            lines.push(format!("Client: {c}"));
        }
        if i.peer_ip.is_some() || i.peer_domain.is_some() {
            lines.push(format!(
                "Peer: {}{}",
                i.peer_domain.clone().or(i.peer_ip.clone()).unwrap_or_default(),
                i.port.map(|p| format!(":{p}")).unwrap_or_default()
            ));
        }
        lines.push(format!("First seen: {}", i.first_seen_at.format("%Y-%m-%d %H:%M:%SZ")));
        ctx.alerts.enqueue_event(AlertEvent {
            event_type: "IdsIncident",
            message: i.detail.clone(),
            target_id: Some(i.key.clone()),
            timestamp: Utc::now(),
            details: Some(lines.join("\n")),
            title: Some(format!("{}{}", if is_new { "" } else { "Escalated: " }, i.title)),
            level: Some(i.severity as f64),
            // The incident's panel shows the peer, the client and the flows behind it
            link: Some(format!("/security?incident={}", i.id)),
        });
        self.broadcast(ctx, i);
    }

    /// Tells open pages, without an alert.
    fn broadcast(&self, ctx: &AppCtx, i: &IdsIncident) {
        ctx.hub.send(
            "IdsIncident",
            json!({ "id": i.id, "severity": severity_name(i.severity), "title": i.title, "detail": i.detail, "timestamp": Utc::now() }),
        );
    }
}

fn snapshot(i: &OpenIncident, resolve: bool) -> IdsIncident {
    IdsIncident {
        id: i.db_id,
        key: truncate(&i.key, 300),
        rule_id: i.rule_id.clone(),
        severity: i.severity,
        title: truncate(&i.title, 200),
        detail: truncate(&i.detail, 1000),
        device_id: i.device_id,
        client_key: clip(&i.client_key, 45),
        client_ip: clip(&i.client_ip, 45),
        client_mac: clip(&i.client_mac, 17),
        peer_ip: clip(&i.peer_ip, 45),
        peer_domain: clip(&i.peer_domain, 255),
        port: i.port,
        source_port: i.source_port,
        protocol: clip(&i.protocol, 10),
        inbound: i.inbound,
        first_seen_at: i.first_seen,
        last_seen_at: i.last_seen,
        resolved_at: if resolve { Some(i.last_seen) } else { None },
        hit_count: i.hits,
        peak_metric: i.peak,
        evidence_json: if i.evidence.is_empty() { None } else { crate::json::to_string(&i.evidence).ok() },
        acknowledged_at: None,
        acknowledged_by: None,
    }
}

/// Runs every connection rule over the open, client-originated flows and drops findings that
/// another rule firing for the same client suppresses (`suppressedBy`). `label_of` names a client,
/// `first_seen_of` tells when a flow (by id) was first polled.
pub fn evaluate_connection_rules(
    set: &IdsRuleSet,
    intel: &dyn ThreatLookup,
    public: &PublicServices,
    rows: &[ActiveConnectionDto],
    now: Ts,
    label_of: &dyn Fn(&ActiveConnectionDto) -> String,
    first_seen_of: &dyn Fn(&str) -> Option<Ts>,
) -> Vec<IdsFinding> {
    let ectx = EvalCtx::new(intel, public);
    let mut clients: HashMap<(Option<String>, String), (String, String)> = HashMap::new();
    let mut flows: Vec<FlowFacts> = Vec::with_capacity(rows.len());
    for c in rows {
        if !c.is_open || c.is_router_originated {
            continue;
        }
        let (key, label) = clients
            .entry((c.client_mac.clone(), c.client_ip.clone()))
            .or_insert_with(|| (client_key_of(c), label_of(c)))
            .clone();
        let age = first_seen_of(&c.id).map(|t| (now - t).num_milliseconds() as f64 / 1000.0);
        flows.push(FlowFacts::new(c, key, label, age, &ectx));
    }
    let mut output: Vec<(&rules::ConnectionRule, IdsFinding)> = vec![];
    for r in set.connection_rules() {
        for f in r.evaluate(&flows, now, &set.lists) {
            output.push((r, f));
        }
    }
    let fired: HashSet<(String, Option<String>)> = output.iter().map(|(r, f)| (r.id.clone(), f.client_key.clone())).collect();
    output
        .into_iter()
        .filter(|(r, f)| !r.suppressed_by.iter().any(|o| fired.contains(&(o.clone(), f.client_key.clone()))))
        .map(|(_, f)| f)
        .collect()
}

#[cfg(test)]
mod tests;
