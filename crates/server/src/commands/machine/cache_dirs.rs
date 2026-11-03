//! The allowlisted cache folders `machine.*` measures and empties. Walks and
//! removals never follow symbolic links.
use std::{path::Path, time::Duration};

#[cfg(unix)]
use std::{io, os::unix::fs::MetadataExt, time::Instant};

use rushdino_common::commands::{CommandError, ErrorCode};
use serde_json::{json, Value};

pub(super) struct Target {
    pub id: &'static str,
    label: &'static str,
    #[cfg(unix)]
    relative: &'static str,
    description: &'static str,
}

#[cfg(unix)]
pub(super) const TARGETS: [Target; 7] = [
    Target {
        id: "user-caches",
        label: "App caches",
        relative: "Library/Caches",
        description: "Caches apps rebuild on demand. Quit running apps first.",
    },
    Target {
        id: "user-logs",
        label: "App logs",
        relative: "Library/Logs",
        description: "Diagnostic logs apps wrote over time.",
    },
    Target {
        id: "xcode-derived-data",
        label: "Xcode DerivedData",
        relative: "Library/Developer/Xcode/DerivedData",
        description: "Xcode build products and indexes; the next build recreates them.",
    },
    Target {
        id: "simulator-caches",
        label: "Simulator caches",
        relative: "Library/Developer/CoreSimulator/Caches",
        description: "iOS Simulator caches; simulators rebuild them.",
    },
    Target {
        id: "npm-cache",
        label: "npm cache",
        relative: ".npm/_cacache",
        description: "Downloaded npm packages; npm fetches them again when needed.",
    },
    Target {
        id: "cargo-registry-cache",
        label: "Cargo crate cache",
        relative: ".cargo/registry/cache",
        description: "Downloaded Rust crate archives; cargo fetches them again when needed.",
    },
    Target {
        id: "trash",
        label: "Trash",
        relative: ".Trash",
        description: "Items already in the Trash. Emptying it is permanent.",
    },
];

// Cleanup targets are not yet allowlisted on Windows.
#[cfg(windows)]
pub(super) const TARGETS: [Target; 1] = [Target {
    id: "npm-cache",
    label: "Cache cleanup unavailable",
    description: "Cache cleanup targets have not been configured for Windows.",
}];

#[cfg(unix)]
const LARGEST: usize = 5;
#[cfg(unix)]
const MAX_ERRORS: usize = 5;
pub(super) const STATUS_WALK: Duration = Duration::from_secs(10);
#[cfg(unix)]
const CLEANUP_WALK: Duration = Duration::from_secs(120);

pub(super) fn find(id: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|target| target.id == id)
}

#[cfg(unix)]
struct Measured {
    state: &'static str,
    reason: Option<String>,
    size: u64,
    entries: u64,
    largest: Vec<(String, u64)>,
}

#[cfg(unix)]
impl Measured {
    fn empty(state: &'static str, reason: Option<String>) -> Self {
        Self {
            state,
            reason,
            size: 0,
            entries: 0,
            largest: Vec::new(),
        }
    }
}

/// Size and largest entries of `target` under `home`, bounded by `budget`.
#[cfg(unix)]
pub(super) fn status(home: &Path, target: &Target, budget: Duration) -> Value {
    let root = home.join(target.relative);
    let measured = measure(&root, Instant::now() + budget);
    json!({
        "id": target.id,
        "label": target.label,
        "path": root.display().to_string(),
        "description": target.description,
        "state": measured.state,
        "reason": measured.reason,
        "sizeBytes": measured.size,
        "entries": measured.entries,
        "largest": measured.largest.iter().map(|(name, size)| json!({"name": name, "sizeBytes": size})).collect::<Vec<_>>(),
    })
}

#[cfg(unix)]
fn measure(root: &Path, deadline: Instant) -> Measured {
    if let Err(refused) = check_root(root) {
        return refused;
    }
    let children = match std::fs::read_dir(root) {
        Ok(children) => children,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Measured::empty("missing", None);
        }
        Err(error) => return Measured::empty("unreadable", Some(describe(&error))),
    };
    let mut timed_out = false;
    let mut sizes = Vec::new();
    for child in children.flatten() {
        let name = child.file_name().to_string_lossy().into_owned();
        sizes.push((name, tree_size(&child.path(), deadline, &mut timed_out)));
    }
    sizes.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Measured {
        state: if timed_out { "partial" } else { "ok" },
        reason: timed_out.then(|| "the walk hit its time bound; the size is a lower bound".into()),
        size: sizes.iter().map(|(_, size)| size).sum(),
        entries: sizes.len() as u64,
        largest: sizes.into_iter().take(LARGEST).collect(),
    }
}

#[cfg(unix)]
fn check_root(root: &Path) -> Result<(), Measured> {
    match std::fs::symlink_metadata(root) {
        Ok(meta) if meta.file_type().is_symlink() => Err(Measured::empty(
            "unreadable",
            Some("the folder is a symbolic link; it is neither measured nor cleaned".into()),
        )),
        Ok(meta) if !meta.is_dir() => Err(Measured::empty(
            "unreadable",
            Some("the path is not a folder".into()),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(Measured::empty("missing", None))
        }
        Err(error) => Err(Measured::empty("unreadable", Some(describe(&error)))),
    }
}

/// Allocated bytes of `path` and everything below it, links counted as links.
#[cfg(unix)]
fn tree_size(path: &Path, deadline: Instant, timed_out: &mut bool) -> u64 {
    let mut total = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        if Instant::now() >= deadline {
            *timed_out = true;
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        total += meta.blocks() * 512;
        if meta.is_dir() {
            if let Ok(children) = std::fs::read_dir(&path) {
                pending.extend(children.flatten().map(|child| child.path()));
            }
        }
    }
    total
}

#[cfg(unix)]
fn describe(error: &io::Error) -> String {
    if error.kind() == io::ErrorKind::PermissionDenied {
        "access denied; grant RushDino Full Disk Access in System Settings > Privacy & Security"
            .into()
    } else {
        error.to_string()
    }
}

/// Deletes every entry inside `target`'s folder; the folder itself stays.
#[cfg(unix)]
pub(super) fn empty(home: &Path, target: &Target) -> Result<Value, CommandError> {
    let root = home.join(target.relative);
    let before = measure(&root, Instant::now() + CLEANUP_WALK);
    match before.state {
        "missing" => return Ok(emptied(target, &root, 0, 0, Vec::new())),
        "unreadable" => {
            return Err(CommandError::new(
                ErrorCode::PathDenied,
                format!(
                    "{} cannot be cleaned: {}",
                    target.id,
                    before.reason.unwrap_or_default()
                ),
            ));
        }
        _ => {}
    }
    let children = std::fs::read_dir(&root)
        .map_err(|error| CommandError::new(ErrorCode::PathDenied, describe(&error)))?;
    let mut removed = 0;
    let mut errors = Vec::new();
    for child in children.flatten() {
        let path = child.path();
        let result = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => removed += 1,
            Err(error) => errors.push((child.file_name().to_string_lossy().into_owned(), error)),
        }
    }
    let after = measure(&root, Instant::now() + CLEANUP_WALK);
    Ok(emptied(
        target,
        &root,
        before.size.saturating_sub(after.size),
        removed,
        errors,
    ))
}

#[cfg(unix)]
fn emptied(
    target: &Target,
    root: &Path,
    freed: u64,
    removed: u64,
    errors: Vec<(String, io::Error)>,
) -> Value {
    json!({
        "targetId": target.id,
        "path": root.display().to_string(),
        "freedBytes": freed,
        "removedEntries": removed,
        "failedEntries": errors.len(),
        "errors": errors
            .iter()
            .take(MAX_ERRORS)
            .map(|(name, error)| json!({"name": name, "message": describe(error)}))
            .collect::<Vec<_>>(),
    })
}

#[cfg(windows)]
pub(super) fn status(_home: &Path, target: &Target, _budget: Duration) -> Value {
    json!({"id": target.id, "label": target.label, "path": "",
        "description": target.description, "state": "unreadable",
        "reason": "cache cleanup is not supported on Windows", "sizeBytes": 0,
        "entries": 0, "largest": []})
}

#[cfg(windows)]
pub(super) fn empty(_home: &Path, _target: &Target) -> Result<Value, CommandError> {
    Err(CommandError::new(
        ErrorCode::ExecutionFailed,
        "cache cleanup is not supported on Windows",
    ))
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn cleanup_reports_unavailable_without_touching_files() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("keep.txt");
        std::fs::write(&file, b"keep").unwrap();
        let target = &TARGETS[0];
        let status = status(home.path(), target, Duration::from_secs(1));
        assert_eq!(status["state"], "unreadable");
        assert_eq!(
            status["reason"],
            "cache cleanup is not supported on Windows"
        );
        assert!(empty(home.path(), target).is_err());
        assert_eq!(std::fs::read(file).unwrap(), b"keep");
    }
}
