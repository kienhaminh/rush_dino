//! A workspace's current files compared with a base: the HEAD commit of a
//! project folder's own repository, or an immutable isolation snapshot.
//! Current files are read descriptor-relative and never through links.
use std::collections::{BTreeMap, BTreeSet};

use rushdino_common::commands::{CommandError, ErrorCode};
use rushdino_security::workspace_fs::{
    digest, is_protected_path, EntryKind, FsError, WorkspaceRoot, MAX_FILE_BYTES,
};
use serde_json::{json, Value};

use crate::commands::workspace::git::{blob_oid, Repo};

pub(crate) const MAX_ENTRIES: usize = 20_000;
const MAX_TOTAL_BYTES: u64 = 1 << 30;
const BINARY_SNIFF: usize = 8000;

#[derive(Clone)]
pub(crate) struct FileState {
    pub mode: u32,
    pub digest: String,
    pub oid: String,
    pub size: u64,
    pub binary: bool,
}

#[derive(Clone)]
pub(crate) enum Now {
    File(FileState),
    Unsupported(&'static str),
}

#[derive(Clone)]
pub(crate) struct Base {
    pub mode: u32,
    pub digest: Option<String>,
    pub oid: Option<String>,
    pub size: u64,
}

pub(crate) struct Change {
    pub path: String,
    pub kind: &'static str,
    pub base: Option<Base>,
    pub now: Option<Now>,
    pub reason: Option<&'static str>,
}

impl Change {
    pub fn supported(&self) -> bool {
        self.reason.is_none()
    }

    pub fn under(&self, selected: &[String]) -> bool {
        selected
            .iter()
            .any(|s| self.path == *s || self.path.starts_with(&format!("{s}/")))
    }
}

pub(crate) struct Scan {
    pub head: Option<String>,
    pub branch: Option<String>,
    pub base: BTreeMap<String, Base>,
    pub now: BTreeMap<String, Now>,
    pub excluded: Vec<(String, &'static str)>,
}

pub(crate) fn git_mode(mode: u32) -> &'static str {
    if mode & 0o111 != 0 {
        "100755"
    } else {
        "100644"
    }
}

pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0) || std::str::from_utf8(bytes).is_err()
}

pub(crate) fn limit(message: &str) -> CommandError {
    CommandError::new(ErrorCode::LimitExceeded, message.to_owned()).with_details(json!({
        "maxEntries": MAX_ENTRIES,
        "maxTotalBytes": MAX_TOTAL_BYTES,
        "maxFileBytes": MAX_FILE_BYTES,
    }))
}

fn io_failed(error: FsError) -> CommandError {
    crate::commands::files::fs_error(error)
}

/// Tracks bytes read so a scan stays bounded.
#[derive(Default)]
pub(crate) struct Budget {
    read: u64,
}

impl Budget {
    fn take(&mut self, bytes: u64) -> Result<(), CommandError> {
        self.read += bytes;
        if self.read > MAX_TOTAL_BYTES {
            return Err(limit("the workspace holds more bytes than one scan reads"));
        }
        Ok(())
    }
}

/// The file at `path` now, `None` when absent. Links, special files,
/// protected and oversize paths are unsupported and never read.
pub(crate) fn current(
    root: &WorkspaceRoot,
    path: &str,
    oid_len: usize,
    budget: &mut Budget,
) -> Result<Option<Now>, CommandError> {
    if is_protected_path(path) {
        return Ok(Some(Now::Unsupported("protected_path")));
    }
    let rel = match root.relative(path) {
        Ok(rel) => rel,
        Err(FsError::Denied(_)) => return Ok(Some(Now::Unsupported("protected_path"))),
        Err(error) => return Err(io_failed(error)),
    };
    let inspected = match root.inspect(&rel) {
        Ok(inspected) => inspected,
        Err(FsError::Denied(_)) => return Ok(Some(Now::Unsupported("symlink"))),
        Err(error) => return Err(io_failed(error)),
    };
    let Some(inspected) = inspected else {
        return Ok(None);
    };
    match inspected.kind {
        EntryKind::File if inspected.size > MAX_FILE_BYTES => {
            return Ok(Some(Now::Unsupported("too_large")));
        }
        EntryKind::File => {}
        EntryKind::Symlink => return Ok(Some(Now::Unsupported("symlink"))),
        EntryKind::Directory => return Ok(Some(Now::Unsupported("directory"))),
        EntryKind::Other => return Ok(Some(Now::Unsupported("special_file"))),
    }
    budget.take(inspected.size)?;
    let read = match root.read(&rel) {
        Ok(read) => read,
        Err(FsError::NotFound(_)) => return Ok(None),
        Err(FsError::TooLarge { .. }) => return Ok(Some(Now::Unsupported("too_large"))),
        Err(FsError::Denied(_)) => return Ok(Some(Now::Unsupported("symlink"))),
        Err(error) => return Err(io_failed(error)),
    };
    Ok(Some(Now::File(FileState {
        mode: if inspected.mode & 0o111 != 0 {
            0o755
        } else {
            0o644
        },
        oid: blob_oid(&read.bytes, oid_len),
        size: read.bytes.len() as u64,
        binary: is_binary(&read.bytes),
        digest: read.digest,
    })))
}

/// HEAD and the current files a project folder's repository tracks or
/// would add; ignored files are outside the snapshot.
pub(crate) fn scan_git(root: &WorkspaceRoot, repo: &Repo) -> Result<Scan, CommandError> {
    let head = repo.head()?;
    let branch = repo.branch()?;
    let oid_len = head.as_ref().map_or(40, String::len);
    let mut scan = Scan {
        head: head.clone(),
        branch,
        base: BTreeMap::new(),
        now: BTreeMap::new(),
        excluded: Vec::new(),
    };
    if let Some(head) = &head {
        for entry in repo.tree(head)? {
            let path = match entry.path {
                Ok(path) => path,
                Err(lossy) => {
                    scan.excluded.push((lossy, "non_utf8_path"));
                    continue;
                }
            };
            if is_protected_path(&path) {
                scan.excluded.push((path, "protected_path"));
                continue;
            }
            let mode = match entry.mode.as_str() {
                "100644" => 0o644,
                "100755" => 0o755,
                "120000" => {
                    scan.excluded.push((path, "symlink"));
                    continue;
                }
                "160000" => {
                    scan.excluded.push((path, "gitlink"));
                    continue;
                }
                _ => {
                    scan.excluded.push((path, "special_file"));
                    continue;
                }
            };
            let size = entry.size.unwrap_or(0);
            if size > MAX_FILE_BYTES {
                scan.excluded.push((path, "too_large"));
                continue;
            }
            scan.base.insert(
                path,
                Base {
                    mode,
                    digest: None,
                    oid: Some(entry.oid),
                    size,
                },
            );
        }
    }
    let untracked = repo.untracked()?;
    if scan.base.len() + untracked.len() > MAX_ENTRIES {
        return Err(limit("the repository has more files than one scan covers"));
    }
    let mut budget = Budget::default();
    let tracked: Vec<String> = scan.base.keys().cloned().collect();
    for path in tracked {
        if let Some(now) = current(root, &path, oid_len, &mut budget)? {
            scan.now.insert(path, now);
        }
    }
    for path in untracked {
        match path {
            Err(lossy) => {
                scan.now.insert(lossy, Now::Unsupported("non_utf8_path"));
            }
            Ok(path) if path.ends_with('/') => {
                let path = path.trim_end_matches('/').to_owned();
                scan.now.insert(path, Now::Unsupported("nested_repository"));
            }
            Ok(path) => {
                if let Some(now) = current(root, &path, oid_len, &mut budget)? {
                    scan.now.insert(path, now);
                }
            }
        }
    }
    scan.excluded.sort();
    Ok(scan)
}

/// Every visible entry under an isolated root.
pub(crate) fn scan_tree(
    root: &WorkspaceRoot,
    base: BTreeMap<String, Base>,
) -> Result<Scan, CommandError> {
    let (entries, truncated) = root.walk(MAX_ENTRIES).map_err(io_failed)?;
    if truncated {
        return Err(limit("the workspace has more files than one scan covers"));
    }
    let mut budget = Budget::default();
    let mut now = BTreeMap::new();
    for entry in entries {
        let state = match entry.kind {
            EntryKind::Directory => continue,
            EntryKind::File => current(root, &entry.path, 40, &mut budget)?,
            EntryKind::Symlink => Some(Now::Unsupported("symlink")),
            EntryKind::Other => Some(Now::Unsupported("special_file")),
        };
        if let Some(state) = state {
            now.insert(entry.path, state);
        }
    }
    Ok(Scan {
        head: None,
        branch: None,
        base,
        now,
        excluded: Vec::new(),
    })
}

/// Paths whose current state differs from the base, sorted.
pub(crate) fn compare(scan: &Scan) -> Vec<Change> {
    let paths: BTreeSet<&String> = scan.base.keys().chain(scan.now.keys()).collect();
    let mut changes = Vec::new();
    for path in paths {
        let base = scan.base.get(path);
        let now = scan.now.get(path);
        let (kind, reason) = match (base, now) {
            (None, None) => continue,
            (Some(_), None) => ("deleted", None),
            (None, Some(Now::File(_))) => ("added", None),
            (None, Some(Now::Unsupported(reason))) => ("added", Some(*reason)),
            (Some(_), Some(Now::Unsupported("too_large"))) => ("modified", Some("too_large")),
            (Some(_), Some(Now::Unsupported(reason))) => ("type_changed", Some(*reason)),
            (Some(base), Some(Now::File(file))) => {
                let same = match (&base.digest, &base.oid) {
                    (Some(digest), _) => *digest == file.digest,
                    (None, Some(oid)) => *oid == file.oid,
                    (None, None) => false,
                };
                match (same, base.mode == file.mode) {
                    (true, true) => continue,
                    (true, false) => ("mode_changed", Some("mode_change")),
                    (false, true) => ("modified", None),
                    (false, false) => ("modified", Some("mode_change")),
                }
            }
        };
        changes.push(Change {
            path: path.clone(),
            kind,
            base: base.cloned(),
            now: now.cloned(),
            reason,
        });
    }
    changes
}

/// A content identity for the compared state.
pub(crate) fn identity(anchor: &Value, changes: &[Change]) -> String {
    let listed: Vec<Value> = changes
        .iter()
        .map(|c| {
            let (digest, mode) = match &c.now {
                Some(Now::File(file)) => (json!(file.digest), json!(file.mode)),
                Some(Now::Unsupported(reason)) => (json!(reason), Value::Null),
                None => (Value::Null, Value::Null),
            };
            json!([c.path, c.kind, digest, mode])
        })
        .collect();
    digest(
        json!({"base": anchor, "changes": listed})
            .to_string()
            .as_bytes(),
    )
}

/// Base digests for changed paths whose base is a HEAD blob.
pub(crate) fn fill_head_digests(
    repo: &Repo,
    changes: &mut [Change],
) -> Result<Vec<Option<Vec<u8>>>, CommandError> {
    let wanted: Vec<(usize, String)> = changes
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let base = c.base.as_ref()?;
            let oid = base.oid.clone().filter(|_| base.digest.is_none())?;
            Some((i, oid))
        })
        .collect();
    let oids: Vec<String> = wanted.iter().map(|(_, oid)| oid.clone()).collect();
    let blobs = repo.blobs(&oids, MAX_FILE_BYTES)?;
    let mut out = vec![None; changes.len()];
    for ((index, _), bytes) in wanted.into_iter().zip(blobs) {
        if let Some(base) = changes[index].base.as_mut() {
            base.digest = Some(digest(&bytes));
        }
        out[index] = Some(bytes);
    }
    Ok(out)
}

pub(crate) fn change_json(change: &Change) -> Value {
    let (digest, size, mode, binary) = match &change.now {
        Some(Now::File(file)) => (
            json!(file.digest),
            json!(file.size),
            json!(git_mode(file.mode)),
            json!(file.binary),
        ),
        _ => (Value::Null, Value::Null, Value::Null, Value::Null),
    };
    json!({
        "path": change.path,
        "change": change.kind,
        "supported": change.supported(),
        "reason": change.reason,
        "binary": binary,
        "size": size,
        "digest": digest,
        "mode": mode,
        "baseDigest": change.base.as_ref().and_then(|b| b.digest.clone()),
        "baseSize": change.base.as_ref().map(|b| b.size),
        "baseMode": change.base.as_ref().map(|b| git_mode(b.mode)),
    })
}
