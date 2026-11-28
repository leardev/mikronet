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
}
