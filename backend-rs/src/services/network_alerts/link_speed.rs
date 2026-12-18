//! `LinkSpeedDrop`: a port that runs below the speed it usually has (a 1 Gbps link that came back at
//! 100 Mbps points to a bad cable or a port that renegotiated). Its own alert type, so it can be turned
//! off without losing link flap alerts: a PC's network card that drops to 10/100 Mbps for Wake-on-LAN
//! while it sleeps is a speed drop too.
//!
//! Every reading of a running port stores its speed with the port samples. The usual speed is the one
//! the port had most often in the last [`HISTORY_DAYS`] days, once there are [`MIN_SAMPLES`] readings;
//! it is cached per device and read again every [`REFRESH_MINUTES`] minutes. A drop must last
//! [`HOLD_MINUTES`] minutes before it is an issue.

use std::collections::{HashMap, HashSet};

use chrono::Duration;
use parking_lot::Mutex;
use uuid::Uuid;

use crate::models::Ts;
use crate::polling::insights::Port;
use crate::services::insights::{AREA_LINK_SPEED, Finding, ItemState, Level, is_physical};

pub const HISTORY_DAYS: i64 = 7;
/// About an hour of readings (one a minute).
pub const MIN_SAMPLES: i64 = 60;
pub const REFRESH_MINUTES: i64 = 60;
/// How long a port must run slower than usual before it is an issue.
pub const HOLD_MINUTES: i64 = 15;
pub const EVENT_TYPE: &str = "LinkSpeedDrop";

/// Mbit/s of a RouterOS `rate` ("10Mbps", "100Mbps", "1Gbps", "2.5Gbps", "10G", …).
pub fn parse_mbps(rate: &str) -> Option<i32> {
    let r = rate.trim().to_ascii_lowercase();
    let r = r.trim_end_matches("bps").trim_end_matches("bit/s");
    let (num, factor) = match r.strip_suffix('g') {
        Some(n) => (n, 1000.0),
        None => (r.strip_suffix('m')?, 1.0),
    };
    let v: f64 = num.trim().parse().ok()?;
    (v > 0.0).then(|| (v * factor).round() as i32)
}

/// "100 Mbps", "2.5 Gbps".
pub fn speed_text(mbps: i32) -> String {
    if mbps >= 1000 {
        let g = mbps as f64 / 1000.0;
        if g.fract() == 0.0 { format!("{g:.0} Gbps") } else { format!("{g} Gbps") }
    } else {
        format!("{mbps} Mbps")
    }
}

/// The speed to store with a port sample: only while the link is up.
pub fn sample_mbps(p: &Port) -> Option<i32> {
    p.running.then_some(())?;
    parse_mbps(p.rate.as_deref()?)
}

/// How long a device's usual speeds are cached: [`REFRESH_MINUTES`] plus up to 10 minutes per device, so
/// the routers don't all read their week of port samples in the same poll after a restart.
fn refresh_after(device: Uuid) -> Duration {
    Duration::minutes(REFRESH_MINUTES) + Duration::seconds((device.as_u128() % 600) as i64)
}

#[derive(Default)]
pub struct UsualSpeedCache {
    devices: Mutex<HashMap<Uuid, (Ts, HashMap<String, i32>)>>,
    /// Per device: since when each port has run slower than usual (in memory: a restart starts the hold again).
    slow_since: Mutex<HashMap<Uuid, HashMap<String, Ts>>>,
}

impl UsualSpeedCache {
    /// The usual speed per port of a device, from the cache or the database.
    pub async fn get(&self, db: &sqlx::PgPool, device: Uuid, now: Ts) -> anyhow::Result<HashMap<String, i32>> {
        if let Some((at, speeds)) = self.devices.lock().get(&device)
            && now - *at < refresh_after(device)
        {
            return Ok(speeds.clone());
        }
        let rows: Vec<(String, i32)> = sqlx::query_as(
            r#"SELECT "Port", mode() WITHIN GROUP (ORDER BY "LinkMbps")
               FROM "DevicePortSamples"
               WHERE "DeviceId" = $1 AND "Timestamp" > $2 AND "LinkMbps" IS NOT NULL
               GROUP BY "Port" HAVING count(*) >= $3"#,
        )
        .bind(device)
        .bind(now - Duration::days(HISTORY_DAYS))
        .bind(MIN_SAMPLES)
        .fetch_all(db)
        .await?;
        let speeds: HashMap<String, i32> = rows.into_iter().collect();
        self.devices.lock().insert(device, (now, speeds.clone()));
        Ok(speeds)
    }

    /// [`findings`] for one device, with the device's hold timers.
    pub fn findings(&self, device: Uuid, ports: &[Port], usual: &HashMap<String, i32>, prev: &[ItemState], now: Ts) -> Vec<Finding> {
        findings(ports, usual, prev, self.slow_since.lock().entry(device).or_default(), now)
    }

    /// Moves a device's hold timers back by `by`, as if its ports had run slower that much longer.
    ///
    /// For the API tests only. They link the library as a normal dependency, where `cfg(test)` is off, and
    /// a Cargo feature would have to be passed to every test run; the hook only shortens a warning's wait.
    #[doc(hidden)]
    pub fn backdate_holds(&self, device: Uuid, by: Duration) {
        if let Some(ports) = self.slow_since.lock().get_mut(&device) {
            ports.values_mut().for_each(|at| *at -= by);
        }
    }

    pub fn retain_devices(&self, known: &HashSet<Uuid>) {
        self.devices.lock().retain(|k, _| known.contains(k));
        self.slow_since.lock().retain(|k, _| known.contains(k));
    }
}

/// Findings for the physical ports of one reading; `slow_since` holds when each port began to run slower.
///
/// A port that is down or reports no speed keeps an open issue (a link that is down is not "back to
/// normal"), for at most [`HISTORY_DAYS`] days; a port without a usual speed any more settles to normal.
pub fn findings(ports: &[Port], usual: &HashMap<String, i32>, prev: &[ItemState], slow_since: &mut HashMap<String, Ts>, now: Ts) -> Vec<Finding> {
    let mut out = vec![];
    let mut current: HashSet<String> = HashSet::new();
    let mut slower: HashSet<String> = HashSet::new();
    for p in ports.iter().filter(|p| is_physical(p) && !p.disabled) {
        let Some(mbps) = sample_mbps(p) else {
            if let Some(s) = prev.iter().find(|s| s.area == AREA_LINK_SPEED && s.item == p.name)
                && s.level().is_issue()
                && now - s.since < Duration::days(HISTORY_DAYS)
            {
                let title = s.title.clone().unwrap_or_else(|| s.label.clone());
                out.push(Finding::new(AREA_LINK_SPEED, s.item.clone(), s.label.clone(), s.level()).text(title.clone(), title).immediate(true).alert(EVENT_TYPE, true));
                current.insert(p.name.clone());
            }
            continue;
        };
        let Some(&normal) = usual.get(&p.name) else { continue };
        current.insert(p.name.clone());
        let open = prev.iter().any(|s| s.area == AREA_LINK_SPEED && s.item == p.name && s.level().is_issue());
        let held = mbps < normal && {
            slower.insert(p.name.clone());
            let since = *slow_since.entry(p.name.clone()).or_insert(now);
            open || now - since >= Duration::minutes(HOLD_MINUTES)
        };
        let (level, title, message) = if held {
            let t = format!("{} runs at {} instead of {}", p.name, speed_text(mbps), speed_text(normal));
            (Level::Warning, t.clone(), t)
        } else {
            (Level::Normal, format!("{} runs at {}", p.name, speed_text(mbps)), format!("{} back to {}", p.name, speed_text(mbps)))
        };
        // The hold already is the debounce
        out.push(Finding::new(AREA_LINK_SPEED, p.name.clone(), p.name.clone(), level).text(title, message).value(Some(mbps as f64), "Mbps").immediate(held).alert(EVENT_TYPE, true));
    }
    slow_since.retain(|port, _| slower.contains(port));
    out.extend(
        super::settling(prev, AREA_LINK_SPEED, &current, |s| format!("{} no longer runs slower than usual", s.item))
            .into_iter()
            .map(|f| f.alert(EVENT_TYPE, true)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn port(name: &str, rate: Option<&str>, running: bool) -> Port {
        Port { name: name.into(), kind: "ether".into(), running, rate: rate.map(str::to_string), ..Default::default() }
    }

    #[test]
    fn rates_parse() {
        assert_eq!(parse_mbps("10Mbps"), Some(10));
        assert_eq!(parse_mbps("100Mbps"), Some(100));
        assert_eq!(parse_mbps("1Gbps"), Some(1000));
        assert_eq!(parse_mbps("2.5Gbps"), Some(2500));
        assert_eq!(parse_mbps("10G"), Some(10000));
        assert_eq!(parse_mbps("unknown"), None);
        assert_eq!(parse_mbps(""), None);
        assert_eq!(speed_text(2500), "2.5 Gbps");
        assert_eq!(speed_text(1000), "1 Gbps");
        assert_eq!(speed_text(100), "100 Mbps");
    }

    #[test]
    fn speed_is_stored_only_while_running() {
        assert_eq!(sample_mbps(&port("ether1", Some("1Gbps"), true)), Some(1000));
        assert_eq!(sample_mbps(&port("ether1", Some("1Gbps"), false)), None);
    }

    #[test]
    fn below_the_usual_speed_is_a_warning() {
        let usual: HashMap<String, i32> = [("ether1".into(), 1000), ("ether2".into(), 1000), ("ether3".into(), 100)].into();
        let ports = [port("ether1", Some("100Mbps"), true), port("ether2", Some("1Gbps"), true), port("ether3", Some("1Gbps"), true), port("ether4", Some("1Gbps"), true)];
        let t0 = Utc::now();
        let mut since = HashMap::new();
        let f = findings(&ports, &usual, &[], &mut since, t0);
        assert_eq!(f.len(), 3, "ether4 has no history yet");
        assert_eq!(f[0].level, Level::Normal, "not slower for long enough yet");
        assert_eq!(since.keys().collect::<Vec<_>>(), ["ether1"]);
        let f = findings(&ports, &usual, &[], &mut since, t0 + Duration::minutes(HOLD_MINUTES - 1));
        assert_eq!(f[0].level, Level::Normal);
        let f = findings(&ports, &usual, &[], &mut since, t0 + Duration::minutes(HOLD_MINUTES));
        assert_eq!(f[0].level, Level::Warning);
        assert_eq!(f[0].title, "ether1 runs at 100 Mbps instead of 1 Gbps");
        assert_eq!(f[0].alert.as_ref().unwrap().event_type, "LinkSpeedDrop");
        assert_eq!(f[1].level, Level::Normal);
        assert_eq!(f[2].level, Level::Normal, "faster than usual is fine");
    }

    #[test]
    fn a_short_drop_restarts_the_hold() {
        let usual: HashMap<String, i32> = [("ether1".into(), 1000)].into();
        let t0 = Utc::now();
        let mut since = HashMap::new();
        findings(&[port("ether1", Some("100Mbps"), true)], &usual, &[], &mut since, t0);
        findings(&[port("ether1", Some("1Gbps"), true)], &usual, &[], &mut since, t0 + Duration::minutes(10));
        assert!(since.is_empty());
        let f = findings(&[port("ether1", Some("100Mbps"), true)], &usual, &[], &mut since, t0 + Duration::minutes(20));
        assert_eq!(f[0].level, Level::Normal, "the hold starts again");
    }

    fn open(item: &str, since: Ts) -> ItemState {
        ItemState {
            area: AREA_LINK_SPEED.into(),
            item: item.into(),
            label: item.into(),
            state: "warning".into(),
            since,
            pending_state: None,
            pending_count: 0,
            title: Some(format!("{item} runs at 100 Mbps instead of 1 Gbps")),
            ever_up: false,
            last_seen_at: since,
        }
    }

    #[test]
    fn a_port_that_went_down_keeps_its_state_for_a_while() {
        let now = Utc::now();
        let usual: HashMap<String, i32> = [("ether1".into(), 1000)].into();
        let f = findings(&[port("ether1", None, false), port("ether2", None, false)], &usual, &[open("ether1", now)], &mut HashMap::new(), now);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Warning);
        assert!(f[0].immediate, "kept as it is");

        let old = open("ether1", now - Duration::days(HISTORY_DAYS));
        let f = findings(&[port("ether1", None, false)], &usual, &[old], &mut HashMap::new(), now);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Normal, "down for a week: settles");
    }

    #[test]
    fn an_open_issue_settles_when_the_usual_speed_is_gone() {
        let now = Utc::now();
        let f = findings(&[port("ether1", Some("100Mbps"), true)], &HashMap::new(), &[open("ether1", now)], &mut HashMap::new(), now);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].level, Level::Normal);
        assert_eq!(f[0].message, "ether1 no longer runs slower than usual");
        assert_eq!(f[0].alert.as_ref().map(|a| a.event_type), Some(EVENT_TYPE), "it recovers with a message");
    }
}
