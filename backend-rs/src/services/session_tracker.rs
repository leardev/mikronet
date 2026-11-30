//! Turns each poll's connected/disconnected state of the clients into ClientSession rows.

use std::collections::HashMap;

use chrono::Duration;

use crate::models::{Client, ClientSession, Ts};

pub fn reconnect_grace() -> Duration {
    Duration::minutes(5)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Connected,
    Disconnected,
    IdentityChanged,
}

#[derive(Debug, Clone)]
pub struct Transition {
    pub change: Change,
    pub client_index: usize,
    pub previous_hostname: Option<String>,
}

/// Sessions are addressed by id; new sessions (id 0) are returned in `new_sessions`.
pub struct SessionChanges {
    pub transitions: Vec<Transition>,
    pub new_sessions: Vec<ClientSession>,
    /// Ids of existing sessions that were modified (open or closed sessions)
    pub touched: Vec<i64>,
}

pub fn apply(
    clients: &[Client],
    open_sessions: &mut HashMap<i64, ClientSession>,
    last_closed: &mut HashMap<i64, ClientSession>,
    traffic_of: impl Fn(&Client) -> (i64, i64),
    now: Ts,
) -> SessionChanges {
    let mut out = SessionChanges { transitions: vec![], new_sessions: vec![], touched: vec![] };
    for (idx, client) in clients.iter().enumerate() {
        if client.id == 0 {
            continue;
        }
        let has_open = open_sessions.contains_key(&client.id);
        if client.is_connected && !has_open {
            if let Some(prev) = last_closed.get_mut(&client.id) {
                if let Some(left) = prev.disconnected_at {
                    if now - left <= reconnect_grace() && same_machine(prev.hostname.as_deref(), client.hostname.as_deref()) {
                        prev.disconnected_at = None;
                        if prev.hostname.is_none() {
                            prev.hostname = client.hostname.clone();
                        }
                        let (tx, rx) = traffic_of(client);
                        prev.tx_bytes += tx;
                        prev.rx_bytes += rx;
                        out.touched.push(prev.id);
                        continue;
                    }
                }
            }
            out.new_sessions.push(open(client, now));
            out.transitions.push(Transition { change: Change::Connected, client_index: idx, previous_hostname: None });
        } else if client.is_connected && has_open {
            let session = open_sessions.get_mut(&client.id).unwrap();
            if !same_machine(session.hostname.as_deref(), client.hostname.as_deref()) {
                session.disconnected_at = Some(now);
                out.touched.push(session.id);
                let prev_host = session.hostname.clone();
                let mut next = open(client, now);
                let (tx, rx) = traffic_of(client);
                next.tx_bytes += tx;
                next.rx_bytes += rx;
                out.new_sessions.push(next);
                out.transitions.push(Transition {
                    change: Change::IdentityChanged,
                    client_index: idx,
                    previous_hostname: prev_host,
                });
                continue;
            }
            if session.hostname.is_none() {
                session.hostname = client.hostname.clone();
            }
            let (tx, rx) = traffic_of(client);
            session.tx_bytes += tx;
            session.rx_bytes += rx;
            out.touched.push(session.id);
        } else if !client.is_connected && has_open {
            let session = open_sessions.get_mut(&client.id).unwrap();
            session.disconnected_at =
                Some(if client.last_seen_at > session.connected_at { client.last_seen_at } else { session.connected_at });
            out.touched.push(session.id);
            out.transitions.push(Transition { change: Change::Disconnected, client_index: idx, previous_hostname: None });
        }
    }
    out
}

/// Closes sessions whose client has not been seen for `stale_after`. Returns how many were closed.
pub fn close_stale(open: &mut [(ClientSession, Ts)], now: Ts, stale_after: Duration) -> usize {
    let mut closed = 0;
    for (s, last_seen) in open.iter_mut() {
        if now - *last_seen <= stale_after {
            continue;
        }
        s.disconnected_at = Some(if *last_seen > s.connected_at { *last_seen } else { s.connected_at });
        closed += 1;
    }
    closed
}

pub fn same_machine(a: Option<&str>, b: Option<&str>) -> bool {
    let (Some(a), Some(b)) = (a, b) else { return true };
    if a.trim().is_empty() || b.trim().is_empty() {
        return true;
    }
    fn first_label(n: &str) -> String {
        let n = n.trim();
        match n.find('.') {
            Some(d) if d > 0 => n[..d].to_lowercase(),
            _ => n.to_lowercase(),
        }
    }
    first_label(a) == first_label(b)
}

fn open(c: &Client, now: Ts) -> ClientSession {
    ClientSession {
        id: 0,
        client_id: c.id,
        connected_at: now,
        disconnected_at: None,
        tx_bytes: 0,
        rx_bytes: 0,
        ip_address: c.ip_address.clone(),
        interface: c.interface.clone(),
        signal: c.signal,
        wifi_channel: c.wifi_channel,
        hostname: c.hostname.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn same() {
        assert!(same_machine(Some("Aikos-PC"), Some("aikos-pc.home.lan")));
        assert!(!same_machine(Some("a"), Some("b")));
        assert!(same_machine(None, Some("b")));
    }

    use chrono::{TimeZone, Utc};

    fn now() -> Ts {
        Utc.with_ymd_and_hms(2026, 10, 23, 12, 0, 0).unwrap()
    }

    fn client(connected: bool, hostname: Option<&str>, last_seen_seconds_ago: i64) -> Client {
        Client {
            id: 7,
            mac_address: "DD:DD:DD:00:00:01".into(),
            ip_address: Some("192.168.40.50".into()),
            hostname: hostname.map(str::to_string),
            is_connected: connected,
            last_seen_at: now() - Duration::seconds(last_seen_seconds_ago),
            ..Default::default()
        }
    }

    fn session(id: i64, connected_minutes_ago: i64, disconnected_seconds_ago: Option<i64>, hostname: Option<&str>) -> ClientSession {
        ClientSession {
            id,
            client_id: 7,
            connected_at: now() - Duration::minutes(connected_minutes_ago),
            disconnected_at: disconnected_seconds_ago.map(|s| now() - Duration::seconds(s)),
            hostname: hostname.map(str::to_string),
            ..Default::default()
        }
    }

    struct Run {
        changes: SessionChanges,
        open: HashMap<i64, ClientSession>,
        closed: HashMap<i64, ClientSession>,
    }

    fn run(c: Client, open: Option<ClientSession>, last_closed: Option<ClientSession>, traffic: (i64, i64)) -> Run {
        let mut open: HashMap<i64, ClientSession> = open.into_iter().map(|s| (7, s)).collect();
        let mut closed: HashMap<i64, ClientSession> = last_closed.into_iter().map(|s| (7, s)).collect();
        let changes = apply(&[c], &mut open, &mut closed, |_| traffic, now());
        Run { changes, open, closed }
    }

    #[test]
    fn new_connection_opens_session_with_hostname() {
        let r = run(client(true, Some("laptop-a"), 0), None, None, (0, 0));
        assert_eq!(r.changes.new_sessions.len(), 1);
        assert_eq!(r.changes.new_sessions[0].hostname.as_deref(), Some("laptop-a"));
        assert_eq!(r.changes.new_sessions[0].connected_at, now());
        assert_eq!(r.changes.transitions.len(), 1);
        assert_eq!(r.changes.transitions[0].change, Change::Connected);
    }

    #[test]
    fn short_drop_continues_previous_session() {
        // A phone dozing through a liveness probe is back 20 s later
        let previous = session(11, 60, Some(20), Some("laptop-a"));
        let r = run(client(true, Some("laptop-a"), 0), None, Some(previous), (100, 200));
        assert!(r.changes.new_sessions.is_empty());
        assert!(r.changes.transitions.is_empty());
        let prev = &r.closed[&7];
        assert_eq!(prev.disconnected_at, None);
        assert_eq!(prev.tx_bytes + prev.rx_bytes, 300);
        assert_eq!(r.changes.touched, [11]);
    }

    #[test]
    fn return_after_grace_starts_new_session() {
        let previous = session(11, 60, Some(reconnect_grace().num_seconds() + 1), Some("laptop-a"));
        let r = run(client(true, Some("laptop-a"), 0), None, Some(previous), (0, 0));
        assert_eq!(r.changes.new_sessions.len(), 1);
        assert!(r.closed[&7].disconnected_at.is_some());
    }

    #[test]
    fn other_machine_on_same_mac_does_not_continue_session() {
        // Laptop A left the docking station, laptop B was plugged in a minute later
        let previous = session(11, 60, Some(60), Some("laptop-a"));
        let r = run(client(true, Some("laptop-b"), 0), None, Some(previous), (0, 0));
        assert_eq!(r.changes.new_sessions.len(), 1);
        assert_eq!(r.changes.new_sessions[0].hostname.as_deref(), Some("laptop-b"));
        assert!(r.closed[&7].disconnected_at.is_some());
    }

    #[test]
    fn hostname_change_while_connected_splits_session() {
        let open = session(11, 30, None, Some("laptop-a"));
        let r = run(client(true, Some("laptop-b"), 0), Some(open), None, (5, 5));
        assert_eq!(r.open[&7].disconnected_at, Some(now()));
        assert_eq!(r.changes.new_sessions.len(), 1);
        let next = &r.changes.new_sessions[0];
        assert_eq!(next.hostname.as_deref(), Some("laptop-b"));
        assert_eq!(next.tx_bytes + next.rx_bytes, 10);
        assert_eq!(r.changes.transitions.len(), 1);
        assert_eq!(r.changes.transitions[0].change, Change::IdentityChanged);
        assert_eq!(r.changes.transitions[0].previous_hostname.as_deref(), Some("laptop-a"));
    }

    #[test]
    fn same_machine_ignores_case_domain_and_unknown_names() {
        assert!(same_machine(Some("Aikos-PC"), Some("aikos-pc.home.lan")));
        assert!(same_machine(Some("laptop-a"), None));
        assert!(same_machine(None, Some("laptop-a")));
    }

    #[test]
    fn disconnect_ends_at_last_seen() {
        let open = session(11, 30, None, Some("laptop-a"));
        let r = run(client(false, Some("laptop-a"), 90), Some(open), None, (0, 0));
        assert_eq!(r.open[&7].disconnected_at, Some(now() - Duration::seconds(90)));
        assert_eq!(r.changes.transitions.len(), 1);
        assert_eq!(r.changes.transitions[0].change, Change::Disconnected);
    }

    #[test]
    fn unsaved_client_is_skipped() {
        let mut c = client(true, Some("laptop-a"), 0);
        c.id = 0;
        let r = run(c, None, None, (0, 0));
        assert!(r.changes.new_sessions.is_empty());
        assert!(r.changes.transitions.is_empty());
    }

    #[test]
    fn close_stale_ends_sessions_at_last_seen_and_keeps_recent_ones() {
        let stale = session(1, 600, None, Some("laptop-a"));
        let fresh = session(2, 600, None, Some("laptop-a"));
        let mut open = vec![(stale, now() - Duration::days(8)), (fresh, now() - Duration::seconds(30))];
        let closed = close_stale(&mut open, now(), Duration::minutes(2));
        assert_eq!(closed, 1);
        // The last sighting predates the session: it ends where it began, never negative
        assert_eq!(open[0].0.disconnected_at, Some(open[0].0.connected_at));
        assert_eq!(open[1].0.disconnected_at, None);
    }
}
