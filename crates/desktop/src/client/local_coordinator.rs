//! In-process coordinator for local Space filesystem events, watcher lifecycle,
//! and sync status broadcasts.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::broadcast;

use crate::models::spaces::SyncStatus;

const EVENT_CAPACITY: usize = 64;
const WATCH_DEBOUNCE: Duration = Duration::from_millis(250);

/// Local Space events broadcast to desktop UI subscribers.
#[derive(Debug, Clone)]
pub enum SpaceEvent {
    CatalogChanged {
        space_id: String,
    },
    FileMutated {
        space_id: String,
        path: String,
    },
    /// An entry went elsewhere, or to the Trash.
    EntryMoved {
        space_id: String,
        from: String,
        to: Option<String>,
    },
    SyncStatusChanged {
        space_id: String,
        status: SyncStatus,
    },
    Relinked {
        space_id: String,
    },
}

struct WatcherEntry {
    root: PathBuf,
    stop: Arc<AtomicBool>,
    _watcher: RecommendedWatcher,
}

impl Drop for WatcherEntry {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Coordinates filesystem watching and event broadcasting for local Spaces
/// belonging to one [`super::ApiClient`].
pub struct LocalSpaceCoordinator {
    tx: broadcast::Sender<SpaceEvent>,
    watchers: Mutex<HashMap<String, WatcherEntry>>,
}

impl fmt::Debug for LocalSpaceCoordinator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let watched = self
            .watchers
            .lock()
            .map(|map| map.len())
            .unwrap_or_default();
        f.debug_struct("LocalSpaceCoordinator")
            .field("watched_spaces", &watched)
            .finish()
    }
}

impl Default for LocalSpaceCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalSpaceCoordinator {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            tx,
            watchers: Mutex::new(HashMap::new()),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SpaceEvent> {
        self.tx.subscribe()
    }

    pub fn emit_catalog_changed(&self, space_id: impl Into<String>) {
        let _ = self.tx.send(SpaceEvent::CatalogChanged {
            space_id: space_id.into(),
        });
    }

    pub fn emit_file_mutated(&self, space_id: impl Into<String>, path: impl Into<String>) {
        let _ = self.tx.send(SpaceEvent::FileMutated {
            space_id: space_id.into(),
            path: path.into(),
        });
    }

    pub fn emit_entry_moved(&self, space_id: &str, from: &str, to: Option<&str>) {
        let _ = self.tx.send(SpaceEvent::EntryMoved {
            space_id: space_id.to_owned(),
            from: from.to_owned(),
            to: to.map(str::to_owned),
        });
    }

    pub fn emit_sync_status(&self, space_id: impl Into<String>, status: SyncStatus) {
        let _ = self.tx.send(SpaceEvent::SyncStatusChanged {
            space_id: space_id.into(),
            status,
        });
    }

    pub fn emit_relinked(&self, space_id: impl Into<String>) {
        let _ = self.tx.send(SpaceEvent::Relinked {
            space_id: space_id.into(),
        });
    }

    /// Starts or replaces the recursive OS watcher for `space_id` at `root`.
    /// Logs a warning and falls back gracefully if the OS watcher cannot start.
    pub fn watch_root(
        &self,
        space_id: &str,
        root: PathBuf,
        on_invalidate: Arc<dyn Fn() + Send + Sync + 'static>,
    ) {
        let canonical = root.canonicalize().unwrap_or(root);
        {
            let guard = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .get(space_id)
                .is_some_and(|entry| entry.root == canonical)
            {
                return;
            }
        }

        let (event_tx, event_rx) = mpsc::channel::<notify::Result<Event>>();
        let mut watcher = match notify::recommended_watcher(move |res| {
            let _ = event_tx.send(res);
        }) {
            Ok(w) => w,
            Err(err) => {
                log::warn!(
                    "local Space watcher unavailable for {space_id} at {}: {err}",
                    canonical.display()
                );
                return;
            }
        };

        if let Err(err) = watcher.watch(&canonical, RecursiveMode::Recursive) {
            log::warn!(
                "local Space watcher failed to watch {space_id} at {}: {err}",
                canonical.display()
            );
            return;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let tx = self.tx.clone();
        let watch_space = space_id.to_owned();
        let watch_root = canonical.clone();

        if let Err(err) = std::thread::Builder::new()
            .name(format!("space-watch-{space_id}"))
            .spawn(move || {
                debounce_loop(
                    &watch_space,
                    &watch_root,
                    event_rx,
                    thread_stop,
                    on_invalidate,
                    tx,
                    WATCH_DEBOUNCE,
                );
            })
        {
            log::warn!("local Space watcher thread failed for {space_id}: {err}");
            return;
        }

        let mut guard = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            space_id.to_owned(),
            WatcherEntry {
                root: canonical,
                stop,
                _watcher: watcher,
            },
        );
    }

    pub fn stop(&self, space_id: &str) {
        let mut guard = self.watchers.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(space_id);
    }
}

fn debounce_loop(
    space_id: &str,
    root: &Path,
    rx: mpsc::Receiver<notify::Result<Event>>,
    stop: Arc<AtomicBool>,
    on_invalidate: Arc<dyn Fn() + Send + Sync + 'static>,
    tx: broadcast::Sender<SpaceEvent>,
    debounce: Duration,
) {
    let mut pending_paths = HashSet::<String>::new();
    let mut catalog_dirty = false;
    let mut flush_at: Option<Instant> = None;

    let flush = |pending_paths: &mut HashSet<String>, catalog_dirty: &mut bool| {
        if *catalog_dirty || !pending_paths.is_empty() {
            on_invalidate();
            let mut paths: Vec<String> = pending_paths.drain().collect();
            paths.sort();
            for path in paths {
                let _ = tx.send(SpaceEvent::FileMutated {
                    space_id: space_id.to_owned(),
                    path,
                });
            }
            if *catalog_dirty {
                *catalog_dirty = false;
                let _ = tx.send(SpaceEvent::CatalogChanged {
                    space_id: space_id.to_owned(),
                });
            }
        }
    };

    loop {
        if stop.load(Ordering::Acquire) {
            return;
        }
        if let Some(at) = flush_at
            && Instant::now() >= at
        {
            flush(&mut pending_paths, &mut catalog_dirty);
            flush_at = None;
            continue;
        }

        let wait = flush_at.map_or(debounce, |at| at.saturating_duration_since(Instant::now()));
        match rx.recv_timeout(wait) {
            Ok(Ok(event)) => {
                if is_noise_event_kind(&event.kind) {
                    continue;
                }
                let mut matched_any = false;
                for path in &event.paths {
                    if path == root {
                        catalog_dirty = true;
                        matched_any = true;
                        continue;
                    }
                    if let Some(rel) = normalize_rel_path(root, path) {
                        catalog_dirty = true;
                        matched_any = true;
                        if is_file_event_kind(&event.kind) {
                            pending_paths.insert(rel);
                        }
                    }
                }
                if matched_any && flush_at.is_none() {
                    flush_at = Some(Instant::now() + debounce);
                }
            }
            Ok(Err(err)) => {
                log::warn!("local Space watcher error for {space_id}: {err}");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                flush(&mut pending_paths, &mut catalog_dirty);
                flush_at = None;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn is_noise_event_kind(kind: &EventKind) -> bool {
    matches!(kind, EventKind::Access(_))
}

fn is_file_event_kind(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) | EventKind::Any
    )
}

/// Computes a clean relative POSIX path under `root`, filtering out hidden files,
/// `.rushdino*` internal noise, and traversal components.
pub(crate) fn normalize_rel_path(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s.starts_with('.') {
                    return None;
                }
                parts.push(s);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn normalize_rel_path_returns_posix_and_filters_hidden_noise() {
        let root = Path::new("/tmp/space");
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/notes/plan.md")).as_deref(),
            Some("notes/plan.md")
        );
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/Deck.canvas/Home/hero.svg")).as_deref(),
            Some("Deck.canvas/Home/hero.svg")
        );
        assert_eq!(normalize_rel_path(root, Path::new("/tmp/space")), None);
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/.rushdino/state.json")),
            None
        );
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/.rushdino-tmp")),
            None
        );
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/notes/.hidden.md")),
            None
        );
        assert_eq!(
            normalize_rel_path(root, Path::new("/tmp/space/.DS_Store")),
            None
        );
        assert_eq!(normalize_rel_path(root, Path::new("/other/file.md")), None);
    }

    #[test]
    fn debounce_loop_coalesces_bursts_and_skips_noise() {
        let (event_tx, event_rx) = mpsc::channel();
        let (bcast_tx, mut bcast_rx) = broadcast::channel(16);
        let stop = Arc::new(AtomicBool::new(false));
        let invalidations = Arc::new(AtomicUsize::new(0));
        let inv_cb = Arc::clone(&invalidations);
        let root = PathBuf::from("/tmp/space");

        let handle = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                debounce_loop(
                    "personal",
                    &root,
                    event_rx,
                    stop,
                    Arc::new(move || {
                        inv_cb.fetch_add(1, Ordering::SeqCst);
                    }),
                    bcast_tx,
                    Duration::from_millis(60),
                );
            }
        });

        let modify = EventKind::Modify(notify::event::ModifyKind::Data(
            notify::event::DataChange::Content,
        ));
        // Burst of edits to the same file + hidden noise + access event.
        event_tx
            .send(Ok(Event {
                kind: modify,
                paths: vec![PathBuf::from("/tmp/space/a.md")],
                attrs: Default::default(),
            }))
            .unwrap();
        event_tx
            .send(Ok(Event {
                kind: modify,
                paths: vec![PathBuf::from("/tmp/space/a.md")],
                attrs: Default::default(),
            }))
            .unwrap();
        event_tx
            .send(Ok(Event {
                kind: modify,
                paths: vec![PathBuf::from("/tmp/space/.rushdino/tmp")],
                attrs: Default::default(),
            }))
            .unwrap();
        event_tx
            .send(Ok(Event {
                kind: EventKind::Access(notify::event::AccessKind::Read),
                paths: vec![PathBuf::from("/tmp/space/ignored.md")],
                attrs: Default::default(),
            }))
            .unwrap();

        std::thread::sleep(Duration::from_millis(180));
        drop(event_tx);
        handle.join().unwrap();

        assert_eq!(invalidations.load(Ordering::SeqCst), 1);
        let mut events = Vec::new();
        while let Ok(ev) = bcast_rx.try_recv() {
            events.push(ev);
        }
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0],
            SpaceEvent::FileMutated { space_id, path } if space_id == "personal" && path == "a.md"
        ));
        assert!(matches!(
            &events[1],
            SpaceEvent::CatalogChanged { space_id } if space_id == "personal"
        ));
    }

    #[test]
    fn coordinator_broadcasts_direct_events() {
        let coord = LocalSpaceCoordinator::new();
        let mut rx = coord.subscribe();
        coord.emit_catalog_changed("personal");
        coord.emit_file_mutated("personal", "notes/hello.md");
        coord.emit_sync_status("personal", SyncStatus::Synced);
        coord.emit_relinked("personal");

        assert!(matches!(
            rx.try_recv().unwrap(),
            SpaceEvent::CatalogChanged { space_id } if space_id == "personal"
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SpaceEvent::FileMutated { space_id, path }
                if space_id == "personal" && path == "notes/hello.md"
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SpaceEvent::SyncStatusChanged { space_id, status }
                if space_id == "personal" && status == SyncStatus::Synced
        ));
        assert!(matches!(
            rx.try_recv().unwrap(),
            SpaceEvent::Relinked { space_id } if space_id == "personal"
        ));
    }
}
