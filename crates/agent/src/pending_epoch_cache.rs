//! Caches `pendingChanges` per conversation so `?pending=true` does not rebuild the prompt on every poll.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        RwLock,
    },
    time::{Duration, Instant},
};

const MAX_AGE: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Entry {
    generation: u64,
    bound_epoch_id: String,
    pending: bool,
    stored_at: Instant,
}

#[derive(Default)]
pub struct PendingEpochCache {
    generation: AtomicU64,
    entries: RwLock<HashMap<String, Entry>>,
}

impl PendingEpochCache {
    pub fn bump(&self) {
        if let Ok(mut entries) = self.entries.write() {
            self.generation.fetch_add(1, Ordering::SeqCst);
            entries.clear();
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn read(&self, conversation_id: &str, bound_epoch_id: &str) -> Option<bool> {
        let entries = self.entries.read().ok()?;
        let generation = self.generation();
        entries.get(conversation_id).and_then(|entry| {
            (entry.generation == generation
                && entry.bound_epoch_id == bound_epoch_id
                && entry.stored_at.elapsed() < MAX_AGE)
                .then_some(entry.pending)
        })
    }

    /// Only `pending == true` is cached so a later prompt-input change cannot return a stale
    /// `false` without rebuilding the snapshot digest.
    pub fn store(
        &self,
        conversation_id: &str,
        bound_epoch_id: &str,
        generation: u64,
        pending: bool,
    ) {
        if !pending {
            return;
        }
        let Ok(mut entries) = self.entries.write() else {
            return;
        };
        if generation != self.generation() {
            return;
        }
        entries.insert(
            conversation_id.to_owned(),
            Entry {
                generation,
                bound_epoch_id: bound_epoch_id.to_owned(),
                pending,
                stored_at: Instant::now(),
            },
        );
    }
}

#[cfg(test)]
#[path = "pending_epoch_cache_tests.rs"]
mod tests;
