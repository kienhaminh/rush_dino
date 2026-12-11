//! Generic bounded, TTL-expiring in-memory map for short-lived OAuth and PKCE sessions/outcomes.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

struct ExpiringEntry<T> {
    value: T,
    created_at: Instant,
}

/// Thread-safe map bounded by maximum item count and expiration TTL using clock-skew-safe monotonic checks.
pub(crate) struct PendingExpiringMap<T> {
    entries: Mutex<HashMap<String, ExpiringEntry<T>>>,
    ttl: Duration,
    limit: usize,
}

impl<T> PendingExpiringMap<T> {
    pub(crate) fn new(ttl: Duration, limit: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            ttl,
            limit: limit.max(1),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, ExpiringEntry<T>>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_fresh_at(created_at: Instant, max_age: Duration, now: Instant) -> bool {
        now.checked_duration_since(created_at).unwrap_or_default() < max_age
    }

    fn purge_expired(entries: &mut HashMap<String, ExpiringEntry<T>>, ttl: Duration, now: Instant) {
        entries.retain(|_, entry| Self::is_fresh_at(entry.created_at, ttl, now));
    }

    pub(crate) fn insert_at(&self, key: String, value: T, created_at: Instant) {
        let now = Instant::now();
        let mut entries = self.lock();
        Self::purge_expired(&mut entries, self.ttl, now);
        while entries.len() >= self.limit {
            let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.created_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            entries.remove(&oldest);
        }
        entries.insert(key, ExpiringEntry { value, created_at });
    }

    pub(crate) fn insert(&self, key: String, value: T) {
        self.insert_at(key, value, Instant::now());
    }

    pub(crate) fn get_fresh(&self, key: &str, max_age: Duration, now: Instant) -> Option<T>
    where
        T: Clone,
    {
        let mut entries = self.lock();
        let fresh = entries
            .get(key)
            .is_some_and(|entry| Self::is_fresh_at(entry.created_at, max_age, now));
        if !fresh {
            entries.remove(key);
            return None;
        }
        entries.get(key).map(|entry| entry.value.clone())
    }

    pub(crate) fn find_key(&self, pred: impl Fn(&T) -> bool) -> Option<String> {
        let now = Instant::now();
        let mut entries = self.lock();
        Self::purge_expired(&mut entries, self.ttl, now);
        entries
            .iter()
            .find(|(_, entry)| pred(&entry.value))
            .map(|(k, _)| k.clone())
    }

    pub(crate) fn is_empty(&self) -> bool {
        let now = Instant::now();
        let mut entries = self.lock();
        Self::purge_expired(&mut entries, self.ttl, now);
        entries.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lock().len()
    }

    pub(crate) fn remove(&self, key: &str) -> Option<T> {
        self.lock().remove(key).map(|entry| entry.value)
    }

    pub(crate) fn take_if_fresh(&self, key: &str, max_age: Duration, now: Instant) -> Option<T> {
        let mut entries = self.lock();
        let fresh = entries
            .get(key)
            .is_some_and(|entry| Self::is_fresh_at(entry.created_at, max_age, now));
        if !fresh {
            entries.remove(key);
            return None;
        }
        entries.remove(key).map(|entry| entry.value)
    }

    pub(crate) fn update_fresh<R>(
        &self,
        key: &str,
        max_age: Duration,
        now: Instant,
        update: impl FnOnce(&mut T) -> Option<R>,
    ) -> Option<R> {
        let mut entries = self.lock();
        let fresh = entries
            .get(key)
            .is_some_and(|entry| Self::is_fresh_at(entry.created_at, max_age, now));
        if !fresh {
            entries.remove(key);
            return None;
        }
        let entry = entries.get_mut(key)?;
        update(&mut entry.value)
    }

    pub(crate) fn take_if(
        &self,
        key: &str,
        max_age: Duration,
        now: Instant,
        pred: impl FnOnce(&T) -> bool,
    ) -> Option<T> {
        let mut entries = self.lock();
        let fresh = entries
            .get(key)
            .is_some_and(|entry| Self::is_fresh_at(entry.created_at, max_age, now));
        if !fresh {
            entries.remove(key);
            return None;
        }
        if !entries.get(key).is_some_and(|entry| pred(&entry.value)) {
            return None;
        }
        entries.remove(key).map(|entry| entry.value)
    }
}
