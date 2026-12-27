//! Bounded prefixes of fully composited source clips. Holding an IOSurface
//! leases that surface from the pool, so budget the allocated bytes, not pixels.
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

use super::Pixel;

pub(super) const LENGTH: usize = 16;
const BUDGET: usize = 48 * 1024 * 1024;
static PREFIXES: Mutex<Cache<Arc<Pixel>>> = Mutex::new(Cache::new(BUDGET));

struct Entry<T> {
    key: u64,
    bytes: usize,
    pictures: Vec<T>,
}

struct Cache<T> {
    entries: VecDeque<Entry<T>>,
    capacity: usize,
    bytes: usize,
}

impl<T: Clone> Cache<T> {
    const fn new(capacity: usize) -> Self {
        Self {
            entries: VecDeque::new(),
            capacity,
            bytes: 0,
        }
    }

    fn lock(cache: &Mutex<Self>) -> MutexGuard<'_, Self> {
        cache.lock().unwrap_or_else(|err| {
            // A partially appended prefix may no longer match the byte count.
            // All frames are reproducible from the source, so rebuild on demand.
            let mut guard = err.into_inner();
            *guard = Self::new(guard.capacity);
            cache.clear_poison();
            guard
        })
    }

    fn get(&mut self, key: u64, at: usize) -> Vec<T> {
        let Some(i) = self
            .entries
            .iter()
            .position(|e| e.key == key && at < e.pictures.len())
        else {
            return Vec::new();
        };
        let entry = self.entries.remove(i).unwrap();
        let cached = entry.pictures[at..].to_vec();
        self.entries.push_back(entry);
        cached
    }

    fn append(&mut self, key: u64, index: usize, picture: T, bytes: usize) {
        if key == 0 || bytes == 0 || bytes > self.capacity || index >= LENGTH {
            return;
        }
        let entry = self.entries.iter_mut().find(|entry| entry.key == key);
        if let Some(entry) = entry {
            // A concurrent reader may already have supplied this index. Never leave holes.
            if entry.pictures.len() != index {
                return;
            }
            entry.pictures.push(picture);
            entry.bytes += bytes;
        } else if index == 0 {
            self.entries.push_back(Entry {
                key,
                bytes,
                pictures: vec![picture],
            });
        } else {
            return;
        }
        self.bytes += bytes;
        while self.bytes > self.capacity {
            self.bytes -= self.entries.pop_front().unwrap().bytes;
        }
    }
}

pub(super) fn get(key: u64, at: usize) -> Vec<Arc<Pixel>> {
    if key == 0 || at >= LENGTH {
        return Vec::new();
    }
    Cache::lock(&PREFIXES).get(key, at)
}

pub(super) fn remember(key: u64, at: usize, frame: &Arc<Pixel>) {
    if key != 0 && at < LENGTH {
        let bytes = frame.storage_bytes();
        Cache::lock(&PREFIXES).append(key, at, frame.clone(), bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_cache_discards_incomplete_prefixes_and_reuses_its_budget() {
        let cache = Mutex::new(Cache::new(10));
        let interrupted = std::panic::catch_unwind(|| {
            let mut guard = Cache::lock(&cache);
            guard.append(1, 0, 10, 3);
            guard.bytes = 9;
            panic!("incomplete cache update");
        });
        assert!(interrupted.is_err());
        let mut guard = Cache::lock(&cache);
        assert!(guard.get(1, 0).is_empty());
        assert_eq!(guard.bytes, 0);
        guard.append(2, 0, 20, 10);
        drop(guard);
        assert_eq!(Cache::lock(&cache).get(2, 0), [20]);
    }

    #[test]
    fn prefixes_are_contiguous_and_evict_the_least_recent_clip_by_bytes() {
        let mut cache = Cache::new(10);
        cache.append(1, 0, 10, 3);
        cache.append(1, 0, 99, 3);
        cache.append(1, 2, 99, 3);
        cache.append(1, 1, 11, 2);
        cache.append(2, 0, 20, 4);
        assert_eq!(cache.get(1, 1), [11]);
        cache.append(3, 0, 30, 4);
        assert!(cache.get(2, 0).is_empty());
        assert_eq!(cache.get(1, 0), [10, 11]);
        assert_eq!(cache.bytes, 9);
        cache.append(4, 0, 40, 20);
        cache.append(0, 0, 50, 1);
        assert_eq!(cache.bytes, 9);
    }
}
