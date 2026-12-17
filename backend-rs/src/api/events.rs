//! /api/v1/events: the live-updates stream (Server-Sent Events) the frontend keeps open.
//!
//! A plain HTTP response, so it is authenticated like every other request, with the Authorization
//! header; nothing puts a token in a URL. Access is checked when the stream opens, so the stream ends
//! when the token stops being accepted (its expiry plus the leeway), and after [`MAX_LIFETIME`] at the
//! latest (bootstrap mode has no token, and roles can change in the identity provider); the client then
//! reconnects with fresh credentials. A stream opened with a local session or API key also ends within
//! [`TOKEN_CHECK`] of signing out or revocation.

use std::convert::Infallible;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::Utc;
use futures::StreamExt;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::Instant;

use crate::auth::{JWT_LEEWAY_SECS, Principal, Viewer};
use crate::state::AppCtx;

/// Often enough that proxies (nginx: 60 s by default) never close an idle stream.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Longest a stream stays open before the client has to authenticate again.
pub const MAX_LIFETIME: Duration = Duration::from_secs(3600);

/// How often a stream opened with a local session or API key checks that it still works.
const TOKEN_CHECK: Duration = Duration::from_secs(60);

/// Sent when this stream fell so far behind that events were dropped: the client reloads everything.
const RESYNC: &str = "event: Resync\ndata: {}\n\n";

pub fn routes() -> Router<AppCtx> {
    Router::new().route("/api/v1/events", get(events))
}

/// When the stream has to end: when the token stops being accepted (its expiry plus the leeway every
/// request gets), capped at [`MAX_LIFETIME`]. Without the leeway, a token past its expiry but still
/// accepted would open streams that end at once, and the client would reconnect in a tight loop.
fn deadline(expires_at: Option<chrono::DateTime<Utc>>) -> Instant {
    let leeway = chrono::Duration::seconds(JWT_LEEWAY_SECS as i64);
    let left = expires_at.map_or(MAX_LIFETIME, |exp| {
        // `exp` comes from the token: an absurd one must not overflow (`+` would panic)
        let until = exp.checked_add_signed(leeway).unwrap_or(exp);
        (until - Utc::now()).to_std().unwrap_or_default()
    });
    Instant::now() + left.min(MAX_LIFETIME)
}

/// Whose stream budget a stream counts against: the token's subject, or without a token (bootstrap mode,
/// where every caller is the same user) the caller's address.
fn stream_owner(user: &Principal) -> String {
    match (&user.subject, &user.remote_ip) {
        (Some(sub), _) => format!("sub {sub}"),
        (None, ip) => format!("ip {}", ip.as_deref().unwrap_or_default()),
    }
}

async fn events(State(ctx): State<AppCtx>, Viewer(user): Viewer) -> Response {
    let Some(slot) = ctx.hub.open_stream(stream_owner(&user)) else {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "30")]).into_response();
    };
    let rx = ctx.hub.subscribe();
    let ping = tokio::time::interval_at(Instant::now() + KEEP_ALIVE, KEEP_ALIVE);
    let end = Box::pin(tokio::time::sleep_until(deadline(user.expires_at)));
    let closed = Box::pin(ctx.hub.closed());
    // Ends once the session or key is gone (signed out, revoked, user disabled); JWTs only expire
    let token = user.token_id;
    let db = ctx.db.clone();
    let revoked = Box::pin(async move {
        let Some(id) = token else { return std::future::pending().await };
        let mut check = tokio::time::interval_at(Instant::now() + TOKEN_CHECK, TOKEN_CHECK);
        loop {
            check.tick().await;
            if !crate::services::local_auth::token_valid(&db, id).await.unwrap_or(true) {
                return;
            }
        }
    });
    // `slot` lives in the state, so the user's place is held until the stream is dropped
    let state = (rx, ping, end, closed, revoked, slot);
    let live = futures::stream::unfold(state, |(mut rx, mut ping, mut end, mut closed, mut revoked, slot)| async move {
        let frame = tokio::select! {
            msg = rx.recv() => match msg {
                Ok(frame) => frame,
                Err(RecvError::Lagged(_)) => RESYNC.to_string(),
                Err(RecvError::Closed) => return None,
            },
            _ = ping.tick() => ": keep-alive\n\n".to_string(),
            _ = &mut end => return None,
            _ = &mut closed => return None,
            _ = &mut revoked => return None,
        };
        Some((Ok::<_, Infallible>(frame), (rx, ping, end, closed, revoked, slot)))
    });
    // A comment first, so the browser sees the stream open before the first event
    let stream = futures::stream::once(async { Ok(": connected\n\n".to_string()) }).chain(live);
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-store"),
            // nginx would otherwise buffer the response and hold events back
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::{MAX_LIFETIME, deadline, stream_owner};
    use crate::auth::{JWT_LEEWAY_SECS, Principal};
    use chrono::Utc;
    use std::time::Duration;
    use tokio::time::Instant;

    #[test]
    fn streams_end_when_the_token_stops_being_accepted_or_after_an_hour() {
        let now = Instant::now();
        let leeway = Duration::from_secs(JWT_LEEWAY_SECS);
        let soon = deadline(Some(Utc::now() + chrono::Duration::seconds(60)));
        assert!(soon <= now + leeway + Duration::from_secs(61) && soon >= now + leeway + Duration::from_secs(58));
        // Expired but still accepted: the stream stays open for the rest of the leeway instead of ending at once
        let late = deadline(Some(Utc::now() - chrono::Duration::seconds(5)));
        assert!(late >= now + leeway - Duration::from_secs(7) && late <= now + leeway);
        // Past the leeway too: no time left (such a token is rejected before the stream opens)
        assert!(deadline(Some(Utc::now() - chrono::Duration::seconds(JWT_LEEWAY_SECS as i64 + 5))) <= Instant::now());
        assert!(deadline(None) >= now + MAX_LIFETIME);
        // An `exp` at the end of time must not overflow when the leeway is added
        assert!(deadline(Some(chrono::DateTime::<Utc>::MAX_UTC)) <= Instant::now() + MAX_LIFETIME);
        assert!(deadline(Some(Utc::now() + chrono::Duration::days(1))) <= Instant::now() + MAX_LIFETIME);
    }

    #[test]
    fn streams_count_per_token_subject_or_else_per_address() {
        let user = |subject: Option<&str>, ip: &str| Principal {
            authenticated: true,
            name: Some("bootstrap-user".into()),
            subject: subject.map(str::to_string),
            roles: Default::default(),
            remote_ip: Some(ip.into()),
            ..Default::default()
        };
        // Same display name, different people
        assert_ne!(stream_owner(&user(Some("iss a"), "10.0.0.1")), stream_owner(&user(Some("iss b"), "10.0.0.1")));
        // The same person from two places
        assert_eq!(stream_owner(&user(Some("iss a"), "10.0.0.1")), stream_owner(&user(Some("iss a"), "2001:db8::1")));
        // Bootstrap mode: one user name, told apart by address (IPv4 and IPv6)
        assert_ne!(stream_owner(&user(None, "10.0.0.1")), stream_owner(&user(None, "2001:db8::1")));
    }
}
