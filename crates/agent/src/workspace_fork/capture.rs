use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::Digest;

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
    /// `None` when either side is binary or the base is no longer readable.
    #[serde(default)]
    pub lines: Option<LineCounts>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineCounts {
    pub added: u64,
    pub removed: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    pub changes: Vec<Change>,
    /// Excluded paths the copy added, changed or deleted; never applied.
    pub excluded_changed: Vec<String>,
}

/// Compares `copy` with its `base` and stores each result's bytes in `blobs`.
/// Line counts read base bytes from `source` while they still match the base.
/// Paths excluded at the base stay excluded even if the copy un-ignores them.
pub fn capture(copy: &Path, source: Option<&Path>, base: &Snapshot, blobs: &Path) -> Result<Diff> {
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
        let (binary, new_text) = match &after {
            Some(result) => {
                let (binary, text) = store_blob(&copy.join(path), result, blobs)?;
                (binary, text.filter(|_| result.kind != EntryKind::Symlink))
            }
            None => (false, Some(String::new())),
        };
        let old_text = match (before, source) {
            (None, _) => Some(String::new()),
            (Some(base), Some(source)) => base_text(&source.join(path), base),
            (Some(_), None) => None,
        };
        let lines = old_text
            .zip(new_text)
            .map(|(old, new)| line_counts(&old, &new));
        diff.changes.push(Change {
            path: (*path).clone(),
            kind,
            base: before.cloned(),
            result: after,
            binary,
            lines,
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

/// Stores the bytes (or symlink target) at `path`; returns whether it is
/// binary, and its text when it is not.
fn store_blob(path: &Path, result: &Entry, blobs: &Path) -> Result<(bool, Option<String>)> {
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
    let text = text_of(bytes);
    Ok((text.is_none(), text))
}

fn text_of(bytes: Vec<u8>) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The text at `path` if it is still the file `base` recorded.
fn base_text(path: &Path, base: &Entry) -> Option<String> {
    if base.kind == EntryKind::Symlink {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if format!("{:x}", sha2::Sha256::digest(&bytes)) != base.digest {
        return None;
    }
    text_of(bytes)
}

fn line_counts(old: &str, new: &str) -> LineCounts {
    let mut counts = LineCounts::default();
    for change in similar::TextDiff::from_lines(old, new).iter_all_changes() {
        match change.tag() {
            similar::ChangeTag::Insert => counts.added += 1,
            similar::ChangeTag::Delete => counts.removed += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    counts
}
