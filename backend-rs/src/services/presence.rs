//! "Who's home": the clients an admin marked for presence (usually phones), grouped by person,
//! with when each was home in a time range, built from the existing ClientSessions. Keeps no
//! history of its own, so it follows the client session retention.

use std::collections::{BTreeMap, HashMap};

use chrono::Duration;
use serde::Serialize;
use sqlx::PgPool;

use crate::models::{Client, ClientSession, Ts};
use crate::services::{device_types, settings};

pub const AWAY_MINUTES_KEY: &str = "presence.awayMinutes";
pub const DEFAULT_AWAY_MINUTES: i64 = 10;
pub const MAX_AWAY_MINUTES: i64 = 240;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval {
    pub from: Ts,
    pub to: Ts,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PresenceDevice {
    pub client_id: i64,
    pub name: String,
    pub icon: String,
    pub home: bool,
    pub last_seen_at: Ts,
    pub is_randomized_mac: bool,
    pub intervals: Vec<Interval>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    /// Stable and unique per group: "person:<name, lower case>" or "client:<id>" for a device without a person
    pub key: String,
    pub name: String,
    pub home: bool,
    /// When home: when the current stay began (no earlier than the range's start).
    /// When away: when one of their devices was last seen.
    pub since: Option<Ts>,
    pub intervals: Vec<Interval>,
    pub devices: Vec<PresenceDevice>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Presence {
    pub away_after_minutes: i64,
    pub from: Ts,
    pub to: Ts,
    pub people: Vec<Person>,
}

pub async fn away_minutes(db: &PgPool) -> anyhow::Result<i64> {
    Ok(settings::get(db, AWAY_MINUTES_KEY)
        .await?
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|m| (1..=MAX_AWAY_MINUTES).contains(m))
        .unwrap_or(DEFAULT_AWAY_MINUTES))
}

/// Joins intervals that overlap or are less than `gap` apart. Sorts them first.
fn merge(mut v: Vec<Interval>, gap: Duration) -> Vec<Interval> {
    v.sort_by_key(|i| i.from);
    let mut out: Vec<Interval> = Vec::with_capacity(v.len());
    for i in v {
        match out.last_mut() {
            Some(last) if i.from <= last.to + gap => last.to = last.to.max(i.to),
            _ => out.push(i),
        }
    }
    out
}

fn display_name(c: &Client) -> String {
    c.display_name.clone().or(c.hostname.clone()).unwrap_or_else(|| c.mac_address.clone())
}

/// Presence of `clients` in [from, now] from their `sessions`. A device counts as home while
/// connected and for `away` after it was last seen, so short drops (phones sleeping their Wi-Fi)
/// don't show as leaving.
pub fn build(clients: &[Client], sessions: &[ClientSession], from: Ts, now: Ts, away: Duration) -> Vec<Person> {
    // A person's devices go together (case doesn't matter); a device without a person stands alone,
    // even when its name matches a person or another device
    #[derive(PartialEq, Eq, PartialOrd, Ord)]
    enum Group {
        Person(String),
        Device(i64),
    }
    let mut by_person: BTreeMap<Group, (String, Vec<PresenceDevice>)> = BTreeMap::new();
    for c in clients {
        let home = c.is_connected || now - c.last_seen_at <= away;
        let end_of_open = if c.is_connected { now } else { c.last_seen_at };
        let mut intervals: Vec<Interval> = sessions
            .iter()
            .filter(|s| s.client_id == c.id)
            .map(|s| Interval { from: s.connected_at.max(from), to: s.disconnected_at.unwrap_or(end_of_open).min(now) })
            .filter(|i| i.to > i.from)
            .collect();
        if home {
            // Still within the grace period: home up to now
            intervals.push(Interval { from: c.last_seen_at.clamp(from, now), to: now });
        }
        let intervals = merge(intervals, away).into_iter().filter(|i| i.to > i.from).collect();
        let (icon, _) = device_types::effective_for_client(c);
        let name = display_name(c);
        let (key, label) = match c.person.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) => (Group::Person(p.to_lowercase()), p.to_string()),
            None => (Group::Device(c.id), name.clone()),
        };
        // The first spelling seen names the person
        by_person.entry(key).or_insert_with(|| (label, vec![])).1.push(PresenceDevice {
            client_id: c.id,
            name,
            icon,
            home,
            last_seen_at: c.last_seen_at,
            is_randomized_mac: crate::services::net::is_randomized_client_mac(&c.mac_address),
            intervals,
        });
    }
    let mut people: Vec<Person> = by_person
        .into_iter()
        .map(|(group, (name, mut devices))| {
            let key = match group {
                Group::Person(p) => format!("person:{p}"),
                Group::Device(id) => format!("client:{id}"),
            };
            devices.sort_by(|a, b| b.home.cmp(&a.home).then(a.name.cmp(&b.name)));
            let home = devices.iter().any(|d| d.home);
            let intervals = merge(devices.iter().flat_map(|d| d.intervals.iter().copied()).collect(), Duration::zero());
            let since = if home {
                intervals.last().map(|i| i.from)
            } else {
                devices.iter().map(|d| d.last_seen_at).max()
            };
            Person { key, name, home, since, intervals, devices }
        })
        .collect();
    people.sort_by(|a, b| b.home.cmp(&a.home).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    people
}

pub async fn load(db: &PgPool, hours: i64, now: Ts) -> anyhow::Result<Presence> {
    let away_after_minutes = away_minutes(db).await?;
    let from = now - Duration::hours(hours);
    let clients = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" WHERE "TrackPresence" ORDER BY "FirstSeenAt", "Id""#).fetch_all(db).await?;
    let ids: Vec<i64> = clients.iter().map(|c| c.id).collect();
    let sessions = sqlx::query_as::<_, ClientSession>(
        r#"SELECT * FROM "ClientSessions"
           WHERE "ClientId" = ANY($1) AND "ConnectedAt" < $3 AND ("DisconnectedAt" IS NULL OR "DisconnectedAt" > $2)"#,
    )
    .bind(&ids)
    .bind(from)
    .bind(now)
    .fetch_all(db)
    .await?;
    Ok(Presence { away_after_minutes, from, to: now, people: build(&clients, &sessions, from, now, Duration::minutes(away_after_minutes)) })
}

/// One row of the presence history: a device's sessions with the short gaps between them joined.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Stay {
    pub client_id: i64,
    pub name: String,
    pub icon: String,
    pub mac_address: String,
    pub person: Option<String>,
    /// When the device connected, also when that was before the range
    pub from: Ts,
    /// `None` while the device is still home
    pub to: Option<Ts>,
}

pub struct StayFilter {
    /// Only the devices on "Who's home", instead of every known client
    pub tracked_only: bool,
    pub search: Option<String>,
    pub since: Ts,
    pub until: Ts,
}

#[derive(sqlx::FromRow)]
struct StayRow {
    client_id: i64,
    started: Ts,
    ended: Option<Ts>,
    total: i64,
}

/// Stays overlapping the filter's range, the latest arrival first, and how many there are in all.
/// Joins sessions by the same rule as [`build`], in SQL because the whole network's history is paged.
pub async fn stays(db: &PgPool, f: &StayFilter, limit: i64, offset: i64, now: Ts) -> anyhow::Result<(Vec<Stay>, i64)> {
    let away = away_minutes(db).await?;
    let page = async |limit: i64, offset: i64| {
        // For devices seen in the range, sessions before it are read too: a stay that began earlier keeps its real start
        sqlx::query_as::<_, StayRow>(
            r#"WITH sessions AS (
                 SELECT s."Id" AS id, c."Id" AS client_id, s."ConnectedAt" AS started,
                        LEAST(GREATEST(COALESCE(s."DisconnectedAt", CASE WHEN c."IsConnected" THEN $1 ELSE c."LastSeenAt" END), s."ConnectedAt"), $1) AS ended,
                        c."LastSeenAt" AS last_seen,
                        c."IsConnected" OR c."LastSeenAt" >= $1 - make_interval(mins => $2) AS home
                 FROM "ClientSessions" s JOIN "Clients" c ON c."Id" = s."ClientId"
                 WHERE s."ConnectedAt" < $1
                   AND EXISTS (SELECT 1 FROM "ClientSessions" r WHERE r."ClientId" = c."Id" AND r."ConnectedAt" < $6
                               AND (r."DisconnectedAt" IS NULL OR r."DisconnectedAt" > $5 - make_interval(mins => $2)))
                   AND (NOT $3 OR c."TrackPresence")
                   AND ($4::text IS NULL OR strpos(lower(c."DisplayName"), $4) > 0 OR strpos(lower(c."Hostname"), $4) > 0
                        OR strpos(lower(c."Person"), $4) > 0 OR strpos(lower(c."MacAddress"), $4) > 0)
               ), marked AS (
                 SELECT *, COALESCE(started > max(ended) OVER (PARTITION BY client_id ORDER BY started, id ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING)
                                              + make_interval(mins => $2), true) AS arrives
                 FROM sessions
               ), numbered AS (
                 SELECT *, count(*) FILTER (WHERE arrives) OVER (PARTITION BY client_id ORDER BY started, id) AS stay FROM marked
               ), joined AS (
                 SELECT client_id, stay, min(started) AS started, max(ended) AS ended,
                        bool_and(home) AND max(ended) >= max(last_seen) - make_interval(mins => $2)
                          AND stay = max(stay) OVER (PARTITION BY client_id) AS ongoing
                 FROM numbered GROUP BY client_id, stay
               )
               SELECT client_id, started, CASE WHEN ongoing THEN NULL ELSE ended END AS ended, count(*) OVER () AS total
               FROM joined
               WHERE started < $6 AND (ongoing OR ended > $5)
               ORDER BY started DESC, client_id
               LIMIT $7 OFFSET $8"#,
        )
        .bind(now)
        .bind(away as i32)
        .bind(f.tracked_only)
        .bind(&f.search)
        .bind(f.since)
        .bind(f.until)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
    };
    let rows = page(limit, offset).await?;
    let total = match rows.first() {
        Some(r) => r.total,
        // Past the last page no row carries the total
        None if offset > 0 => page(1, 0).await?.first().map_or(0, |r| r.total),
        None => 0,
    };
    let ids: Vec<i64> = rows.iter().map(|r| r.client_id).collect();
    let clients: HashMap<i64, Client> = sqlx::query_as::<_, Client>(r#"SELECT * FROM "Clients" WHERE "Id" = ANY($1)"#)
        .bind(&ids)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();
    let items = rows
        .into_iter()
        .filter_map(|r| {
            let c = clients.get(&r.client_id)?;
            Some(Stay {
                client_id: c.id,
                name: display_name(c),
                icon: device_types::effective_for_client(c).0,
                mac_address: c.mac_address.clone(),
                person: c.person.clone(),
                from: r.started,
                to: r.ended,
            })
        })
        .collect();
    Ok((items, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn at(min: i64) -> Ts {
        Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap() + Duration::minutes(min)
    }

    fn client(id: i64, person: Option<&str>, connected: bool, last_seen: i64) -> Client {
        Client {
            id,
            mac_address: format!("AA:BB:CC:00:00:{id:02}"),
            hostname: Some(format!("phone-{id}")),
            icon: "unknown".into(),
            person: person.map(String::from),
            track_presence: true,
            is_connected: connected,
            last_seen_at: at(last_seen),
            ..Default::default()
        }
    }

    fn session(client_id: i64, from: i64, to: Option<i64>) -> ClientSession {
        ClientSession { client_id, connected_at: at(from), disconnected_at: to.map(at), ..Default::default() }
    }

    #[test]
    fn connected_devices_are_home_and_short_gaps_are_bridged() {
        let c = [client(1, Some("Alex"), true, 0)];
        let s = [session(1, -120, Some(-60)), session(1, -55, None)];
        let p = build(&c, &s, at(-24 * 60), at(0), Duration::minutes(10));
        assert_eq!(p.len(), 1);
        assert!(p[0].home);
        assert_eq!(p[0].intervals, vec![Interval { from: at(-120), to: at(0) }]);
        assert_eq!(p[0].since, Some(at(-120)));
    }

    #[test]
    fn a_device_last_seen_within_the_grace_period_still_counts_as_home() {
        let c = [client(1, None, false, -5)];
        let s = [session(1, -60, Some(-5))];
        let p = build(&c, &s, at(-60), at(0), Duration::minutes(10));
        assert!(p[0].home, "phones drop off Wi-Fi while asleep");
        assert_eq!(p[0].intervals, vec![Interval { from: at(-60), to: at(0) }]);
    }

    #[test]
    fn away_after_the_grace_period_with_the_time_they_left() {
        let c = [client(1, Some("Sam"), false, -90)];
        let s = [session(1, -300, Some(-90))];
        let p = build(&c, &s, at(-24 * 60), at(0), Duration::minutes(10));
        assert!(!p[0].home);
        assert_eq!(p[0].since, Some(at(-90)));
        assert_eq!(p[0].intervals, vec![Interval { from: at(-300), to: at(-90) }]);
    }

    #[test]
    fn a_person_is_home_when_any_of_their_devices_is_and_people_at_home_come_first() {
        let c = [client(1, Some("Alex"), false, -200), client(2, Some("Alex"), true, 0), client(3, Some("Bea"), false, -500)];
        let s = [session(2, -30, None), session(1, -400, Some(-200)), session(3, -600, Some(-500))];
        let p = build(&c, &s, at(-24 * 60), at(0), Duration::minutes(10));
        assert_eq!(p.iter().map(|p| (p.name.as_str(), p.home)).collect::<Vec<_>>(), vec![("Alex", true), ("Bea", false)]);
        assert_eq!(p[0].devices.len(), 2);
        assert!(p[0].devices[0].home, "the device at home is listed first");
    }

    #[test]
    fn a_device_without_a_person_never_merges_with_a_person_or_a_same_named_device() {
        let mut alone = client(1, None, true, 0);
        alone.hostname = Some("Alex".into());
        let mut twin = client(2, None, true, 0);
        twin.hostname = Some("Alex".into());
        let c = [alone, twin, client(3, Some("Alex"), true, 0), client(4, Some("alex "), false, -100)];
        let p = build(&c, &[], at(-60), at(0), Duration::minutes(10));
        assert_eq!(p.len(), 3, "person Alex (two devices, any case) and two lone devices named Alex");
        let person = p.iter().find(|p| p.devices.len() == 2).unwrap();
        assert_eq!(person.name, "Alex", "the first spelling names the person");
        let mut keys: Vec<&str> = p.iter().map(|p| p.key.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["client:1", "client:2", "person:alex"], "same-named groups get different keys");
    }

    #[test]
    fn sessions_are_clipped_to_the_range_and_devices_without_a_person_stand_alone() {
        let c = [client(7, None, false, -1000)];
        let s = [session(7, -1500, Some(-1000)), session(7, -3000, Some(-2000))];
        let p = build(&c, &s, at(-24 * 60), at(0), Duration::minutes(10));
        assert_eq!(p[0].name, "phone-7");
        assert_eq!(p[0].intervals, vec![Interval { from: at(-24 * 60), to: at(-1000) }]);
    }
}
