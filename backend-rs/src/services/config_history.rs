//! Router configuration history: reads a fixed set of menus every few minutes and records what changed.
//!
//! Only the properties listed in [`MENUS`] are requested, so passwords, private and pre-shared keys never
//! reach MikroNet (and a change to one of them goes unnoticed). Script bodies may contain secrets too:
//! only their hash is kept. Dynamic entries and counters are left out; they are state, not configuration.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration as StdDuration;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::models::{DEVICE_COLUMNS, Device, Ts};
use crate::polling::routeros_client::Row;
use crate::state::AppCtx;

pub const INTERVAL_SECS: u64 = 900;
/// Larger tables (imported block lists) are compared as a whole.
const MAX_ROWS: usize = 5000;
/// Changes kept per check; the total is stored next to them.
const MAX_CHANGES: usize = 200;

pub struct Menu {
    pub path: &'static str,
    pub label: &'static str,
    props: &'static str,
    /// Entries are evaluated top to bottom.
    ordered: bool,
}

const fn menu(path: &'static str, label: &'static str, props: &'static str) -> Menu {
    Menu { path, label, props, ordered: false }
}

const fn rules(path: &'static str, label: &'static str) -> Menu {
    Menu {
        path,
        label,
        props: "chain,action,comment,disabled,protocol,src-address,dst-address,src-port,dst-port,port,src-address-list,dst-address-list,\
                in-interface,out-interface,in-interface-list,out-interface-list,connection-state,connection-nat-state,connection-type,\
                connection-mark,packet-mark,routing-mark,new-connection-mark,new-packet-mark,new-routing-mark,passthrough,to-addresses,to-ports,\
                jump-target,reject-with,address-list,address-list-timeout,layer7-protocol,content,tls-host,src-mac-address,icmp-options,tcp-flags,\
                limit,dst-limit,connection-limit,connection-rate,psd,nth,random,time,ipsec-policy,hotspot,fragment,src-address-type,dst-address-type,\
                log,log-prefix,new-mss,new-dscp,dscp,new-ttl,hw-offload,tcp-mss,packet-size,per-connection-classifier",
        ordered: true,
    }
}

pub const MENUS: &[Menu] = &[
    menu("/system/identity", "Identity", "name"),
    menu("/system/ntp/client", "NTP client", "enabled,mode,servers,primary-ntp,secondary-ntp,server-dns-names,vrf"),
    menu("/system/clock", "Clock", "time-zone-name,time-zone-autodetect"),
    menu("/system/scheduler", "Scheduler", "name,comment,disabled,interval,start-date,start-time,policy,on-event"),
    menu("/system/script", "Scripts", "name,comment,policy,dont-require-permissions,source"),
    menu("/system/logging", "Logging", "topics,action,prefix,disabled"),
    menu("/user", "Users", "name,group,address,comment,disabled"),
    menu("/user/group", "User groups", "name,policy,comment"),
    menu("/interface", "Interfaces", "name,type,mtu,comment,disabled"),
    menu("/interface/ethernet", "Ethernet", "name,auto-negotiation,speed,advertise,poe-out,comment,disabled"),
    menu("/interface/bridge", "Bridges", "name,protocol-mode,priority,vlan-filtering,pvid,frame-types,ingress-filtering,igmp-snooping,dhcp-snooping,arp,mtu,comment,disabled"),
    menu("/interface/bridge/port", "Bridge ports", "interface,bridge,pvid,frame-types,ingress-filtering,horizon,hw,edge,path-cost,priority,trusted,bpdu-guard,comment,disabled"),
    menu("/interface/bridge/vlan", "Bridge VLANs", "bridge,vlan-ids,tagged,untagged,comment,disabled"),
    menu("/interface/vlan", "VLANs", "name,vlan-id,interface,mtu,arp,comment,disabled"),
    menu("/interface/bonding", "Bonding", "name,mode,slaves,lacp-rate,transmit-hash-policy,comment,disabled"),
    menu("/interface/list", "Interface lists", "name,include,exclude,comment"),
    menu("/interface/list/member", "Interface list members", "list,interface,comment,disabled"),
    menu("/interface/pppoe-client", "PPPoE clients", "name,interface,user,add-default-route,default-route-distance,use-peer-dns,profile,comment,disabled"),
    menu("/interface/wireguard", "WireGuard", "name,listen-port,mtu,public-key,comment,disabled"),
    menu("/interface/wireguard/peers", "WireGuard peers", "name,interface,public-key,endpoint-address,endpoint-port,allowed-address,persistent-keepalive,comment,disabled"),
    menu("/ip/address", "IPv4 addresses", "address,interface,comment,disabled"),
    menu("/ip/route", "IPv4 routes", "dst-address,gateway,distance,scope,target-scope,routing-table,routing-mark,check-gateway,pref-src,blackhole,type,comment,disabled"),
    menu("/ip/pool", "IP pools", "name,ranges,next-pool,comment"),
    menu("/ip/dhcp-server", "DHCP servers", "name,interface,address-pool,lease-time,authoritative,add-arp,lease-script,comment,disabled"),
    menu("/ip/dhcp-server/network", "DHCP networks", "address,gateway,netmask,dns-server,domain,ntp-server,dhcp-option,comment"),
    menu("/ip/dhcp-server/lease", "Static DHCP leases", "address,mac-address,client-id,server,comment,disabled"),
    menu("/ip/dhcp-client", "DHCP clients", "interface,add-default-route,default-route-distance,use-peer-dns,use-peer-ntp,comment,disabled"),
    menu("/ip/dns", "DNS", "servers,allow-remote-requests,use-doh-server,verify-doh-cert,cache-size,cache-max-ttl"),
    menu("/ip/dns/static", "Static DNS", "name,regexp,type,address,cname,forward-to,ttl,match-subdomain,address-list,comment,disabled"),
    menu("/ip/service", "Services", "name,port,address,certificate,tls-version,vrf,disabled"),
    menu("/ip/neighbor/discovery-settings", "Neighbor discovery", "discover-interface-list,protocol"),
    rules("/ip/firewall/filter", "IPv4 firewall filter"),
    rules("/ip/firewall/nat", "IPv4 NAT"),
    rules("/ip/firewall/mangle", "IPv4 mangle"),
    rules("/ip/firewall/raw", "IPv4 raw"),
    menu("/ip/firewall/address-list", "IPv4 address lists", "list,address,comment,disabled"),
    menu("/ip/ipsec/peer", "IPsec peers", "name,address,local-address,profile,exchange-mode,passive,comment,disabled"),
    menu("/ip/ipsec/policy", "IPsec policies", "peer,src-address,dst-address,protocol,action,tunnel,proposal,comment,disabled"),
    menu("/ipv6/address", "IPv6 addresses", "address,interface,advertise,from-pool,comment,disabled"),
    menu("/ipv6/route", "IPv6 routes", "dst-address,gateway,distance,routing-table,check-gateway,blackhole,type,comment,disabled"),
    rules("/ipv6/firewall/filter", "IPv6 firewall filter"),
    rules("/ipv6/firewall/nat", "IPv6 NAT"),
    rules("/ipv6/firewall/mangle", "IPv6 mangle"),
    rules("/ipv6/firewall/raw", "IPv6 raw"),
    menu("/ipv6/firewall/address-list", "IPv6 address lists", "list,address,comment,disabled"),
    menu("/ppp/secret", "PPP users", "name,service,profile,local-address,remote-address,routes,comment,disabled"),
    menu("/ppp/profile", "PPP profiles", "name,local-address,remote-address,dns-server,rate-limit,use-encryption,only-one,comment"),
    menu("/queue/simple", "Simple queues", "name,target,dst,parent,max-limit,limit-at,burst-limit,priority,queue,comment,disabled"),
    menu("/queue/tree", "Queue tree", "name,parent,packet-mark,max-limit,limit-at,priority,queue,comment,disabled"),
    menu("/routing/table", "Routing tables", "name,fib,comment,disabled"),
    menu("/routing/rule", "Routing rules", "src-address,dst-address,routing-mark,interface,action,table,comment,disabled"),
    menu("/routing/ospf/instance", "OSPF instances", "name,version,router-id,redistribute,originate-default,comment,disabled"),
    menu("/routing/ospf/area", "OSPF areas", "name,area-id,instance,type,comment,disabled"),
    menu("/routing/ospf/interface-template", "OSPF interfaces", "interfaces,networks,area,cost,type,passive,priority,comment,disabled"),
    menu("/routing/bgp/connection", "BGP connections", "name,remote.address,remote.as,local.role,local.address,as,templates,router-id,comment,disabled"),
];

/// Properties whose text may hold secrets: only a hash is kept.
const HASHED: &[&str] = &["source", "on-event", "lease-script"];

/// Menus where dynamic entries can outnumber the configured ones by far (learned routes, leases, block lists).
const MOSTLY_DYNAMIC: &[&str] = &["/ip/route", "/ipv6/route", "/ip/dhcp-server/lease", "/ip/firewall/address-list", "/ipv6/firewall/address-list"];

type Item = BTreeMap<String, String>;
/// Menu path → entries, each with its RouterOS id under ".id".
pub type Config = BTreeMap<String, Vec<Item>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    pub name: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub menu: String,
    /// "added" | "removed" | "changed" | "moved" (rule order)
    pub kind: String,
    pub item: String,
    pub fields: Vec<FieldChange>,
}

/// Keeps the requested properties of the static entries.
pub fn normalize(menu: &Menu, rows: &[Row]) -> Vec<Item> {
    let wanted: HashSet<&str> = menu.props.split(',').map(str::trim).collect();
    let items: Vec<Item> = rows
        .iter()
        .filter(|r| !matches!(r.get("dynamic").map(String::as_str), Some("true" | "yes")))
        .map(|r| {
            r.iter()
                .filter(|(k, v)| (*k == ".id" || wanted.contains(k.as_str())) && !v.is_empty())
                .map(|(k, v)| (k.clone(), if HASHED.contains(&k.as_str()) { fingerprint(v) } else { v.clone() }))
                .collect()
        })
        .collect();
    if items.len() <= MAX_ROWS {
        return items;
    }
    let mut contents: Vec<String> = items.iter().map(|i| format!("{:?}", content(i))).collect();
    contents.sort();
    vec![Item::from([("entries".to_string(), items.len().to_string()), ("content".to_string(), fingerprint(&contents.join("\n")))])]
}

fn fingerprint(v: &str) -> String {
    format!("{} characters, SHA-256 {}", v.chars().count(), &hex::encode(Sha256::digest(v.as_bytes()))[..16])
}

fn content(i: &Item) -> Vec<(&String, &String)> {
    i.iter().filter(|(k, _)| *k != ".id").collect()
}

/// A short name for an entry: its name, or what it matches.
fn describe(i: &Item) -> String {
    let get = |k: &str| i.get(k).map(String::as_str);
    if let Some(chain) = get("chain") {
        let mut s = format!("{chain} → {}", get("action").unwrap_or("accept"));
        if let Some(c) = get("comment") {
            s.push_str(&format!(" “{c}”"));
        }
        return s;
    }
    if let Some(n) = get("name") {
        return n.into();
    }
    let parts: Vec<&str> = ["list", "bridge", "vlan-ids", "interface", "interfaces", "dst-address", "address", "gateway", "peer", "topics", "regexp"]
        .iter()
        .filter_map(|k| get(k))
        .take(2)
        .collect();
    if parts.is_empty() { get("comment").unwrap_or("settings").into() } else { parts.join(" · ") }
}

/// What changed in one menu. Entries are matched by RouterOS id; an entry that was recreated with the
/// same content (an import, a restore) is not a change.
fn diff_menu(menu: &Menu, old: &[Item], new: &[Item], out: &mut Vec<Change>) {
    fn id(i: &Item) -> &str {
        i.get(".id").map(String::as_str).unwrap_or("")
    }
    let old_by_id: HashMap<&str, &Item> = old.iter().map(|i| (id(i), i)).collect();
    let new_ids: HashSet<&str> = new.iter().map(id).collect();
    let mut removed: Vec<&Item> = old.iter().filter(|i| !new_ids.contains(id(i))).collect();
    let mut push = |kind: &str, i: &Item, fields| out.push(Change { menu: menu.label.into(), kind: kind.into(), item: describe(i), fields });
    for n in new {
        let Some(o) = old_by_id.get(id(n)) else {
            if let Some(same) = removed.iter().position(|r| content(r) == content(n)) {
                removed.remove(same);
                continue;
            }
            push("added", n, content(n).into_iter().map(|(k, v)| FieldChange { name: k.clone(), from: None, to: Some(v.clone()) }).collect());
            continue;
        };
        let names: std::collections::BTreeSet<&String> = o.keys().chain(n.keys()).filter(|k| *k != ".id").collect();
        let fields: Vec<FieldChange> = names
            .into_iter()
            .filter(|k| o.get(*k) != n.get(*k))
            .map(|k| FieldChange { name: k.clone(), from: o.get(k).cloned(), to: n.get(k).cloned() })
            .collect();
        if !fields.is_empty() {
            push("changed", n, fields);
        }
    }
    for r in removed {
        push("removed", r, content(r).into_iter().map(|(k, v)| FieldChange { name: k.clone(), from: Some(v.clone()), to: None }).collect());
    }
    if menu.ordered {
        let kept_old: Vec<&str> = old.iter().map(id).filter(|i| new_ids.contains(i)).collect();
        let kept_new: Vec<&str> = new.iter().map(id).filter(|i| old_by_id.contains_key(i)).collect();
        if kept_old != kept_new {
            out.push(Change { menu: menu.label.into(), kind: "moved".into(), item: "Rule order changed".into(), fields: vec![] });
        }
    }
}

/// Menus missing on either side are skipped: they were not readable, or are read for the first time.
pub fn diff(old: &Config, new: &Config) -> Vec<Change> {
    let mut out = vec![];
    for m in MENUS {
        if let (Some(o), Some(n)) = (old.get(m.path), new.get(m.path)) {
            diff_menu(m, o, n, &mut out);
        }
    }
    out
}

const MAX_SLOW_MENUS: usize = 2;

/// Reads all menus; returns the configuration and the labels of menus the API user may not read.
async fn read(ctx: &AppCtx, device: &Device) -> anyhow::Result<(Config, Vec<String>)> {
    let password = ctx.creds.unprotect(&device.encrypted_password);
    let shared = ctx.ext.polling.routeros.connection(device, &password).await?;
    let (mut config, mut unreadable, mut slow) = (Config::new(), vec![], 0);
    for m in MENUS {
        let props = format!("=.proplist=.id,dynamic,{}", m.props);
        let mut words = vec![props.as_str()];
        if MOSTLY_DYNAMIC.contains(&m.path) {
            // Not dynamic ("?#!" negates). Elsewhere `normalize` drops the few dynamic entries
            words.extend(["?dynamic=true", "?#!"]);
        }
        // The connection is released between menus, so polling continues meanwhile
        let res = shared.lock().await.execute_optional(&format!("{}/print", m.path), &words).await;
        match res {
            Ok(rows) => {
                config.insert(m.path.into(), normalize(m, &rows));
            }
            Err(e) => {
                let msg = e.to_string();
                if !msg.starts_with("Command error") {
                    // A menu that is only too slow keeps its last state. Once the connection broke, or the whole
                    // router is slow, the rest isn't worth trying
                    slow += 1;
                    if slow > MAX_SLOW_MENUS || shared.lock().await.ensure_usable().is_err() {
                        return Err(e);
                    }
                    tracing::debug!("Configuration of {}: {msg}", device.name);
                }
                if msg.contains("permission") {
                    unreadable.push(m.label.to_string());
                }
                // Anything else: this RouterOS version or its packages lack the menu
            }
        }
    }
    Ok((config, unreadable))
}

/// Compares `config` with the stored one, records the differences and stores it. Returns their number.
pub async fn store(ctx: &AppCtx, device: Uuid, mut config: Config, unreadable: &[String], now: Ts) -> anyhow::Result<usize> {
    let mut tx = ctx.db.begin().await?;
    let prev: Option<(Value, Ts)> =
        sqlx::query_as(r#"SELECT "Data","CheckedAt" FROM "DeviceConfigs" WHERE "DeviceId" = $1 FOR UPDATE"#).bind(device).fetch_optional(&mut *tx).await?;
    let mut count = 0;
    if let Some((data, checked_at)) = prev {
        let old: Config = serde_json::from_value(data)?;
        let mut changes = diff(&old, &config);
        count = changes.len();
        if count > 0 {
            changes.truncate(MAX_CHANGES);
            sqlx::query(r#"INSERT INTO "DeviceConfigChanges" ("DeviceId","After","DetectedAt","Changes","ChangeCount") VALUES ($1,$2,$3,$4,$5)"#)
                .bind(device)
                .bind(checked_at)
                .bind(now)
                .bind(serde_json::to_value(&changes)?)
                .bind(count as i32)
                .execute(&mut *tx)
                .await?;
        }
        // Menus that could not be read this time keep their last state for the next comparison
        for (path, items) in old {
            config.entry(path).or_insert(items);
        }
    }
    sqlx::query(
        r#"INSERT INTO "DeviceConfigs" ("DeviceId","Data","Unreadable","FirstReadAt","CheckedAt") VALUES ($1,$2,$3,$4,$4)
           ON CONFLICT ("DeviceId") DO UPDATE SET "Data"=EXCLUDED."Data","Unreadable"=EXCLUDED."Unreadable","CheckedAt"=EXCLUDED."CheckedAt""#,
    )
    .bind(device)
    .bind(serde_json::to_value(&config)?)
    .bind(unreadable)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if count > 0 {
        ctx.hub.send("ConfigChanged", serde_json::json!({ "deviceId": device, "count": count }));
    }
    Ok(count)
}

pub async fn check(ctx: &AppCtx, device: &Device) -> anyhow::Result<usize> {
    let (config, unreadable) = read(ctx, device).await?;
    store(ctx, device.id, config, &unreadable, Utc::now()).await
}

pub async fn run(ctx: AppCtx) {
    // Demo devices have no router behind them
    if ctx.config.seed_demo_data {
        return;
    }
    loop {
        tokio::time::sleep(StdDuration::from_secs(60)).await;
        if let Err(e) = check_due(&ctx).await {
            tracing::warn!("Reading router configurations failed: {e:#}");
        }
    }
}

async fn check_due(ctx: &AppCtx) -> anyhow::Result<()> {
    let due: Vec<Device> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"SELECT {DEVICE_COLUMNS} FROM "Devices" WHERE "Status" = 'Online' AND "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')
           AND NOT EXISTS (SELECT 1 FROM "DeviceConfigs" c WHERE c."DeviceId" = "Devices"."Id" AND c."CheckedAt" > $1)"#
    )))
    .bind(Utc::now() - chrono::Duration::seconds(INTERVAL_SECS as i64))
    .fetch_all(&ctx.db)
    .await?;
    for d in due {
        match check(ctx, &d).await {
            Ok(n) if n > 0 => tracing::info!("{n} configuration changes on {}", d.name),
            Ok(_) => {}
            Err(e) => tracing::warn!("Reading the configuration of {} failed: {e:#}", d.name),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pairs: &[(&str, &str)]) -> Row {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn find(path: &str) -> &'static Menu {
        MENUS.iter().find(|m| m.path == path).unwrap()
    }

    fn config(path: &str, rows: &[Row]) -> Config {
        Config::from([(path.to_string(), normalize(find(path), rows))])
    }

    #[test]
    fn no_menu_requests_secrets() {
        for m in MENUS {
            for p in m.props.split(',').map(str::trim) {
                let bad = ["password", "secret", "passphrase", "private-key", "preshared", "pre-shared", "auth-key"].iter().any(|s| p.contains(s));
                assert!(!bad, "{} requests {p}", m.path);
            }
        }
    }

    #[test]
    fn counters_dynamic_entries_and_unrequested_properties_are_ignored() {
        let rows = [
            row(&[(".id", "*1"), ("address", "10.0.0.1/24"), ("interface", "bridge"), ("actual-interface", "bridge"), ("password", "x")]),
            row(&[(".id", "*2"), ("address", "10.9.9.9/24"), ("dynamic", "true")]),
        ];
        let items = normalize(find("/ip/address"), &rows);
        assert_eq!(items, vec![Item::from([(".id".into(), "*1".into()), ("address".into(), "10.0.0.1/24".into()), ("interface".into(), "bridge".into())])]);
    }

    #[test]
    fn script_bodies_are_hashed() {
        let items = normalize(find("/system/script"), &[row(&[(".id", "*1"), ("name", "backup"), ("source", "password=hunter2")])]);
        assert!(!items[0]["source"].contains("hunter2"));
        assert!(items[0]["source"].starts_with("16 characters, SHA-256 "));
    }

    #[test]
    fn added_removed_and_changed_entries() {
        let p = "/ip/firewall/filter";
        let old = config(p, &[row(&[(".id", "*1"), ("chain", "input"), ("action", "accept")]), row(&[(".id", "*2"), ("chain", "input"), ("action", "drop"), ("comment", "end")])]);
        let new = config(p, &[row(&[(".id", "*1"), ("chain", "input"), ("action", "accept"), ("disabled", "true")]), row(&[(".id", "*3"), ("chain", "forward"), ("action", "drop")])]);
        let d = diff(&old, &new);
        assert_eq!(d.iter().map(|c| (c.kind.as_str(), c.item.as_str())).collect::<Vec<_>>(), vec![("changed", "input → accept"), ("added", "forward → drop"), ("removed", "input → drop “end”")]);
        assert_eq!(d[0].fields, vec![FieldChange { name: "disabled".into(), from: None, to: Some("true".into()) }]);
    }

    #[test]
    fn reordered_rules_are_one_change_and_recreated_entries_none() {
        let (a, b) = (row(&[(".id", "*1"), ("chain", "input"), ("action", "accept")]), row(&[(".id", "*2"), ("chain", "input"), ("action", "drop")]));
        let p = "/ip/firewall/filter";
        let moved = diff(&config(p, &[a.clone(), b.clone()]), &config(p, &[b, a]));
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].kind, "moved");
        let q = "/ip/pool";
        assert!(diff(&config(q, &[row(&[(".id", "*1"), ("name", "lan")])]), &config(q, &[row(&[(".id", "*7"), ("name", "lan")])])).is_empty());
    }

    #[test]
    fn menus_missing_on_one_side_are_not_changes() {
        let c = config("/ip/pool", &[row(&[(".id", "*1"), ("name", "lan")])]);
        assert!(diff(&c, &Config::new()).is_empty());
        assert!(diff(&Config::new(), &c).is_empty());
    }

    #[test]
    fn huge_tables_are_compared_as_a_whole() {
        let rows: Vec<Row> = (0..MAX_ROWS + 1).map(|i| row(&[(".id", &format!("*{i}")), ("list", "block"), ("address", &format!("10.{i}"))])).collect();
        let p = "/ip/firewall/address-list";
        let before = config(p, &rows);
        assert_eq!(before[p].len(), 1);
        let d = diff(&before, &config(p, &[&rows[..], &[row(&[(".id", "*x"), ("list", "block"), ("address", "1.1.1.1")])]].concat()));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].kind, "changed");
    }
}
