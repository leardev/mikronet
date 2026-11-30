//! In-process TTL cache (IMemoryCache equivalent).

use std::any::Any;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;

#[derive(Default)]
pub struct MemCache {
    entries: DashMap<String, (Instant, Arc<dyn Any + Send + Sync>)>,
}

impl MemCache {
    pub fn get<T: Clone + Send + Sync + 'static>(&self, key: &str) -> Option<T> {
        let e = self.entries.get(key)?;
        if e.0 <= Instant::now() {
            drop(e);
            self.entries.remove(key);
            return None;
        }
        e.1.downcast_ref::<T>().cloned()
    }

    pub fn set<T: Send + Sync + 'static>(&self, key: impl Into<String>, value: T, ttl: Duration) {
        if self.entries.len() > 100_000 {
            let now = Instant::now();
            self.entries.retain(|_, v| v.0 > now);
        }
        self.entries.insert(key.into(), (Instant::now() + ttl, Arc::new(value)));
    }

    pub fn remove(&self, key: &str) {
        self.entries.remove(key);
    }
}

impl MemCache {
    /// MemoryCache.Compact(1.0)
    pub fn clear(&self) {
        self.entries.clear();
    }
}
