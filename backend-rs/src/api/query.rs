//! Query-string building blocks shared by the handlers: the look-back [`Window`] and [`Paging`].
//!
//! Both are extractors that read only their own fields, so a handler takes them next to its own
//! `Q<...>` struct, and every endpoint gets the same defaults, limits and validation.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

use crate::api::Q;
use crate::error::ApiError;
use crate::models::Ts;

/// Look-back window from `?hours=` (default `DEFAULT_HOURS`), optionally pinned by `?from=` / `?to=`.
///
/// `hours` is clamped to [`Window::MIN_HOURS`, `Window::MAX_HOURS`]; a non-finite value uses the default.
#[derive(Debug, Clone, Copy)]
pub struct Window<const DEFAULT_HOURS: u32 = 24> {
    /// The clamped look-back length (also used to pick chart bucket sizes).
    pub hours: f64,
    /// `from` when given, otherwise now − `hours`.
    pub since: Ts,
    /// Whether `from` was given: the window then starts at a fixed time instead of moving along.
    pub pinned: bool,
    /// `to` when given.
    pub until: Option<Ts>,
}

#[derive(Deserialize)]
struct WindowQ {
    hours: Option<f64>,
    #[serde(default, deserialize_with = "de_opt_datetime")]
    from: Option<Ts>,
    #[serde(default, deserialize_with = "de_opt_datetime")]
    to: Option<Ts>,
}

impl<const D: u32> Window<D> {
    /// One minute.
    pub const MIN_HOURS: f64 = 1.0 / 60.0;
    /// Ten years: the longest retention a setting allows.
    pub const MAX_HOURS: f64 = 24.0 * 3650.0;

    pub fn new(hours: Option<f64>, from: Option<Ts>, to: Option<Ts>, now: Ts) -> Result<Self, ApiError> {
        if let (Some(f), Some(t)) = (from, to)
            && f >= t
        {
            return Err(ApiError::problem("'from' must be before 'to'"));
        }
        let hours = hours.filter(|h| h.is_finite()).unwrap_or(D as f64).clamp(Self::MIN_HOURS, Self::MAX_HOURS);
        let since = from.unwrap_or_else(|| now - Duration::milliseconds((hours * 3_600_000.0) as i64));
        Ok(Window { hours, since, pinned: from.is_some(), until: to })
    }

    /// The last `hours` before now, clamped like a query value.
    pub fn last(hours: f64) -> Self {
        Self::new(Some(hours), None, None, Utc::now()).expect("no from/to to validate")
    }
}

impl<S: Send + Sync, const D: u32> FromRequestParts<S> for Window<D> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Q(q) = Q::<WindowQ>::from_request_parts(parts, state).await?;
        Window::new(q.hours, q.from, q.to, Utc::now())
    }
}

/// `?page=` (1-based, default 1) and `?pageSize=` (default `DEFAULT_SIZE`, at most [`Paging::MAX_SIZE`]).
#[derive(Debug, Clone, Copy)]
pub struct Paging<const DEFAULT_SIZE: i64 = 50> {
    pub page: i64,
    pub size: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PagingQ {
    page: Option<i64>,
    page_size: Option<i64>,
}

impl<const D: i64> Paging<D> {
    pub const MAX_SIZE: i64 = 200;

    pub fn new(page: Option<i64>, size: Option<i64>) -> Self {
        Paging { page: page.unwrap_or(1).max(1), size: size.unwrap_or(D).clamp(1, Self::MAX_SIZE) }
    }

    /// Rows to skip (SQL `OFFSET`).
    pub fn offset(&self) -> i64 {
        (self.page - 1).saturating_mul(self.size)
    }

    /// Wraps one page of rows in the shared envelope.
    pub fn wrap<T: Serialize>(&self, items: Vec<T>, total: i64) -> Page<T> {
        Page { items, total, page: self.page, page_size: self.size }
    }

    /// Pages an already-sorted in-memory list.
    pub fn slice<T: Serialize>(&self, all: Vec<T>) -> Page<T> {
        let total = all.len() as i64;
        let items = all.into_iter().skip(self.offset() as usize).take(self.size as usize).collect();
        self.wrap(items, total)
    }
}

impl<S: Send + Sync, const D: i64> FromRequestParts<S> for Paging<D> {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let Q(q) = Q::<PagingQ>::from_request_parts(parts, state).await?;
        Ok(Paging::new(q.page, q.page_size))
    }
}

/// The response envelope of every paged endpoint.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T: Serialize> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

/// ASP.NET DateTime binding: ISO-8601 with or without offset (no offset = UTC in the container).
pub fn de_opt_datetime<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Ts>, D::Error> {
    let s: Option<String> = Option::deserialize(d)?;
    let Some(s) = s.filter(|s| !s.is_empty()) else { return Ok(None) };
    parse_datetime(&s).map(Some).ok_or_else(|| serde::de::Error::custom(format!("The value '{s}' is not valid.")))
}

pub fn parse_datetime(s: &str) -> Option<Ts> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(n) = NaiveDateTime::parse_from_str(s, f) {
            return Some(n.and_utc());
        }
    }
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok().map(|d| d.and_hms_opt(0, 0, 0).unwrap().and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Ts {
        "2026-01-01T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn window_clamps_hours_instead_of_overflowing() {
        let w = Window::<24>::new(Some(1e15), None, None, now()).unwrap();
        assert_eq!(w.hours, Window::<24>::MAX_HOURS);
        let w = Window::<24>::new(Some(-5.0), None, None, now()).unwrap();
        assert_eq!(w.hours, Window::<24>::MIN_HOURS);
        assert!(w.since < now());
        let w = Window::<1>::new(Some(f64::NAN), None, None, now()).unwrap();
        assert_eq!(w.hours, 1.0);
        assert_eq!(Window::<24>::new(None, None, None, now()).unwrap().since, now() - Duration::hours(24));
    }

    #[test]
    fn window_from_and_to_override_hours() {
        let f = now() - Duration::hours(3);
        let w = Window::<24>::new(Some(1.0), Some(f), Some(now()), now()).unwrap();
        assert_eq!((w.since, w.until), (f, Some(now())));
        assert!(Window::<24>::new(None, Some(now()), Some(f), now()).is_err());
    }

    #[test]
    fn paging_clamps_page_and_size() {
        let p = Paging::<50>::new(Some(0), Some(-1));
        assert_eq!((p.page, p.size, p.offset()), (1, 1, 0));
        let p = Paging::<50>::new(None, Some(100_000));
        assert_eq!(p.size, Paging::<50>::MAX_SIZE);
        let p = Paging::<20>::new(Some(3), None);
        assert_eq!((p.size, p.offset()), (20, 40));
        assert_eq!(Paging::<50>::new(Some(i64::MAX), Some(200)).offset(), i64::MAX);
    }

    #[test]
    fn paging_slices_in_memory_lists() {
        let p = Paging::<2>::new(Some(2), None).slice(vec![1, 2, 3, 4, 5]);
        assert_eq!((p.items, p.total, p.page, p.page_size), (vec![3, 4], 5, 2, 2));
    }
}
