use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde::Serialize;

use rushdino_common::{AppError, Result};

use super::{scan::entry, Change, Diff, Entry, EntryKind};

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub applied: Vec<String>,
    /// Already equal to the result.
    pub unchanged: Vec<String>,
    /// Changed in `target` since the base; left untouched.
    pub conflicts: Vec<String>,
}

/// Three-way applies `diff` to `target`: a path is written only while it
/// still matches the base, so applying twice changes nothing. Blocking.
pub fn apply(target: &Path, diff: &Diff, blobs: &Path) -> Result<ApplyReport> {
    three_way(target, diff, Some(blobs))
}

/// What `apply` would do to `target` now, without writing. Blocking.
pub fn preview(target: &Path, diff: &Diff) -> Result<ApplyReport> {
    three_way(target, diff, None)
}

fn three_way(target: &Path, diff: &Diff, blobs: Option<&Path>) -> Result<ApplyReport> {
    let target = target.canonicalize()?;
    let mut report = ApplyReport::default();
    for change in &diff.changes {
        let Some(path) = inside(&target, &change.path) else {
            report.conflicts.push(change.path.clone());
            continue;
        };
        let Ok(current) = entry(&path) else {
            report.conflicts.push(change.path.clone());
            continue;
        };
        let unchanged = |e: &Option<Entry>| same(current.as_ref(), e.as_ref());
        if unchanged(&change.result) {
            report.unchanged.push(change.path.clone());
        } else if unchanged(&change.base) {
            if let Some(blobs) = blobs {
                write(&path, change, blobs)?;
            }
            report.applied.push(change.path.clone());
        } else {
            report.conflicts.push(change.path.clone());
        }
    }
    Ok(report)
}

fn same(a: Option<&Entry>, b: Option<&Entry>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.kind == b.kind && a.digest == b.digest,
        (None, None) => true,
        _ => false,
    }
}

/// `root/relative`, unless `relative` escapes `root` or passes through a symlink.
fn inside(root: &Path, relative: &str) -> Option<PathBuf> {
    let relative = Path::new(relative);
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let mut path = root.to_path_buf();
    for ancestor in relative.parent()?.components() {
        path.push(ancestor);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => return None,
            _ => {}
        }
    }
    Some(root.join(relative))
}

fn write(path: &Path, change: &Change, blobs: &Path) -> Result<()> {
    let Some(result) = &change.result else {
        fs::remove_file(path)?;
        return Ok(());
    };
    let bytes = fs::read(blobs.join(&result.digest))?;
    let parent = path
        .parent()
        .ok_or_else(|| AppError::Agent(format!("no parent for {}", path.display())))?;
    fs::create_dir_all(parent)?;
    let staged = parent.join(format!(".rushdino-apply-{}", uuid::Uuid::new_v4().simple()));
    match result.kind {
        EntryKind::Symlink => rushdino_common::platform_fs::symlink(
            rushdino_common::platform_fs::path_from_bytes(&bytes)?,
            &staged,
        )?,
        EntryKind::File | EntryKind::Executable => {
            fs::write(&staged, bytes)?;
            let current = fs::symlink_metadata(path)
                .ok()
                .filter(|meta| meta.is_file())
                .map_or(0o644, |meta| {
                    rushdino_common::platform_fs::mode(&meta) & 0o777
                });
            let mode = if result.kind == EntryKind::Executable {
                current | 0o111
            } else {
                current & !0o111
            };
            rushdino_common::platform_fs::set_mode(&staged, mode)?;
        }
    }
    fs::rename(&staged, path).inspect_err(|_| {
        let _ = fs::remove_file(&staged);
    })?;
    Ok(())
}
