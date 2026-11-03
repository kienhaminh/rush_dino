//! Whole-disk usage for `machine.scan` and `machine.usage`: one bounded
//! parallel walk of the scan root that stays on its volume and never follows
//! links. The finished tree is kept in memory; listings resolve paths against
//! it and never touch the filesystem.
use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, PoisonError,
    },
};

#[cfg(unix)]
use std::{os::unix::fs::MetadataExt, sync::atomic::AtomicUsize};

use rushdino_common::commands::{CommandError, ErrorCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Entries smaller than this are grouped instead of listed.
#[cfg(unix)]
const MIN_LISTED: u64 = 1 << 20;
#[cfg(unix)]
const MAX_LISTED: usize = 50;
/// Folders at this depth or shallower are split into parallel jobs.
#[cfg(unix)]
const SPLIT_DEPTH: usize = 3;

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
enum Kind {
    Dir,
    File,
    Group,
}

#[derive(Serialize, Deserialize)]
struct Node {
    name: String,
    kind: Kind,
    size: u64,
    items: u64,
    children: Vec<Node>,
}

impl Node {
    #[cfg(unix)]
    fn leaf(name: String, kind: Kind, size: u64) -> Self {
        Self {
            name,
            kind,
            size,
            items: 1,
            children: Vec::new(),
        }
    }

    /// Adds up `children`, keeps the largest and groups the rest.
    #[cfg(unix)]
    fn dir(name: String, own: u64, mut children: Vec<Node>) -> Self {
        let size = own + children.iter().map(|c| c.size).sum::<u64>();
        let items = 1 + children.iter().map(|c| c.items).sum::<u64>();
        children.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        let keep = children
            .iter()
            .take(MAX_LISTED)
            .take_while(|c| c.size >= MIN_LISTED)
            .count();
        let rest = children.split_off(keep);
        if !rest.is_empty() {
            children.push(Node {
                name: String::new(),
                kind: Kind::Group,
                size: rest.iter().map(|c| c.size).sum(),
                items: rest.len() as u64,
                children: Vec::new(),
            });
        }
        Self {
            name,
            kind: Kind::Dir,
            size,
            items,
            children,
        }
    }

    fn listing(&self) -> Vec<Value> {
        self.children
            .iter()
            .map(|child| {
                json!({
                    "name": child.name,
                    "kind": match child.kind {
                        Kind::Dir => "dir",
                        Kind::File => "file",
                        Kind::Group => "group",
                    },
                    "sizeBytes": child.size,
                    "items": child.items,
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct Progress {
    entries: AtomicU64,
    bytes: AtomicU64,
    unreadable: AtomicU64,
}

#[derive(Serialize, Deserialize)]
struct Finished {
    #[serde(default)]
    root: Option<PathBuf>,
    started_at: String,
    finished_at: String,
    entries: u64,
    unreadable: u64,
    tree: Node,
}

#[derive(Default)]
struct State {
    running: Option<(String, Arc<Progress>)>,
    last: Option<Arc<Finished>>,
    failure: Option<String>,
}

pub(crate) struct DiskScanner {
    root: PathBuf,
    snapshot_path: Option<PathBuf>,
    workers: usize,
    state: Mutex<State>,
}

impl DiskScanner {
    pub(crate) fn new(root: PathBuf, snapshot_path: Option<PathBuf>) -> Arc<Self> {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        #[cfg(unix)]
        let initial_last = snapshot_path
            .as_deref()
            .and_then(|path| Self::load_snapshot(&root, path));
        #[cfg(windows)]
        let initial_last: Option<Finished> = None;
        Arc::new(Self {
            root,
            snapshot_path,
            workers: (cores / 2).clamp(1, 4),
            state: Mutex::new(State {
                running: None,
                last: initial_last.map(Arc::new),
                failure: cfg!(windows).then(|| "disk scanning is not supported on Windows".into()),
            }),
        })
    }

    #[cfg(unix)]
    fn load_snapshot(root: &Path, path: &Path) -> Option<Finished> {
        let content = fs::read_to_string(path).ok()?;
        let finished: Finished = serde_json::from_str(&content)
            .map_err(|e| {
                tracing::warn!(error = %e, path = %path.display(), "failed to parse disk scan snapshot");
            })
            .ok()?;
        if let Some(ref snapshot_root) = finished.root {
            if snapshot_root != root {
                tracing::info!(
                    snapshot_root = %snapshot_root.display(),
                    current_root = %root.display(),
                    "ignoring disk scan snapshot from a different scan root"
                );
                return None;
            }
        }
        tracing::info!(
            entries = finished.entries,
            finished_at = %finished.finished_at,
            path = %path.display(),
            "loaded disk scan snapshot from disk"
        );
        Some(finished)
    }

    fn save_snapshot(path: &Path, finished: &Finished) {
        if let Some(parent) = path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                tracing::warn!(error = %e, path = %parent.display(), "failed to create snapshot directory");
                return;
            }
        }
        let serialized = match serde_json::to_string(finished) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(error = %e, "failed to serialize disk scan snapshot");
                return;
            }
        };
        let tmp_path = path.with_extension("tmp");
        if let Err(e) = fs::write(&tmp_path, serialized) {
            tracing::warn!(error = %e, path = %tmp_path.display(), "failed to write disk scan snapshot tmp file");
            return;
        }
        if let Err(e) = fs::rename(&tmp_path, path) {
            tracing::warn!(error = %e, from = %tmp_path.display(), to = %path.display(), "failed to rename disk scan snapshot");
        } else {
            tracing::info!(path = %path.display(), entries = finished.entries, "saved disk scan snapshot to disk");
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a walk unless one is running; either way returns its status.
    pub(super) fn start(self: &Arc<Self>) -> Value {
        let mut state = self.state();
        if state.running.is_none() {
            let progress = Arc::new(Progress::default());
            let started_at = chrono::Utc::now().to_rfc3339();
            state.running = Some((started_at.clone(), progress.clone()));
            state.failure = None;
            let scanner = self.clone();
            let spawned = std::thread::Builder::new()
                .name("machine-disk-scan".into())
                .spawn(move || scanner.run(started_at, progress));
            if let Err(error) = spawned {
                state.running = None;
                state.failure = Some(error.to_string());
            }
        }
        self.status(&state)
    }

    fn run(&self, started_at: String, progress: Arc<Progress>) {
        let result = scan(&self.root, self.workers, &progress);
        let mut state = self.state();
        state.running = None;
        match result {
            Ok(tree) => {
                let finished = Arc::new(Finished {
                    root: Some(self.root.clone()),
                    started_at,
                    finished_at: chrono::Utc::now().to_rfc3339(),
                    entries: progress.entries.load(Ordering::Relaxed),
                    unreadable: progress.unreadable.load(Ordering::Relaxed),
                    tree,
                });
                state.last = Some(finished.clone());
                if let Some(path) = &self.snapshot_path {
                    Self::save_snapshot(path, &finished);
                }
            }
            Err(error) => {
                tracing::warn!(%error, "machine disk scan failed");
                state.failure = Some(error);
            }
        }
    }

    fn status(&self, state: &State) -> Value {
        let (state_label, started_at, entries, bytes, unreadable) =
            match (&state.running, &state.last) {
                (Some((started, progress)), _) => (
                    "scanning",
                    Some(started.clone()),
                    progress.entries.load(Ordering::Relaxed),
                    progress.bytes.load(Ordering::Relaxed),
                    progress.unreadable.load(Ordering::Relaxed),
                ),
                (None, Some(last)) => (
                    "done",
                    Some(last.started_at.clone()),
                    last.entries,
                    last.tree.size,
                    last.unreadable,
                ),
                (None, None) if state.failure.is_some() => ("failed", None, 0, 0, 0),
                (None, None) => ("idle", None, 0, 0, 0),
            };
        json!({
            "state": state_label,
            "root": self.root.display().to_string(),
            "startedAt": started_at,
            "finishedAt": state.last.as_ref().map(|last| last.finished_at.clone()),
            "entries": entries,
            "bytes": bytes,
            "unreadable": unreadable,
            "error": state.failure,
        })
    }

    /// The last finished scan's listing of `path` (the root by default).
    pub(super) fn usage(&self, path: Option<&str>) -> Result<Value, CommandError> {
        let (status, last) = {
            let state = self.state();
            (self.status(&state), state.last.clone())
        };
        let names = self.relative(path)?;
        let Some(last) = last else {
            return Ok(json!({
                "scan": status,
                "path": self.root.join(names.join("/")).display().to_string(),
                "sizeBytes": 0,
                "items": 0,
                "children": [],
                "unaccountedBytes": null,
            }));
        };
        let mut node = &last.tree;
        for name in &names {
            node = node
                .children
                .iter()
                .find(|child| child.kind == Kind::Dir && &child.name == name)
                .ok_or_else(|| {
                    CommandError::new(
                        ErrorCode::NotFound,
                        format!("{name:?} is not a folder in the last scan"),
                    )
                })?;
        }
        let unaccounted = names.is_empty().then(|| {
            super::host::disk_bytes(&self.root)
                .map(|(total, available)| total.saturating_sub(available).saturating_sub(node.size))
        });
        let mut path_buf = self.root.clone();
        path_buf.extend(&names);
        Ok(json!({
            "scan": status,
            "path": path_buf.display().to_string(),
            "sizeBytes": node.size,
            "items": node.items,
            "children": node.listing(),
            "unaccountedBytes": unaccounted.flatten(),
        }))
    }

    fn relative(&self, path: Option<&str>) -> Result<Vec<String>, CommandError> {
        let Some(path) = path else {
            return Ok(Vec::new());
        };
        let outside = || {
            CommandError::invalid(format!(
                "path must be {} or a folder inside it",
                self.root.display()
            ))
        };
        let rest = Path::new(path)
            .strip_prefix(&self.root)
            .map_err(|_| outside())?;
        rest.components()
            .map(|component| match component {
                Component::Normal(name) => Ok(name.to_string_lossy().into_owned()),
                _ => Err(outside()),
            })
            .collect::<Result<Vec<_>, _>>()
            .and_then(|names| {
                if path
                    .split('/')
                    .skip(1)
                    .any(|part| part == "." || part == "..")
                {
                    Err(outside())
                } else {
                    Ok(names)
                }
            })
    }
}

/// A folder above the split depth, or a job index for a deeper one.
#[cfg(unix)]
enum Draft {
    Leaf(Node),
    Job(usize),
    Dir {
        name: String,
        own: u64,
        children: Vec<Draft>,
    },
}

#[cfg(unix)]
fn scan(root: &Path, workers: usize, progress: &Progress) -> Result<Node, String> {
    let meta = fs::symlink_metadata(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !meta.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    let device = meta.dev();
    let mut jobs = Vec::new();
    let draft = plan(root, String::new(), &meta, device, 0, progress, &mut jobs);
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<Node>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some((path, name, own)) = jobs.get(index) else {
                    break;
                };
                let node = walk(path, name.clone(), *own, device, progress);
                *results[index]
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(node);
            });
        }
    });
    let mut results: Vec<Option<Node>> = results
        .into_iter()
        .map(|slot| slot.into_inner().unwrap_or_else(PoisonError::into_inner))
        .collect();
    Ok(finish(draft, &mut results))
}

#[cfg(unix)]
fn plan(
    path: &Path,
    name: String,
    meta: &fs::Metadata,
    device: u64,
    depth: usize,
    progress: &Progress,
    jobs: &mut Vec<(PathBuf, String, u64)>,
) -> Draft {
    let own = counted(meta, progress);
    if meta.dev() != device {
        return Draft::Leaf(Node::leaf(name, Kind::Dir, own));
    }
    if depth >= SPLIT_DEPTH {
        jobs.push((path.to_path_buf(), name, own));
        return Draft::Job(jobs.len() - 1);
    }
    let Ok(entries) = fs::read_dir(path) else {
        progress.unreadable.fetch_add(1, Ordering::Relaxed);
        return Draft::Leaf(Node::leaf(name, Kind::Dir, own));
    };
    let children = entries
        .flatten()
        .filter_map(|entry| {
            let child_name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata().ok()?;
            Some(if meta.is_dir() {
                plan(
                    &entry.path(),
                    child_name,
                    &meta,
                    device,
                    depth + 1,
                    progress,
                    jobs,
                )
            } else {
                let size = counted(&meta, progress);
                Draft::Leaf(Node::leaf(child_name, Kind::File, size))
            })
        })
        .collect();
    Draft::Dir {
        name,
        own,
        children,
    }
}

#[cfg(unix)]
fn finish(draft: Draft, results: &mut [Option<Node>]) -> Node {
    match draft {
        Draft::Leaf(node) => node,
        Draft::Job(index) => results[index]
            .take()
            .unwrap_or_else(|| Node::leaf(String::new(), Kind::Dir, 0)),
        Draft::Dir {
            name,
            own,
            children,
        } => Node::dir(
            name,
            own,
            children.into_iter().map(|c| finish(c, results)).collect(),
        ),
    }
}

#[cfg(unix)]
fn walk(path: &Path, name: String, own: u64, device: u64, progress: &Progress) -> Node {
    let Ok(entries) = fs::read_dir(path) else {
        progress.unreadable.fetch_add(1, Ordering::Relaxed);
        return Node::leaf(name, Kind::Dir, own);
    };
    let children = entries
        .flatten()
        .filter_map(|entry| {
            let child_name = entry.file_name().to_string_lossy().into_owned();
            let meta = entry.metadata().ok()?;
            let size = counted(&meta, progress);
            Some(if meta.is_dir() && meta.dev() == device {
                walk(&entry.path(), child_name, size, device, progress)
            } else {
                let kind = if meta.is_dir() { Kind::Dir } else { Kind::File };
                Node::leaf(child_name, kind, size)
            })
        })
        .collect();
    Node::dir(name, own, children)
}

#[cfg(unix)]
fn counted(meta: &fs::Metadata, progress: &Progress) -> u64 {
    let size = meta.blocks() * 512;
    progress.entries.fetch_add(1, Ordering::Relaxed);
    progress.bytes.fetch_add(size, Ordering::Relaxed);
    size
}

#[cfg(windows)]
fn scan(_root: &Path, _workers: usize, _progress: &Progress) -> Result<Node, String> {
    Err("disk scanning is not supported on Windows".into())
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn unsupported_scan_reports_failure() {
        let root = tempfile::tempdir().unwrap();
        let scanner = DiskScanner::new(root.path().to_path_buf(), None);
        scanner.run("2026-01-01T00:00:00Z".into(), Arc::new(Progress::default()));
        let status = scanner.status(&scanner.state());
        assert_eq!(status["state"], "failed");
        assert_eq!(status["error"], "disk scanning is not supported on Windows");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn test_snapshot_save_and_load() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("scan_root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("file1.bin"), vec![0u8; 2 << 20]).unwrap();
        fs::write(root.join("file2.bin"), vec![0u8; 1 << 20]).unwrap();

        let snapshot_file = temp.path().join("snapshot.json");
        let scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));

        // Initially no snapshot exists
        let initial_status = scanner.status(&scanner.state());
        assert_eq!(initial_status["state"], "idle");

        // Run scan synchronously by calling run directly
        let progress = Arc::new(Progress::default());
        scanner.run("2026-10-06T12:00:00Z".into(), progress);

        // Snapshot file should now exist on disk
        assert!(snapshot_file.exists());

        // A new scanner instance pointing to the same snapshot file loads the snapshot
        let loaded_scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));
        let loaded_status = loaded_scanner.status(&loaded_scanner.state());
        assert_eq!(loaded_status["state"], "done");
        assert_eq!(loaded_status["entries"], 3); // root dir + 2 files

        // Usage works on the loaded scanner without running a scan
        let usage = loaded_scanner.usage(None).unwrap();
        assert_eq!(usage["scan"]["state"], "done");
        let children = usage["children"].as_array().unwrap();
        assert_eq!(children.len(), 2);
    }

    #[test]
    fn test_snapshot_different_root_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let root1 = temp.path().join("root1");
        let root2 = temp.path().join("root2");
        fs::create_dir_all(&root1).unwrap();
        fs::create_dir_all(&root2).unwrap();
        fs::write(root1.join("a.bin"), vec![0u8; 1 << 20]).unwrap();

        let snapshot_file = temp.path().join("snapshot.json");
        let scanner1 = DiskScanner::new(root1.clone(), Some(snapshot_file.clone()));
        scanner1.run("2026-10-06T12:00:00Z".into(), Arc::new(Progress::default()));

        // Scanner 2 has a different root, so it ignores root1's snapshot
        let scanner2 = DiskScanner::new(root2, Some(snapshot_file));
        let status2 = scanner2.status(&scanner2.state());
        assert_eq!(status2["state"], "idle");
    }

    #[test]
    fn test_rescan_updates_snapshot() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("initial.bin"), vec![0u8; 1 << 20]).unwrap();

        let snapshot_file = temp.path().join("snapshot.json");
        let scanner = DiskScanner::new(root.clone(), Some(snapshot_file.clone()));
        scanner.run("2026-10-06T12:00:00Z".into(), Arc::new(Progress::default()));

        // Add a new file and rescan
        fs::write(root.join("added.bin"), vec![0u8; 2 << 20]).unwrap();
        scanner.run("2026-10-06T12:05:00Z".into(), Arc::new(Progress::default()));

        // New scanner loads the updated snapshot with the added file
        let reloaded = DiskScanner::new(root, Some(snapshot_file));
        let usage = reloaded.usage(None).unwrap();
        let names: Vec<&str> = usage["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"added.bin"));
        assert!(names.contains(&"initial.bin"));
    }
}
