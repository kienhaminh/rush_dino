use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
    process::Command,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use walkdir::WalkDir;

use rushdino_common::{AppError, RefusalKind, Result};

use super::{unsupported, CODE_WORKSPACE_TOO_LARGE};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_files: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Executable,
    Symlink,
}

/// A manifested path; a symlink's digest covers its target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub kind: EntryKind,
    pub size: u64,
    pub digest: String,
}

/// Size and mtime of an excluded path, compared only against the same copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    size: u64,
    mtime: i64,
    mtime_nsec: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub manifest: BTreeMap<String, Entry>,
    /// `.git` and paths ignored by Git.
    pub excluded: BTreeMap<String, Stamp>,
}

#[derive(Debug, Clone, Copy)]
pub struct Measured {
    pub files: u64,
    pub bytes: u64,
    pub git: bool,
}

pub(super) struct Listing {
    pub manifested: BTreeSet<String>,
    pub excluded: BTreeSet<String>,
    pub git: bool,
}

/// Measures the manifested content of `root`, refusing it above `limits`.
pub fn measure(root: &Path, limits: Limits) -> Result<Measured> {
    let listing = list(root)?;
    let mut bytes = 0;
    for path in &listing.manifested {
        bytes += fs::symlink_metadata(root.join(path))?.len();
    }
    let measured = Measured {
        files: listing.manifested.len() as u64,
        bytes,
        git: listing.git,
    };
    if measured.files > limits.max_files || measured.bytes > limits.max_bytes {
        return Err(AppError::Refused {
            kind: RefusalKind::Invalid,
            code: CODE_WORKSPACE_TOO_LARGE,
            message: format!(
                "{} has {} files and {} bytes; the limit is {} files and {} bytes",
                root.display(),
                measured.files,
                measured.bytes,
                limits.max_files,
                limits.max_bytes
            ),
        });
    }
    Ok(measured)
}

pub fn snapshot(root: &Path) -> Result<Snapshot> {
    let listing = list(root)?;
    let mut snapshot = Snapshot::default();
    for path in listing.manifested {
        let entry = entry(&root.join(&path))?
            .ok_or_else(|| AppError::Agent(format!("{path} disappeared while snapshotting")))?;
        snapshot.manifest.insert(path, entry);
    }
    for path in listing.excluded {
        if let Some(stamp) = stamp(&root.join(&path))? {
            snapshot.excluded.insert(path, stamp);
        }
    }
    Ok(snapshot)
}

/// Every file and symlink under `root`, split by whether Git would track it.
pub(super) fn list(root: &Path) -> Result<Listing> {
    let tracked = git_listed(root)?;
    let mut listing = Listing {
        manifested: BTreeSet::new(),
        excluded: BTreeSet::new(),
        git: tracked.is_some(),
    };
    for item in WalkDir::new(root).min_depth(1).follow_links(false) {
        let item = match item {
            Ok(item) => item,
            Err(e)
                if e.io_error().map(std::io::Error::kind) == Some(std::io::ErrorKind::NotFound) =>
            {
                continue
            }
            Err(e) => {
                return Err(AppError::Agent(format!(
                    "cannot walk {}: {e}",
                    root.display()
                )))
            }
        };
        let kind = item.file_type();
        if kind.is_dir() {
            continue;
        }
        let path = relative(root, item.path())?;
        if !kind.is_file() && !kind.is_symlink() {
            return Err(unsupported(format!(
                "{path} in {} is not a regular file or symlink",
                root.display()
            )));
        }
        let listed = tracked.as_ref().is_none_or(|set| set.contains(&path));
        if listed && !path.split('/').any(|part| part == ".git") {
            listing.manifested.insert(path);
        } else {
            listing.excluded.insert(path);
        }
    }
    Ok(listing)
}

pub(super) fn relative(root: &Path, path: &Path) -> Result<String> {
    let rel = path.strip_prefix(root).map_err(|_| {
        AppError::Agent(format!("{} is outside {}", path.display(), root.display()))
    })?;
    rel.to_str()
        .map(|path| {
            if cfg!(windows) {
                path.replace('\\', "/")
            } else {
                path.to_owned()
            }
        })
        .ok_or_else(|| unsupported(format!("{} is not valid UTF-8", rel.display())))
}

/// Tracked and untracked-but-not-ignored files, or `None` outside a Git work tree.
pub fn git_listed(root: &Path) -> Result<Option<BTreeSet<String>>> {
    let inside = git(root, &["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Ok(None);
    }
    let output = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    if !output.status.success() {
        return Err(AppError::Agent(format!(
            "git ls-files in {}: {}",
            root.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    output
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| {
            String::from_utf8(p.to_vec()).map_err(|_| {
                unsupported(format!("a path in {} is not valid UTF-8", root.display()))
            })
        })
        .collect::<Result<_>>()
        .map(Some)
}

/// Variables that would point Git at another repository than `cwd`'s.
const GIT_REPO_ENV: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
];

pub(super) fn git(cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    let mut command = Command::new("git");
    for var in GIT_REPO_ENV {
        command.env_remove(var);
    }
    Ok(command
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotePath=false"])
        .args(args)
        .output()?)
}

/// The entry at `path`, or `None` when nothing is there.
pub(super) fn entry(path: &Path) -> Result<Option<Entry>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        let target = fs::read_link(path)?;
        let bytes = target.as_os_str().as_encoded_bytes();
        return Ok(Some(Entry {
            kind: EntryKind::Symlink,
            size: bytes.len() as u64,
            digest: rushdino_common::digest::sha256_hex(bytes),
        }));
    }
    if !meta.is_file() {
        return Err(unsupported(format!(
            "{} is not a regular file or symlink",
            path.display()
        )));
    }
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(Some(Entry {
        kind: if rushdino_common::platform_fs::mode(&meta) & 0o111 != 0 {
            EntryKind::Executable
        } else {
            EntryKind::File
        },
        size: meta.len(),
        digest: format!("{:x}", hasher.finalize()),
    }))
}

pub(super) fn stamp(path: &Path) -> Result<Option<Stamp>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(Stamp {
            size: meta.len(),
            mtime: rushdino_common::platform_fs::modified_ns(&meta) / 1_000_000_000,
            mtime_nsec: rushdino_common::platform_fs::modified_ns(&meta) % 1_000_000_000,
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
