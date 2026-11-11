//! Caches `pendingChanges` per conversation so `?pending=true` does not rebuild the prompt on every poll.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        RwLock,
    },
};

#[derive(Clone)]
struct Entry {
    generation: u64,
    bound_epoch_id: String,
    pending: bool,
}

#[derive(Default)]
pub struct PendingEpochCache {
    generation: AtomicU64,
    entries: RwLock<HashMap<String, Entry>>,
}

impl PendingEpochCache {
    pub fn bump(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut entries) = self.entries.write() {
            entries.clear();
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn read(&self, conversation_id: &str, bound_epoch_id: &str) -> Option<bool> {
        let generation = self.generation();
        let entries = self.entries.read().ok()?;
        entries.get(conversation_id).and_then(|entry| {
            (entry.generation == generation && entry.bound_epoch_id == bound_epoch_id)
                .then_some(entry.pending)
        })
    }

    /// Only `pending == true` is cached so a later prompt-input change cannot return a stale
    /// `false` without rebuilding the snapshot digest.
    pub fn store(&self, conversation_id: &str, bound_epoch_id: &str, pending: bool) {
        if !pending {
            return;
        }
        let generation = self.generation();
        let Ok(mut entries) = self.entries.write() else {
            return;
        };
        entries.insert(
            conversation_id.to_owned(),
            Entry {
                generation,
                bound_epoch_id: bound_epoch_id.to_owned(),
                pending,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::PendingEpochCache;

    #[test]
    fn cache_hits_until_generation_bumps() {
        let cache = PendingEpochCache::default();
        cache.store("desktop", "epoch_a", true);
        assert_eq!(cache.read("desktop", "epoch_a"), Some(true));
        cache.bump();
        assert_eq!(cache.read("desktop", "epoch_a"), None);
    }

    #[test]
    fn cache_misses_when_epoch_changes() {
        let cache = PendingEpochCache::default();
        cache.store("desktop", "epoch_a", true);
        assert_eq!(cache.read("desktop", "epoch_b"), None);
    }

    #[test]
    fn cache_does_not_remember_pending_false() {
        let cache = PendingEpochCache::default();
        cache.store("desktop", "epoch_a", false);
        assert_eq!(cache.read("desktop", "epoch_a"), None);
    }
}
