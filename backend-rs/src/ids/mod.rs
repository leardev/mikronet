//! Intrusion detection: connection rules, DNS/log/ARP detectors, threat intel and incidents.

use std::collections::{HashMap, HashSet};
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
pub mod threat_intel;

use analyzers::{ArpAnalyzer, ClientRef, DnsAnalyzer, RouterLogAnalyzer};
use models::*;
use rules::{EvalCtx, FlowFacts, IdsRuleSet, IdsRuleStore, client_key_of};
use threat_intel::{ThreatIntel, ThreatLookup};

use crate::models::{IdsIncident, IdsSuppression, Ts};

/// Comma-separated RouterOS address-list name patterns the IDS watches (overrides the rule default).
pub const ADDRESS_LISTS_SETTING: &str = "ids.addressLists";
use crate::polling::dto::ActiveConnectionDto;
use crate::polling::routeros_client::Row;
use crate::polling::types::PolledArpEntry;
use crate::services::router_logs::RouterLogEntry;
use crate::state::AppCtx;

pub mod router_state {
    pub const PATHS: &[&str] = &["/ip/service/print", "/ip/socks/print", "/ip/proxy/print", "/tool/bandwidth-server/print", "/ip/upnp/print", "/user/print"];
}

const MAX_EVIDENCE: usize = 50;
const MAX_OPEN: usize = 5000;

fn quiet_period() -> Duration {
    Duration::minutes(10)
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
    cap_warned: bool,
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
    s.as_ref().map(|v| if v.chars().count() <= max { v.clone() } else { v.chars().take(max).collect() })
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
        let findings = Arc::new(evaluate_connection_rules(&set, &self.intel, rows, now, &label_of, &first_seen_of));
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

    pub fn observe_arp(&self, ctx: &AppCtx, device: Uuid, entries: &[PolledArpEntry], now: Ts) {
        let set = self.rules.current();
        let roster = self.roster.load();
        let f = self.arp.observe(&set, device, entries, &roster.infrastructure_ips, &|m| Self::resolve_mac(ctx, m), now);
        self.report(f, now);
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
        self.arp.forget(device);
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
            if g.open.len() >= MAX_OPEN {
                if !g.cap_warned {
                    g.cap_warned = true;
                    tracing::warn!("IDS has {MAX_OPEN} open incidents; new ones are dropped until some resolve");
                }
                return;
            }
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
        fill!(inbound);
        fill!(device_id);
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
                inc.suppressed = !set.is_enabled(&inc.rule_id) || mutes.iter().any(|m| m.matches(&t, now));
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
        let mut last_category = Utc::now();
        loop {
            let r: anyhow::Result<()> = async {
                if !ctx.modules.get().await.security() {
                    if me.loaded.load(std::sync::atomic::Ordering::Acquire) {
                        me.flush(&ctx).await?;
                    }
                    return Ok(());
                }
                if !me.loaded.load(std::sync::atomic::Ordering::Acquire) {
                    me.load_open(&ctx).await?;
                }
                if me.rules.reload_if_changed() {
                    me.resolve_disabled_rules();
                }
                ctx.clients.get().await;
                let now = Utc::now();
                if now - last_roster > Duration::seconds(60) {
                    me.refresh_roster(&ctx).await?;
                    me.reload_suppressions(&ctx).await?;
                    last_roster = now;
                    let set = me.rules.current();
                    me.dns.prune(&set, now);
                    me.log.prune(&set, now);
                }
                if now - last_category > me.rules.current().params(rule_ids::DNS_CATEGORY).minutes("scanIntervalMinutes", 5.0) {
                    last_category = now;
                    me.scan_domain_categories(&ctx).await?;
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

    async fn refresh_roster(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let devices: Vec<(String, String)> = sqlx::query_as(r#"SELECT "Username","Host" FROM "Devices""#).fetch_all(&ctx.db).await?;
        let address_list_patterns = crate::services::settings::get_list(&ctx.db, ADDRESS_LISTS_SETTING).await?;
        self.roster.store(Arc::new(Roster {
            service_accounts: devices.iter().map(|d| d.0.to_lowercase()).filter(|u| !u.is_empty()).collect(),
            infrastructure_ips: devices.iter().map(|d| d.1.to_lowercase()).collect(),
            address_list_patterns,
        }));
        Ok(())
    }

    async fn scan_domain_categories(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let recent = self.dns.drain_recent();
        if recent.is_empty() {
            return Ok(());
        }
        let now = Utc::now();
        let set = self.rules.current();
        let p = set.params(rule_ids::DNS_CATEGORY).clone();
        let budget = p.int("fetchPerScan", 40);
        let cf_enabled: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "CloudflareConfigs" WHERE "Enabled")"#).fetch_one(&ctx.db).await?;
        if budget > 0 && cf_enabled {
            let dir = ctx.clients.get().await;
            let mut local: HashSet<String> = p.strings("ignoreSuffixes").iter().map(|s| s.to_lowercase()).collect();
            for (_, c) in dir.addresses() {
                if let Some(i) = c.name.find('.')
                    && i > 0 && i < c.name.len() - 1
                {
                    local.insert(c.name[i..].to_lowercase());
                }
            }
            let mut sorted = recent.clone();
            sorted.sort_by_key(|a| std::cmp::Reverse(a.1.len()));
            let cands: Vec<String> = sorted.into_iter().map(|r| r.0).filter(|d| !local.iter().any(|s| d.to_lowercase().ends_with(s.as_str()))).collect();
            match crate::services::cloudflare::uncached(ctx, &cands).await {
                Ok(unknown) if !unknown.is_empty() => {
                    let _ = crate::services::cloudflare::bulk(ctx, &unknown, budget as usize).await;
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("Cloudflare prefetch for the dns-category rule failed: {e}"),
            }
        }
        for chunk in recent.chunks(500) {
            let names: Vec<String> = chunk.iter().map(|r| r.0.clone()).collect();
            let cached: Vec<(String, String, String)> = sqlx::query_as(
                r#"SELECT "Domain","CategoriesJson","RiskTypesJson" FROM "DomainCategoryCache" WHERE "Domain" = ANY($1)"#,
            )
            .bind(&names)
            .fetch_all(&ctx.db)
            .await?;
            for (domain, cats, risks) in cached {
                let a = risk_of(&risks, &p);
                let b = risk_of(&cats, &p);
                // Risk wins unless missing or outranked by the category
                let (sev, category) = if a.0.is_none() || b.0 > a.0 { b } else { a };
                let Some(sev) = sev else { continue };
                let Some((_, clients)) = chunk.iter().find(|r| r.0.eq_ignore_ascii_case(&domain)) else { continue };
                let mut fs = vec![];
                for ip in clients {
                    let c = Self::resolve_ip(ctx, ip);
                    let mut f = IdsFinding::new(
                        format!("dns-cat|{}|{domain}", c.key),
                        rule_ids::DNS_CATEGORY,
                        sev,
                        format!("{category} domain lookup"),
                        format!("{} looked up {domain}, categorised as {category} by Cloudflare", c.label),
                    );
                    f.client_key = Some(c.key);
                    f.client_ip = Some(ip.clone());
                    f.client_mac = c.mac;
                    f.peer_domain = Some(domain.clone());
                    let mut e = IdsEvidence::at(now);
                    e.client_ip = Some(ip.clone());
                    e.domain = Some(domain.clone());
                    e.note = Some(category.clone());
                    f.evidence = vec![e];
                    fs.push(f);
                }
                self.report(fs, now);
            }
        }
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
            g.cap_warned = false;
        }
        Ok(sqlx::query(r#"DELETE FROM "IdsIncidents""#).execute(&ctx.db).await?.rows_affected())
    }

    async fn flush_core(&self, ctx: &AppCtx) -> anyhow::Result<()> {
        let now = Utc::now();
        let mut inserts: Vec<(OpenIncident, IdsIncident, bool)> = vec![];
        let mut updates: Vec<(IdsIncident, bool, bool)> = vec![];
        {
            let mut g = self.inner.lock();
            let keys: Vec<String> = g.open.keys().cloned().collect();
            for k in keys {
                let resolve = {
                    let inc = &g.open[&k];
                    inc.suppressed || now - inc.last_seen > quiet_period()
                };
                let mut inc = if resolve { g.open.remove(&k).unwrap() } else { g.open[&k].clone() };
                let target_insert = if inc.db_id == 0 {
                    if inc.suppressed {
                        continue;
                    }
                    true
                } else if resolve || inc.significant || (inc.dirty && now - inc.last_written > Duration::seconds(60)) {
                    false
                } else {
                    continue;
                };
                let escalated = inc.severity > inc.notified_severity;
                let snap = snapshot(&inc, resolve);
                inc.dirty = false;
                inc.significant = false;
                inc.last_written = now;
                inc.notified_severity = inc.severity;
                if !resolve {
                    g.open.insert(k.clone(), inc.clone());
                }
                if target_insert {
                    inserts.push((inc, snap, resolve));
                } else {
                    updates.push((snap, resolve, escalated));
                }
            }
        }
        if inserts.is_empty() && updates.is_empty() {
            return Ok(());
        }
        let mut new_ids = vec![];
        let ins: anyhow::Result<()> = async {
            let mut tx = ctx.db.begin().await?;
            for (_, s, _) in &inserts {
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
                new_ids.push(id);
            }
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(e) = ins {
            let mut g = self.inner.lock();
            for (inc, _, resolve) in &inserts {
                if !resolve {
                    g.open.entry(inc.key.clone()).or_insert_with(|| inc.clone());
                }
            }
            return Err(e);
        }
        {
            let mut g = self.inner.lock();
            for ((inc, _, _), id) in inserts.iter().zip(new_ids.iter()) {
                if let Some(o) = g.open.get_mut(&inc.key) {
                    o.db_id = *id;
                }
            }
        }
        if !updates.is_empty() {
            let mut tx = ctx.db.begin().await?;
            for (s, _, _) in &updates {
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
        }
        for ((_, s, _), id) in inserts.iter().zip(new_ids.iter()) {
            let mut s = s.clone();
            s.id = *id;
            self.notify(ctx, &s, true);
        }
        for (s, resolve, escalated) in &updates {
            if *escalated && !resolve {
                self.notify(ctx, s, false);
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
        ctx.alerts.enqueue(
            "IdsIncident",
            i.detail.clone(),
            Some(i.key.clone()),
            Some(lines.join("\n")),
            Some(format!("{}{}", if is_new { "" } else { "Escalated: " }, i.title)),
            Some(i.severity as f64),
        );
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

/// Worst Cloudflare category by the dns-category rule's keyword lists.
/// Runs every connection rule over the open, client-originated flows and drops findings that
/// another rule firing for the same client suppresses (`suppressedBy`). `label_of` names a client,
/// `first_seen_of` tells when a flow (by id) was first polled.
pub fn evaluate_connection_rules(
    set: &IdsRuleSet,
    intel: &dyn ThreatLookup,
    rows: &[ActiveConnectionDto],
    now: Ts,
    label_of: &dyn Fn(&ActiveConnectionDto) -> String,
    first_seen_of: &dyn Fn(&str) -> Option<Ts>,
) -> Vec<IdsFinding> {
    let ectx = EvalCtx::new(intel);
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

pub fn risk_of(json: &str, p: &rules::RuleParams) -> (Option<i32>, String) {
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_str::<serde_json::Value>(json) else { return (None, String::new()) };
    let critical: Vec<String> = p.strings("critical").iter().map(|s| s.to_lowercase()).collect();
    let warning: Vec<String> = p.strings("warning").iter().map(|s| s.to_lowercase()).collect();
    let mut worst: Option<i32> = None;
    let mut label = String::new();
    for el in arr {
        let Some(name) = el.get("name").and_then(|n| n.as_str()) else { continue };
        let l = name.to_lowercase();
        let sev = if critical.iter().any(|c| l.contains(c.as_str())) {
            Some(CRITICAL)
        } else if warning.iter().any(|c| l.contains(c.as_str())) {
            Some(WARNING)
        } else {
            None
        };
        if sev.is_some() && (worst.is_none() || sev > worst) {
            worst = sev;
            label = name.to_string();
        }
    }
    (worst, label)
}

#[cfg(test)]
mod tests;
