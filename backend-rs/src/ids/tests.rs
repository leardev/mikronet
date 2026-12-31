//! Rule set, connection rules, detectors and mutes (ported from the .NET IdsRuleSetTests,
//! IdsConnectionRulesTests, IdsAnalyzerTests and the pure parts of IdsServiceTests).

use std::collections::{HashMap, HashSet};

use chrono::{Duration, TimeZone, Utc};
use serde_json::Value;
use uuid::Uuid;

use super::analyzers::*;
use super::models::*;
use super::rules::*;
use super::services::PublicServices;
use super::threat_intel::{NoThreatIntel, ThreatLookup, contains_domain_or_parent};
use super::{IdsService, Inner, evaluate_connection_rules};
use crate::models::{IdsSuppression, Ts};
use crate::polling::dto::ActiveConnectionDto;
use crate::polling::routeros_client::Row;
use crate::polling::types::{CiSet, Ipv6Neighbors, PolledArpEntry};
use crate::services::router_logs::RouterLogEntry;

fn now() -> Ts {
    Utc.with_ymd_and_hms(2026, 10, 14, 12, 0, 0).unwrap()
}

fn defaults() -> IdsRuleSet {
    IdsRuleSet::parse(&IdsRuleSet::default_json()).unwrap()
}

fn with_override(json: &str) -> Result<IdsRuleSet, RuleError> {
    let overlay: Value = serde_json::from_str(&strip_jsonc(json)).unwrap();
    IdsRuleSet::parse(&IdsRuleSet::merge(&IdsRuleSet::default_json(), &overlay)?)
}

// ── Connections ──

struct C<'a> {
    peer: &'a str,
    port: Option<i32>,
    proto: &'a str,
    client: &'a str,
    mac: Option<&'a str>,
    client_name: Option<&'a str>,
    tx: i64,
    rx: i64,
    state: Option<&'a str>,
    app: &'a str,
    domain: Option<&'a str>,
    cname_target: Option<&'a str>,
    count: i32,
    inbound: bool,
    rate: i64,
}

fn c(peer: &str, port: Option<i32>) -> C<'_> {
    C {
        peer,
        port,
        proto: "TCP",
        client: "192.168.1.10",
        mac: Some("AA:BB:CC:00:00:01"),
        client_name: None,
        tx: 100,
        rx: 100,
        state: Some("established"),
        app: "HTTPS",
        domain: None,
        cname_target: None,
        count: 1,
        inbound: false,
        rate: 0,
    }
}

impl C<'_> {
    fn dto(&self) -> ActiveConnectionDto {
        ActiveConnectionDto {
            id: format!("{}|{}|{:?}|{}", self.client, self.peer, self.port, self.proto),
            device_id: Uuid::nil(),
            device_name: "router".into(),
            protocol: self.proto.into(),
            client_ip: self.client.into(),
            client_mac: self.mac.map(str::to_string),
            client_name: self.client_name.map(str::to_string),
            client_icon: None,
            client_id: None,
            peer_ip: self.peer.into(),
            port: self.port,
            source_port: None,
            domain: self.domain.map(str::to_string),
            cname_target: self.cname_target.map(str::to_string),
            application: self.app.into(),
            as_name: None,
            as_domain: None,
            country_code: None,
            country_name: None,
            tx_bytes: self.tx,
            rx_bytes: self.rx,
            total_bytes: self.tx + self.rx,
            tx_rate: self.rate,
            rx_rate: 0,
            connection_count: self.count,
            tcp_state: self.state.map(str::to_string),
            is_router_originated: false,
            is_active: true,
            idle_seconds: Some(0.0),
            is_open: true,
            closed_seconds: None,
            timeout_seconds: Some(60.0),
            is_inbound: self.inbound,
        }
    }
}

#[derive(Default)]
struct FakeIntel {
    ips: HashMap<String, Vec<ThreatMatch>>,
    domains: HashMap<String, Vec<ThreatMatch>>,
}

impl ThreatLookup for FakeIntel {
    fn match_ip(&self, ip: &str, _: Option<i32>) -> Vec<ThreatMatch> {
        self.ips.get(ip).cloned().unwrap_or_default()
    }
    fn match_domain(&self, domain: &str) -> Vec<ThreatMatch> {
        self.domains.get(domain).cloned().unwrap_or_default()
    }
}

fn threat(feed_id: &str, name: &str, severity: i32, category: &str) -> ThreatMatch {
    ThreatMatch { feed_id: feed_id.into(), feed_name: name.into(), severity, category: category.into() }
}

fn evaluate_full(set: &IdsRuleSet, rows: &[ActiveConnectionDto], intel: &dyn ThreatLookup, first_seen: Option<Ts>) -> Vec<IdsFinding> {
    let label = |c: &ActiveConnectionDto| c.client_name.clone().unwrap_or_else(|| c.client_ip.clone());
    evaluate_connection_rules(set, intel, &PublicServices::new(), rows, now(), &label, &|_| first_seen)
}

fn evaluate(rows: &[ActiveConnectionDto]) -> Vec<IdsFinding> {
    evaluate_full(&defaults(), rows, &NoThreatIntel, None)
}

fn evaluate_with(set: &IdsRuleSet, rows: &[ActiveConnectionDto]) -> Vec<IdsFinding> {
    evaluate_full(set, rows, &NoThreatIntel, None)
}

fn only<'a>(findings: &'a [IdsFinding], rule: &str) -> &'a IdsFinding {
    let hits: Vec<&IdsFinding> = findings.iter().filter(|f| f.rule_id == rule).collect();
    assert_eq!(hits.len(), 1, "expected exactly one {rule} finding, got {:?}", findings.iter().map(|f| &f.rule_id).collect::<Vec<_>>());
    hits[0]
}

fn fires(findings: &[IdsFinding], rule: &str) -> bool {
    findings.iter().any(|f| f.rule_id == rule)
}

// ── Rule set ──

#[test]
fn default_rules_cover_every_rule_the_code_raises() {
    use rule_ids::*;
    let set = defaults();
    let ids = [
        PORT_SCAN, HOST_SWEEP, UNANSWERED, CONNECTION_FLOOD, DNS_BYPASS, DNS_OVER_HTTPS, RISKY_PORT, LARGE_UPLOAD, UNCLASSIFIED,
        THREAT_INTEL, TOR, OUTBOUND_SMTP, MINING, LATERAL_MOVEMENT, LONG_LIVED, DNS_THREAT, DNS_TUNNEL, DGA,
        LOGIN_FAILURE, ROUTER_LOGIN, CONFIG_CHANGE, FIREWALL_LOG, ADDRESS_LIST, ARP_CONFLICT, ARP_MULTI_IP, ROUTER_HARDENING,
    ];
    for id in ids.into_iter().chain(["vpn-tunnel", "remote-desktop", "port-forward"]) {
        assert!(set.find(id).is_some(), "{id} has no default rule");
    }
}

#[test]
fn mining_tells_time_servers_from_pools() {
    let cases = [
        ("UDP", 123, "stratum2-1.ntp.techfak.net", false),
        ("TCP", 4460, "stratum2-1.ntp.techfak.net", false),
        ("TCP", 123, "stratum1.time.example.org", false),
        ("TCP", 3333, "stratum.example-pool.com", true),
        ("TCP", 4444, "xmr-eu1.nanopool.org", true),
        ("UDP", 4444, "xmr-eu1.nanopool.org", false),
    ];
    for (proto, port, domain, expected) in cases {
        let row = C { proto, domain: Some(domain), ..c("129.70.132.34", Some(port)) }.dto();
        assert_eq!(fires(&evaluate(&[row]), rule_ids::MINING), expected, "{proto}/{port} {domain}");
    }
}

#[test]
fn override_exclude_by_client_name_silences_dns_bypass_for_that_client_only() {
    let set = with_override(r#"{ "rules": [ { "id": "dns-bypass", "exclude": [ { "client": ["dc01.example.loc"] } ] } ] }"#).unwrap();
    let rows = [
        C { proto: "UDP", client: "192.168.40.11", client_name: Some("dc01.example.loc"), ..c("8.8.8.8", Some(53)) }.dto(),
        C { proto: "UDP", client: "192.168.40.50", client_name: Some("laptop"), mac: Some("AA:BB:CC:00:00:02"), ..c("8.8.8.8", Some(53)) }.dto(),
    ];
    let findings = evaluate_with(&set, &rows);
    assert_eq!(only(&findings, rule_ids::DNS_BYPASS).client_ip.as_deref(), Some("192.168.40.50"));
}

#[test]
fn override_patches_only_the_given_fields() {
    let set = with_override(r#"{ "rules": [ { "id": "port-scan", "having": { "portCount": { "gte": 5 } } } ] }"#).unwrap();
    let rows: Vec<_> = (1000..1006).map(|p| C { rx: 0, ..c("8.8.4.4", Some(p)) }.dto()).collect();
    let findings = evaluate_with(&set, &rows);
    let f = only(&findings, rule_ids::PORT_SCAN);
    // The silent-ratio requirement and the title came through from the defaults
    assert_eq!(f.title, "Possible port scan");
    assert_eq!(f.metric, Some(6.0));
}

#[test]
fn override_disabled_rule_never_fires() {
    let set = with_override(r#"{ "rules": [ { "id": "dns-doh", "enabled": false } ] }"#).unwrap();
    assert!(!set.is_enabled(rule_ids::DNS_OVER_HTTPS));
    assert!(!fires(&evaluate_with(&set, &[c("1.1.1.1", Some(443)).dto()]), rule_ids::DNS_OVER_HTTPS));
}

#[test]
fn override_list_append_extends_the_default_list() {
    let set = with_override(r#"{ "lists": { "miningDomains+": ["pool.example.net"] } }"#).unwrap();
    let custom = C { domain: Some("eu.pool.example.net"), ..c("51.15.1.1", Some(3333)) }.dto();
    let builtin = C { domain: Some("xmr.nanopool.org"), ..c("51.15.1.1", Some(3333)) }.dto();
    assert!(fires(&evaluate_with(&set, &[custom]), rule_ids::MINING));
    assert!(fires(&evaluate_with(&set, &[builtin]), rule_ids::MINING));
}

#[test]
fn override_new_rule_with_aggregate_template_and_escalation() {
    let set = with_override(
        r#"{
          "rules": [{
            "id": "telnet-lan",
            "title": "Telnet on the LAN",
            "severity": "info",
            "match": { "port": 23, "peer": "private", "clientIp": "192.168.1.0/24" },
            "groupBy": ["client"],
            "aggregate": { "hostCount": { "countDistinct": "peer" } },
            "metric": "hostCount",
            "escalate": [ { "gte": 3, "severity": "warning" } ],
            "detail": "{client} uses Telnet with {hostCount|n:host}: {peers|list}"
          }]
        }"#,
    )
    .unwrap();
    let peers: Vec<String> = (1..=4).map(|i| format!("192.168.1.{}", 100 + i)).collect();
    let rows: Vec<_> = peers.iter().map(|p| c(p, Some(23)).dto()).collect();
    let findings = evaluate_with(&set, &rows);
    let f = only(&findings, "telnet-lan");
    assert_eq!(f.severity, WARNING);
    assert_eq!(f.title, "Telnet on the LAN");
    assert_eq!(f.detail, "192.168.1.10 uses Telnet with 4 hosts: 192.168.1.101, 192.168.1.102, 192.168.1.103 +1");
}

#[test]
fn invalid_override_names_the_problem() {
    let cases = [
        (r#"{ "rules": [ { "id": "dns-doh", "match": { "prot": "tcp" } } ] }"#, "match.prot"),
        (r#"{ "rules": [ { "id": "dns-doh", "detail": "{clinet}" } ] }"#, "{clinet}"),
        (r#"{ "rules": [ { "id": "dns-doh", "match": { "peerIp": "@nope" } } ] }"#, "@nope"),
        (r#"{ "rules": [ { "id": "dns-tunnel", "params": { "windowMinute": 5 } } ] }"#, "windowMinute"),
        (r#"{ "rules": [ { "id": "port-scan", "having": { "nothing": { "gte": 1 } } } ] }"#, "having.nothing"),
        (r#"{ "rules": [ { "id": "dns-doh", "match": { "txBytes": "lots" } } ] }"#, "txBytes"),
        (r#"{ "rules": [ { "id": "x", "title": "X", "severity": "loud", "detail": "d" } ] }"#, "severity"),
        (r#"{ "rules": [ { "id": "unanswered", "suppressedBy": ["ghost"] } ] }"#, "ghost"),
    ];
    for (json, expected) in cases {
        match with_override(json) {
            Ok(_) => panic!("{json} was accepted"),
            Err(e) => assert!(e.to_string().contains(expected), "{json}: '{e}' does not name {expected}"),
        }
    }
}

#[test]
fn store_with_broken_file_keeps_previous_rules_and_reports_the_error() {
    let dir = std::env::temp_dir().join(format!("ids-rules-{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("rules.json");
    std::fs::write(&path, r#"{ "rules": [ { "id": "dns-doh", "enabled": false } ] }"#).unwrap();

    let store = IdsRuleStore::new(Some(path.to_string_lossy().into_owned()));
    assert_eq!(store.status().error, None);
    assert!(!store.current().is_enabled(rule_ids::DNS_OVER_HTTPS));
    assert_eq!(store.status().customized_rules, ["dns-doh"]);

    std::fs::write(&path, r#"{ "rules": [ { "id": "dns-doh", "enabled": "nope" "#).unwrap();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    assert!(store.reload_if_changed());
    assert!(store.status().error.is_some());
    assert!(!store.current().is_enabled(rule_ids::DNS_OVER_HTTPS));

    std::fs::remove_file(&path).unwrap();
    assert!(store.reload_if_changed());
    assert_eq!(store.status().error, None);
    assert!(store.current().is_enabled(rule_ids::DNS_OVER_HTTPS));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn findings_explain_why_they_fired() {
    let risky_rows = [C { inbound: true, ..c("8.8.8.8", Some(3389)) }.dto()];
    let risky = evaluate(&risky_rows);
    let risky = only(&risky, rule_ids::RISKY_PORT);
    let scan_rows: Vec<_> = (1000..1020).map(|p| C { rx: 0, ..c("8.8.4.4", Some(p)) }.dto()).collect();
    let scan = evaluate(&scan_rows);
    let scan = only(&scan, rule_ids::PORT_SCAN);
    let mining_rows = [C { domain: Some("stratum.example-pool.com"), ..c("51.15.1.1", Some(3333)) }.dto()];
    let mining = evaluate(&mining_rows);
    let mining = only(&mining, rule_ids::MINING);

    let has = |why: &[String], s: &str| assert!(why.iter().any(|w| w.contains(s)), "{s:?} not in {why:#?}");
    has(&risky.why, "port 3389 ∈ @riskyPorts");
    has(&risky.why, "peer 8.8.8.8 (public)");
    has(&risky.why, "case direction inbound");
    has(&scan.why, "portCount 20 ≥ 15");
    has(&scan.why, "20 flows grouped by client, peer");
    has(&mining.why, "domain stratum.example-pool.com (contains stratum)");
    assert!(
        mining.why.iter().any(|w| w.starts_with("not any of (") && w.contains("domain label @timeServerLabels")),
        "{:#?}",
        mining.why
    );
}

fn arp(mac: &str, ips: &[&str]) -> PolledArpEntry {
    let mut all = CiSet::new();
    for ip in ips {
        all.insert(ip);
    }
    PolledArpEntry {
        mac_address: mac.into(),
        ip_address: Some(ips[0].into()),
        ipv6_addresses: None,
        interface: Some("bridge".into()),
        hostname: None,
        is_complete: true,
        all_ipv4_addresses: all,
        link_local_ipv6: None,
    }
}

fn by_mac(mac: &str) -> ClientRef {
    ClientRef { key: mac.into(), mac: Some(mac.into()), label: mac.into() }
}

#[test]
fn detector_params_reach_the_analyzers() {
    let set = with_override(r#"{ "rules": [ { "id": "arp-multi-ip", "params": { "threshold": 2 }, "severity": "critical" } ] }"#).unwrap();
    let findings =
        ArpAnalyzer::default().observe(&set, Uuid::new_v4(), &[arp("AA:BB:CC:00:00:09", &["192.168.1.5", "192.168.1.6"])], &HashSet::new(), &by_mac, &|_| false, now());
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, CRITICAL);
}

// ── Connection rules ──

#[test]
fn port_scan_many_silent_ports_on_one_peer_is_critical() {
    let rows: Vec<_> = (1000..1020).map(|p| C { rx: 0, state: Some("syn-sent"), ..c("8.8.4.4", Some(p)) }.dto()).collect();
    let findings = evaluate(&rows);
    let f = only(&findings, rule_ids::PORT_SCAN);
    assert_eq!(f.severity, CRITICAL);
    assert_eq!(f.client_key.as_deref(), Some("AA:BB:CC:00:00:01"));
    assert_eq!(f.peer_ip.as_deref(), Some("8.8.4.4"));
    assert_eq!(f.metric, Some(20.0));
    assert_eq!(f.flow_ids.len(), 20);
}

#[test]
fn port_scan_answered_ports_are_not_a_scan() {
    let rows: Vec<_> = (1000..1020).map(|p| C { rx: 5000, ..c("8.8.4.4", Some(p)) }.dto()).collect();
    assert!(!fires(&evaluate(&rows), rule_ids::PORT_SCAN));
}

#[test]
fn host_sweep_same_port_on_many_hosts_suppresses_unanswered_warning() {
    let peers: Vec<String> = (1..=30).map(|i| format!("10.0.0.{i}")).collect();
    let rows: Vec<_> = peers.iter().map(|p| C { rx: 0, state: Some("syn-sent"), ..c(p, Some(445)) }.dto()).collect();
    let findings = evaluate(&rows);
    assert!(findings.iter().any(|f| f.rule_id == rule_ids::HOST_SWEEP && f.port == Some(445)));
    assert!(!fires(&findings, rule_ids::UNANSWERED));
}

#[test]
fn risky_port_inbound_is_reported_as_exposure() {
    let findings = evaluate(&[C { inbound: true, ..c("8.8.8.8", Some(3389)) }.dto()]);
    assert!(only(&findings, rule_ids::RISKY_PORT).title.contains("exposed"));
}

#[test]
fn a_port_that_never_answered_the_internet_is_not_exposed() {
    let probe = |port, proto, app, inbound| evaluate(&[C { inbound, proto, app, tx: 0, ..c("8.8.8.8", Some(port)) }.dto()]);
    assert!(!fires(&probe(3389, "TCP", "RDP", true), rule_ids::RISKY_PORT));
    assert!(!fires(&probe(1194, "UDP", "OpenVPN", true), "vpn-tunnel"));
    // The client's own attempts count, answered or not
    assert!(fires(&probe(3389, "TCP", "RDP", false), rule_ids::RISKY_PORT));
    assert!(fires(&probe(1194, "UDP", "OpenVPN", false), "vpn-tunnel"));
}

#[test]
fn risky_port_udp_is_ignored_but_inbound_udp_is_still_a_port_forward() {
    // Steam game traffic on UDP 27017 is not MongoDB (which is TCP only)
    let findings = evaluate(&[
        C { proto: "UDP", app: "Steam", tx: 64, rx: 72, ..c("155.133.248.38", Some(27017)) }.dto(),
        C { proto: "UDP", inbound: true, app: "Unknown", ..c("8.8.8.8", Some(27017)) }.dto(),
    ]);
    assert!(!fires(&findings, rule_ids::RISKY_PORT));
    assert!(findings.iter().any(|f| f.rule_id == "port-forward" && f.port == Some(27017)));
    assert!(fires(&evaluate(&[c("155.133.248.38", Some(27017)).dto()]), rule_ids::RISKY_PORT));
}

#[test]
fn risky_port_lan_peer_is_ignored() {
    assert!(!fires(&evaluate(&[c("192.168.1.20", Some(445)).dto()]), rule_ids::RISKY_PORT));
}

#[test]
fn unclassified_is_live_only() {
    let findings = evaluate(&[C { app: "TCP/5555", rate: 500_000, ..c("8.8.8.8", Some(5555)) }.dto()]);
    assert!(!only(&findings, rule_ids::UNCLASSIFIED).persist);
}

#[test]
fn threat_intel_outbound_match_is_critical_inbound_is_capped_at_warning() {
    let intel = FakeIntel {
        ips: HashMap::from([("45.9.148.50".to_string(), vec![threat("feodo", "Feodo", CRITICAL, "botnet-c2")])]),
        ..Default::default()
    };
    let out = evaluate_full(&defaults(), &[c("45.9.148.50", Some(443)).dto()], &intel, None);
    let inb = evaluate_full(&defaults(), &[C { inbound: true, ..c("45.9.148.50", Some(22)) }.dto()], &intel, None);
    assert_eq!(only(&out, rule_ids::THREAT_INTEL).severity, CRITICAL);
    assert_eq!(only(&inb, rule_ids::THREAT_INTEL).severity, WARNING);
}

#[test]
fn an_unlisted_cname_alias_does_not_hide_a_listed_target() {
    // The client looked up an unlisted name that is a CNAME of a listed C2 host.
    let intel = FakeIntel {
        domains: HashMap::from([("c2.evil.example".to_string(), vec![threat("threatfox", "ThreatFox", CRITICAL, "botnet-c2")])]),
        ..Default::default()
    };
    let row = C { domain: Some("update.innocuous.example"), cname_target: Some("c2.evil.example"), ..c("203.0.113.7", Some(443)) }.dto();
    assert_eq!(only(&evaluate_full(&defaults(), &[row], &intel, None), rule_ids::THREAT_INTEL).severity, CRITICAL);
    // and the domain rules see the target too
    let pool = C { domain: Some("cdn.innocuous.example"), cname_target: Some("xmr.nanopool.org"), ..c("51.15.1.1", Some(3333)) }.dto();
    assert!(fires(&evaluate(&[pool]), rule_ids::MINING));
}

#[test]
fn a_chosen_cname_alias_does_not_create_an_exception() {
    // `ntp` in the alias would satisfy the time-server exception of crypto-mining; the target doesn't.
    let evading = C { domain: Some("ntp.attacker.test"), cname_target: Some("stratum.pool.test"), ..c("51.15.1.1", Some(3333)) }.dto();
    assert!(fires(&evaluate(&[evading]), rule_ids::MINING));
    // When every name is a time server, the exception still holds.
    let ntp = C { domain: Some("ntp.example.test"), cname_target: Some("stratum1.time.example.org"), ..c("129.70.132.34", Some(123)) }.dto();
    assert!(!fires(&evaluate(&[ntp]), rule_ids::MINING));
    // An `exclude` is an exception too.
    let set = with_override(
        r#"{ "rules": [{ "id": "custom-cdn", "title": "CDN", "severity": "info", "match": { "domain": { "suffix": "cdn.test" } }, "exclude": { "domain": { "label": "trusted" } }, "detail": "{client} reached {host}" }] }"#,
    )
    .unwrap();
    let chosen = C { domain: Some("trusted.attacker.test"), cname_target: Some("edge.cdn.test"), ..c("192.0.2.80", Some(443)) }.dto();
    assert!(fires(&evaluate_with(&set, &[chosen]), "custom-cdn"));
    let both = C { domain: Some("trusted.cdn.test"), cname_target: Some("trusted.edge.cdn.test"), ..c("192.0.2.80", Some(443)) }.dto();
    assert!(!fires(&evaluate_with(&set, &[both]), "custom-cdn"));
}

#[test]
fn tor_relay_match_is_separate_from_threat_intel() {
    let intel = FakeIntel {
        ips: HashMap::from([("185.220.101.5".to_string(), vec![threat("tor-relay", "Tor relays", WARNING, "tor-relay")])]),
        ..Default::default()
    };
    let findings = evaluate_full(&defaults(), &[c("185.220.101.5", Some(9001)).dto()], &intel, None);
    assert!(fires(&findings, rule_ids::TOR));
    assert!(!fires(&findings, rule_ids::THREAT_INTEL));
}

#[test]
fn tor_udp_flows_are_never_tor() {
    let intel = FakeIntel {
        ips: HashMap::from([(
            "185.220.101.5".to_string(),
            vec![threat("tor-relay", "Tor relays", WARNING, "tor-relay"), threat("tor-exit", "Tor exit nodes", INFO, "tor-exit")],
        )]),
        ..Default::default()
    };
    let rows = [
        C { proto: "UDP", app: "NTP", ..c("185.220.101.5", Some(123)) }.dto(),
        C { proto: "UDP", app: "NTP", inbound: true, ..c("185.220.101.5", Some(123)) }.dto(),
    ];
    assert!(!fires(&evaluate_full(&defaults(), &rows, &intel, None), rule_ids::TOR));
}

#[test]
fn smtp_and_mining_are_detected() {
    let findings = evaluate(&[c("8.8.8.8", Some(25)).dto(), C { domain: Some("xmr-eu1.nanopool.org"), ..c("51.15.1.1", Some(4444)) }.dto()]);
    assert!(fires(&findings, rule_ids::OUTBOUND_SMTP));
    assert!(fires(&findings, rule_ids::MINING));
}

#[test]
fn mining_ntp_stratum_hosts_are_not_mining_pools() {
    let findings = evaluate(&[
        C { proto: "UDP", app: "NTP", domain: Some("stratum2-1.ntp.techfak.net"), ..c("129.70.132.34", Some(123)) }.dto(),
        C { app: "NTS", domain: Some("stratum2-1.ntp.techfak.net"), ..c("129.70.132.34", Some(4460)) }.dto(),
        C { app: "TCP/3333", domain: Some("stratum.example-pool.com"), ..c("51.15.1.1", Some(3333)) }.dto(),
    ]);
    assert_eq!(only(&findings, rule_ids::MINING).peer_ip.as_deref(), Some("51.15.1.1"));
}

#[test]
fn lateral_movement_admin_ports_on_many_lan_hosts() {
    let peers: Vec<String> = (1..=12).map(|i| format!("192.168.1.{}", 100 + i)).collect();
    let rows: Vec<_> = peers.iter().map(|p| C { rx: 4000, ..c(p, Some(22)) }.dto()).collect();
    let findings = evaluate(&rows);
    assert_eq!(only(&findings, rule_ids::LATERAL_MOVEMENT).metric, Some(12.0));
}

#[test]
fn long_lived_unnamed_unclassified_after_threshold() {
    let row = [C { app: "TCP/8443", ..c("8.8.8.8", Some(8443)) }.dto()];
    assert!(!fires(&evaluate_full(&defaults(), &row, &NoThreatIntel, Some(now() - Duration::hours(1))), rule_ids::LONG_LIVED));
    assert!(fires(&evaluate_full(&defaults(), &row, &NoThreatIntel, Some(now() - Duration::hours(7))), rule_ids::LONG_LIVED));
}

#[test]
fn router_originated_and_closed_flows_are_ignored() {
    let mut router_own = c("8.8.8.8", Some(445)).dto();
    router_own.is_router_originated = true;
    let mut closed = c("8.8.8.8", Some(3389)).dto();
    closed.is_open = false;
    assert!(evaluate(&[router_own, closed]).is_empty());
}

#[test]
fn doh_resolver_is_info() {
    let findings = evaluate(&[c("1.1.1.1", Some(443)).dto()]);
    assert_eq!(only(&findings, rule_ids::DNS_OVER_HTTPS).severity, INFO);
}

#[test]
fn vpn_tunnel_wireguard_is_info() {
    let findings = evaluate(&[C { proto: "UDP", app: "WireGuard", ..c("185.65.135.10", Some(51820)) }.dto()]);
    let f = only(&findings, "vpn-tunnel");
    assert_eq!(f.severity, INFO);
    assert!(f.detail.contains("WireGuard"));
}

#[test]
fn vpn_tunnel_pptp_is_warning() {
    let findings = evaluate(&[C { app: "PPTP VPN", ..c("185.65.135.10", Some(1723)) }.dto()]);
    let f = only(&findings, "vpn-tunnel");
    assert_eq!(f.severity, WARNING);
    assert!(f.title.contains("PPTP"));
}

#[test]
fn vpn_tunnel_wifi_calling_is_not_a_vpn() {
    let row = C { proto: "UDP", app: "IPSec VPN", domain: Some("epdg.epc.mnc001.mcc262.pub.3gppnetwork.org"), ..c("80.187.1.1", Some(4500)) };
    assert!(!fires(&evaluate(&[row.dto()]), "vpn-tunnel"));
}

#[test]
fn remote_desktop_anydesk_is_info() {
    let findings = evaluate(&[C { app: "AnyDesk", domain: Some("relay-1.net.anydesk.com"), ..c("195.181.174.1", Some(443)) }.dto()]);
    assert_eq!(only(&findings, "remote-desktop").severity, INFO);
}

#[test]
fn remote_desktop_icmp_to_a_hoster_is_not_a_session() {
    let row = C { proto: "ICMP", app: "TeamViewer", ..c("144.208.192.250", None) };
    assert!(!fires(&evaluate(&[row.dto()]), "remote-desktop"));
}

#[test]
fn port_forward_inbound_service_is_reported_risky_and_vpn_ports_are_left_to_their_rules() {
    let findings = evaluate(&[
        C { inbound: true, app: "Unknown", ..c("8.8.8.8", Some(8443)) }.dto(),
        C { inbound: true, app: "Unknown", ..c("8.8.4.4", Some(8443)) }.dto(),
        C { inbound: true, ..c("8.8.8.8", Some(3389)) }.dto(),
        C { proto: "UDP", inbound: true, app: "WireGuard", ..c("8.8.8.8", Some(51820)) }.dto(),
        C { proto: "ICMPV6", client: "2a00:6020::10", inbound: true, app: "ICMP", ..c("2600:1f18::1", None) }.dto(),
    ]);
    let forward = only(&findings, "port-forward");
    assert_eq!(forward.port, Some(8443));
    assert_eq!(forward.metric, Some(2.0));
    assert!(findings.iter().any(|f| f.rule_id == "vpn-tunnel" && f.title.contains("reachable")));
}

// ── IP ranges and feeds ──

#[test]
fn ip_range_set_contains() {
    let cases = [
        ("45.9.148.0/24", "45.9.148.50", true),
        ("45.9.148.0/24", "45.9.149.1", false),
        ("2a0e:1c80::/29", "2a0e:1c80:1::5", true),
        ("8.8.8.8", "8.8.8.8", true),
    ];
    for (range, ip, expected) in cases {
        let r = parse_public_range(range).unwrap_or_else(|| panic!("{range} rejected"));
        assert_eq!(IpRangeSet::build(vec![r]).contains_str(ip), expected, "{range} ∋ {ip}");
    }
}

#[test]
fn ip_range_set_rejects_private_and_absurd_ranges() {
    for range in ["10.0.0.0/8", "192.168.0.0/16", "224.0.0.0/3", "0.0.0.0/8", "1.0.0.0/4"] {
        assert!(parse_public_range(range).is_none(), "{range}");
    }
}

#[test]
fn contains_domain_or_parent_matches_subdomains_but_not_tld() {
    let set: HashSet<String> = ["evil.example".to_string()].into();
    assert!(contains_domain_or_parent(&set, "cdn.evil.example"));
    assert!(contains_domain_or_parent(&set, "evil.example"));
    assert!(!contains_domain_or_parent(&set, "notevil.example"));
    assert!(!contains_domain_or_parent(&["example".to_string()].into(), "foo.example"));
}

#[test]
fn is_public_ip() {
    let cases = [
        ("8.8.8.8", true),
        ("192.168.1.1", false),
        ("100.64.1.1", false),
        ("172.20.0.1", false),
        ("2001:4860::1", true),
        ("fd00::1", false),
        ("fe80::1", false),
    ];
    for (ip, expected) in cases {
        assert_eq!(crate::services::net::is_public_ip_str(ip), expected, "{ip}");
    }
}

// ── DNS ──

fn resolve(ip: &str) -> ClientRef {
    if ip == "192.168.1.10" {
        ClientRef { key: "AA:BB:CC:00:00:01".into(), mac: None, label: "laptop".into() }
    } else {
        ClientRef { key: ip.into(), mac: None, label: ip.into() }
    }
}

#[test]
fn base_domains() {
    for (domain, expected) in [("a.b.example.com", "example.com"), ("www.bbc.co.uk", "bbc.co.uk"), ("example.com", "example.com")] {
        assert_eq!(base_domain(domain), expected, "{domain}");
    }
}

#[test]
fn looks_generated_labels() {
    let set = defaults();
    let p = set.params(rule_ids::DGA);
    let cases = [("stackoverflow", false), ("google", false), ("xkqzvbnmtrwp", true), ("a7k29xq4mz8r", true), ("microsoftonline", false)];
    for (label, expected) in cases {
        assert_eq!(looks_generated(label, p), expected, "{label}");
    }
}

struct DomainIntel(&'static str);

impl ThreatLookup for DomainIntel {
    fn match_ip(&self, _: &str, _: Option<i32>) -> Vec<ThreatMatch> {
        vec![]
    }
    fn match_domain(&self, domain: &str) -> Vec<ThreatMatch> {
        if contains_domain_or_parent(&[self.0.to_string()].into(), domain) {
            vec![threat("urlhaus", "URLhaus", CRITICAL, "malware")]
        } else {
            vec![]
        }
    }
}

#[test]
fn dns_blocklisted_domain_is_reported() {
    let findings = DnsAnalyzer::default().observe(&defaults(), &DomainIntel("evil.example"), &resolve, "192.168.1.10", "cdn.evil.example", "A", now());
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, rule_ids::DNS_THREAT);
    assert_eq!(findings[0].client_key.as_deref(), Some("AA:BB:CC:00:00:01"));
    assert!(findings[0].detail.contains("laptop"));
}

#[test]
fn dns_tunnelling_fires_after_many_long_unique_subdomains() {
    let set = defaults();
    let analyzer = DnsAnalyzer::default();
    let mut last = vec![];
    for i in 0..set.params(rule_ids::DNS_TUNNEL).int("uniqueNames", 0) {
        let name = format!("{}{i}.t.tunnel.example", Uuid::new_v4().simple());
        last = analyzer.observe(&set, &NoThreatIntel, &resolve, "192.168.1.10", &name, "TXT", now() + Duration::seconds(i));
    }
    assert!(fires(&last, rule_ids::DNS_TUNNEL));
}

#[test]
fn dns_tunnelling_ignores_allowlisted_reputation_lookups() {
    let set = defaults();
    let analyzer = DnsAnalyzer::default();
    let mut findings = vec![];
    for _ in 0..150 {
        let name = format!("{}.avqs.mcafee.com", Uuid::new_v4().simple());
        findings.extend(analyzer.observe(&set, &NoThreatIntel, &resolve, "192.168.1.10", &name, "A", now()));
    }
    assert!(!fires(&findings, rule_ids::DNS_TUNNEL));
}

#[test]
fn dns_dga_fires_on_many_random_domains() {
    let set = defaults();
    let analyzer = DnsAnalyzer::default();
    let labels = [
        "xkqzvbnmtrwp", "qwrtzpsdfghj", "zxcvbnmlkjhg", "pqwrtzxcvbnm", "mnbvcxzlkjhg", "hjklzxcvbnmq", "tzrwqpsdfgkl", "vbnmzxcwrtpq",
        "lkjhgfdszxcv", "rtzpqwxcvbnm",
    ];
    let findings: Vec<IdsFinding> =
        labels.iter().flat_map(|l| analyzer.observe(&set, &NoThreatIntel, &resolve, "192.168.1.10", &format!("{l}.com"), "A", now())).collect();
    assert!(fires(&findings, rule_ids::DGA));
}

#[test]
fn dns_single_label_and_local_names_are_ignored() {
    let set = defaults();
    let analyzer = DnsAnalyzer::default();
    let intel = DomainIntel("nas.lan");
    assert!(analyzer.observe(&set, &intel, &resolve, "192.168.1.10", "xkqzvbnmtrwp", "A", now()).is_empty());
    assert!(analyzer.observe(&set, &intel, &resolve, "192.168.1.10", "nas.lan", "A", now()).is_empty());
}

// ── Router log ──

fn log(topics: &str, message: &str, second: i64) -> RouterLogEntry {
    RouterLogEntry { timestamp: now() + Duration::seconds(second), time: String::new(), topics: topics.into(), message: message.into() }
}

fn observe_log(analyzer: &RouterLogAnalyzer, set: &IdsRuleSet, entry: RouterLogEntry) -> Vec<IdsFinding> {
    analyzer.observe(set, &resolve, &|user| user == "mikronet", &entry)
}

#[test]
fn log_login_failures_escalate_to_brute_force() {
    let set = defaults();
    let analyzer = RouterLogAnalyzer::default();
    let mut last = vec![];
    for i in 0..set.params(rule_ids::LOGIN_FAILURE).int("criticalCount", 0) {
        last = observe_log(&analyzer, &set, log("system,error,critical", "login failure for user admin from 185.220.101.5 via ssh", i));
    }
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].rule_id, rule_ids::LOGIN_FAILURE);
    assert_eq!(last[0].severity, CRITICAL);
    assert_eq!(last[0].peer_ip.as_deref(), Some("185.220.101.5"));
}

#[test]
fn log_single_lan_failure_is_info() {
    let findings =
        observe_log(&RouterLogAnalyzer::default(), &defaults(), log("system,error,critical", "login failure for user admin from 192.168.1.10 via winbox", 0));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, INFO);
    assert_eq!(findings[0].client_key.as_deref(), Some("AA:BB:CC:00:00:01"));
}

#[test]
fn log_service_account_api_login_is_ignored_public_login_warns() {
    let (set, analyzer) = (defaults(), RouterLogAnalyzer::default());
    assert!(observe_log(&analyzer, &set, log("system,info,account", "user mikronet logged in from 192.168.1.5 via api", 0)).is_empty());
    let findings = observe_log(&analyzer, &set, log("system,info,account", "user admin logged in from 8.8.8.8 via winbox", 0));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, WARNING);
}

#[test]
fn log_config_changes() {
    let cases = [
        ("filter rule changed by admin", "admin", WARNING),
        (
            "item added by winbox-3.40/tcp-msg(winbox):admin@192.168.1.10 (/system scheduler add name=x on-event=y)",
            "admin",
            WARNING,
        ),
        ("interface comment changed by admin", "admin", INFO),
    ];
    for (message, user, severity) in cases {
        let findings = observe_log(&RouterLogAnalyzer::default(), &defaults(), log("system,info", message, 0));
        assert_eq!(findings.len(), 1, "{message}");
        assert_eq!(findings[0].rule_id, rule_ids::CONFIG_CHANGE);
        assert_eq!(findings[0].key, format!("config|{user}"));
        assert_eq!(findings[0].severity, severity, "{message}");
    }
}

#[test]
fn log_firewall_hits_become_a_scan_after_many_ports() {
    let set = defaults();
    let analyzer = RouterLogAnalyzer::default();
    let mut last = vec![];
    for port in 20..20 + set.params(rule_ids::FIREWALL_LOG).int("scanPorts", 0) {
        let msg = format!(
            "WAN-DROP input: in:ether1 out:(unknown 0), connection-state:new src-mac 00:11:22:33:44:55, proto TCP (SYN), 45.9.148.50:51234->93.184.216.34:{port}, len 60"
        );
        last = observe_log(&analyzer, &set, log("firewall,info", &msg, 0));
    }
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].rule_id, rule_ids::FIREWALL_LOG);
    assert_eq!(last[0].severity, WARNING);
    assert_eq!(last[0].key, "fwlog|WAN-DROP|45.9.148.50");
    assert_eq!(last[0].peer_ip.as_deref(), Some("45.9.148.50"));
}

#[test]
fn log_firewall_hits_from_many_internet_sources_roll_up_into_one_incident() {
    let set = defaults();
    let analyzer = RouterLogAnalyzer::default();
    let mut keys: Vec<String> = (1..=50)
        .flat_map(|i| {
            let msg = format!("WAN-DROP input: in:ether1 out:(unknown 0), proto TCP (SYN), 45.9.148.{i}:51234->93.184.216.34:22, len 60");
            observe_log(&analyzer, &set, log("firewall,info", &msg, 0))
        })
        .map(|f| f.key)
        .collect();
    keys.dedup();
    assert_eq!(keys, ["fwlog|WAN-DROP|*"]);
}

#[test]
fn split_endpoints() {
    let cases = [
        ("1.2.3.4:80", "1.2.3.4", Some(80)),
        ("1.2.3.4", "1.2.3.4", None),
        ("[2001:db8::1]:443", "2001:db8::1", Some(443)),
        ("2001:db8::1", "2001:db8::1", None),
    ];
    for (text, ip, port) in cases {
        assert_eq!(split_endpoint(text), (Some(ip.to_string()), port), "{text}");
    }
}

// ── ARP, address lists, router hardening ──

#[test]
fn arp_ip_moving_while_old_mac_stays_present_is_a_conflict() {
    let (set, analyzer, device) = (defaults(), ArpAnalyzer::default(), Uuid::new_v4());
    analyzer.observe(&set, device, &[arp("AA:00:00:00:00:01", &["192.168.1.10"]), arp("AA:00:00:00:00:02", &["192.168.1.20"])], &HashSet::new(), &by_mac, &|_| false, now());
    let findings = analyzer.observe(
        &set,
        device,
        &[arp("AA:00:00:00:00:02", &["192.168.1.10", "192.168.1.20"]), arp("AA:00:00:00:00:01", &["192.168.1.11"])],
        &HashSet::from(["192.168.1.10".to_string()]),
        &by_mac,
        &|_| false,
        now() + Duration::seconds(5),
    );
    assert_eq!(only(&findings, rule_ids::ARP_CONFLICT).severity, CRITICAL);
}

#[test]
fn arp_dhcp_reassignment_is_not_a_conflict() {
    let (set, analyzer, device) = (defaults(), ArpAnalyzer::default(), Uuid::new_v4());
    analyzer.observe(&set, device, &[arp("AA:00:00:00:00:01", &["192.168.1.10"])], &HashSet::new(), &by_mac, &|_| false, now());
    let findings = analyzer.observe(&set, device, &[arp("AA:00:00:00:00:02", &["192.168.1.10"])], &HashSet::new(), &by_mac, &|_| false, now() + Duration::minutes(1));
    assert!(findings.is_empty());
}

/// The hosts in a router's neighbor table: MAC, addresses, and whether it is reachable.
fn neighbors(hosts: &[(&str, &[&str], bool)]) -> Ipv6Neighbors {
    let mut n = Ipv6Neighbors::default();
    for (mac, ips, is_reachable) in hosts {
        n.addresses.extend(ips.iter().map(|ip| (ip.parse().unwrap(), mac.to_string())));
        if *is_reachable {
            n.reachable.insert(mac);
        }
    }
    n
}

#[test]
fn an_ipv6_address_that_moves_is_a_conflict_once_its_old_host_is_reachable() {
    const A: &str = "AA:00:00:00:00:01";
    const B: &str = "aa:00:00:00:00:02";
    let (set, start) = (defaults(), now());
    let infra = HashSet::from(["2001:db8::5".to_string()]);
    // What the router has some minutes after A had both addresses, and whether that is a conflict
    let run = |readings: &[(i64, Ipv6Neighbors)]| {
        let (analyzer, device) = (ArpAnalyzer::default(), Uuid::new_v4());
        let observe = |n: &Ipv6Neighbors, at| analyzer.observe_ipv6(&set, device, n, &infra, &by_mac, start + Duration::minutes(at));
        assert!(observe(&neighbors(&[(A, &["2001:DB8:0::5", "2001:db8::6"], true)]), 0).is_empty());
        readings.iter().map(|(at, n)| observe(n, *at).into_iter().map(|f| (f.client_ip.unwrap(), f.severity)).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let device = || vec![("2001:db8::5".to_string(), CRITICAL)];
    let taken = |old_is_reachable| neighbors(&[(A, &["2001:db8::6"], old_is_reachable), (B, &["2001:db8::5"], true)]);

    assert_eq!(run(&[(1, taken(true)), (2, taken(true))]), [device(), vec![]], "reported once");
    assert_eq!(run(&[(1, neighbors(&[(A, &["2001:db8::5"], true), (B, &["2001:db8::6"], false)]))]), [vec![("2001:db8::6".to_string(), WARNING)]]);
    assert_eq!(run(&[(1, neighbors(&[(A, &[], true), (B, &["2001:db8::5"], true)]))]), [device()], "its only address");
    assert_eq!(run(&[(1, taken(false)), (20, taken(false)), (29, taken(true))]), [vec![], vec![], device()], "the old host was idle");
    assert_eq!(run(&[(1, taken(false)), (31, taken(false)), (32, taken(true))]), [vec![], vec![], vec![]], "it moved long ago");
    // Another MAC for the same host: a new network card, or a phone that changes its MAC
    assert_eq!(run(&[(1, neighbors(&[(B, &["2001:db8::5", "2001:db8::6"], true)]))]), [vec![]]);
    // On two interfaces, with an old entry on one of them
    for both in [[(A, true), (B, false)], [(B, false), (A, true)]] {
        assert_eq!(run(&[(1, neighbors(&both.map(|(mac, r)| (mac, &["2001:db8::5"][..], r))))]), [vec![]]);
    }
}

#[test]
fn remembered_ipv6_addresses_are_capped() {
    let ips: Vec<String> = (0..MAX_ARP_MEMORY).map(|i| format!("2001:db8::1:{i:x}")).collect();
    let known: Vec<&str> = ips.iter().map(String::as_str).collect();
    let (set, analyzer, device) = (defaults(), ArpAnalyzer::default(), Uuid::new_v4());
    let observe = |hosts: &[(&str, &[&str], bool)]| {
        let f = analyzer.observe_ipv6(&set, device, &neighbors(hosts), &HashSet::new(), &by_mac, now());
        f.into_iter().filter_map(|f| f.client_ip).collect::<Vec<_>>()
    };
    assert!(observe(&[("AA:00:00:00:00:01", &known, true)]).is_empty());
    assert!(observe(&[("AA:00:00:00:00:01", &["2001:db8::2:1"], true)]).is_empty());
    assert_eq!(observe(&[("AA:00:00:00:00:01", &[], true), ("AA:00:00:00:00:02", &["2001:db8::1:7", "2001:db8::2:1"], true)]), ["2001:db8::1:7"]);
}

#[test]
fn arp_one_mac_many_ips() {
    let entry = arp("AA:00:00:00:00:01", &["192.168.1.10", "192.168.1.11", "192.168.1.12", "192.168.1.13", "192.168.1.14"]);
    let findings = ArpAnalyzer::default().observe(&defaults(), Uuid::new_v4(), &[entry], &HashSet::new(), &by_mac, &|_| false, now());
    only(&findings, rule_ids::ARP_MULTI_IP);
}

#[test]
fn arp_addresses_an_admin_expects_do_not_count() {
    let addresses: Vec<String> = (10..15).chain(200..210).map(|i| format!("192.168.1.{i}")).collect();
    let node = |own: usize| arp("AA:00:00:00:00:01", &addresses[5 - own..].iter().map(String::as_str).collect::<Vec<_>>());
    let load_balancers = |ip: &str| ip.starts_with("192.168.1.20");
    let observe = |own| ArpAnalyzer::default().observe(&defaults(), Uuid::new_v4(), &[node(own)], &HashSet::new(), &by_mac, &load_balancers, now());
    assert!(observe(4).is_empty());
    let f = observe(5);
    let f = only(&f, rule_ids::ARP_MULTI_IP);
    assert_eq!((f.metric, f.evidence.len()), (Some(5.0), 5), "only the others are evidence");
}

#[test]
fn mute_by_client_address_range() {
    let mut f = finding();
    for (client, ip, expected) in [
        ("192.168.1.192/27", "192.168.1.200", true),
        ("192.168.1.192/27", "192.168.1.10", false),
        ("192.168.1.9-192.168.1.11", "192.168.1.10", true),
        ("192.168.1.9-192.168.1.11", "192.168.1.12", false),
        ("2001:db8:9::/64", "2001:db8:9::202", true),
        ("2001:db8:9::/64", "192.168.1.10", false),
        ("::/0", "192.168.1.10", false),
        ("2001:0db8:9:0::202", "2001:db8:9::202", true),
    ] {
        f.client_ip = Some(ip.into());
        assert_eq!(matches(IdsSuppression { clients: vec![client.into()], ..mute() }, &f), expected, "{client} {ip}");
    }
    // A client without a known MAC goes by its address
    (f.client_key, f.client_ip) = (Some("192.168.1.10".into()), None);
    assert!(matches(IdsSuppression { clients: vec!["192.168.1.0/24".into()], ..mute() }, &f));
}

#[test]
fn address_list_pattern_matching() {
    let cases = [
        ("port_scanners", "*scan*", true),
        ("ssh_stage3", "ssh_stage*", true),
        ("ssh_stage3", "*stage", false),
        ("allowed", "*scan*", false),
        ("blacklist", "blacklist", true),
    ];
    for (name, pattern, expected) in cases {
        assert_eq!(matches_pattern(name, pattern), expected, "{name} ~ {pattern}");
    }
}

fn row(kv: &[(&str, &str)]) -> Row {
    kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn address_list_lan_hosts_individually_internet_rolled_up() {
    let entry = |list: &str, address: &str, dynamic: &str| row(&[("list", list), ("address", address), ("dynamic", dynamic), ("timeout", "1d")]);
    let rows = [
        entry("port_scanners", "192.168.1.10", "true"),
        entry("port_scanners", "45.9.148.50", "true"),
        entry("port_scanners", "45.9.148.51", "true"),
        entry("port_scanners", "45.9.148.52", "false"),
        entry("allowed", "8.8.8.8", "true"),
    ];
    let set = defaults();
    let patterns = set.params(rule_ids::ADDRESS_LIST).strings("patterns").to_vec();
    let findings = address_lists(Uuid::new_v4(), &rows, &patterns, &resolve, now());
    assert_eq!(findings.len(), 2);
    assert!(findings.iter().any(|f| f.key == "addrlist|port_scanners|192.168.1.10" && f.severity == WARNING));
    assert!(findings.iter().any(|f| f.key == "addrlist|port_scanners" && f.metric == Some(2.0)));
}

#[test]
fn router_hardening_flags_clear_text_services_and_proxies() {
    let tables: HashMap<String, Vec<Row>> = HashMap::from([
        (
            "/ip/service/print".to_string(),
            vec![
                row(&[("name", "telnet"), ("port", "23"), ("disabled", "false"), ("address", "")]),
                row(&[("name", "ftp"), ("port", "21"), ("disabled", "true")]),
                row(&[("name", "www"), ("port", "80"), ("disabled", "false"), ("address", "192.168.88.0/24")]),
                row(&[("name", "api"), ("port", "8728"), ("disabled", "false")]),
            ],
        ),
        ("/ip/socks/print".to_string(), vec![row(&[("enabled", "true")])]),
        ("/ip/upnp/print".to_string(), vec![row(&[("enabled", "false")])]),
        ("/user/print".to_string(), vec![row(&[("name", "admin"), ("disabled", "false")])]),
    ]);
    let findings = router_hardening(Uuid::new_v4(), "gw", &tables, &|k| k == "admin-user", Utc::now());
    let ends = |suffix: &str| findings.iter().filter(|f| f.key.ends_with(suffix)).collect::<Vec<_>>();
    assert_eq!(ends("service-telnet").len(), 1);
    assert_eq!(ends("service-telnet")[0].severity, WARNING);
    assert_eq!(ends("service-www")[0].severity, INFO);
    assert_eq!(ends("socks")[0].severity, WARNING);
    for absent in ["service-ftp", "service-api", "upnp", "admin-user"] {
        assert!(ends(absent).is_empty(), "{absent} was flagged");
    }
    assert!(findings.iter().all(|f| f.rule_id == rule_ids::ROUTER_HARDENING));
}

// ── Mutes (suppressions) ──

fn mute() -> IdsSuppression {
    IdsSuppression {
        id: Uuid::new_v4(),
        name: None,
        enabled: true,
        rule_ids: vec![],
        clients: vec![],
        peer: None,
        ports: None,
        source_ports: None,
        protocol: None,
        direction: None,
        max_severity: None,
        reason: None,
        created_by: None,
        created_at: Utc::now(),
        expires_at: None,
    }
}

fn finding() -> IdsFinding {
    let mut f = IdsFinding::new("scan|AA|8.8.8.8", rule_ids::PORT_SCAN, WARNING, "Possible port scan", "touched 10 ports");
    f.client_key = Some("AA:BB:CC:00:00:01".into());
    f.client_ip = Some("192.168.1.10".into());
    f.peer_ip = Some("8.8.8.8".into());
    f.metric = Some(10.0);
    f
}

fn matches(s: IdsSuppression, f: &IdsFinding) -> bool {
    IdsMute::compile(s).matches(&MuteTarget::of_finding(f), Utc::now())
}

#[test]
fn mute_matching_by_rule_client_peer_and_port() {
    // rule, client, peer, ports, expected
    type Case<'a> = (Option<&'a str>, Option<&'a str>, Option<&'a str>, Option<&'a str>, bool);
    let cases: [Case; 7] = [
        (None, Some("AA:BB:CC:00:00:01"), None, None, true),
        (Some(rule_ids::PORT_SCAN), None, None, None, true),
        (Some(rule_ids::HOST_SWEEP), None, None, None, false),
        (None, None, Some("example.com"), None, true),
        (None, None, Some("other.com"), None, false),
        (None, Some("192.168.1.10"), None, Some("443"), true),
        (None, Some("192.168.1.10"), None, Some("80"), false),
    ];
    let mut f = finding();
    f.peer_domain = Some("cdn.example.com".into());
    f.port = Some(443);
    for (rule, client, peer, port, expected) in cases {
        let s = IdsSuppression {
            rule_ids: rule.map(|r| vec![r.to_string()]).unwrap_or_default(),
            clients: client.map(|c| vec![c.to_string()]).unwrap_or_default(),
            peer: peer.map(str::to_string),
            ports: port.map(str::to_string),
            ..mute()
        };
        assert_eq!(matches(s, &f), expected, "{rule:?} {client:?} {peer:?} {port:?}");
    }
}

#[test]
fn mute_port_lists_and_ranges() {
    let mut f = finding();
    f.port = Some(443);
    for (ports, expected) in [("22,443", true), ("400-500", true), ("80, 8000-9000", false)] {
        assert_eq!(matches(IdsSuppression { ports: Some(ports.into()), ..mute() }, &f), expected, "{ports}");
    }
}

#[test]
fn mute_source_port_matches_findings_without_a_single_source_port() {
    for (source_port, expected) in [(Some(50000), true), (Some(1234), false), (None, true)] {
        let mut f = finding();
        f.source_port = source_port;
        assert_eq!(matches(IdsSuppression { source_ports: Some("49152-65535".into()), ..mute() }, &f), expected, "{source_port:?}");
    }
}

#[test]
fn mute_protocol_and_direction() {
    let cases = [
        (Some("TCP"), None, false.into(), true),
        (Some("UDP"), None, false.into(), false),
        (None, Some("outbound"), Some(false), true),
        (None, Some("inbound"), Some(false), false),
        (None, Some("inbound"), Some(true), true),
        (None, Some("outbound"), None, false),
    ];
    for (protocol, direction, inbound, expected) in cases {
        let mut f = finding();
        f.protocol = Some("TCP".into());
        f.inbound = inbound;
        let s = IdsSuppression { protocol: protocol.map(str::to_string), direction: direction.map(str::to_string), ..mute() };
        assert_eq!(matches(s, &f), expected, "{protocol:?} {direction:?} {inbound:?}");
    }
}

#[test]
fn mute_max_severity_lets_worse_findings_through() {
    for (severity, expected) in [(INFO, true), (WARNING, true), (CRITICAL, false)] {
        let mut f = finding();
        f.severity = severity;
        let s = IdsSuppression { rule_ids: vec![rule_ids::PORT_SCAN.into()], max_severity: Some(WARNING), ..mute() };
        assert_eq!(matches(s, &f), expected, "{severity}");
    }
}

#[test]
fn mute_multiple_clients_and_rules_match_any() {
    let s = IdsSuppression {
        rule_ids: vec![rule_ids::HOST_SWEEP.into(), rule_ids::PORT_SCAN.into()],
        clients: vec!["192.168.1.99".into(), "aa:bb:cc:00:00:01".into()],
        ..mute()
    };
    assert!(matches(s, &finding()));
}

#[test]
fn mute_disabled_expired_or_without_criteria_never_matches() {
    assert!(!matches(IdsSuppression { rule_ids: vec![rule_ids::PORT_SCAN.into()], enabled: false, ..mute() }, &finding()));
    assert!(!matches(mute(), &finding()));
    let expired = IdsSuppression { rule_ids: vec![rule_ids::PORT_SCAN.into()], expires_at: Some(Utc::now() - Duration::minutes(1)), ..mute() };
    assert!(!matches(expired, &finding()));
}

#[test]
fn port_spec_is_normalized() {
    assert_eq!(normalize_ports(Some(" 443, 22,6000 - 6100,22")), Ok(Some("22,443,6000-6100".into())));
    assert_eq!(normalize_ports(Some("")), Ok(None));
    for invalid in ["70000", "100-50", "ssh"] {
        assert!(normalize_ports(Some(invalid)).is_err(), "{invalid}");
    }
}

#[test]
fn a_rules_file_that_still_customizes_the_retired_cloudflare_rule_loads() {
    let set = with_override(r#"{"rules":[{"id":"dns-category","enabled":false,"params":{"fetchPerScan":0}}]}"#).unwrap();
    assert!(set.find("dns-category").is_none());
    assert!(set.find(rule_ids::DNS_THREAT).is_some());
}

#[test]
fn services_marked_as_public_raise_no_findings_about_being_reachable() {
    let set = defaults();
    let label = |c: &ActiveConnectionDto| c.client_ip.clone();
    let mut intel = FakeIntel::default();
    intel.ips.insert("45.9.148.50".into(), vec![threat("drop", "Spamhaus DROP", CRITICAL, "reputation")]);
    intel.ips.insert("45.9.148.51".into(), vec![threat("tor", "Tor exits", WARNING, "tor-exit")]);
    let flow = |port, peer: &'static str, app: &'static str, inbound| C { app, inbound, ..c(peer, Some(port)) }.dto();
    let rows = [
        flow(443, "8.8.4.4", "HTTPS", true),
        flow(443, "45.9.148.50", "HTTPS", true),
        flow(443, "45.9.148.51", "HTTPS", true),
        flow(3389, "8.8.4.4", "RDP", true),
        flow(1194, "8.8.4.4", "OpenVPN", true),
    ];
    let rules = |public: &PublicServices, rows: &[ActiveConnectionDto]| {
        let mut ids: Vec<_> = evaluate_connection_rules(&set, &intel, public, rows, now(), &label, &|_| None).into_iter().map(|f| f.rule_id).collect();
        ids.sort();
        ids
    };
    assert_eq!(rules(&PublicServices::new(), &rows), ["port-forward", "risky-port", "threat-intel", "tor", "vpn-tunnel"]);
    let service = |protocol: &str, port| ("192.168.1.10".to_string(), protocol.to_string(), port);
    let public = PublicServices::from([service("TCP", 443), service("TCP", 3389), service("TCP", 1194)]);
    assert_eq!(rules(&public, &rows), [""; 0]);
    // A blocklisted host at a database or remote-access port is still worth knowing
    assert_eq!(rules(&public, &[flow(3389, "45.9.148.50", "RDP", true)]), ["threat-intel"]);
    // Another protocol is another service, and the client's own connections still count
    let quic = C { proto: "UDP", inbound: true, ..c("8.8.4.4", Some(443)) }.dto();
    let both = [rows[0].clone(), quic];
    assert_eq!(rules(&PublicServices::new(), &both), ["port-forward", "port-forward"]);
    // The ServicesByAddress migration writes such keys
    let keys: Vec<String> = evaluate_connection_rules(&set, &intel, &PublicServices::new(), &both, now(), &label, &|_| None).into_iter().map(|f| f.key).collect();
    assert_eq!(keys, ["port-forward|192.168.1.10|TCP|443", "port-forward|192.168.1.10|UDP|443"]);
    assert_eq!(rules(&PublicServices::from([service("TCP", 443)]), &both), ["port-forward"]);
    assert_eq!(rules(&public, &[flow(443, "45.9.148.50", "HTTPS", false)]), ["threat-intel"]);
}

#[test]
fn a_mark_is_for_one_address_of_a_host_and_follows_it_to_another() {
    let set = defaults();
    let label = |c: &ActiveConnectionDto| c.client_ip.clone();
    // Kubernetes nodes answer for load balancer addresses with their own MAC
    let (node_a, node_b) = ("AA:BB:CC:00:00:0A", "AA:BB:CC:00:00:0B");
    let visit = |client: &'static str, mac| C { client, mac: Some(mac), inbound: true, ..c("8.8.4.4", Some(443)) }.dto();
    let exposed = |public: &PublicServices, rows: &[ActiveConnectionDto]| -> Vec<_> {
        evaluate_connection_rules(&set, &NoThreatIntel, public, rows, now(), &label, &|_| None).into_iter().map(|f| (f.key, f.client_ip.unwrap())).collect()
    };
    let of = |ip: &str| (format!("port-forward|{ip}|TCP|443"), ip.to_string());
    let on_a = [visit("10.5.0.202", node_a), visit("10.5.0.205", node_a), visit("2001:db8:9::202", node_a)];
    let mut all = exposed(&PublicServices::new(), &on_a);
    all.sort();
    assert_eq!(all, [of("10.5.0.202"), of("10.5.0.205"), of("2001:db8:9::202")], "one incident for each service");
    let public = PublicServices::from([("10.5.0.202".into(), "TCP".into(), 443), ("2001:db8:9::202".into(), "TCP".into(), 443)]);
    assert_eq!(exposed(&public, &on_a), [of("10.5.0.205")], "the other service of the host still counts");
    assert_eq!(exposed(&public, &[visit("10.5.0.202", node_b), visit("2001:db8:9::202", node_b)]), [], "the mark moves along");
    // The same visitor at both: the mark of one doesn't answer the incident of the other
    let transfer = |client, port| C { client, mac: Some(node_a), inbound: true, tx: 2 << 30, ..c("8.8.4.4", Some(port)) }.dto();
    for (port, rule) in [(8443, "inbound-transfer"), (3389, "risky-port")] {
        let keys = |public: &PublicServices| -> Vec<_> {
            let rows = [transfer("10.5.0.202", port), transfer("10.5.0.205", port)];
            let mut found: Vec<_> = evaluate_connection_rules(&set, &NoThreatIntel, public, &rows, now(), &label, &|_| None)
                .into_iter().filter(|f| f.rule_id == rule).map(|f| f.client_ip.unwrap()).collect();
            found.sort();
            found
        };
        assert_eq!(keys(&PublicServices::new()), ["10.5.0.202", "10.5.0.205"], "{rule}");
        assert_eq!(keys(&PublicServices::from([("10.5.0.202".into(), "TCP".into(), port)])), ["10.5.0.205"], "{rule}");
    }
    // Without a mark, the move is no news either
    assert_eq!(exposed(&PublicServices::new(), &[visit("10.5.0.205", node_b)]), [of("10.5.0.205")]);
}

fn visits(n: usize, change: impl Fn(usize, &mut ActiveConnectionDto)) -> Vec<ActiveConnectionDto> {
    let visit = |i| {
        let mut row = C { inbound: true, ..c("203.0.113.5", Some(443)) }.dto();
        change(i, &mut row);
        row.id = format!("{}|{}|{:?}", row.peer_ip, row.client_ip, row.port);
        row
    };
    (0..n).map(visit).collect()
}

fn found(rows: &[ActiveConnectionDto], rule: &str) -> Option<String> {
    evaluate(rows).into_iter().find(|f| f.rule_id == rule).map(|f| f.detail)
}

#[test]
fn incoming_scans_are_noticed_across_ports_and_clients() {
    let unanswered = |row: &mut ActiveConnectionDto| {
        row.tx_bytes = 0;
        row.tcp_state = Some("syn-sent".into());
    };
    let ports = |n| visits(n, |i, row| { unanswered(row); row.port = Some(1000 + i as i32); });
    let hosts = |n| visits(n, |i, row| { unanswered(row); row.client_ip = format!("192.168.1.{i}"); row.client_mac = None; });
    assert_eq!(found(&ports(15), "inbound-scan").unwrap(), "203.0.113.5 tried 15 services on 1 client, most without an answer");
    assert_eq!(found(&hosts(15), "inbound-scan").unwrap(), "203.0.113.5 tried 15 services on 15 clients, most without an answer");
    assert_eq!(found(&ports(14), "inbound-scan"), None);
    // A visitor that uses many services gets answers, and a scan of the client's own is the outgoing rule's
    assert_eq!(found(&visits(40, |i, row| row.port = Some(1000 + i as i32)), "inbound-scan"), None);
    assert_eq!(found(&visits(40, |i, row| { unanswered(row); row.port = Some(1000 + i as i32); row.is_inbound = false; }), "inbound-scan"), None);
}

#[test]
fn floods_and_hogs_are_told_from_a_busy_server() {
    let from = |i: usize| format!("198.18.{}.{}", i / 250, i % 250);
    let busy = visits(5_000, |i, row| row.peer_ip = from(i));
    for rule in ["connection-flood", "inbound-flood", "inbound-hog", "inbound-scan"] {
        assert_eq!(found(&busy, rule), None, "{rule}");
    }
    let handshakes = |n| visits(n, |i, row| (row.peer_ip, row.tcp_state) = (from(i), Some("syn-received".into())));
    assert_eq!(
        found(&handshakes(500), "inbound-flood").unwrap(),
        "500 unanswered connections from 500 internet hosts to 192.168.1.10:443 (TCP) — a flood, or the service is down or overloaded"
    );
    assert_eq!(found(&handshakes(499), "inbound-flood"), None);
    let datagrams = |sent| visits(500, |i, row| (row.peer_ip, row.protocol, row.tcp_state, row.tx_bytes) = (from(i), "UDP".into(), None, sent));
    assert!(found(&datagrams(0), "inbound-flood").is_some() && found(&datagrams(1), "inbound-flood").is_none());
    let hog = |n| visits(1, |_, row| row.connection_count = n);
    assert_eq!(found(&hog(1_000), "inbound-hog").unwrap(), "203.0.113.5 holds 1,000 connections to 192.168.1.10");
    assert_eq!(found(&hog(999), "inbound-hog"), None);
    let v6 = visits(1, |_, row| (row.peer_ip, row.connection_count) = ("2001:db8::9".into(), 1_000));
    assert_eq!(found(&v6, "inbound-hog").unwrap(), "2001:db8::9 holds 1,000 connections to 192.168.1.10");
    // A flood of one service doesn't hide a visitor that takes up another
    let mut both = handshakes(500);
    both.extend(visits(1, |_, row| (row.port, row.connection_count) = (Some(22), 1_000)));
    assert!(found(&both, "inbound-flood").is_some() && found(&both, "inbound-hog").is_some());
    // The client's own connections still have a limit
    assert!(found(&[C { count: 1_500, ..c("203.0.113.5", Some(443)) }.dto()], "connection-flood").is_some());
}

#[test]
fn large_transfers_to_visitors_count_unless_the_service_is_public() {
    let set = defaults();
    let label = |c: &ActiveConnectionDto| c.client_ip.clone();
    let rows = |tx| visits(1, |_, row| row.tx_bytes = tx);
    let found = |public: &PublicServices, tx| {
        evaluate_connection_rules(&set, &NoThreatIntel, public, &rows(tx), now(), &label, &|_| None).iter().any(|f| f.rule_id == "inbound-transfer")
    };
    assert!(found(&PublicServices::new(), 1 << 30));
    assert!(!found(&PublicServices::new(), (1 << 30) - 1));
    let detail = |port| {
        let rows = visits(1, |_, row| (row.tx_bytes, row.port) = (1 << 30, port));
        evaluate(&rows).into_iter().find(|f| f.rule_id == "inbound-transfer").unwrap().detail
    };
    assert_eq!(detail(Some(443)), "192.168.1.10:443 sent 1 GB to 203.0.113.5, which connected from the internet");
    assert_eq!(detail(None), "192.168.1.10 sent 1 GB to 203.0.113.5, which connected from the internet");
    assert!(!found(&PublicServices::from([("192.168.1.10".into(), "TCP".into(), 443)]), 1 << 30));
}

#[test]
fn incoming_and_outgoing_connections_are_incidents_of_their_own() {
    // The IncidentDirection and ServicesByAddress migrations write such keys
    let rows = [true, false].map(|inbound| C { inbound, ..c("203.0.113.5", Some(3389)) }.dto());
    let mut keys: Vec<String> = evaluate(&rows).into_iter().filter(|f| f.rule_id == "risky-port").map(|f| f.key).collect();
    keys.sort();
    assert_eq!(keys, ["risky-port|192.168.1.10|203.0.113.5|3389|inbound", "risky-port|192.168.1.10|203.0.113.5|3389|outbound"]);
}

#[test]
fn an_incident_that_comes_back_while_it_cannot_be_stored_keeps_its_history() {
    let ids = super::IdsService::new(None, None);
    let report = |severity, metric| {
        let mut f = IdsFinding::new("k", "inbound-hog", severity, "t", format!("{severity}"));
        f.metric = Some(metric);
        ids.report(vec![f], now());
    };
    report(CRITICAL, 9.0);
    let mut inc = ids.inner.lock().open.remove("k").unwrap();
    (inc.db_id, inc.first_seen) = (7, now() - Duration::minutes(30));
    report(WARNING, 2.0);
    let write = |inc: &super::OpenIncident| super::Write { inc: inc.clone(), resolve: true, notified: CRITICAL, resumed: false };
    // The second time it already has its history
    for _ in 0..2 {
        ids.keep_unsaved(vec![write(&inc)], now());
        let g = ids.inner.lock();
        let o = &g.open["k"];
        assert_eq!((o.db_id, o.first_seen, o.hits, o.severity, o.peak, o.detail.as_str()), (7, inc.first_seen, 2, CRITICAL, Some(9.0), "3"));
        assert_eq!((o.significant, o.notified_severity), (true, CRITICAL));
    }
}

#[test]
fn open_incidents_only_compete_with_those_as_severe_and_from_the_same_side() {
    // Adds up to 10,000 of each, and returns how many were added
    let run = |steps: &[(i32, bool)]| {
        let mut g = Inner::default();
        let mut add = |(severity, from_outside): &(i32, bool)| {
            let before = g.open.len();
            for i in 0..10_000 {
                let mut f = IdsFinding::new(format!("{severity}|{from_outside}|{i}"), rule_ids::LOGIN_FAILURE, *severity, "x", "x");
                // Half of them are failed logins, which only have a peer if it is on the internet
                match i % 2 {
                    0 => f.inbound = Some(*from_outside),
                    _ => f.peer_ip = from_outside.then(|| "203.0.113.9".into()),
                }
                IdsService::fold(&mut g, &f, now());
            }
            g.open.len() - before
        };
        steps.iter().map(&mut add).collect::<Vec<_>>()
    };
    const OWN: bool = false;
    const OUTSIDE: bool = true;
    let from_info_to_critical = [(INFO, OUTSIDE), (WARNING, OUTSIDE), (CRITICAL, OUTSIDE), (INFO, OWN), (WARNING, OWN), (CRITICAL, OWN)];
    assert_eq!(run(&from_info_to_critical), [1_000, 1_500, 2_500, 4_000, 1_000, 2_500]);
    assert_eq!(run(&[(CRITICAL, OWN), (WARNING, OWN), (INFO, OWN), (WARNING, OUTSIDE), (CRITICAL, OUTSIDE)]), [7_500, 0, 0, 2_500, 2_500]);
    assert_eq!(run(&[(CRITICAL, OUTSIDE), (INFO, OUTSIDE), (INFO, OWN), (WARNING, OWN)]), [5_000, 0, 4_000, 1_000]);
}
