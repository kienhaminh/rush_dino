use super::PendingEpochCache;

#[test]
fn cache_hits_until_generation_bumps() {
    let cache = PendingEpochCache::default();
    cache.store("desktop", "epoch_a", cache.generation(), true);
    assert_eq!(cache.read("desktop", "epoch_a"), Some(true));
    cache.bump();
    assert_eq!(cache.read("desktop", "epoch_a"), None);
}

#[test]
fn cache_misses_when_epoch_changes() {
    let cache = PendingEpochCache::default();
    cache.store("desktop", "epoch_a", cache.generation(), true);
    assert_eq!(cache.read("desktop", "epoch_b"), None);
}

#[test]
fn cache_does_not_remember_pending_false() {
    let cache = PendingEpochCache::default();
    cache.store("desktop", "epoch_a", cache.generation(), false);
    assert_eq!(cache.read("desktop", "epoch_a"), None);
}

#[test]
fn stale_computation_cannot_replace_a_current_result() {
    let cache = PendingEpochCache::default();
    let old_generation = cache.generation();
    cache.bump();
    cache.store("desktop", "epoch_b", cache.generation(), true);
    cache.store("desktop", "epoch_a", old_generation, true);
    assert_eq!(cache.read("desktop", "epoch_b"), Some(true));
    assert_eq!(cache.read("desktop", "epoch_a"), None);
}
