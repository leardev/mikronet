//! The lists of a settings backup: entries from the file are added here or update the one they match; others stay.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool};
use uuid::Uuid;

use super::{file_error, reason};
use crate::api::{audit_in, clients, ids, maintenance, misc, shared_addresses, watchdog};
use crate::auth::Principal;
use crate::error::ApiError;
use crate::ids::services;
use crate::models::{IdsSuppression, WatchdogTarget};
use crate::services::shared_addresses::SharedAddress;

/// Per list; far more than anyone enters by hand.
const MAX_ENTRIES: usize = 10_000;
const MAX_LAYOUT: usize = 64 * 1024;

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Lists {
    shared_addresses: Vec<SharedAddress>,
    monitored_hosts: Vec<Host>,
    watchdog_targets: Vec<Target>,
    mutes: Vec<IdsSuppression>,
    public_services: Vec<PublicService>,
    service_names: Vec<ServiceName>,
    clients: Vec<ClientChoice>,
    maintenance_windows: Vec<Window>,
    dashboard_layouts: Vec<Layout>,
}

/// A latency target, matched by its host.
#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct Host {
    label: String,
    host: String,
    enabled: bool,
    sort_order: i32,
}

/// A watchdog target, matched by its hostname and type of check.
#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct Target {
    label: String,
    hostname: String,
    check_type: String,
    dns_server: Option<String>,
    check_interval_seconds: i32,
    enabled: bool,
    sort_order: i32,
    latency_window_minutes: i32,
    latency_change_percent: f64,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct PublicService {
    client_ip: String,
    protocol: String,
    port: i32,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct ServiceName {
    client_ip: String,
    port: i32,
    name: String,
}

/// What an admin chose for a client, matched by its MAC address.
#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct ClientChoice {
    mac_address: String,
    display_name: Option<String>,
    icon: String,
    track_presence: bool,
    person: Option<String>,
    /// For a client this installation hasn't seen yet
    source: String,
    first_seen_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct Window {
    id: Uuid,
    name: String,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    all_devices: bool,
    /// By address: devices have another id on another installation
    hosts: Vec<String>,
}

#[derive(Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
#[sqlx(rename_all = "PascalCase")]
struct Layout {
    username: String,
    layout_json: String,
}

impl Layout {
    /// Any viewer can save a layout, and the API takes it as it is.
    fn is_valid(&self) -> bool {
        !self.username.trim().is_empty()
            && self.username.chars().count() <= 200
            && self.layout_json.len() <= MAX_LAYOUT
            && serde_json::from_str::<Vec<serde_json::Value>>(&self.layout_json).is_ok()
    }
}

/// Mutes and maintenance windows that ended are left out, as are clients nobody changed anything about. One entry an
/// import refuses makes the whole file useless: clients without a MAC address and windows without a device are left out
/// here, and [`Lists::drop_invalid`] takes out what an admin should hear about.
pub(super) async fn load(db: &PgPool) -> anyhow::Result<Lists> {
    Ok(Lists {
        shared_addresses: crate::services::shared_addresses::load(db).await?,
        monitored_hosts: sqlx::query_as(r#"SELECT "Label","Host","Enabled","SortOrder" FROM "MonitoredHosts" ORDER BY "SortOrder""#).fetch_all(db).await?,
        watchdog_targets: sqlx::query_as(
            r#"SELECT "Label","Hostname","CheckType","DnsServer","CheckIntervalSeconds","Enabled","SortOrder","LatencyWindowMinutes","LatencyChangePercent"
               FROM "WatchdogTargets" ORDER BY "SortOrder","Label""#,
        )
        .fetch_all(db)
        .await?,
        mutes: sqlx::query_as(r#"SELECT * FROM "IdsSuppressions" WHERE "ExpiresAt" IS NULL OR "ExpiresAt" > now() ORDER BY "CreatedAt""#).fetch_all(db).await?,
        public_services: sqlx::query_as(r#"SELECT "ClientIp","Protocol","Port" FROM "PublicServices" ORDER BY 1,2,3"#).fetch_all(db).await?,
        service_names: sqlx::query_as(r#"SELECT "ClientIp","Port","Name" FROM "ServiceNames" ORDER BY 1,2"#).fetch_all(db).await?,
        clients: sqlx::query_as(
            r#"SELECT * FROM (SELECT "MacAddress","DisplayName",CASE WHEN "Icon" = ANY($1) THEN "Icon" ELSE 'unknown' END AS "Icon",
                 "TrackPresence","Person","Source","FirstSeenAt","LastSeenAt" FROM "Clients") c
               WHERE ("DisplayName" <> '' OR "Icon" <> 'unknown' OR "TrackPresence") AND "MacAddress" ~* '^([0-9a-f]{2}:){5}[0-9a-f]{2}$' ORDER BY "MacAddress""#,
        )
        .bind(clients::AVAILABLE_ICONS)
        .fetch_all(db)
        .await?,
        maintenance_windows: sqlx::query_as(
            r#"SELECT * FROM (SELECT "Id","Name","StartsAt","EndsAt","AllDevices",
                 ARRAY(SELECT d."Host"::text FROM "Devices" d WHERE d."Id" = ANY(w."DeviceIds") ORDER BY 1) AS "Hosts"
               FROM "MaintenanceWindows" w WHERE "EndsAt" > now()) o
               WHERE "AllDevices" OR cardinality("Hosts") > 0 ORDER BY "StartsAt""#,
        )
        .fetch_all(db)
        .await?,
        dashboard_layouts: sqlx::query_as(r#"SELECT "Username","LayoutJson" FROM "DashboardLayouts" ORDER BY "Username""#).fetch_all(db).await?,
    })
}

/// What [`Checked::save`] did; mutes and services by name, as far as they changed.
pub(super) struct Saved {
    pub entries: usize,
    pub mutes: Vec<String>,
    pub public_services: Vec<String>,
}

/// What an entry is called in an error message.
fn shown(name: &str) -> String {
    name.trim().chars().take(60).collect()
}

fn invalid(what: &str, name: &str, why: &str) -> ApiError {
    file_error(&format!("The {what} \"{}\" in the backup isn't valid. {why}", shown(name)))
}

/// Entries checked like the forms check them, in the form they are stored in.
pub(super) struct Checked {
    lists: Lists,
    targets: Vec<WatchdogTarget>,
    services: Vec<services::ServiceKey>,
    names: Vec<((String, i32), String)>,
}

impl Lists {
    pub(super) fn len(&self) -> usize {
        self.sizes().iter().sum()
    }

    fn sizes(&self) -> [usize; 9] {
        [
            self.shared_addresses.len(),
            self.monitored_hosts.len(),
            self.watchdog_targets.len(),
            self.mutes.len(),
            self.public_services.len(),
            self.service_names.len(),
            self.clients.len(),
            self.maintenance_windows.len(),
            self.dashboard_layouts.len(),
        ]
    }

    /// Takes out latency targets and dashboards that an import refuses, though they could be saved; returns what they are.
    pub(super) fn drop_invalid(&mut self) -> Vec<String> {
        let hosts = self.monitored_hosts.extract_if(.., |h| misc::checked_target(&h.host, &h.label).is_err()).map(|h| format!("latency target {}", h.host));
        let layouts = self.dashboard_layouts.extract_if(.., |l| !l.is_valid()).map(|l| format!("dashboard of {}", l.username));
        hosts.chain(layouts).collect()
    }

    pub(super) fn have_too_many_entries(&self) -> bool {
        self.sizes().iter().any(|n| *n > MAX_ENTRIES)
    }

    /// The caller checks that there aren't too many.
    pub(super) fn checked(mut self) -> Result<Checked, ApiError> {
        let now = Utc::now();
        // Ahead of the checks, which copy an entry: a small file can hold millions of these
        if let Some(s) = self.shared_addresses.iter().find(|s| s.addresses.len() > shared_addresses::MAX_ADDRESSES) {
            return Err(invalid("shared address", &s.name, &format!("It can have up to {} addresses.", shared_addresses::MAX_ADDRESSES)));
        }
        if let Some(m) = self.mutes.iter().find(|m| m.rule_ids.len().max(m.clients.len()) > ids::MAX_MUTE_ENTRIES) {
            let max = ids::MAX_MUTE_ENTRIES;
            return Err(invalid("mute", m.name.as_deref().unwrap_or("without a name"), &format!("It can have up to {max} rules and {max} clients.")));
        }
        if let Some(w) = self.maintenance_windows.iter().find(|w| w.hosts.len() > super::MAX_DEVICES) {
            return Err(invalid("maintenance window", &w.name, &format!("It can have up to {} devices.", super::MAX_DEVICES)));
        }
        for s in &mut self.shared_addresses {
            *s = shared_addresses::checked(s.clone()).map_err(|e| invalid("shared address", &s.name, &reason(&e)))?;
        }
        for h in &mut self.monitored_hosts {
            (h.host, h.label) = misc::checked_target(&h.host, &h.label).map_err(|e| invalid("latency target", &h.host, &reason(&e)))?;
        }
        let mut targets = vec![];
        for t in self.watchdog_targets.drain(..) {
            let (name, enabled) = (shown(&t.hostname), t.enabled);
            let checked = watchdog::checked(watchdog::CreateDto {
                label: Some(t.label),
                hostname: Some(t.hostname),
                check_type: t.check_type,
                check_interval_seconds: Some(t.check_interval_seconds),
                sort_order: Some(t.sort_order),
                latency_window_minutes: Some(t.latency_window_minutes),
                latency_change_percent: Some(t.latency_change_percent),
                dns_server: t.dns_server,
            });
            targets.push(WatchdogTarget { enabled, ..checked.map_err(|e| invalid("watchdog target", &name, &reason(&e)))? });
        }
        self.mutes.retain(|m| m.expires_at.is_none_or(|t| t > now));
        for m in &mut self.mutes {
            *m = ids::checked_mute(m.clone()).map_err(|e| invalid("mute", m.name.as_deref().unwrap_or("without a name"), &e))?;
        }
        let mut keys = vec![];
        for s in &self.public_services {
            keys.push(
                services::parse_key(&s.client_ip, &s.protocol, s.port)
                    .ok_or_else(|| invalid("public service", &format!("{} {} {}", s.client_ip, s.protocol, s.port), "It needs an address, TCP or UDP, and a port."))?,
            );
        }
        let mut names = vec![];
        for s in &self.service_names {
            let key = services::parse_address(&s.client_ip, s.port)
                .ok_or_else(|| invalid("service name", &s.name, "It needs an address and a port from 1 to 65535."))?;
            let name = ids::checked_service_name(&s.name).map_err(|e| invalid("service name", &s.name, &reason(&e)))?;
            // An empty name would remove the one here
            if !name.is_empty() {
                names.push((key, name.to_string()));
            }
        }
        for c in &mut self.clients {
            let bad = |why: &str| invalid("client", &c.mac_address, why);
            if !ids::is_mac(&c.mac_address) {
                return Err(bad("It needs a MAC address."));
            }
            clients::check_icon(&c.icon).map_err(|e| bad(&reason(&e)))?;
            if !["Mikrotik", "UniFi", "Multiple"].contains(&c.source.as_str()) {
                return Err(bad("Its source is unknown."));
            }
            let name = c.display_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
            if name.as_ref().is_some_and(|n| n.chars().count() > 200) {
                return Err(bad("Its name can have up to 200 characters."));
            }
            let person = clients::checked_person(c.person.as_deref().unwrap_or_default()).map_err(|e| bad(&reason(&e)))?;
            c.display_name = name;
            c.person = person.filter(|_| c.track_presence);
            c.last_seen_at = c.last_seen_at.min(now);
            c.first_seen_at = c.first_seen_at.min(c.last_seen_at);
        }
        self.maintenance_windows.retain(|w| w.ends_at > now);
        for w in &mut self.maintenance_windows {
            w.name = maintenance::checked_name(&w.name, w.starts_at, w.ends_at).map_err(|e| invalid("maintenance window", &w.name, &reason(&e)))?;
        }
        if let Some(l) = self.dashboard_layouts.iter().find(|l| !l.is_valid()) {
            return Err(invalid("dashboard layout of", &l.username, "It can't be read."));
        }
        Ok(Checked { lists: self, targets, services: keys, names })
    }
}

impl Checked {
    pub(super) fn has_clients(&self) -> bool {
        !self.lists.clients.is_empty()
    }

    /// The devices of the file are already saved.
    pub(super) async fn save(&self, tx: &mut PgConnection, user: &Principal) -> Result<Saved, ApiError> {
        let l = &self.lists;
        let mut saved = Saved { entries: l.len() + self.targets.len(), mutes: vec![], public_services: vec![] };
        for s in &l.shared_addresses {
            sqlx::query(
                r#"INSERT INTO "SharedAddresses" ("Id","Name","Addresses") VALUES ($1,$2,$3)
                   ON CONFLICT ("Id") DO UPDATE SET "Name"=EXCLUDED."Name","Addresses"=EXCLUDED."Addresses""#,
            )
            .bind(s.id)
            .bind(&s.name)
            .bind(&s.addresses)
            .execute(&mut *tx)
            .await?;
        }
        let shared: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "SharedAddresses""#).fetch_one(&mut *tx).await?;
        if !l.shared_addresses.is_empty() && shared > shared_addresses::MAX_ENTRIES {
            let max = shared_addresses::MAX_ENTRIES;
            return Err(file_error(&format!("With this backup there would be more than {max} shared address entries. Delete some under Settings first.")));
        }
        for h in &l.monitored_hosts {
            sqlx::query(
                r#"INSERT INTO "MonitoredHosts" ("Id","Label","Host","Enabled","SortOrder") VALUES ($1,$2,$3,$4,$5)
                   ON CONFLICT ("Host") DO UPDATE SET "Label"=EXCLUDED."Label","Enabled"=EXCLUDED."Enabled","SortOrder"=EXCLUDED."SortOrder""#,
            )
            .bind(Uuid::new_v4())
            .bind(&h.label)
            .bind(&h.host)
            .bind(h.enabled)
            .bind(h.sort_order)
            .execute(&mut *tx)
            .await?;
        }
        for t in &self.targets {
            // Another DNS server may answer differently, which isn't a change of the target
            sqlx::query(
                r#"INSERT INTO "WatchdogTargets" ("Id","Label","Hostname","CheckType","DnsServer","CheckIntervalSeconds","Enabled","SortOrder","LatencyWindowMinutes","LatencyChangePercent","LastSuccess")
                   VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,true)
                   ON CONFLICT ("Hostname","CheckType") DO UPDATE SET "Label"=EXCLUDED."Label","DnsServer"=EXCLUDED."DnsServer",
                     "CheckIntervalSeconds"=EXCLUDED."CheckIntervalSeconds","Enabled"=EXCLUDED."Enabled","SortOrder"=EXCLUDED."SortOrder",
                     "LatencyWindowMinutes"=EXCLUDED."LatencyWindowMinutes","LatencyChangePercent"=EXCLUDED."LatencyChangePercent",
                     "LastValue"=CASE WHEN "WatchdogTargets"."DnsServer" IS NOT DISTINCT FROM EXCLUDED."DnsServer" THEN "WatchdogTargets"."LastValue" END,
                     "LastCheckedAt"=CASE WHEN "WatchdogTargets"."DnsServer" IS NOT DISTINCT FROM EXCLUDED."DnsServer" THEN "WatchdogTargets"."LastCheckedAt" END"#,
            )
            .bind(t.id)
            .bind(&t.label)
            .bind(&t.hostname)
            .bind(&t.check_type)
            .bind(&t.dns_server)
            .bind(t.check_interval_seconds)
            .bind(t.enabled)
            .bind(t.sort_order)
            .bind(t.latency_window_minutes)
            .bind(t.latency_change_percent)
            .execute(&mut *tx)
            .await?;
        }
        for m in &l.mutes {
            let here = sqlx::query_as::<_, IdsSuppression>(r#"SELECT * FROM "IdsSuppressions" WHERE "Id" = $1"#).bind(m.id).fetch_optional(&mut *tx).await?;
            ids::save_suppression(&mut *tx, m).await?;
            let now = ids::describe(m);
            if here.is_none_or(|h| ids::describe(&h) != now || h.expires_at != m.expires_at) {
                saved.mutes.push(now);
            }
        }
        for key in &self.services {
            if services::store_public(tx, user, key, true).await? {
                let (client, protocol, port) = key;
                saved.public_services.push(format!("{client} {protocol} {port}"));
            }
        }
        for (key, name) in &self.names {
            services::store_name(tx, key, name).await?;
        }
        for c in &l.clients {
            save_client(tx, user, c).await?;
        }
        for w in &l.maintenance_windows {
            let devices: Vec<Uuid> =
                if w.all_devices { vec![] } else { sqlx::query_scalar(r#"SELECT "Id" FROM "Devices" WHERE "Host" = ANY($1)"#).bind(&w.hosts).fetch_all(&mut *tx).await? };
            if !w.all_devices && devices.is_empty() {
                return Err(invalid("maintenance window", &w.name, "None of its devices is in the backup."));
            }
            sqlx::query(
                r#"INSERT INTO "MaintenanceWindows" ("Id","Name","StartsAt","EndsAt","AllDevices","DeviceIds","CreatedBy","CreatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,now())
                   ON CONFLICT ("Id") DO UPDATE SET "Name"=EXCLUDED."Name","StartsAt"=EXCLUDED."StartsAt","EndsAt"=EXCLUDED."EndsAt",
                     "AllDevices"=EXCLUDED."AllDevices","DeviceIds"=EXCLUDED."DeviceIds""#,
            )
            .bind(w.id)
            .bind(&w.name)
            .bind(w.starts_at)
            .bind(w.ends_at)
            .bind(w.all_devices)
            .bind(devices)
            .bind(user.name.as_deref().map(|n| crate::polling::service::truncate(n, 100)))
            .execute(&mut *tx)
            .await?;
        }
        for d in &l.dashboard_layouts {
            sqlx::query(
                r#"INSERT INTO "DashboardLayouts" ("Username","LayoutJson","UpdatedAt") VALUES ($1,$2,now())
                   ON CONFLICT ("Username") DO UPDATE SET "LayoutJson"=EXCLUDED."LayoutJson","UpdatedAt"=EXCLUDED."UpdatedAt""#,
            )
            .bind(&d.username)
            .bind(&d.layout_json)
            .execute(&mut *tx)
            .await?;
        }
        Ok(saved)
    }
}

/// A client this installation hasn't seen yet is added as offline, so its name is there when it shows up.
async fn save_client(tx: &mut PgConnection, user: &Principal, c: &ClientChoice) -> anyhow::Result<()> {
    let here: Option<(bool, Option<String>)> =
        sqlx::query_as(r#"SELECT "TrackPresence","Person" FROM "Clients" WHERE "MacAddress" = $1 FOR UPDATE"#).bind(&c.mac_address).fetch_optional(&mut *tx).await?;
    let (tracked, person) = here.unwrap_or_default();
    sqlx::query(
        r#"INSERT INTO "Clients" ("MacAddress","DisplayName","Icon","TrackPresence","Person","Source","IsConnected","TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ($1,$2,$3,$4,$5,$6,false,0,0,0,0,0,0,$7,$8)
           ON CONFLICT ("MacAddress") DO UPDATE SET "DisplayName"=EXCLUDED."DisplayName","Icon"=EXCLUDED."Icon","TrackPresence"=EXCLUDED."TrackPresence","Person"=EXCLUDED."Person""#,
    )
    .bind(&c.mac_address)
    .bind(&c.display_name)
    .bind(&c.icon)
    .bind(c.track_presence)
    .bind(&c.person)
    .bind(&c.source)
    .bind(c.first_seen_at)
    .bind(c.last_seen_at)
    .execute(&mut *tx)
    .await?;
    // Tracking a person's presence is sensitive: audited like on the Clients page
    if (tracked, &person) != (c.track_presence, &c.person) {
        let detail = match (tracked, c.track_presence) {
            (false, true) => "Presence tracking on, by a settings import",
            (true, false) => "Presence tracking off, by a settings import",
            _ => "Presence person changed, by a settings import",
        };
        audit_in(tx, user, "Update", "Client", Some(c.mac_address.clone()), Some(detail.into())).await?;
    }
    Ok(())
}
