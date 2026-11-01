//! Descriptor-relative file operations confined to one granted root.
//!
//! Every path is walked component by component from the root's directory
//! descriptor with `O_NOFOLLOW`, so a symlink or a directory swapped for one
//! is refused instead of followed. Protected names (`.git`, `.env*`,
//! `credentials.toml`) and protected directories (the runtime home, by
//! device and inode) are invisible and unwritable even inside a root.
use std::{
    collections::HashMap,
    ffi::OsStr,
    io::{Read, Write},
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use rand::RngCore;
use rustix::{
    fs::{AtFlags, Dir, FileType, Mode, OFlags, Stat},
    io::Errno,
};
use sha2::{Digest, Sha256};

pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const TEMP_MARKER: &str = ".rushdino-tmp-";

#[derive(Debug)]
pub enum FsError {
    /// Outside the grant: traversal, a symlink, a protected path or mount.
    Denied(String),
    NotFound(String),
    /// The file does not hold the expected content, or already exists.
    Conflict {
        message: String,
        current: Option<String>,
    },
    Invalid(String),
    TooLarge {
        size: u64,
        limit: u64,
    },
    Io(std::io::Error),
}

impl From<Errno> for FsError {
    fn from(errno: Errno) -> Self {
        Self::Io(errno.into())
    }
}

pub type FsResult<T> = Result<T, FsError>;

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// True for names that are never exposed or written.
pub fn is_protected_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == ".git"
        || name == ".env"
        || name.starts_with(".env.")
        || name == "credentials.toml"
        || name.contains(TEMP_MARKER)
}

/// True when any component of a `/`-separated relative path is protected.
pub fn is_protected_path(path: &str) -> bool {
    path.split('/').any(is_protected_name)
}

/// A workspace-relative path that has passed lexical checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelPath {
    parts: Vec<String>,
}

impl RelPath {
    pub fn display(&self) -> String {
        self.parts.join("/")
    }

    /// The names, outermost first.
    pub fn parts(&self) -> &[String] {
        &self.parts
    }

    fn split(&self) -> (&[String], &str) {
        let (name, parents) = self.parts.split_last().expect("non-empty path");
        (parents, name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Identity {
    dev: rustix::fs::Dev,
    ino: u64,
}

impl Identity {
    fn of(stat: &Stat) -> Self {
        Self {
            dev: stat.st_dev,
            ino: stat.st_ino,
        }
    }
}

pub struct WorkspaceRoot {
    fd: OwnedFd,
    path: PathBuf,
    identity: Identity,
    protected: Vec<Identity>,
}

pub struct FileRead {
    pub bytes: Vec<u8>,
    pub digest: String,
}

pub enum Condition<'a> {
    CreateOnly,
    Digest(&'a str),
}

pub struct Replaced {
    pub old_digest: Option<String>,
    pub new_digest: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Other,
}

impl EntryKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Directory => "directory",
            Self::Symlink => "symlink",
            Self::Other => "other",
        }
    }
}

/// What a path is, seen without following it.
#[derive(Debug, Clone)]
pub struct Inspected {
    pub kind: EntryKind,
    pub mode: u32,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: String,
    pub kind: EntryKind,
    pub size: u64,
}

fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

impl WorkspaceRoot {
    /// Opens a granted root. A root that is, or lies inside, a protected
    /// directory is refused.
    pub fn open(root: &Path, protected_dirs: &[PathBuf]) -> FsResult<Self> {
        Self::open_checked(root, protected_dirs, true)
    }

    /// Opens a root the runtime created inside its own state. Only that exact
    /// directory is granted: its path may contain no link, and protected
    /// directories stay refused below it.
    pub fn open_owned(root: &Path, protected_dirs: &[PathBuf]) -> FsResult<Self> {
        if root.canonicalize().ok().as_deref() != Some(root) {
            return Err(FsError::Denied(
                "the runtime workspace path is not canonical".into(),
            ));
        }
        Self::open_checked(root, protected_dirs, false)
    }

    /// Opens the runtime-owned folder `parts` below the trusted `base`, one
    /// name at a time from `base`'s descriptor without following links, so
    /// no link can be swapped in between a check and the open. Missing
    /// folders are created when `create` is set, a racing creator included;
    /// otherwise a missing folder is `None`.
    pub fn open_below(base: &Path, parts: &[&str], create: bool) -> FsResult<Option<Self>> {
        let mut dir =
            rustix::fs::open(base, dir_flags(), Mode::empty()).map_err(|errno| match errno {
                Errno::NOENT | Errno::NOTDIR => {
                    FsError::NotFound("the base folder is not a directory".into())
                }
                errno => errno.into(),
            })?;
        let mut path = base.to_path_buf();
        for &part in parts {
            if part.is_empty() || part == "." || part == ".." || part.contains('/') {
                return Err(FsError::Invalid(format!("{part:?} is not a folder name")));
            }
            let opened = match rustix::fs::openat(&dir, part, dir_flags(), Mode::empty()) {
                Err(Errno::NOENT) if create => {
                    match rustix::fs::mkdirat(&dir, part, Mode::from_raw_mode(0o755)) {
                        Ok(()) | Err(Errno::EXIST) => {}
                        Err(errno) => return Err(errno.into()),
                    }
                    rustix::fs::openat(&dir, part, dir_flags(), Mode::empty())
                }
                Err(Errno::NOENT) => return Ok(None),
                opened => opened,
            };
            dir = opened.map_err(|errno| Self::explain(&dir, part, errno, "a folder"))?;
            path.push(part);
        }
        let identity = Identity::of(&rustix::fs::fstat(&dir)?);
        Ok(Some(Self {
            fd: dir,
            path,
            identity,
            protected: Vec::new(),
        }))
    }

    fn open_checked(
        root: &Path,
        protected_dirs: &[PathBuf],
        refuse_inside: bool,
    ) -> FsResult<Self> {
        let canonical = root
            .canonicalize()
            .map_err(|_| FsError::NotFound("the workspace folder does not exist".into()))?;
        let fd = rustix::fs::open(&canonical, dir_flags(), Mode::empty())
            .map_err(|_| FsError::NotFound("the workspace folder is not a directory".into()))?;
        let identity = Identity::of(&rustix::fs::fstat(&fd)?);
        let mut protected = Vec::new();
        for dir in protected_dirs {
            let Ok(dir) = dir.canonicalize() else {
                continue;
            };
            if refuse_inside && canonical.starts_with(&dir) {
                return Err(FsError::Denied(
                    "the workspace folder is inside protected runtime state".into(),
                ));
            }
            if let Ok(stat) = rustix::fs::stat(&dir) {
                protected.push(Identity::of(&stat));
            }
        }
        Ok(Self {
            fd,
            path: canonical,
            identity,
            protected,
        })
    }

    /// Normalizes a caller path: relative, or absolute under the root.
    pub fn relative(&self, input: &str) -> FsResult<RelPath> {
        if input.is_empty() || input.contains('\0') {
            return Err(FsError::Invalid("path must be a non-empty string".into()));
        }
        let path = Path::new(input);
        let relative = if path.is_absolute() {
            path.strip_prefix(&self.path)
                .map_err(|_| FsError::Denied("the absolute path is outside the workspace".into()))?
        } else {
            path
        };
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(part) => {
                    let part = part
                        .to_str()
                        .ok_or_else(|| FsError::Invalid("path is not valid UTF-8".into()))?;
                    if is_protected_name(part) {
                        return Err(FsError::Denied(format!("{part} is a protected path")));
                    }
                    parts.push(part.to_owned());
                }
                Component::CurDir => {}
                Component::ParentDir => {
                    return Err(FsError::Denied(
                        "`..` would leave the workspace; paths are resolved without it".into(),
                    ))
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(FsError::Denied("the path is outside the workspace".into()))
                }
            }
        }
        if parts.is_empty() {
            return Err(FsError::Invalid("path names the workspace itself".into()));
        }
        Ok(RelPath { parts })
    }

    fn check_dir(&self, fd: &OwnedFd) -> FsResult<()> {
        let identity = Identity::of(&rustix::fs::fstat(fd)?);
        if identity.dev != self.identity.dev {
            return Err(FsError::Denied(
                "the path crosses into another filesystem".into(),
            ));
        }
        if self.protected.contains(&identity) {
            return Err(FsError::Denied(
                "the path is protected runtime state".into(),
            ));
        }
        Ok(())
    }

    /// Why `name` in `dir` could not be opened as requested.
    fn explain(dir: &OwnedFd, name: &str, errno: Errno, what: &str) -> FsError {
        if errno == Errno::NOENT {
            return FsError::NotFound(format!("{what} does not exist"));
        }
        match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink => {
                FsError::Denied(format!("{what} is a symbolic link; links are not followed"))
            }
            Ok(stat) if FileType::from_raw_mode(stat.st_mode) != FileType::Directory => {
                FsError::NotFound(format!("{what} is not a directory"))
            }
            // A directory now, so a link or file was swapped for it after the refused open.
            Ok(_) if matches!(errno, Errno::NOTDIR | Errno::LOOP) => {
                FsError::Denied(format!("{what} changed while it was opened"))
            }
            Err(Errno::NOENT) => FsError::NotFound(format!("{what} does not exist")),
            _ => FsError::Io(errno.into()),
        }
    }

    /// The directory holding `path`, opened without following links.
    fn open_parent(&self, path: &RelPath) -> FsResult<OwnedFd> {
        let (parents, _) = path.split();
        let mut dir = rustix::fs::openat(&self.fd, ".", dir_flags(), Mode::empty())?;
        for part in parents {
            dir = rustix::fs::openat(&dir, part.as_str(), dir_flags(), Mode::empty())
                .map_err(|errno| Self::explain(&dir, part, errno, "a parent directory"))?;
            self.check_dir(&dir)?;
        }
        Ok(dir)
    }

    fn open_file(dir: &OwnedFd, name: &str) -> FsResult<Option<(std::fs::File, Stat)>> {
        let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
        let fd = match rustix::fs::openat(dir, name, flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) => return Ok(None),
            Err(Errno::LOOP) => {
                return Err(FsError::Denied(
                    "the file is a symbolic link; links are not followed".into(),
                ))
            }
            Err(errno) => return Err(errno.into()),
        };
        let stat = rustix::fs::fstat(&fd)?;
        match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => {}
            FileType::Directory => return Err(FsError::Invalid("the path is a directory".into())),
            _ => return Err(FsError::Denied("the path is not a regular file".into())),
        }
        if stat.st_size as u64 > MAX_FILE_BYTES {
            return Err(FsError::TooLarge {
                size: stat.st_size as u64,
                limit: MAX_FILE_BYTES,
            });
        }
        Ok(Some((std::fs::File::from(fd), stat)))
    }

    fn read_open(file: &mut std::fs::File) -> FsResult<FileRead> {
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(FsError::Io)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(FsError::TooLarge {
                size: bytes.len() as u64,
                limit: MAX_FILE_BYTES,
            });
        }
        let digest = digest(&bytes);
        Ok(FileRead { bytes, digest })
    }

    pub fn read(&self, path: &RelPath) -> FsResult<FileRead> {
        let dir = self.open_parent(path)?;
        let (_, name) = path.split();
        let (mut file, _) = Self::open_file(&dir, name)?
            .ok_or_else(|| FsError::NotFound("the file does not exist".into()))?;
        Self::read_open(&mut file)
    }

    /// The entry at `path` without following it; `None` when it is absent.
    pub fn inspect(&self, path: &RelPath) -> FsResult<Option<Inspected>> {
        let dir = match self.open_parent(path) {
            Ok(dir) => dir,
            Err(FsError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let (_, name) = path.split();
        let stat = match rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        };
        let kind = match FileType::from_raw_mode(stat.st_mode) {
            FileType::RegularFile => EntryKind::File,
            FileType::Directory => EntryKind::Directory,
            FileType::Symlink => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        Ok(Some(Inspected {
            kind,
            mode: stat.st_mode as u32 & 0o7777,
            size: stat.st_size as u64,
        }))
    }

    /// Replaces or creates one file atomically when `condition` holds at the
    /// moment of application. Writers in this process are serialized per file.
    pub fn replace(
        &self,
        path: &RelPath,
        condition: Condition<'_>,
        bytes: &[u8],
        before_apply: impl FnOnce(&Replaced) -> FsResult<()>,
    ) -> FsResult<Replaced> {
        let dir = self.open_parent(path)?;
        let (_, name) = path.split();
        let dir_identity = Identity::of(&rustix::fs::fstat(&dir)?);
        let lock = file_lock((dir_identity, name.to_owned()));
        let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        let existing = Self::open_file(&dir, name)?;
        let new_digest = digest(bytes);
        let (mode, old) = match (&condition, existing) {
            (Condition::CreateOnly, Some((mut file, _))) => {
                let current = Self::read_open(&mut file).ok().map(|read| read.digest);
                return Err(FsError::Conflict {
                    message: "the file already exists".into(),
                    current,
                });
            }
            (Condition::CreateOnly, None) => (Mode::from_raw_mode(0o644), None),
            (Condition::Digest(_), None) => {
                return Err(FsError::NotFound("the file does not exist".into()))
            }
            (Condition::Digest(expected), Some((mut file, stat))) => {
                let read = Self::read_open(&mut file)?;
                if read.digest != *expected {
                    return Err(FsError::Conflict {
                        message: "the file no longer has the expected digest".into(),
                        current: Some(read.digest),
                    });
                }
                (
                    Mode::from_raw_mode(stat.st_mode) & Mode::from_raw_mode(0o7777),
                    Some((read.digest, stat)),
                )
            }
        };
        let outcome = Replaced {
            old_digest: old.as_ref().map(|(digest, _)| digest.clone()),
            new_digest,
            created: old.is_none(),
        };
        let temp = temp_name(name);
        let result = write_temp(&dir, &temp, mode, bytes)
            .and_then(|()| before_apply(&outcome))
            .and_then(|()| match &old {
                None => match rustix::fs::linkat(&dir, temp.as_str(), &dir, name, AtFlags::empty())
                {
                    Ok(()) => Ok(()),
                    Err(Errno::EXIST) => Err(FsError::Conflict {
                        message: "the file was created concurrently".into(),
                        current: None,
                    }),
                    Err(errno) => Err(errno.into()),
                },
                Some((_, checked)) => {
                    let now = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)
                        .map_err(|errno| Self::explain(&dir, name, errno, "the file"))?;
                    if !same_version(checked, &now) {
                        return Err(FsError::Conflict {
                            message: "the file changed while it was being replaced".into(),
                            current: None,
                        });
                    }
                    rustix::fs::renameat(&dir, temp.as_str(), &dir, name).map_err(Into::into)
                }
            });
        let _ = rustix::fs::unlinkat(&dir, temp.as_str(), AtFlags::empty());
        result?;
        let _ = rustix::fs::fsync(&dir);
        Ok(outcome)
    }

    /// Removes one file when it holds `expected` at the moment of removal.
    pub fn remove(
        &self,
        path: &RelPath,
        expected: &str,
        before_apply: impl FnOnce() -> FsResult<()>,
    ) -> FsResult<()> {
        let dir = self.open_parent(path)?;
        let (_, name) = path.split();
        let dir_identity = Identity::of(&rustix::fs::fstat(&dir)?);
        let lock = file_lock((dir_identity, name.to_owned()));
        let _held = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        let (mut file, checked) = Self::open_file(&dir, name)?
            .ok_or_else(|| FsError::NotFound("the file does not exist".into()))?;
        let read = Self::read_open(&mut file)?;
        if read.digest != expected {
            return Err(FsError::Conflict {
                message: "the file no longer has the expected digest".into(),
                current: Some(read.digest),
            });
        }
        before_apply()?;
        let now = rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(|errno| Self::explain(&dir, name, errno, "the file"))?;
        if !same_version(&checked, &now) {
            return Err(FsError::Conflict {
                message: "the file changed while it was being removed".into(),
                current: None,
            });
        }
        rustix::fs::unlinkat(&dir, name, AtFlags::empty())?;
        let _ = rustix::fs::fsync(&dir);
        Ok(())
    }

    /// Creates the missing parent directories of `path` without following
    /// links; returns those created, outermost first.
    pub fn create_parents(&self, path: &RelPath) -> FsResult<Vec<String>> {
        let (parents, _) = path.split();
        let mut dir = rustix::fs::openat(&self.fd, ".", dir_flags(), Mode::empty())?;
        let mut created = Vec::new();
        for (index, part) in parents.iter().enumerate() {
            match rustix::fs::mkdirat(&dir, part.as_str(), Mode::from_raw_mode(0o755)) {
                Ok(()) => {
                    let _ = rustix::fs::fsync(&dir);
                    created.push(parents[..=index].join("/"));
                }
                Err(Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
            dir = rustix::fs::openat(&dir, part.as_str(), dir_flags(), Mode::empty())
                .map_err(|errno| Self::explain(&dir, part, errno, "a parent directory"))?;
            self.check_dir(&dir)?;
        }
        Ok(created)
    }

    /// Every visible entry, sorted by path, without following links or
    /// entering protected directories; at most `limit` entries.
    pub fn walk(&self, limit: usize) -> FsResult<(Vec<Entry>, bool)> {
        let mut entries = Vec::new();
        let mut truncated = false;
        let root = rustix::fs::openat(&self.fd, ".", dir_flags(), Mode::empty())?;
        let mut stack: Vec<(OwnedFd, String)> = vec![(root, String::new())];
        'walk: while let Some((dir, prefix)) = stack.pop() {
            let mut names = Vec::new();
            for item in Dir::read_from(&dir)? {
                let item = item?;
                let name = item.file_name().to_bytes();
                if name == b"." || name == b".." {
                    continue;
                }
                let Some(name) = OsStr::from_bytes(name).to_str() else {
                    continue;
                };
                if !is_protected_name(name) {
                    names.push(name.to_owned());
                }
            }
            for name in names {
                let Ok(stat) = rustix::fs::statat(&dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                else {
                    continue;
                };
                let path = format!("{prefix}{name}");
                let kind = match FileType::from_raw_mode(stat.st_mode) {
                    FileType::RegularFile => EntryKind::File,
                    FileType::Directory => {
                        let Ok(child) =
                            rustix::fs::openat(&dir, name.as_str(), dir_flags(), Mode::empty())
                        else {
                            continue;
                        };
                        if self.check_dir(&child).is_err() {
                            continue;
                        }
                        stack.push((child, format!("{path}/")));
                        EntryKind::Directory
                    }
                    FileType::Symlink => EntryKind::Symlink,
                    _ => EntryKind::Other,
                };
                if entries.len() == limit {
                    truncated = true;
                    break 'walk;
                }
                entries.push(Entry {
                    path,
                    kind,
                    size: stat.st_size as u64,
                });
            }
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((entries, truncated))
    }
}

fn same_version(a: &Stat, b: &Stat) -> bool {
    Identity::of(a) == Identity::of(b)
        && a.st_size == b.st_size
        && a.st_mtime == b.st_mtime
        && a.st_mtime_nsec == b.st_mtime_nsec
}

fn temp_name(name: &str) -> String {
    let mut bytes = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let stem: String = name.chars().take(64).collect();
    format!(".{stem}{TEMP_MARKER}{}", hex::encode(bytes))
}

fn write_temp(dir: &OwnedFd, temp: &str, mode: Mode, bytes: &[u8]) -> FsResult<()> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = rustix::fs::openat(dir, temp, flags, Mode::from_raw_mode(0o600))?;
    rustix::fs::fchmod(&fd, mode)?;
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes).map_err(FsError::Io)?;
    file.sync_all().map_err(FsError::Io)
}

type LockKey = (Identity, String);

fn file_lock(key: LockKey) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<LockKey, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(key).or_default().clone()
}

#[cfg(test)]
#[path = "workspace_fs_tests.rs"]
mod tests;
