//! Classification behaviour and the structure of app-signatures.json (ported from the .NET
//! ApplicationClassifierTests, AppSignaturesFileTests and ApplicationClassifierPerformanceTests).

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::*;

fn cls() -> Arc<Classifier> {
    global()
}

/// classify() with named evidence, like the C# optional parameters.
#[derive(Default, Clone, Copy)]
struct Ev<'a> {
    as_name: Option<&'a str>,
    as_domain: Option<&'a str>,
    host: Option<&'a str>,
    ptr: bool,
    source_port: Option<i32>,
}

fn classify_ev(proto: &str, port: Option<i32>, e: Ev) -> String {
    cls().classify(proto, port, e.as_name, e.as_domain, e.host, e.ptr, e.source_port)
}

fn explain_ev(proto: &str, port: Option<i32>, e: Ev) -> ExplainResult {
    cls().explain(proto, port, e.as_name, e.as_domain, e.host, usize::MAX, e.ptr, e.source_port)
}

fn port_only(proto: &str, port: i32) -> String {
    classify_ev(proto, Some(port), Ev::default())
}

// ── Port / protocol only ──

#[test]
fn well_known_ports() {
    let cases: [(&str, i32, &str); 45] = [
        ("TCP", 80, "HTTP"),
        ("TCP", 443, "HTTPS"),
        ("UDP", 443, "QUIC / HTTP3"),
        ("TCP", 22, "SSH"),
        ("TCP", 53, "DNS"),
        ("UDP", 53, "DNS"),
        ("TCP", 3389, "RDP"),
        ("TCP", 25, "Email (SMTP)"),
        ("TCP", 993, "Email (IMAP)"),
        ("TCP", 5432, "PostgreSQL"),
        ("TCP", 3306, "MySQL"),
        ("TCP", 6379, "Redis"),
        ("UDP", 51820, "WireGuard"),
        ("TCP", 1194, "OpenVPN"),
        ("TCP", 8728, "RouterOS API"),
        ("TCP", 8291, "Winbox"),
        ("TCP", 445, "SMB / CIFS"),
        ("TCP", 21, "FTP"),
        ("UDP", 123, "NTP"),
        ("UDP", 161, "SNMP"),
        ("TCP", 25565, "Minecraft"),
        ("TCP", 8006, "Proxmox VE"),
        ("TCP", 8123, "Home Assistant"),
        ("UDP", 9987, "TeamSpeak"),
        ("UDP", 5353, "mDNS"),
        ("TCP", 853, "DNS over TLS"),
        ("TCP", 179, "BGP"),
        ("TCP", 5000, "Synology DSM"),
        ("TCP", 1935, "RTMP (Streaming)"),
        ("TCP", 8443, "HTTPS (Alt)"),
        ("UDP", 27015, "Steam"),
        ("UDP", 27030, "Steam"),
        ("TCP", 27036, "Steam"),
        ("TCP", 1119, "Battle.net"),
        ("TCP", 3074, "Xbox Live"),
        ("UDP", 67, "DHCP"),
        ("UDP", 547, "DHCPv6"),
        ("UDP", 514, "Syslog"),
        ("TCP", 5900, "VNC"),
        ("TCP", 5909, "VNC"),
        ("TCP", 4500, "IPSec VPN"),
        ("TCP", 1701, "L2TP VPN"),
        ("TCP", 2375, "Docker"),
        ("TCP", 6443, "Kubernetes API"),
        ("TCP", 2379, "etcd"),
    ];
    for (proto, port, expected) in cases {
        assert_eq!(port_only(proto, port), expected, "{proto}/{port}");
    }
}

#[test]
fn protocols_without_ports_return_the_protocol_name() {
    let cases = [
        ("ICMP", "ICMP"),
        ("GRE", "GRE / VPN"),
        ("ESP", "IPSec VPN"),
        ("OSPF", "OSPF"),
        ("IGMP", "IGMP"),
        ("VRRP", "VRRP"),
    ];
    for (proto, expected) in cases {
        assert_eq!(classify_ev(proto, None, Ev::default()), expected, "{proto}");
    }
}

#[test]
fn icmp_is_never_named_after_the_peer() {
    // A ping to a RIPE Atlas anchor hosted by Anexia, or to Google, is still just ICMP
    for proto in ["ICMP", "ICMPV6"] {
        let anchor = Ev {
            as_name: Some("Anexia Cloud Solutions GmbH"),
            host: Some("at-lei-as40980-client.anchors.atlas.ripe.net"),
            ..Ev::default()
        };
        assert_eq!(classify_ev(proto, None, anchor), "ICMP");
        let google = Ev { as_name: Some("Google LLC"), as_domain: Some("google.com"), ..Ev::default() };
        assert_eq!(classify_ev(proto, None, google), "ICMP");
    }
}

#[test]
fn unknown_ports_keep_protocol_and_port() {
    assert_eq!(port_only("TCP", 40800), "TCP/40800");
    // Unknown low ports stay visible instead of being lumped into a generic bucket
    assert_eq!(port_only("TCP", 7), "TCP/7");
    assert_eq!(port_only("TCP", 0), "TCP"); // port 0 means no port
    assert_eq!(port_only("tcp", 443), "HTTPS"); // protocol is case-insensitive
}

#[test]
fn source_port_identifies_gta_v() {
    // GTA V pins a fixed local UDP source port (6672) rather than a well-known destination port
    assert_eq!(classify_ev("UDP", Some(51234), Ev { source_port: Some(6672), ..Ev::default() }), "GTA V");
    assert_eq!(port_only("UDP", 51234), "UDP/51234");
}

// ── ASN evidence ──

#[test]
fn generic_port_refined_by_as_domain() {
    for (as_domain, expected) in [
        ("netflix.com", "Netflix"),
        ("google.com", "Google"),
        ("facebook.com", "Facebook / Meta"),
        ("discord.com", "Discord"),
        ("apple.com", "Apple"),
    ] {
        assert_eq!(classify_ev("TCP", Some(443), Ev { as_domain: Some(as_domain), ..Ev::default() }), expected, "{as_domain}");
    }
}

#[test]
fn generic_port_refined_by_as_name() {
    for (as_name, expected) in [
        ("GOOGLE LLC", "Google"),
        ("NETFLIX INC", "Netflix"),
        ("FACEBOOK, INC.", "Facebook / Meta"),
    ] {
        assert_eq!(classify_ev("TCP", Some(443), Ev { as_name: Some(as_name), ..Ev::default() }), expected, "{as_name}");
    }
}

#[test]
fn as_domain_outranks_as_name() {
    let e = Ev { as_name: Some("GOOGLE LLC"), as_domain: Some("netflix.com"), ..Ev::default() };
    assert_eq!(classify_ev("TCP", Some(443), e), "Netflix");
}

#[test]
fn unknown_high_port_refined_by_asn() {
    let e = Ev { as_name: Some("GOOGLE LLC"), as_domain: Some("google.com"), ..Ev::default() };
    assert_eq!(classify_ev("TCP", Some(40800), e), "Google");
}

#[test]
fn service_ports_outrank_asn() {
    let google = Ev { as_name: Some("GOOGLE LLC"), as_domain: Some("google.com"), ..Ev::default() };
    for (proto, port, expected) in [
        ("TCP", 22, "SSH"),
        ("TCP", 53, "DNS"),
        ("UDP", 123, "NTP"),
        ("TCP", 3389, "RDP"),
        ("TCP", 5432, "PostgreSQL"),
    ] {
        assert_eq!(classify_ev(proto, Some(port), google), expected, "{proto}/{port}");
    }
}

// ── Hostname evidence ──

#[test]
fn generic_port_refined_by_hostname() {
    for (host, expected) in [
        ("video.netflix.com", "Netflix"),
        ("api.spotify.com", "Spotify"),
        ("cdn.discordapp.com", "Discord"),
        ("static.xx.fbcdn.net", "Facebook / Meta"),
        ("upload.youtube.com", "YouTube"),
    ] {
        assert_eq!(classify_ev("TCP", Some(443), Ev { host: Some(host), ..Ev::default() }), expected, "{host}");
    }
}

fn full<'a>(as_name: &'a str, as_domain: &'a str, host: &'a str) -> Ev<'a> {
    Ev { as_name: Some(as_name), as_domain: Some(as_domain), host: Some(host), ..Ev::default() }
}

#[test]
fn hostname_outranks_asn() {
    // Netflix served from an Akamai ASN is still Netflix
    let e = full("AKAMAI TECHNOLOGIES", "akamai.com", "ipv4-c001.fra001.netflix.com");
    assert_eq!(classify_ev("TCP", Some(443), e), "Netflix");
}

#[test]
fn longest_hostname_fragment_wins() {
    let e = Ev { host: Some("courier.push.apple.com"), ..Ev::default() };
    assert_eq!(classify_ev("TCP", Some(443), e), "Apple Push Notifications");
}

#[test]
fn longest_host_keyword_wins() {
    // The "apple" and "push.apple" keyword rules are both scoped to the Akamai ASN
    let e = full("AKAMAI TECHNOLOGIES", "akamai.com", "courier.push.apple.com.akadns.net");
    assert_eq!(classify_ev("TCP", Some(443), e), "Apple Push Notifications");
}

#[test]
fn cdn_wrapper_hostname_resolves_to_origin() {
    let e = full("CLOUDFLARE", "cloudflare.com", "video.twimg.com.cdn.cloudflare.net");
    assert_eq!(classify_ev("TCP", Some(443), e), "X / Twitter");
}

// ── Combined signals ──

#[test]
fn asn_scoped_port_rule_beats_both_signals_alone() {
    // TCP/5223 alone is generic XMPP, apple.com alone is just "Apple"
    let apple = Ev { as_name: Some("APPLE INC."), as_domain: Some("apple.com"), ..Ev::default() };
    assert_eq!(classify_ev("TCP", Some(5223), apple), "Apple Push Notifications");
    assert_eq!(port_only("TCP", 5223), "XMPP / Game Chat");
    assert_eq!(classify_ev("TCP", Some(443), Ev { as_domain: Some("apple.com"), ..Ev::default() }), "Apple");
}

#[test]
fn host_keyword_scoped_by_asn_beats_parent_company_domain() {
    let e = full("FACEBOOK, INC.", "facebook.com", "whatsapp-cdn-shv-01-fra3.fbcdn.net");
    assert_eq!(classify_ev("TCP", Some(443), e), "WhatsApp");
}

#[test]
fn host_keyword_scoped_by_host_domain_works_with_isp_asn() {
    // ISP-hosted Meta cache: the ASN belongs to the ISP, only the hostname identifies the service
    let e = full("SOME ISP AG", "some-isp.de", "instagram.fbre2-2.fna.fbcdn.net");
    assert_eq!(classify_ev("TCP", Some(443), e), "Instagram");
}

// ── Explain ──

#[test]
fn explain_returns_winner_and_candidates() {
    let r = explain_ev("TCP", Some(5223), Ev { as_name: Some("APPLE INC."), as_domain: Some("apple.com"), ..Ev::default() });
    assert_eq!(r.app, "Apple Push Notifications");
    assert_eq!(r.source, "rules");
    assert!(r.candidates.iter().any(|c| c.app == "Apple"));
    assert!(r.candidates.iter().any(|c| c.app == "XMPP / Game Chat"));
    assert!(r.candidates.iter().all(|c| !c.evidence.is_empty()));
    let max = r.candidates.iter().map(|c| c.score).max().unwrap();
    assert_eq!(r.candidates[0].score, max);
}

#[test]
fn explain_without_match_reports_fallback() {
    let r = explain_ev("TCP", Some(40800), Ev::default());
    assert_eq!(r.app, "TCP/40800");
    assert_eq!(r.source, "fallback");
}

// ── Forward DNS vs PTR ──

#[test]
fn reverse_dns_hostname_counts_less_than_forward_dns() {
    // The same hostname is weaker evidence when it only comes from a PTR record
    let host = full("AKAMAI-AS", "akamai.com", "e6858.dscx.akamaiedge.net");
    let best = |r: ExplainResult| r.candidates.iter().map(|c| c.score).max().unwrap();
    let forward = best(explain_ev("TCP", Some(443), host));
    let reverse = best(explain_ev("TCP", Some(443), Ev { ptr: true, ..host }));
    assert!(reverse < forward, "PTR score {reverse} should be below forward score {forward}");
}

#[test]
fn forward_dns_beats_hoster_ptr_name() {
    // A PTR name pointing at the hoster must not outrank what the client actually resolved
    let netflix = full("AKAMAI-AS", "akamai.com", "ipv4-c001.fra001.ix.nflxvideo.net");
    assert_eq!(classify_ev("TCP", Some(443), netflix), "Netflix");
    let hoster = Ev { ptr: true, ..full("AKAMAI-AS", "akamai.com", "a23-45-67-89.deploy.static.akamaitechnologies.com") };
    assert_eq!(classify_ev("TCP", Some(443), hoster), "Akamai CDN");
}

#[test]
fn invalid_signature_file_is_rejected() {
    assert!(Classifier::from_json("not json").is_err());
}

// ── Real-world samples ──
// proto, port, AS name, AS domain, hostname -> expected application.
// Add a row here whenever a misclassification is fixed in app-signatures.json.

#[test]
fn real_world_samples() {
    #[rustfmt::skip]
    type Sample<'a> = (&'a str, i32, Option<&'a str>, Option<&'a str>, Option<&'a str>, &'a str);
    let cases: [Sample; 66] = [
        // Streaming served from the provider's own ASN and from ISP/CDN caches
        ("TCP", 443, Some("NETFLIX-ASN"), Some("netflix.com"), Some("ipv4-c001.fra001.ix.nflxvideo.net"), "Netflix"),
        ("UDP", 443, Some("GOOGLE"), Some("google.com"), Some("rr1---sn-4g5e6nez.googlevideo.com"), "YouTube"),
        ("TCP", 443, Some("AKAMAI-AS"), Some("akamai.com"), Some("audio-ak-spotify-com.akamaized.net"), "Spotify"),
        ("TCP", 443, Some("AMAZON-02"), Some("amazonaws.com"), Some("video-weaver.fra05.hls.ttvnw.net"), "Twitch"),
        ("TCP", 443, Some("AMAZON-02"), Some("amazonaws.com"), Some("atv-ps-eu.amazonvideo.com"), "Amazon Prime Video"),
        // Meta properties hosted under shared parent domains
        ("TCP", 443, Some("FACEBOOK"), Some("facebook.com"), Some("instagram.fbre2-1.fna.fbcdn.net"), "Instagram"),
        ("TCP", 443, Some("FACEBOOK"), Some("facebook.com"), Some("whatsapp-cdn-shv-01-fra3.fbcdn.net"), "WhatsApp"),
        ("TCP", 443, Some("FACEBOOK"), Some("facebook.com"), Some("edge-mqtt-shv-01-fra3.facebook.com"), "Facebook / Meta"),
        // Google product split
        ("TCP", 443, Some("GOOGLE"), Some("google.com"), Some("mail.google.com"), "Gmail"),
        ("TCP", 5228, Some("GOOGLE"), Some("google.com"), None, "Firebase Cloud Messaging"),
        ("TCP", 443, Some("GOOGLE"), Some("google.com"), Some("fonts.gstatic.com"), "Google Fonts"),
        ("UDP", 53, Some("GOOGLE"), Some("google.com"), Some("dns.google"), "DNS"),
        // Apple
        ("TCP", 5223, Some("APPLE-ENGINEERING"), Some("apple.com"), None, "Apple Push Notifications"),
        ("TCP", 443, Some("APPLE-ENGINEERING"), Some("apple.com"), Some("swcdn.apple.com"), "Apple Updates"),
        ("TCP", 443, Some("CLOUDFLARENET"), Some("cloudflare.com"), Some("mask-h2.icloud.com"), "iCloud Private Relay"),
        // Infrastructure and self-hosted services keep their protocol identity
        ("TCP", 22, Some("HETZNER-AS"), Some("hetzner.com"), Some("static.1.2.3.4.clients.your-server.de"), "SSH"),
        ("TCP", 8007, Some("OVH SAS"), Some("ovh.com"), None, "Proxmox Backup Server"),
        ("TCP", 32400, None, None, None, "Plex Media Server"),
        ("UDP", 41641, None, None, None, "Tailscale"),
        ("TCP", 6881, None, None, None, "BitTorrent"),
        // Ephemeral UDP ports that collide with legacy defaults must not outrank the peer's ASN:
        // cloud gaming / WebRTC media picks ports in the traceroute and RTP ranges.
        ("UDP", 33442, Some("AMAZON-02"), Some("amazonaws.com"), None, "Amazon / AWS"),
        ("UDP", 33451, Some("Amazon.com, Inc."), Some("amazonaws.com"), Some("ec2-18-194-207-108.eu-central-1.compute.amazonaws.com"), "Amazon / AWS"),
        ("UDP", 50012, Some("AMAZON-02"), Some("amazonaws.com"), None, "Amazon / AWS"),
        ("UDP", 16400, Some("GOOGLE"), Some("google.com"), None, "Google"),
        // ...but with no other evidence the legacy meaning still stands
        ("UDP", 33442, None, None, None, "Traceroute"),
        ("UDP", 33435, Some("B.Root-Server-OPS"), None, Some("b.root-servers.net"), "Traceroute"),
        ("UDP", 16400, None, None, None, "RTP (VoIP)"),
        // The 50000-50100 "TeamSpeak voice" range was dropped: it is pure ephemeral noise
        ("UDP", 50012, None, None, None, "UDP/50012"),
        ("UDP", 443, Some("AMAZON-02"), Some("amazonaws.com"), Some("luna.amazon.com"), "Amazon Luna"),
        // Apple software distribution hides behind the aaplimg.com cache domain
        ("TCP", 443, Some("APPLE-ENGINEERING"), Some("apple.com"), Some("updates.g.aaplimg.com"), "Apple Updates"),
        ("TCP", 443, Some("APPLE-ENGINEERING"), Some("apple.com"), Some("swcdn.g.aaplimg.com"), "Apple Updates"),
        ("TCP", 443, Some("APPLE-ENGINEERING"), Some("apple.com"), Some("iosapps.itunes.g.aaplimg.com"), "App Store"),
        // Fastly's MASQUE relay fronts both iCloud Private Relay and Firefox VPN — name the relay, not a vendor
        ("TCP", 2499, Some("FASTLY"), Some("fastly.com"), Some("muc139.m1.fastly-masque.net"), "MASQUE Proxy (Fastly)"),
        ("TCP", 443, Some("FASTLY"), Some("fastly.com"), Some("mask-h2.icloud.com"), "iCloud Private Relay"),
        // A brand behind a transport port: the domain must beat the bare protocol
        ("TCP", 8883, Some("AMAZON-02"), Some("amazonaws.com"), Some("m1.tuyaeu.com"), "Tuya Smart"),
        ("TCP", 8883, Some("AMAZON-02"), Some("amazonaws.com"), None, "MQTT"),
        ("UDP", 4500, Some("DTAG"), Some("telekom.de"), Some("epdg.epc.mnc001.mcc262.pub.3gppnetwork.org"), "Wi-Fi Calling"),
        ("UDP", 4500, Some("AMAZON-02"), Some("amazonaws.com"), None, "IPSec VPN"),
        ("UDP", 443, Some("GOOGLE"), Some("google.com"), Some("keyhole.l.google.com"), "Google Earth"),
        // ASN-only knowledge is still better than a bare port
        ("TCP", 443, Some("CLOUDFLARENET"), Some("cloudflare.com"), None, "Cloudflare"),
        ("TCP", 443, Some("OVH SAS"), Some("ovh.com"), None, "OVHcloud"),
        ("TCP", 80, None, None, None, "HTTP"),
        // Samples from exported traffic that previously fell back to a bare port or a broad ASN label
        ("TCP", 135, None, None, Some("dc01.focken.loc"), "MS-RPC"),
        ("TCP", 3000, Some("Atruvia AG"), None, Some("fints1.atruvia.de"), "FinTS / HBCI Banking"),
        ("TCP", 3000, Some("EWE TEL GmbH"), None, Some("hbci.olb.de"), "FinTS / HBCI Banking"),
        ("TCP", 5001, None, None, Some("pbx01.focken.loc"), "3CX Phone System"),
        ("TCP", 5001, None, None, Some("surveillance01.focken.loc"), "Synology Surveillance Station"),
        ("TCP", 5001, None, None, None, "Synology DSM (HTTPS)"),
        ("TCP", 11443, None, None, Some("unifi01.appeldorn.loc"), "UniFi"),
        ("TCP", 8000, None, None, Some("cmk01.int.leardev.de"), "CheckMK Agent"),
        ("TCP", 443, Some("Cloudflare, Inc."), Some("cloudflare.com"), Some("speed.cloudflare.com"), "Cloudflare Speed Test"),
        ("UDP", 443, Some("Apple Inc."), Some("apple.com"), Some("mask.apple-dns.net"), "iCloud Private Relay"),
        // A router's DynDNS name (MyFRITZ!, MikroTik IP Cloud) is not an application: the port label stays
        ("UDP", 61792, Some("EWE TEL GmbH"), None, Some("router1.myfritz.net"), "UDP/61792"),
        ("UDP", 5102, Some("EWE TEL GmbH"), None, Some("router1.sn.mynetname.net"), "UDP/5102"),
        ("TCP", 8876, Some("Google LLC"), Some("google.com"), Some("push.myteamspeak.com"), "TeamSpeak"),
        ("TCP", 443, Some("Google LLC"), Some("google.com"), Some("us5.datadoghq.com"), "Datadog"),
        ("TCP", 443, Some("Microsoft Corporation"), Some("microsoft.com"), Some("zne1-ib.adnxs.com"), "Xandr (Microsoft Advertising)"),
        ("TCP", 443, Some("Amazon.com, Inc."), Some("amazonaws.com"), Some("v2.homeconnectegw.com"), "Home Connect"),
        ("TCP", 443, Some("Cloudflare, Inc."), Some("cloudflare.com"), Some("eventtracking-eu1.hubapi.com"), "HubSpot"),
        // From a packet capture: SNI names that fell back to the hosting ASN or a bare port
        ("TCP", 443, Some("Microsoft Corporation"), Some("microsoft.com"), Some("dual-spo-0005.spo-msedge.net"), "OneDrive / SharePoint"),
        // the broad microsoft.com pattern must not hide a sub-service's longer one when the ASN gives no help
        ("TCP", 443, Some("Deutsche Glasfaser Wholesale GmbH"), None, Some("sls.update.microsoft.com"), "Windows Update"),
        ("TCP", 443, Some("Cloudflare, Inc."), Some("cloudflare.com"), Some("res.public.onecdn.static.microsoft"), "Microsoft 365"),
        ("TCP", 443, Some("Akamai Technologies, Inc."), Some("akamai.com"), Some("kv501.prod.do.dsp.mp.microsoft.com"), "Windows Update"),
        ("TCP", 443, Some("Microsoft Corporation"), Some("microsoft.com"), Some("icons.duckduckgo.com"), "DuckDuckGo"),
        ("TCP", 443, Some("Leaseweb USA, Inc."), None, Some("avcvysejs1-dsn.algolia.net"), "Algolia"),
        ("TCP", 443, Some("Fastly, Inc."), Some("fastly.com"), Some("dl.flathub.org"), "Flathub"),
    ];
    let mut failures = vec![];
    for (proto, port, as_name, as_domain, host, expected) in cases {
        let got = classify_ev(proto, Some(port), Ev { as_name, as_domain, host, ..Ev::default() });
        if got != expected {
            failures.push(format!("{proto}/{port} {as_name:?} {as_domain:?} {host:?}: expected {expected:?}, got {got:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

// ── app-signatures.json guard rails: a typo silently mislabels traffic ──

fn root() -> Value {
    serde_json::from_str(EMBEDDED_SIGNATURES).unwrap()
}

fn named_keys(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().unwrap().iter().filter(|(k, _)| !k.starts_with('_'))
}

#[test]
fn every_rule_has_an_app_and_at_least_one_condition() {
    let conditions = ["protocols", "ports", "ranges", "srcPorts", "asDomains", "asNameContains", "domains", "hostContains"];
    for rule in root()["rules"].as_array().unwrap() {
        let app = rule["app"].as_str().unwrap_or_default();
        assert!(!app.trim().is_empty(), "rule without an app: {rule}");
        assert!(conditions.iter().any(|c| rule.get(c).is_some()), "rule '{app}' matches everything because it declares no condition");
    }
}

#[test]
fn port_rules_do_not_claim_the_same_port_twice() {
    let root = root();
    let mut owner: HashMap<String, String> = HashMap::new();
    for rule in root["portRules"]["rules"].as_array().unwrap() {
        let app = rule["app"].as_str().unwrap();
        if rule["generic"].as_bool() == Some(true) {
            continue; // generic ports are meant to be overridden
        }
        let protocols: Vec<&str> = match rule.get("protocols") {
            Some(p) => p.as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect(),
            None => vec!["ANY"],
        };
        let Some(ports) = rule.get("ports") else { continue };
        for port in ports.as_array().unwrap() {
            for proto in &protocols {
                let key = format!("{proto}/{port}");
                if let Some(existing) = owner.insert(key.clone(), app.to_string()) {
                    panic!("{key} is claimed by both '{existing}' and '{app}'");
                }
            }
        }
    }
}

#[test]
fn domain_fragments_are_lowercase_hostname_fragments() {
    let root = root();
    for (app, fragments) in named_keys(&root["domainPatterns"]) {
        for f in fragments.as_array().unwrap().iter().map(|f| f.as_str().unwrap()) {
            assert!(!f.trim().is_empty(), "{app} has an empty domain fragment");
            assert_eq!(f, f.to_lowercase(), "{app}: '{f}' must be lowercase");
            assert!(!f.contains("://"), "{app}: '{f}' contains a scheme");
            assert!(!f.trim_start_matches('*').contains('/'), "{app}: '{f}' contains a path");
            if f.starts_with('*') {
                continue; // wildcards are free-form substrings
            }
            assert!(!f.ends_with('.'), "{app}: '{f}' must not end with a dot");
            assert!(!f.starts_with('.'), "{app}: '{f}' must not start with a dot (suffix matching is implicit)");
            assert!(f.contains('.'), "{app}: '{f}' is not a hostname fragment");
        }
    }
}

#[test]
fn as_domain_keys_are_lowercase() {
    let root = root();
    for (key, _) in named_keys(&root["asDomains"]) {
        assert_eq!(key, &key.to_lowercase());
        assert!(!key.contains('/'), "{key}");
    }
}

#[test]
fn as_name_keywords_are_uppercase() {
    let root = root();
    for (key, _) in named_keys(&root["asNameKeywords"]) {
        assert_eq!(key, &key.to_uppercase());
    }
}

#[test]
fn every_named_service_has_an_icon_domain() {
    let root = root();
    let icons = root["iconDomains"].as_object().unwrap();
    // Protocol labels are rendered with a built-in glyph and need no favicon
    let protocol_labels: HashSet<&str> =
        root["portRules"]["rules"].as_array().unwrap().iter().map(|r| r["app"].as_str().unwrap()).collect();
    let mut named: HashSet<&str> = HashSet::new();
    named.extend(named_keys(&root["domainPatterns"]).map(|(k, _)| k.as_str()));
    named.extend(named_keys(&root["asDomains"]).map(|(_, v)| v.as_str().unwrap()));
    named.extend(root["rules"].as_array().unwrap().iter().map(|r| r["app"].as_str().unwrap()));
    let mut missing: Vec<&str> = named.into_iter().filter(|a| !protocol_labels.contains(a) && !icons.contains_key(*a)).collect();
    missing.sort();
    assert!(missing.is_empty(), "missing iconDomains entries for: {}", missing.join(", "));
}

#[test]
fn every_named_service_has_a_category() {
    let root = root();
    let protocol_labels: HashSet<&str> =
        root["portRules"]["rules"].as_array().unwrap().iter().map(|r| r["app"].as_str().unwrap()).collect();
    let mut named: HashSet<&str> = HashSet::new();
    named.extend(named_keys(&root["domainPatterns"]).map(|(k, _)| k.as_str()));
    named.extend(named_keys(&root["asDomains"]).map(|(_, v)| v.as_str().unwrap()));
    named.extend(named_keys(&root["asNameKeywords"]).map(|(_, v)| v.as_str().unwrap()));
    named.extend(root["rules"].as_array().unwrap().iter().map(|r| r["app"].as_str().unwrap()));
    let c = Classifier::from_json(EMBEDDED_SIGNATURES).unwrap();
    let mut missing: Vec<&str> = named.into_iter().filter(|a| !protocol_labels.contains(a) && c.category_of_app(a).is_none()).collect();
    missing.sort();
    assert!(missing.is_empty(), "missing appCategories entries for: {}", missing.join(", "));
    // The keys of CATEGORIES in frontend/src/domainCategories.ts: keep both in sync, the DNS page drops unknown keys
    const FRONTEND_CATEGORIES: &[&str] = &[
        "ads", "adult", "business", "education", "entertainment", "gambling", "government", "health", "communication", "jobs",
        "misc", "questionable", "realestate", "religion", "security_threats", "shopping", "social", "sports", "technology",
        "travel", "vehicles", "weather", "streaming", "gaming", "social_networks", "search", "messaging", "cdn", "ai", "dns",
        "email", "news", "iot", "vpn", "music", "cloud", "filehosting",
    ];
    for key in root["appCategories"].as_object().unwrap().keys() {
        assert!(FRONTEND_CATEGORIES.contains(&key.as_str()), "appCategories key {key} is not a category of domainCategories.ts");
    }
}

#[test]
fn a_domain_is_categorized_by_the_application_its_name_belongs_to() {
    let c = Classifier::from_json(EMBEDDED_SIGNATURES).unwrap();
    let cases = [
        ("ipv4-c001.fra001.ix.nflxvideo.net", Some(("Netflix", "streaming"))),
        ("chat.teamspeak.com", Some(("TeamSpeak", "messaging"))),
        ("registry.npmjs.org", Some(("npm", "technology"))),
        ("unknown.example", None),
        // A name only a port rule could claim is no evidence of an application
        ("", None),
    ];
    for (domain, expected) in cases {
        let got = c.categorize_domain(domain);
        assert_eq!(got.as_ref().map(|(a, k)| (a.as_str(), k.as_str())), expected, "{domain}");
    }
}

// ── Throughput: the classifier runs for every connection of every poll cycle ──

const HOSTS: [&str; 8] = [
    "ipv4-c001.fra001.ix.nflxvideo.net",
    "rr1---sn-4g5e6nez.googlevideo.com",
    "instagram.fbre2-2.fna.fbcdn.net",
    "video.twimg.com.cdn.cloudflare.net",
    "steamcdn-a.akamaihd.net",
    "courier.push.apple.com",
    "some-host.example.org",
    "a23-45-67-89.deploy.static.akamaitechnologies.com",
];
const ASNS: [(&str, &str); 7] = [
    ("NETFLIX-ASN", "netflix.com"),
    ("GOOGLE LLC", "google.com"),
    ("FACEBOOK, INC.", "facebook.com"),
    ("CLOUDFLARENET", "cloudflare.com"),
    ("AKAMAI-AS", "akamai.com"),
    ("APPLE-ENGINEERING", "apple.com"),
    ("SOME LOCAL ISP AG", "some-isp.example"),
];
const PORTS: [(&str, i32); 10] = [
    ("TCP", 443), ("UDP", 443), ("TCP", 80), ("TCP", 22), ("UDP", 53),
    ("TCP", 5223), ("TCP", 40800), ("UDP", 27015), ("TCP", 8006), ("TCP", 993),
];

/// Fastest of several runs: scheduler hiccups only ever inflate a timing.
fn best_per_call_micros(iterations: usize, mut body: impl FnMut(usize, usize)) -> f64 {
    (0..5)
        .map(|attempt| {
            let start = std::time::Instant::now();
            for i in 0..iterations {
                body(attempt, i);
            }
            start.elapsed().as_secs_f64() * 1e6 / iterations as f64
        })
        .fold(f64::MAX, f64::min)
}

#[test]
#[ignore = "timing: run in release on an idle machine (build.sh test --release --lib -- --ignored)"]
fn cold_cache_handles_high_volume() {
    let c = Classifier::from_json(EMBEDDED_SIGNATURES).unwrap();
    // Distinct inputs per call and attempt, so the result cache never helps
    let per_call = best_per_call_micros(100_000, |attempt, i| {
        let (proto, port) = PORTS[i % PORTS.len()];
        let (as_name, as_domain) = ASNS[i % ASNS.len()];
        let host = format!("n{attempt}x{i}.{}", HOSTS[i % HOSTS.len()]);
        c.classify(proto, Some(port), Some(as_name), Some(as_domain), Some(&host), false, None);
    });
    assert!(per_call < 25.0, "classification took {per_call:.2}µs per connection");
}

#[test]
#[ignore = "timing: run in release on an idle machine (build.sh test --release --lib -- --ignored)"]
fn warm_cache_is_nearly_free() {
    let c = Classifier::from_json(EMBEDDED_SIGNATURES).unwrap();
    let args = ("TCP", Some(443), Some("NETFLIX-ASN"), Some("netflix.com"), Some("ipv4-c001.fra001.ix.nflxvideo.net"));
    c.classify(args.0, args.1, args.2, args.3, args.4, false, None);
    let per_call = best_per_call_micros(200_000, |_, _| {
        c.classify(args.0, args.1, args.2, args.3, args.4, false, None);
    });
    assert!(per_call < 2.0, "cached classification took {per_call:.2}µs per connection");
}

#[test]
fn classification_is_thread_safe() {
    let c = Arc::new(Classifier::from_json(EMBEDDED_SIGNATURES).unwrap());
    let results: Vec<Vec<String>> = (0..8)
        .map(|_| {
            let c = c.clone();
            std::thread::spawn(move || {
                (0..500)
                    .map(|i| {
                        let (proto, port) = PORTS[i % PORTS.len()];
                        let (as_name, as_domain) = ASNS[i % ASNS.len()];
                        c.classify(proto, Some(port), Some(as_name), Some(as_domain), Some(HOSTS[i % HOSTS.len()]), false, None)
                    })
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    assert!(results.iter().all(|r| r == &results[0]));
}

// ── CNAME aliases: the name the client asked for vs. the address record's (CDN) name ──

#[test]
fn queried_name_with_a_signature_beats_the_cname_target() {
    // (proto, port, as_name, as_domain, queried name, cname target, expected app, name it is based on)
    let cases = [
        ("TCP", 443, "Microsoft Corporation", "microsoft.com", "teams.microsoft.com", "s-0005.dual-s-msedge.net", "Microsoft Teams", "teams.microsoft.com"),
        ("TCP", 443, "Amazon.com, Inc.", "amazon.com", "registry-1.docker.io", "ec2-3-94-224-37.compute-1.amazonaws.com", "Docker Hub", "registry-1.docker.io"),
        ("TCP", 443, "Fastly, Inc.", "fastly.com", "formulae.brew.sh", "homebrew.github.io", "Homebrew", "formulae.brew.sh"),
        // Entra ID / Graph resolve through Akamai's DNS (akadns.net) but are Microsoft's own service
        ("TCP", 443, "Microsoft Corporation", "microsoft.com", "login.microsoftonline.com", "www.tm.a.prd.aadg.akadns.net", "Microsoft / Azure", "login.microsoftonline.com"),
        ("TCP", 443, "Microsoft Corporation", "microsoft.com", "graph.microsoft.com", "www.tm.prd.ags.akadns.net", "Microsoft / Azure", "graph.microsoft.com"),
        ("TCP", 443, "Akamai Technologies, Inc.", "akamai.com", "kv501.prod.do.dsp.mp.microsoft.com", "e10370.d.akamaiedge.net", "Windows Update", "kv501.prod.do.dsp.mp.microsoft.com"),
        ("TCP", 443, "Deutsche Glasfaser Wholesale GmbH", "", "oneclient.sfx.ms", "a124.dscd.akamai.net", "OneDrive / SharePoint", "oneclient.sfx.ms"),
        // no signature for the queried name: the target decides, exactly as before
        ("UDP", 5102, "", "", "gw.example.test", "router1.sn.mynetname.net", "UDP/5102", "router1.sn.mynetname.net"),
        ("TCP", 443, "Fastly, Inc.", "fastly.com", "www.schemastore.org", "schemastore.github.io", "GitHub", "schemastore.github.io"),
    ];
    let c = cls();
    for (proto, port, as_name, as_domain, host, target, want, based_on) in cases {
        let as_name = Some(as_name).filter(|s| !s.is_empty());
        let as_domain = Some(as_domain).filter(|s| !s.is_empty());
        let got = c.classify_named(proto, Some(port), as_name, as_domain, Some(host), Some(target), false, None);
        assert_eq!(got, want, "{host} via {target}");
        let (r, matched) = c.explain_named(proto, Some(port), as_name, as_domain, Some(host), Some(target), 5, false, None);
        assert_eq!((r.app.as_str(), matched), (want, Some(based_on)), "explain {host} via {target}");
    }
}

#[test]
fn classify_named_without_a_target_is_classify() {
    let c = cls();
    for host in [Some("www.netflix.com"), None] {
        assert_eq!(
            c.classify_named("TCP", Some(443), None, None, host, None, false, None),
            c.classify("TCP", Some(443), None, None, host, false, None)
        );
    }
    // a PTR target keeps its penalty; the queried name is forward DNS
    assert_eq!(
        c.classify_named("TCP", Some(443), None, None, Some("example.test"), Some("example.test"), true, None),
        c.classify("TCP", Some(443), None, None, Some("example.test"), true, None)
    );
}
