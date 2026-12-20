//! A client's device type (its icon): the one an admin picked, or else the first rule in
//! `data/device-types.json` that matches its hostname, MAC vendor, DHCP vendor class or private MAC.

use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde::Deserialize;

const RULES_JSON: &str = include_str!("../../data/device-types.json");

/// What `Clients.Icon` holds when no admin picked a type.
pub const AUTOMATIC: &str = "unknown";

#[derive(Deserialize)]
struct RuleFile {
    rules: Vec<RawRule>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawRule {
    #[serde(rename = "type")]
    kind: String,
    hostname: Option<String>,
    not_hostname: Option<String>,
    vendor: Option<String>,
    dhcp: Option<String>,
    mac: Option<String>,
    #[serde(default)]
    randomized_mac: bool,
}

struct Rule {
    kind: String,
    hostname: Option<Regex>,
    not_hostname: Option<Regex>,
    vendor: Option<Regex>,
    dhcp: Option<Regex>,
    mac: Option<Regex>,
    randomized_mac: bool,
}

fn compile(p: &Option<String>) -> Option<Regex> {
    p.as_deref().map(|p| RegexBuilder::new(p).case_insensitive(true).build().expect("invalid regex in data/device-types.json"))
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let file: RuleFile = serde_json::from_str(RULES_JSON).expect("invalid data/device-types.json");
    file.rules
        .iter()
        .map(|r| Rule {
            kind: r.kind.clone(),
            hostname: compile(&r.hostname),
            not_hostname: compile(&r.not_hostname),
            vendor: compile(&r.vendor),
            dhcp: compile(&r.dhcp),
            mac: compile(&r.mac),
            randomized_mac: r.randomized_mac,
        })
        .collect()
});

/// What is known about a client that hints at its type.
#[derive(Default, Clone, Copy)]
pub struct Hints<'a> {
    pub hostname: Option<&'a str>,
    pub vendor: Option<&'a str>,
    pub dhcp_vendor_class: Option<&'a str>,
    pub mac: Option<&'a str>,
    pub randomized_mac: bool,
}

fn matches(re: &Option<Regex>, value: Option<&str>) -> bool {
    re.as_ref().is_none_or(|re| value.is_some_and(|v| re.is_match(v)))
}

/// The type the rules give these hints, if any.
pub fn guess(h: Hints) -> Option<&'static str> {
    RULES
        .iter()
        .find(|r| {
            (r.hostname.is_some() || r.vendor.is_some() || r.dhcp.is_some() || r.mac.is_some() || r.randomized_mac)
                && matches(&r.hostname, h.hostname)
                && matches(&r.vendor, h.vendor)
                && matches(&r.dhcp, h.dhcp_vendor_class)
                && matches(&r.mac, h.mac)
                && (!r.randomized_mac || h.randomized_mac)
                && r.not_hostname.as_ref().is_none_or(|re| !h.hostname.is_some_and(|v| re.is_match(v)))
        })
        .map(|r| r.kind.as_str())
}

/// Where a client's shown type comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    /// An admin picked it
    Manual,
    /// A rule matched
    Auto,
    /// Nothing is known
    None,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Auto => "auto",
            Source::None => "none",
        }
    }
}

/// The type to show for a client whose stored icon is `stored`.
pub fn effective(stored: &str, h: Hints) -> (String, Source) {
    if !stored.is_empty() && stored != AUTOMATIC {
        return (stored.to_string(), Source::Manual);
    }
    match guess(h) {
        Some(t) => (t.to_string(), Source::Auto),
        None => (AUTOMATIC.to_string(), Source::None),
    }
}

/// The client fields the rules read.
pub struct ClientFields<'a> {
    pub hostname: Option<&'a str>,
    pub vendor: Option<&'a str>,
    pub dhcp_vendor_class: Option<&'a str>,
    pub mac: &'a str,
}

/// The type to show for a client, from its stored icon and its fields. Every place that shows a
/// client's type goes through here, so they can't disagree.
pub fn effective_for(stored: &str, c: ClientFields) -> (String, Source) {
    effective(
        stored,
        Hints {
            hostname: c.hostname,
            vendor: c.vendor,
            dhcp_vendor_class: c.dhcp_vendor_class,
            mac: Some(c.mac),
            randomized_mac: crate::services::net::is_randomized_client_mac(c.mac),
        },
    )
}

/// `effective_for` for a client row.
pub fn effective_for_client(c: &crate::models::Client) -> (String, Source) {
    effective_for(
        &c.icon,
        ClientFields {
            hostname: c.hostname.as_deref(),
            vendor: c.mac_vendor.as_deref(),
            dhcp_vendor_class: c.dhcp_vendor_class.as_deref(),
            mac: &c.mac_address,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h<'a>(hostname: Option<&'a str>, vendor: Option<&'a str>) -> Hints<'a> {
        Hints { hostname, vendor, ..Default::default() }
    }

    #[test]
    fn every_rule_compiles_and_names_a_known_type() {
        for r in RULES.iter() {
            assert!(crate::api::clients::AVAILABLE_ICONS.contains(&r.kind.as_str()), "unknown type {}", r.kind);
        }
    }

    #[test]
    fn hostnames_vendors_and_dhcp_classes_give_types() {
        assert_eq!(guess(h(Some("Alexs-iPhone"), Some("Apple, Inc."))), Some("phone"));
        assert_eq!(guess(h(Some("MacBook-Pro"), Some("Apple, Inc."))), Some("laptop"));
        assert_eq!(guess(h(Some("living-room-tv"), Some("Samsung Electronics"))), Some("tv"));
        assert_eq!(guess(h(None, Some("Espressif Inc."))), Some("iot"));
        assert_eq!(guess(h(Some("office-laserjet"), Some("Hewlett Packard"))), Some("printer"));
        assert_eq!(guess(h(Some("ds220"), Some("Synology Incorporated"))), Some("nas"));
        assert_eq!(guess(Hints { dhcp_vendor_class: Some("android-dhcp-14"), ..Default::default() }), Some("phone"));
        assert_eq!(guess(h(Some("thing"), None)), None);
    }

    #[test]
    fn the_routers_own_row_is_a_router_with_or_without_a_mac() {
        assert_eq!(guess(h(Some("Main Router"), Some("Routerboard.com"))), Some("router"));
        assert_eq!(guess(h(Some("edgerouter-x"), Some("Ubiquiti Inc"))), Some("router"), "an EdgeRouter is no access point");
        assert_eq!(guess(Hints { hostname: Some("core"), mac: Some("02:FF:3F:2A:10:01"), ..Default::default() }), Some("router"));
    }

    #[test]
    fn broad_words_need_to_stand_alone() {
        assert_eq!(guess(h(Some("camden-laptop"), None)), Some("laptop"), "cam inside a word is no camera");
        assert_eq!(guess(h(Some("garage-cam"), None)), Some("camera"));
        assert_eq!(guess(h(Some("crackle"), Some("Intel Corporate"))), Some("desktop"), "rack inside a word is no server");
        assert_eq!(guess(h(None, Some("Intelbras"))), None);
    }

    #[test]
    fn a_private_mac_alone_is_most_likely_a_phone() {
        assert_eq!(guess(Hints { randomized_mac: true, ..Default::default() }), Some("phone"));
        assert_eq!(guess(Hints::default()), None);
    }

    #[test]
    fn the_admins_choice_wins() {
        let hints = h(Some("Alexs-iPhone"), None);
        assert_eq!(effective("tablet", hints), ("tablet".into(), Source::Manual));
        assert_eq!(effective(AUTOMATIC, hints), ("phone".into(), Source::Auto));
        assert_eq!(effective(AUTOMATIC, Hints::default()), (AUTOMATIC.into(), Source::None));
    }
}
