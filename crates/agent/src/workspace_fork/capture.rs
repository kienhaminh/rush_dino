use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

use serde::{Deserialize, Serialize};

use rushdino_common::Result;

use super::{
    scan::{entry, stamp},
    snapshot, Entry, EntryKind, Snapshot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub path: String,
    pub kind: ChangeKind,
    pub base: Option<Entry>,
    /// Its bytes are stored in the blob directory under `result.digest`.
    pub result: Option<Entry>,
    pub binary: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub changes: Vec<Change>,
    /// Excluded paths the copy added, changed or deleted; never applied.
    pub excluded_changed: Vec<String>,
}

/// Compares `copy` with its `base` and stores each result's bytes in `blobs`.
/// Paths excluded at the base stay excluded even if the copy un-ignores them.
pub fn capture(copy: &Path, base: &Snapshot, blobs: &Path) -> Result<Diff> {
    let now = snapshot(copy)?;
    let manifested: BTreeSet<&String> = base
        .manifest
        .keys()
        .chain(
            now.manifest
                .keys()
                .filter(|path| !base.excluded.contains_key(*path)),
        )
        .collect();
    fs::create_dir_all(blobs)?;
    let mut diff = Diff::default();
    for path in &manifested {
        let before = base.manifest.get(*path);
        let after = match now.manifest.get(*path) {
            Some(entry) => Some(entry.clone()),
            None => entry(&copy.join(path))?,
        };
        let kind = match (before, &after) {
            (None, Some(_)) => ChangeKind::Added,
            (Some(_), None) => ChangeKind::Deleted,
            (Some(b), Some(a)) if b != a => ChangeKind::Modified,
            _ => continue,
        };
        let binary = match &after {
            Some(result) => store_blob(&copy.join(path), result, blobs)?,
            None => false,
        };
        diff.changes.push(Change {
            path: (*path).clone(),
            kind,
            base: before.cloned(),
            result: after,
            binary,
        });
    }
    let excluded: BTreeMap<&String, _> = base
        .excluded
        .iter()
        .chain(now.excluded.iter())
        .filter(|(path, _)| !manifested.contains(path))
        .collect();
    for path in excluded.keys() {
        if base.excluded.get(*path) != stamp(&copy.join(path))?.as_ref() {
            diff.excluded_changed.push((*path).clone());
        }
    }
    Ok(diff)
}

/// Stores the bytes (or symlink target) at `path`; returns whether it is binary.
fn store_blob(path: &Path, result: &Entry, blobs: &Path) -> Result<bool> {
    let bytes = match result.kind {
        EntryKind::Symlink => fs::read_link(path)?.into_os_string().into_encoded_bytes(),
        EntryKind::File | EntryKind::Executable => {
            let mut bytes = Vec::new();
            fs::File::open(path)?.read_to_end(&mut bytes)?;
            bytes
        }
    };
    let blob = blobs.join(&result.digest);
    if !blob.exists() {
        fs::write(&blob, &bytes)?;
    }
    Ok(bytes.contains(&0) || std::str::from_utf8(&bytes).is_err())
}
