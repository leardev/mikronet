//! Published services: what hosts on the internet can reach behind the router. The router's port forwards say what is
//! open, the traffic history who used it. Services an admin marked as public on purpose don't raise the findings that
//! only say they are reachable (the `publicService` condition of the rules).

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use chrono::Utc;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::FromRow;
use sqlx::types::Json;

use crate::api::audit_in;
use crate::auth::Principal;
use crate::models::Ts;
use crate::polling::routeros_client::Row;
use crate::polling::types::CiSet;
use crate::services::client_directory::ClientDirectorySnapshot;
use crate::services::geoip::UNKNOWN_COUNTRY;
use crate::services::net::{address_range, is_in_range, is_private_ip};
use crate::state::AppCtx;

/// The address a service answers on, upper-case protocol and port. Not the MAC: one host can answer for several addresses,
/// and an address can move to another host (Kubernetes load balancers, VRRP).
pub type ServiceKey = (String, String, i32);
pub type PublicServices = HashSet<ServiceKey>;

/// The rules that ask whether a service is meant to be reachable, or used that much: marking it as public answers them.
pub const ANSWERED_RULES: [&str; 3] = ["port-forward", "risky-port", "inbound-transfer"];

/// A port scan that got answers can leave thousands of them.
const MAX_SERVICES: i64 = 500;
/// Any device in the LAN can add some with UPnP.
pub const MAX_FORWARDS: usize = 1000;
const COUNTRIES_LISTED: i64 = 3;
const VISITORS_LISTED: i64 = 50;

pub const NAT_PATHS: &[&str] = &["/ip/firewall/nat/print", "/ipv6/firewall/nat/print"];
pub const NAT_WORDS: &[&str] = &[
    "?chain=dstnat",
    "=.proplist=action,protocol,src-address,src-address-list,dst-address,dst-port,in-interface,in-interface-list,to-addresses,to-address,to-ports,comment,dynamic,disabled",
];

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortForward {
    /// TCP or UDP; None forwards both.
    pub protocol: Option<String>,
    /// The router's own address it is limited to.
    pub external_address: Option<String>,
    /// A port or range on the router; None forwards all of them. Traffic is stored with this port, so it is the one a
    /// service goes by.
    pub external_ports: Option<String>,
    /// An address, or a range of them.
    pub client_ip: String,
    /// The port or range on the client; None for the same as outside.
    pub client_ports: Option<String>,
    /// The only visitors it is open to: an address, a network or the router's address list; None for everyone.
    pub sources: Option<String>,
    pub comment: Option<String>,
    /// Not configured by hand: UPnP and the like add such rules.
    pub dynamic: bool,
}

fn port_range(ports: &str) -> Option<(i32, i32)> {
    let (from, to) = ports.split_once('-').unwrap_or((ports, ports));
    Some((from.trim().parse().ok()?, to.trim().parse().ok()?))
}

impl PortForward {
    /// None for all ports, and for a list the router negates (`!22`).
    fn range(&self) -> Option<(i32, i32)> {
        self.external_ports.as_deref().and_then(port_range)
    }

    /// The port on the client and the one on the router, when it forwards exactly one.
    pub fn single_port(&self) -> Option<(i32, i32)> {
        let single = |ports: &str| port_range(ports).filter(|(from, to)| from == to).map(|r| r.0);
        let port = single(self.external_ports.as_deref()?)?;
        Some((self.client_ports.as_deref().map_or(Some(port), single)?, port))
    }

    /// Whether it leads to this address, which can be one of several.
    fn leads_to(&self, ip: &str) -> bool {
        self.client_ip == ip || ip.parse().is_ok_and(|ip| address_range(&self.client_ip).is_some_and(|range| is_in_range(&ip, &range)))
    }

    fn covers(&self, protocol: &str, port: i32) -> bool {
        self.protocol.as_deref().is_none_or(|p| p == protocol) && match &self.external_ports {
                None => true,
                Some(ports) => match ports.strip_prefix('!') {
                    Some(not) => port_range(not).is_some_and(|(from, to)| !(from..=to).contains(&port)),
                    None => port_range(ports).is_some_and(|(from, to)| (from..=to).contains(&port)),
                },
            }
    }

    /// The forwards in a router's destination NAT rules. Rules that only apply to traffic from the LAN, such as those
    /// that redirect DNS lookups to a filter, publish nothing. Beyond [`MAX_FORWARDS`], those UPnP added are dropped first.
    pub fn parse(rows: &[Row], lan: &CiSet, lan_lists: &[String], wan_lists: &[String]) -> Vec<PortForward> {
        let in_list = |lists: &[String], l: &str| lists.iter().any(|x| x.eq_ignore_ascii_case(l));
        let mut out = vec![];
        for r in rows {
            let get = |k: &str| r.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
            let is = |k: &str| matches!(get(k), Some("true") | Some("yes"));
            // `!WAN` is the LAN, too, unless there is another WAN. A single interface may be one of several to the internet
            let from_lan = get("in-interface").is_some_and(|i| lan.contains(i))
                || get("in-interface-list").is_some_and(|l| l.strip_prefix('!').map_or(in_list(lan_lists, l), |not| wan_lists.len() == 1 && in_list(wan_lists, not)))
                || get("src-address").and_then(|a| a.split(['/', '-']).next()?.parse().ok()).is_some_and(|ip: IpAddr| is_private_ip(&ip));
            if is("disabled") || from_lan || !matches!(get("action"), Some("dst-nat") | Some("netmap")) {
                continue;
            }
            let protocol = get("protocol").map(str::to_uppercase);
            if !matches!(protocol.as_deref(), None | Some("TCP") | Some("UDP")) {
                continue;
            }
            // IPv6 rules name a single address `to-address`, some versions with its prefix length
            let to = get("to-addresses").or_else(|| get("to-address"));
            let Some(to) = to.map(|a| a.trim_end_matches("/32").trim_end_matches("/128")) else { continue };
            let client_ip = to.parse::<IpAddr>().map_or_else(|_| to.to_string(), |ip| ip.to_string());
            for ports in get("dst-port").map_or(vec![None], |p| p.split(',').map(|p| Some(p.trim().to_string())).collect()) {
                out.push(PortForward {
                    protocol: protocol.clone(),
                    external_address: get("dst-address").map(str::to_string),
                    client_ports: get("to-ports").map(str::to_string).filter(|p| ports.as_ref() != Some(p)),
                    external_ports: ports,
                    client_ip: client_ip.clone(),
                    sources: get("src-address").or_else(|| get("src-address-list")).map(str::to_string),
                    comment: get("comment").map(str::to_string),
                    dynamic: is("dynamic"),
                });
            }
        }
        if out.len() > MAX_FORWARDS {
            out.sort_by_key(|f| f.dynamic);
            out.truncate(MAX_FORWARDS);
        }
        out
    }
}

pub async fn load_public(db: &sqlx::PgPool) -> anyhow::Result<PublicServices> {
    Ok(sqlx::query_as::<_, ServiceKey>(r#"SELECT "ClientIp", "Protocol", "Port" FROM "PublicServices""#).fetch_all(db).await?.into_iter().collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicMark {
    by: Option<String>,
    at: Ts,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceDto {
    /// The MAC of the host that has the address, or the address when none is known.
    client_key: String,
    client_id: Option<i64>,
    client_name: Option<String>,
    /// What the service goes by. A range of addresses for a forward to one.
    client_ip: String,
    /// The name of the entry in Settings if the address is a shared one, which moves between hosts.
    shared_name: Option<String>,
    /// The same for all services of one host (see [`group_by_host`]).
    host_key: String,
    /// What an admin calls it; the same for TCP and UDP.
    name: Option<String>,
    protocol: Option<String>,
    /// None for a forwarded range (or everything) nobody used yet.
    port: Option<i32>,
    application: Option<String>,
    visitors: i64,
    tx_bytes: i64,
    rx_bytes: i64,
    last_seen_at: Option<Ts>,
    /// The countries most of the traffic came from.
    countries: Vec<Value>,
    country_count: i64,
    port_forwards: Vec<Value>,
    public: Option<PublicMark>,
}

#[derive(FromRow)]
struct UsedRow {
    client_ip: String,
    mac: Option<String>,
    protocol: String,
    port: i32,
    application: String,
    visitors: i64,
    tx: i64,
    rx: i64,
    last_seen: Ts,
    countries: Json<Vec<Value>>,
    country_count: i64,
}

/// Visits of the services behind the router. The poller adds up the smaller ones, which have no port here (it stores that of
/// marked services for the upload alert). Left out are traffic of the router itself and visitors with a private address: those come from another
/// site or over a VPN, not from the internet (as `net::is_private_ip`; the country is only a quick check, for a
/// private address has none). The added up ones have no address, so those may include some.
const VISITS: &str = r#"visits AS NOT MATERIALIZED (
    SELECT "SourceIp" AS client_ip, upper("SourceMac") AS mac, upper("Protocol") AS protocol, CASE WHEN "Application" = 'Other connections' THEN 0 ELSE COALESCE("Port", 0) END AS port,
           "Application", "DestinationDomain", "DestinationIp", "DestinationAsn", "DestinationCountry", "TxBytes", "RxBytes", "Timestamp"
    FROM "TrafficEntries"
    WHERE "IsInbound" AND NOT "IsRouterOriginated" AND "Timestamp" >= $1 AND ($2::timestamptz IS NULL OR "Timestamp" < $2)
      AND upper("Protocol") IN ('TCP', 'UDP') AND "SourceIp" IS NOT NULL
      AND NOT COALESCE("DestinationCountry" IS NULL AND "DestinationIp" ~* '^((::ffff:)?(10\.|127\.|169\.254\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|100\.(6[4-9]|[7-9][0-9]|1[01][0-9]|12[0-7])\.)|::1$|f[cd]|fe[89a-f])', false)
)"#;

/// Every service that was used in the time range, has a port forward or is marked as public; the busiest first. A port
/// that never sent anything was only probed. It is listed if a mark or a forward of just that port says there is a
/// service (syslog has no answers), but not as part of a forwarded range: a scan would fill the list with it.
pub async fn list(ctx: &AppCtx, since: Ts, until: Option<Ts>) -> anyhow::Result<Value> {
    let forwards = ctx.ext.ids.port_forwards();
    let (mut first_ips, mut last_ips, mut protocols, mut ports) = (vec![], vec![], vec![], vec![]);
    for f in forwards.iter().flat_map(|(_, forwards)| forwards.iter()) {
        let Some((port, _)) = f.range().filter(|(from, to)| from == to) else { continue };
        let Some((first, last)) = address_range(&f.client_ip) else { continue };
        for protocol in ["TCP", "UDP"].into_iter().filter(|p| f.protocol.as_deref().is_none_or(|of| of == *p)) {
            first_ips.push(first.to_string());
            last_ips.push(last.to_string());
            protocols.push(protocol);
            ports.push(port);
        }
    }
    let used: Vec<UsedRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {VISITS}, totals AS MATERIALIZED (
               SELECT client_ip, protocol, port, "DestinationCountry" AS country, "Application" AS application,
                      last(mac, "Timestamp") AS mac, SUM("TxBytes") AS tx, SUM("RxBytes") AS rx, MAX("Timestamp") AS last_seen
               FROM visits WHERE port > 0 GROUP BY 1, 2, 3, 4, 5
           ), visitors AS (
               -- Counted by hash: sorting a week of names is several times slower
               SELECT client_ip, protocol, port, COUNT(DISTINCT hashtextextended(COALESCE("DestinationDomain", "DestinationIp"), 0)) AS visitors
               FROM visits WHERE port > 0 GROUP BY 1, 2, 3
           ), by_country AS (
               SELECT client_ip, protocol, port, country, SUM(tx + rx) AS bytes,
                      ROW_NUMBER() OVER (PARTITION BY client_ip, protocol, port ORDER BY SUM(tx + rx) DESC) AS rank
               FROM totals WHERE country <> $3 GROUP BY 1, 2, 3, 4
           ), countries AS (
               SELECT client_ip, protocol, port, COUNT(*) AS country_count,
                      jsonb_agg(jsonb_build_object('countryCode', country, 'totalBytes', bytes) ORDER BY rank) FILTER (WHERE rank <= $4) AS countries
               FROM by_country GROUP BY 1, 2, 3
           ), applications AS (
               SELECT DISTINCT ON (client_ip, protocol, port) client_ip, protocol, port, application
               FROM totals GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, SUM(tx + rx) DESC
           ), services AS (
               SELECT client_ip, protocol, port, last(mac, last_seen) AS mac,
                      SUM(tx)::bigint AS tx, SUM(rx)::bigint AS rx, MAX(last_seen) AS last_seen
               FROM totals t GROUP BY 1, 2, 3
               HAVING SUM(tx) > 0
                      OR EXISTS (SELECT 1 FROM "PublicServices" p WHERE p."ClientIp" = t.client_ip AND p."Protocol" = t.protocol AND p."Port" = t.port)
                      OR EXISTS (SELECT 1 FROM unnest($6::text[], $7::text[], $8::text[], $9::int[]) f (first, last, protocol, port)
                                 WHERE f.port = t.port AND f.protocol = t.protocol AND t.client_ip::inet BETWEEN f.first::inet AND f.last::inet)
               ORDER BY EXISTS (SELECT 1 FROM "PublicServices" p WHERE p."ClientIp" = t.client_ip AND p."Protocol" = t.protocol AND p."Port" = t.port) DESC,
                        SUM(tx + rx) DESC LIMIT $5
           )
           SELECT s.*, a.application, v.visitors, COALESCE(c.countries, '[]') AS countries, COALESCE(c.country_count, 0) AS country_count
           FROM services s JOIN applications a USING (client_ip, protocol, port) JOIN visitors v USING (client_ip, protocol, port)
                LEFT JOIN countries c USING (client_ip, protocol, port)
           ORDER BY s.tx + s.rx DESC"#
    )))
    .bind(since)
    .bind(until)
    .bind(UNKNOWN_COUNTRY)
    .bind(COUNTRIES_LISTED)
    .bind(MAX_SERVICES)
    .bind(first_ips)
    .bind(last_ips)
    .bind(protocols)
    .bind(ports)
    .fetch_all(&ctx.db)
    .await?;
    let other: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        r#"WITH {VISITS} SELECT COALESCE(SUM("TxBytes" + "RxBytes"), 0)::bigint FROM visits WHERE port = 0"#
    )))
    .bind(since)
    .bind(until)
    .fetch_one(&ctx.db)
    .await?;
    let truncated = used.len() as i64 == MAX_SERVICES;
    let marks: Vec<(String, String, i32, Option<String>, Ts)> =
        sqlx::query_as(r#"SELECT "ClientIp", "Protocol", "Port", "MarkedBy", "MarkedAt" FROM "PublicServices""#).fetch_all(&ctx.db).await?;

    let clients = ctx.clients.get().await;
    let mut services: Vec<ServiceDto> = used
        .into_iter()
        .map(|u| ServiceDto {
            application: Some(u.application),
            visitors: u.visitors,
            tx_bytes: u.tx,
            rx_bytes: u.rx,
            last_seen_at: Some(u.last_seen),
            countries: u.countries.0,
            country_count: u.country_count,
            ..unused(&clients, u.client_ip, u.mac.as_deref(), Some(u.protocol), Some(u.port))
        })
        .collect();
    for (ip, protocol, port, by, at) in marks {
        let i = services.iter().position(|s| s.is(&ip, &protocol, port)).unwrap_or_else(|| {
            services.push(unused(&clients, ip, None, Some(protocol), Some(port)));
            services.len() - 1
        });
        services[i].public = Some(PublicMark { by, at });
    }
    let routers: Vec<(uuid::Uuid, String)> =
        sqlx::query_as(r#"SELECT "Id", "Name" FROM "Devices" WHERE "DeviceType" = 'RouterOsRouter' ORDER BY "Name""#).fetch_all(&ctx.db).await?;
    let unread: Vec<&str> = routers.iter().filter(|(id, _)| !forwards.iter().any(|(d, _)| d == id)).map(|(_, name)| name.as_str()).collect();
    for (device, of_router) in &forwards {
        for f in of_router.iter() {
            let mut dto = json!(f);
            dto["deviceName"] = json!(routers.iter().find(|n| n.0 == *device).map(|n| &n.1));
            let covered = |s: &ServiceDto| f.leads_to(&s.client_ip) && s.protocol.as_deref().zip(s.port).is_some_and(|(protocol, port)| f.covers(protocol, port));
            if services.iter().any(covered) {
                services.iter_mut().filter(|s| covered(s)).for_each(|s| s.port_forwards.push(dto.clone()));
                continue;
            }
            // The same ports opened on another address of the router
            let same = |s: &&mut ServiceDto| {
                s.client_ip == f.client_ip && s.protocol == f.protocol && s.visitors == 0 && s.port_forwards.first().is_some_and(|o| o["externalPorts"] == dto["externalPorts"])
            };
            if let Some(s) = services.iter_mut().find(same) {
                s.port_forwards.push(dto);
                continue;
            }
            // A range of addresses is no client that a mark could be for
            let port = f.range().filter(|(from, to)| from == to && f.client_ip.parse::<IpAddr>().is_ok()).map(|r| r.0);
            let mut s = unused(&clients, f.client_ip.clone(), None, f.protocol.clone(), port);
            s.port_forwards.push(dto);
            services.push(s);
        }
    }
    let names: Vec<(String, i32, String)> = sqlx::query_as(r#"SELECT "ClientIp", "Port", "Name" FROM "ServiceNames""#).fetch_all(&ctx.db).await?;
    let names: HashMap<(String, i32), String> = names.into_iter().map(|(ip, port, name)| ((ip, port), name)).collect();
    for s in services.iter_mut() {
        s.shared_name = ctx.ext.shared_addresses.name_of(&s.client_ip);
        s.name = s.port.and_then(|port| names.get(&(s.client_ip.clone(), port)).cloned());
    }
    group_by_host(&clients, &mut services);
    Ok(json!({ "services": services, "otherBytes": other, "truncated": truncated, "unreadRouters": unread }))
}

/// Puts the addresses of a client together, such as the IPv4 and the IPv6 one of a server. An address listed as shared
/// is a host of its own, whichever client has it, and says nothing about that client's others. A client that also answers for
/// IPv4 addresses other than its own is likely a cluster node or load balancer: there, each address is a host. So is each
/// one of a client that got a new IPv4 address, until the time range has no visits to the old one: nothing here tells the
/// two apart.
fn group_by_host(clients: &ClientDirectorySnapshot, services: &mut [ServiceDto]) {
    // An address can have moved, and a forward nobody used only knows the client by its address: the last visit counts
    let mut owners: HashMap<String, (Option<Ts>, i64)> = HashMap::new();
    for s in services.iter() {
        let Some(id) = s.client_id.filter(|_| s.shared_name.is_none()) else { continue };
        let owner = owners.entry(s.client_ip.clone()).or_insert((s.last_seen_at, id));
        *owner = (*owner).max((s.last_seen_at, id));
    }
    let answers_for_others: HashSet<i64> = owners
        .iter()
        .filter(|(ip, (_, id))| !ip.contains(':') && clients.find_ip(Some(ip)).is_none_or(|c| c.id != *id))
        .map(|(_, (_, id))| *id)
        .collect();
    for s in services {
        s.host_key = match owners.get(&s.client_ip) {
            Some((_, id)) if !answers_for_others.contains(id) => id.to_string(),
            _ => s.client_ip.clone(),
        };
    }
}

fn unused(clients: &ClientDirectorySnapshot, client_ip: String, mac: Option<&str>, protocol: Option<String>, port: Option<i32>) -> ServiceDto {
    let client = clients.resolve(mac, Some(&client_ip));
    ServiceDto {
        client_key: mac.or(client.as_ref().map(|c| c.mac.as_str())).unwrap_or(&client_ip).to_string(),
        client_id: client.as_ref().map(|c| c.id),
        client_name: client.filter(|c| c.has_name).map(|c| c.name.clone()),
        shared_name: None,
        host_key: client_ip.clone(),
        client_ip,
        name: None,
        protocol,
        port,
        application: None,
        visitors: 0,
        tx_bytes: 0,
        rx_bytes: 0,
        last_seen_at: None,
        countries: vec![],
        country_count: 0,
        port_forwards: vec![],
        public: None,
    }
}

impl ServiceDto {
    fn is(&self, ip: &str, protocol: &str, port: i32) -> bool {
        self.client_ip == ip && self.protocol.as_deref() == Some(protocol) && self.port == Some(port)
    }
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct VisitorRow {
    domain: Option<String>,
    ip: Option<String>,
    asn: Option<String>,
    country_code: Option<String>,
    tx_bytes: i64,
    rx_bytes: i64,
    total_bytes: i64,
    last_seen_at: Ts,
}

/// The largest visitors of one service.
pub async fn visitors(ctx: &AppCtx, (ip, protocol, port): &ServiceKey, since: Ts, until: Option<Ts>) -> anyhow::Result<Value> {
    let rows: Vec<VisitorRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        r#"WITH {VISITS}
           SELECT "DestinationDomain" AS domain, max("DestinationIp") AS ip, max("DestinationAsn") AS asn, max(NULLIF("DestinationCountry", $6)) AS country_code,
                  SUM("TxBytes")::bigint AS tx_bytes, SUM("RxBytes")::bigint AS rx_bytes, SUM("TxBytes" + "RxBytes")::bigint AS total_bytes, MAX("Timestamp") AS last_seen_at
           FROM visits WHERE client_ip = $3 AND protocol = $4 AND port = $5
           GROUP BY "DestinationDomain", CASE WHEN "DestinationDomain" IS NULL THEN "DestinationIp" END
           ORDER BY total_bytes DESC LIMIT $7"#
    )))
    .bind(since)
    .bind(until)
    .bind(ip)
    .bind(protocol)
    .bind(port)
    .bind(UNKNOWN_COUNTRY)
    .bind(VISITORS_LISTED)
    .fetch_all(&ctx.db)
    .await?;
    Ok(json!(rows))
}

/// An address and port named in a request, in the form they are stored in.
pub fn parse_address(client: &str, port: i32) -> Option<(String, i32)> {
    let client = client.parse::<IpAddr>().ok()?.to_string();
    (1..=65535).contains(&port).then_some((client, port))
}

/// A service named in a request, in the form the marks are stored in.
pub fn parse_key(client: &str, protocol: &str, port: i32) -> Option<ServiceKey> {
    let (client, port) = parse_address(client, port)?;
    let protocol = protocol.to_uppercase();
    matches!(protocol.as_str(), "TCP" | "UDP").then_some((client, protocol, port))
}

/// Names what answers on a port of an address, over TCP and UDP; an empty name removes it. False when nothing changed.
pub async fn store_name(tx: &mut sqlx::PgConnection, (client, port): &(String, i32), name: &str) -> anyhow::Result<bool> {
    let query = if name.is_empty() {
        sqlx::query(r#"DELETE FROM "ServiceNames" WHERE "ClientIp" = $1 AND "Port" = $2"#).bind(client).bind(port)
    } else {
        sqlx::query(
            r#"INSERT INTO "ServiceNames" ("ClientIp", "Port", "Name") VALUES ($1, $2, $3)
               ON CONFLICT ("ClientIp", "Port") DO UPDATE SET "Name" = EXCLUDED."Name" WHERE "ServiceNames"."Name" <> EXCLUDED."Name""#,
        )
        .bind(client)
        .bind(port)
        .bind(name)
    };
    Ok(query.execute(tx).await?.rows_affected() > 0)
}

/// [`store_name`] as a change of its own, with its audit entry.
pub async fn set_name(ctx: &AppCtx, user: &Principal, key: &(String, i32), name: &str) -> anyhow::Result<bool> {
    let (client, port) = key;
    let mut tx = ctx.db.begin().await?;
    if !store_name(&mut tx, key, name).await? {
        return Ok(false);
    }
    let (action, what) = if name.is_empty() { ("Delete", "no longer has a name".to_string()) } else { ("Update", format!("named \"{name}\"")) };
    audit_in(&mut tx, user, action, "ServiceName", Some(format!("{client} {port}")), Some(format!("Port {port} on {client} {what}"))).await?;
    tx.commit().await?;
    ctx.hub.audit_event(action, "ServiceName", user.name.as_deref());
    Ok(true)
}

/// Marks a service as public on purpose, or takes the mark back. A mark acknowledges the open incidents that only ask
/// about it, and those acknowledgements go with it: the service is exposed again. False when nothing changed.
pub async fn store_public(tx: &mut sqlx::PgConnection, user: &Principal, (client, protocol, port): &ServiceKey, public: bool) -> anyhow::Result<bool> {
    let changed_at: Option<Ts> = if public {
        sqlx::query_scalar(
            r#"INSERT INTO "PublicServices" ("ClientIp", "Protocol", "Port", "MarkedBy", "MarkedAt") VALUES ($1, $2, $3, $4, $5)
               ON CONFLICT DO NOTHING RETURNING "MarkedAt""#,
        )
        .bind(client)
        .bind(protocol)
        .bind(port)
        .bind(user.name.as_deref())
        .bind(Utc::now())
        .fetch_optional(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar(r#"DELETE FROM "PublicServices" WHERE "ClientIp" = $1 AND "Protocol" = $2 AND "Port" = $3 RETURNING "MarkedAt""#)
            .bind(client)
            .bind(protocol)
            .bind(port)
            .fetch_optional(&mut *tx)
            .await?
    };
    let Some(marked_at) = changed_at else { return Ok(false) };
    sqlx::query(
        r#"UPDATE "IdsIncidents" SET "AcknowledgedAt" = CASE WHEN $2 THEN $1 END, "AcknowledgedBy" = CASE WHEN $2 THEN $3 END
           WHERE CASE WHEN $2 THEN "ResolvedAt" IS NULL AND "AcknowledgedAt" IS NULL ELSE "AcknowledgedAt" = $1 END
             AND "Inbound" AND "ClientIp" = $4 AND upper("Protocol") = $5 AND "Port" = $6 AND "RuleId" = ANY($7)"#,
    )
    .bind(marked_at)
    .bind(public)
    .bind(user.name.as_deref())
    .bind(client)
    .bind(protocol)
    .bind(port)
    .bind(ANSWERED_RULES)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// [`store_public`] as a change of its own, with its audit entry and put into effect.
pub async fn set_public(ctx: &AppCtx, user: &Principal, key: &ServiceKey, public: bool) -> anyhow::Result<bool> {
    let (client, protocol, port) = key;
    let mut tx = ctx.db.begin().await?;
    if !store_public(&mut tx, user, key, public).await? {
        return Ok(false);
    }
    let (action, what) = if public { ("Create", "marked as public") } else { ("Delete", "no longer marked as public") };
    let details = format!("{protocol} {port} on {client} {what}");
    audit_in(&mut tx, user, action, "PublicService", Some(format!("{client} {protocol} {port}")), Some(details)).await?;
    tx.commit().await?;
    ctx.hub.audit_event(action, "PublicService", user.name.as_deref());
    ctx.ext.ids.reload_public_services(&ctx.db).await?;
    // Incidents that aren't stored yet would still be, and raise an alert
    ctx.ext.ids.reload_suppressions(ctx).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(fields: &[(&str, &str)]) -> Row {
        fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn parse(fields: &[(&str, &str)]) -> Vec<PortForward> {
        let mut lan = CiSet::new();
        lan.insert("bridge");
        let base = [("action", "dst-nat"), ("protocol", "tcp"), ("dst-port", "443"), ("to-addresses", "10.0.0.5")];
        PortForward::parse(&[row(&[&base[..], fields].concat())], &lan, &["LAN".into()], &["WAN".into()])
    }

    #[test]
    fn forwards_cover_the_ports_they_lead_to() {
        let covers = |fields: &[(&str, &str)], port| parse(fields).iter().any(|f| f.covers("TCP", port));
        assert!(covers(&[], 443) && !covers(&[], 80));
        // A different port on the client: traffic is stored with the one the visitor used
        assert!(covers(&[("to-ports", "8443")], 443) && !covers(&[("to-ports", "8443")], 8443));
        assert!(covers(&[("dst-port", "80,6000-6010")], 80) && covers(&[("dst-port", "80,6000-6010")], 6005) && !covers(&[("dst-port", "80,6000-6010")], 6011));
        assert!(covers(&[("dst-port", "")], 1234));
        assert!(covers(&[("dst-port", "!22")], 443) && !covers(&[("dst-port", "!22")], 22));
        assert!(!parse(&[("protocol", "udp")])[0].covers("TCP", 443));
        assert!(parse(&[("protocol", "")])[0].covers("UDP", 443));
    }

    #[test]
    fn a_forward_of_one_port_knows_it_on_both_sides() {
        let port = |fields: &[(&str, &str)]| parse(fields)[0].single_port();
        assert_eq!(port(&[]), Some((443, 443)));
        assert_eq!(port(&[("to-ports", "8443")]), Some((8443, 443)));
        for several in [("dst-port", "6000-6010"), ("dst-port", ""), ("dst-port", "!22"), ("to-ports", "8443-8445")] {
            assert_eq!(port(&[several]), None, "{several:?}");
        }
    }

    #[test]
    fn only_rules_that_publish_something_are_forwards() {
        let same = |fields: &[(&str, &str)]| assert_eq!(parse(fields).len(), 1, "{fields:?}");
        let none = |fields: &[(&str, &str)]| assert_eq!(parse(fields), [], "{fields:?}");
        same(&[("in-interface-list", "WAN")]);
        same(&[("in-interface", "ether1")]);
        assert_eq!(parse(&[("src-address", "203.0.113.0/24")])[0].sources.as_deref(), Some("203.0.113.0/24"));
        assert_eq!(parse(&[("src-address-list", "partners")])[0].sources.as_deref(), Some("partners"));
        assert_eq!(parse(&[("to-addresses", "10.0.0.5-10.0.0.9")])[0].client_ip, "10.0.0.5-10.0.0.9");
        none(&[("disabled", "true")]);
        none(&[("action", "redirect")]);
        none(&[("protocol", "icmp")]);
        none(&[("to-addresses", "")]);
        // DNS lookups of the LAN sent to a filter
        none(&[("in-interface-list", "lan")]);
        none(&[("in-interface", "Bridge")]);
        none(&[("in-interface-list", "!WAN")]);
        // There may be another way in than ether1
        same(&[("in-interface", "!ether1")]);
        same(&[("in-interface", "!bridge")]);
        none(&[("src-address", "192.168.1.0/24")]);
        let two_wans = PortForward::parse(
            &[row(&[("action", "dst-nat"), ("to-addresses", "10.0.0.5"), ("in-interface-list", "!WAN")])],
            &CiSet::new(),
            &[],
            &["WAN".into(), "LTE".into()],
        );
        assert_eq!(two_wans.len(), 1);
        let v6 = parse(&[("to-addresses", "2001:db8::5/128"), ("dynamic", "true"), ("comment", "upnp")]);
        assert_eq!((v6[0].client_ip.as_str(), v6[0].dynamic, v6[0].comment.as_deref()), ("2001:db8::5", true, Some("upnp")));
    }

    #[test]
    fn too_many_forwards_drop_the_automatic_ones_first() {
        let rule = |dynamic: &str| row(&[("action", "dst-nat"), ("to-addresses", "10.0.0.5"), ("dst-port", "80"), ("dynamic", dynamic)]);
        let rows: Vec<Row> = std::iter::repeat_n(rule("true"), MAX_FORWARDS + 5).chain([rule("false")]).collect();
        let kept = PortForward::parse(&rows, &CiSet::new(), &[], &[]);
        assert_eq!((kept.len(), kept.iter().filter(|f| !f.dynamic).count()), (MAX_FORWARDS, 1));
    }

    #[test]
    fn service_keys_are_normalized() {
        let key = |c, p, n| parse_key(c, p, n).map(|k| (k.0, k.1));
        assert_eq!(key("10.0.0.5", "tcp", 443), Some(("10.0.0.5".into(), "TCP".into())));
        assert_eq!(key("2001:DB8:0::5", "UDP", 53), Some(("2001:db8::5".into(), "UDP".into())));
        for (c, p, n) in [("nas", "tcp", 443), ("aa:bb:cc:00:00:01", "tcp", 443), ("10.0.0.1", "icmp", 1), ("10.0.0.1", "tcp", 0), ("10.0.0.1", "tcp", 65536)] {
            assert_eq!(key(c, p, n), None, "{c} {p} {n}");
        }
    }
}
