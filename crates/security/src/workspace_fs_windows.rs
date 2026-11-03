//! Windows workspace operations. Directory handles deny write and delete sharing
//! while their paths are in use; reparse points are never traversed below a grant.
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Write},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION, DELETE,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const TEMP_MARKER: &str = ".rushdino-tmp-";

#[derive(Debug)]
pub enum FsError {
    Denied(String),
    NotFound(String),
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
pub type FsResult<T> = Result<T, FsError>;
pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
pub fn is_protected_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == ".git"
        || name == ".env"
        || name.starts_with(".env.")
        || name == "credentials.toml"
        || name.contains(TEMP_MARKER)
}
pub fn is_protected_path(path: &str) -> bool {
    path.split(['/', '\\']).any(is_protected_name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelPath {
    parts: Vec<String>,
}
impl RelPath {
    pub fn display(&self) -> String {
        self.parts.join("/")
    }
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
    volume: u32,
    index: u64,
}
fn identity(file: &std::fs::File) -> FsResult<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(FsError::Io(std::io::Error::last_os_error()));
    }
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
    })
}
fn check_actual_name(file: &std::fs::File) -> FsResult<()> {
    let mut buffer = vec![0u16; 32768];
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle() as _,
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    } as usize;
    if len == 0 || len >= buffer.len() {
        return Err(FsError::Io(std::io::Error::last_os_error()));
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]));
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| FsError::Denied("invalid resolved filename".into()))?;
    if is_protected_name(name) {
        return Err(FsError::Denied("protected path".into()));
    }
    Ok(())
}
fn io(error: std::io::Error) -> FsError {
    if error.kind() == std::io::ErrorKind::NotFound {
        FsError::NotFound("the path does not exist".into())
    } else {
        FsError::Io(error)
    }
}
fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || "<>:\"/\\|?*".contains(c))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "CONIN$"
            | "CONOUT$"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
            | "COM¹"
            | "COM²"
            | "COM³"
            | "LPT¹"
            | "LPT²"
            | "LPT³"
    )
}
fn open_handle(path: &Path, directory: bool) -> FsResult<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options
        .read(true)
        .share_mode(FILE_SHARE_READ | if directory { 0 } else { FILE_SHARE_WRITE })
        .custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT
                | if directory {
                    FILE_FLAG_BACKUP_SEMANTICS
                } else {
                    0
                },
        );
    let file = options.open(path).map_err(io)?;
    let metadata = file.metadata().map_err(io)?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(FsError::Denied("reparse points are not followed".into()));
    }
    if directory && !metadata.is_dir() {
        return Err(FsError::NotFound("the path is not a directory".into()));
    }
    if !directory && !metadata.is_file() {
        return Err(FsError::Invalid("the path is not a regular file".into()));
    }
    Ok(file)
}
fn pin_path(path: &Path) -> FsResult<Vec<std::fs::File>> {
    let mut current = PathBuf::new();
    let mut handles = Vec::new();
    for component in path.components() {
        current.push(component.as_os_str());
        match component {
            Component::Prefix(_) => continue,
            Component::RootDir | Component::Normal(_) => handles.push(open_handle(&current, true)?),
            _ => return Err(FsError::Invalid("invalid directory path".into())),
        }
    }
    if handles.is_empty() {
        return Err(FsError::Invalid("directory must be absolute".into()));
    }
    Ok(handles)
}

fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    }
}

fn strip_root<'a>(input: &'a Path, root: &Path) -> Option<&'a Path> {
    let mut input = input.components();
    for component in root.components() {
        if !input
            .next()?
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&component.as_os_str().to_string_lossy())
        {
            return None;
        }
    }
    Some(input.as_path())
}

pub struct WorkspaceRoot {
    path: PathBuf,
    input_path: PathBuf,
    _pins: Vec<std::fs::File>,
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

impl WorkspaceRoot {
    pub fn open(root: &Path, protected_dirs: &[PathBuf]) -> FsResult<Self> {
        Self::open_checked(root, protected_dirs, true)
    }
    pub fn open_owned(root: &Path, protected_dirs: &[PathBuf]) -> FsResult<Self> {
        Self::open_checked(root, protected_dirs, false)
    }
    fn open_checked(
        root: &Path,
        protected_dirs: &[PathBuf],
        refuse_inside: bool,
    ) -> FsResult<Self> {
        let absolute = if root.is_absolute() {
            root.to_path_buf()
        } else {
            std::env::current_dir().map_err(io)?.join(root)
        };
        let original_pins = pin_path(&absolute)?;
        let path = absolute.canonicalize().map_err(io)?;
        let pins = pin_path(&path)?;
        drop(original_pins);
        let root_identity = identity(pins.last().unwrap())?;
        let mut protected = Vec::new();
        for dir in protected_dirs {
            if let Ok(path) = dir.canonicalize() {
                if let Ok(file) = open_handle(&path, true) {
                    protected.push(identity(&file)?);
                }
            }
        }
        if refuse_inside
            && pins.iter().any(|pin| {
                identity(pin)
                    .map(|id| protected.contains(&id))
                    .unwrap_or(true)
            })
        {
            return Err(FsError::Denied(
                "the workspace folder is inside protected runtime state".into(),
            ));
        }
        Ok(Self {
            path,
            input_path: absolute,
            _pins: pins,
            identity: root_identity,
            protected,
        })
    }
    pub fn open_below(base: &Path, parts: &[&str], create: bool) -> FsResult<Option<Self>> {
        let mut root = Self::open_checked(base, &[], false)?;
        for part in parts {
            if !valid_name(part) {
                return Err(FsError::Invalid("invalid folder name".into()));
            }
            let next = root.path.join(part);
            if create {
                match std::fs::create_dir(&next) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io(e)),
                }
            }
            let pin = match open_handle(&next, true) {
                Ok(pin) => pin,
                Err(FsError::NotFound(_)) if !create => return Ok(None),
                Err(e) => return Err(e),
            };
            let id = identity(&pin)?;
            if id.volume != root.identity.volume {
                return Err(FsError::Denied("filesystem boundary".into()));
            }
            root.identity = id;
            root._pins.push(pin);
            root.path = next;
            root.input_path.push(part);
        }
        Ok(Some(root))
    }
    pub fn relative(&self, input: &str) -> FsResult<RelPath> {
        if input.is_empty() || input.contains('\0') {
            return Err(FsError::Invalid("path must be a non-empty string".into()));
        }
        let input_path = plain_path(Path::new(input));
        let canonical_root = plain_path(&self.path);
        let original_root = plain_path(&self.input_path);
        let relative = if input_path.is_absolute() {
            strip_root(&input_path, &canonical_root)
                .or_else(|| strip_root(&input_path, &original_root))
                .ok_or_else(|| {
                    FsError::Denied("the absolute path is outside the workspace".into())
                })?
        } else {
            input_path.as_path()
        };
        let mut parts = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(name) => {
                    let name = name
                        .to_str()
                        .ok_or_else(|| FsError::Invalid("path is not valid UTF-8".into()))?;
                    if !valid_name(name) {
                        return Err(FsError::Denied("invalid Windows path component".into()));
                    }
                    if is_protected_name(name) {
                        return Err(FsError::Denied("protected path".into()));
                    }
                    parts.push(name.to_owned());
                }
                Component::CurDir => {}
                _ => return Err(FsError::Denied("the path is outside the workspace".into())),
            }
        }
        if parts.is_empty() {
            return Err(FsError::Invalid("path names the workspace itself".into()));
        }
        Ok(RelPath { parts })
    }
    fn parent(
        &self,
        path: &RelPath,
        create: bool,
    ) -> FsResult<(PathBuf, Vec<std::fs::File>, Vec<String>)> {
        let (parts, _) = path.split();
        let mut current = self.path.clone();
        let mut pins = Vec::new();
        let mut created = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            current.push(part);
            if create {
                match std::fs::create_dir(&current) {
                    Ok(()) => created.push(parts[..=i].join("/")),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(io(e)),
                }
            }
            let pin = open_handle(&current, true)?;
            check_actual_name(&pin)?;
            let id = identity(&pin)?;
            if id.volume != self.identity.volume || self.protected.contains(&id) {
                return Err(FsError::Denied(
                    "protected directory or filesystem boundary".into(),
                ));
            }
            pins.push(pin);
        }
        Ok((current, pins, created))
    }
    fn open_file(path: &Path) -> FsResult<Option<(std::fs::File, std::fs::Metadata, Identity)>> {
        let file = match open_handle(path, false) {
            Ok(file) => file,
            Err(FsError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        check_actual_name(&file)?;
        let metadata = file.metadata().map_err(io)?;
        if metadata.len() > MAX_FILE_BYTES {
            return Err(FsError::TooLarge {
                size: metadata.len(),
                limit: MAX_FILE_BYTES,
            });
        }
        let id = identity(&file)?;
        Ok(Some((file, metadata, id)))
    }
    fn read_open(mut file: &std::fs::File) -> FsResult<FileRead> {
        let mut bytes = Vec::new();
        Read::take(&mut file, MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(io)?;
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
        let (dir, _pins, _) = self.parent(path, false)?;
        let (file, _, _) = Self::open_file(&dir.join(path.split().1))?
            .ok_or_else(|| FsError::NotFound("the file does not exist".into()))?;
        Self::read_open(&file)
    }
    pub fn inspect(&self, path: &RelPath) -> FsResult<Option<Inspected>> {
        let (dir, _pins, _) = match self.parent(path, false) {
            Ok(v) => v,
            Err(FsError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let p = dir.join(path.split().1);
        let meta = match std::fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(e)),
        };
        let kind = if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            EntryKind::Symlink
        } else if meta.is_dir() {
            let pin = open_handle(&p, true)?;
            check_actual_name(&pin)?;
            let id = identity(&pin)?;
            if id.volume != self.identity.volume || self.protected.contains(&id) {
                return Err(FsError::Denied("protected directory".into()));
            }
            EntryKind::Directory
        } else if meta.is_file() {
            let file = open_handle(&p, false)?;
            check_actual_name(&file)?;
            EntryKind::File
        } else {
            EntryKind::Other
        };
        Ok(Some(Inspected {
            kind,
            mode: if meta.is_dir() {
                0o755
            } else if meta.permissions().readonly() {
                0o444
            } else {
                0o644
            },
            size: meta.len(),
        }))
    }
    pub fn create_parents(&self, path: &RelPath) -> FsResult<Vec<String>> {
        Ok(self.parent(path, true)?.2)
    }
    pub fn replace(
        &self,
        path: &RelPath,
        condition: Condition<'_>,
        bytes: &[u8],
        before_apply: impl FnOnce(&Replaced) -> FsResult<()>,
    ) -> FsResult<Replaced> {
        let (dir, pins, _) = self.parent(path, false)?;
        let name = path.split().1;
        let parent_id = match pins.last() {
            Some(pin) => identity(pin)?,
            None => self.identity,
        };
        let lock = file_lock((parent_id, name.to_ascii_lowercase()));
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let dest = dir.join(name);
        let existing = Self::open_file(&dest)?;
        let old = match (condition, existing) {
            (Condition::CreateOnly, Some((file, _, _))) => {
                return Err(FsError::Conflict {
                    message: "the file already exists".into(),
                    current: Self::read_open(&file).ok().map(|r| r.digest),
                })
            }
            (Condition::CreateOnly, None) => None,
            (Condition::Digest(_), None) => {
                return Err(FsError::NotFound("the file does not exist".into()))
            }
            (Condition::Digest(expected), Some((file, metadata, id))) => {
                let read = Self::read_open(&file)?;
                if read.digest != expected {
                    return Err(FsError::Conflict {
                        message: "the file no longer has the expected digest".into(),
                        current: Some(read.digest),
                    });
                }
                Some((read.digest, metadata, id))
            }
        };
        let outcome = Replaced {
            old_digest: old.as_ref().map(|v| v.0.clone()),
            new_digest: digest(bytes),
            created: old.is_none(),
        };
        let mut random = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let temp = dir.join(format!(
            ".{}{}{}",
            name.chars().take(64).collect::<String>(),
            TEMP_MARKER,
            hex::encode(random)
        ));
        let mut temp_created = false;
        let result = (|| {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .access_mode(windows_sys::Win32::Foundation::GENERIC_WRITE | DELETE)
                .share_mode(FILE_SHARE_READ)
                .open(&temp)
                .map_err(io)?;
            temp_created = true;
            file.write_all(bytes).map_err(io)?;
            file.sync_all().map_err(io)?;
            before_apply(&outcome)?;
            if let Some((old_digest, metadata, id)) = &old {
                let (current, now, now_id) =
                    Self::open_file(&dest)?.ok_or_else(|| FsError::Conflict {
                        message: "the file changed while it was being replaced".into(),
                        current: None,
                    })?;
                if !same_version(metadata, *id, &now, now_id)
                    || Self::read_open(&current)?.digest != *old_digest
                {
                    return Err(FsError::Conflict {
                        message: "the file changed while it was being replaced".into(),
                        current: None,
                    });
                }
                drop(current);
            }
            if let Err(error) = rename_leaf(&file, name, old.is_some()) {
                if old.is_none() && error.kind() == std::io::ErrorKind::AlreadyExists {
                    return Err(FsError::Conflict {
                        message: "the file was created concurrently".into(),
                        current: None,
                    });
                }
                return Err(io(error));
            }
            Ok(())
        })();
        if temp_created {
            let _ = std::fs::remove_file(&temp);
        }
        result?;
        Ok(outcome)
    }
    pub fn remove(
        &self,
        path: &RelPath,
        expected: &str,
        before_apply: impl FnOnce() -> FsResult<()>,
    ) -> FsResult<()> {
        let (dir, pins, _) = self.parent(path, false)?;
        let name = path.split().1;
        let parent_id = match pins.last() {
            Some(pin) => identity(pin)?,
            None => self.identity,
        };
        let lock = file_lock((parent_id, name.to_ascii_lowercase()));
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let dest = dir.join(name);
        let (file, metadata, id) = Self::open_file(&dest)?
            .ok_or_else(|| FsError::NotFound("the file does not exist".into()))?;
        let read = Self::read_open(&file)?;
        if read.digest != expected {
            return Err(FsError::Conflict {
                message: "the file no longer has the expected digest".into(),
                current: Some(read.digest),
            });
        }
        drop(file);
        before_apply()?;
        let (file, now, now_id) = Self::open_file(&dest)?.ok_or_else(|| FsError::Conflict {
            message: "the file changed while it was being removed".into(),
            current: None,
        })?;
        if !same_version(&metadata, id, &now, now_id) || Self::read_open(&file)?.digest != expected
        {
            return Err(FsError::Conflict {
                message: "the file changed while it was being removed".into(),
                current: None,
            });
        }
        drop(file);
        std::fs::remove_file(dest).map_err(io)
    }
    pub fn walk(&self, limit: usize) -> FsResult<(Vec<Entry>, bool)> {
        let mut entries = Vec::new();
        let mut truncated = false;
        let mut stack = vec![(
            self.path.clone(),
            String::new(),
            Vec::<std::fs::File>::new(),
        )];
        'walk: while let Some((dir, prefix, pins)) = stack.pop() {
            for item in std::fs::read_dir(&dir).map_err(io)? {
                let item = item.map_err(io)?;
                let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !valid_name(&name) || is_protected_name(&name) {
                    continue;
                }
                let Ok(meta) = std::fs::symlink_metadata(item.path()) else {
                    continue;
                };
                let path = format!("{prefix}{name}");
                let kind = if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                    EntryKind::Symlink
                } else if meta.is_dir() {
                    let Ok(child) = open_handle(&item.path(), true) else {
                        continue;
                    };
                    let Ok(id) = identity(&child) else { continue };
                    if id.volume != self.identity.volume || self.protected.contains(&id) {
                        continue;
                    }
                    let mut child_pins = Vec::new();
                    for pin in &pins {
                        child_pins.push(pin.try_clone().map_err(io)?);
                    }
                    child_pins.push(child);
                    stack.push((item.path(), format!("{path}/"), child_pins));
                    EntryKind::Directory
                } else if meta.is_file() {
                    EntryKind::File
                } else {
                    EntryKind::Other
                };
                if entries.len() == limit {
                    truncated = true;
                    break 'walk;
                }
                entries.push(Entry {
                    path,
                    kind,
                    size: meta.len(),
                });
            }
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((entries, truncated))
    }
}
fn same_version(
    a: &std::fs::Metadata,
    a_id: Identity,
    b: &std::fs::Metadata,
    b_id: Identity,
) -> bool {
    a_id == b_id && a.len() == b.len() && a.last_write_time() == b.last_write_time()
}
type LockKey = (Identity, String);
fn file_lock(key: LockKey) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<LockKey, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    locks.retain(|_, lock| Arc::strong_count(lock) > 1);
    locks.entry(key).or_default().clone()
}
#[cfg(test)]
#[path = "workspace_fs_windows_tests.rs"]
mod tests;

// A leaf-only native rename uses the source parent without reopening it for write.
// The retained source handle and directory pins prevent replacement of either.
fn rename_leaf(file: &std::fs::File, name: &str, replace: bool) -> std::io::Result<()> {
    use windows_sys::{
        Wdk::Storage::FileSystem::{
            FileRenameInformation, NtSetInformationFile, FILE_RENAME_INFORMATION,
        },
        Win32::{Foundation::RtlNtStatusToDosError, System::IO::IO_STATUS_BLOCK},
    };
    let name: Vec<u16> = name.encode_utf16().collect();
    let offset = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
    let length = offset + name.len() * std::mem::size_of::<u16>();
    let allocated = length.max(std::mem::size_of::<FILE_RENAME_INFORMATION>());
    let mut buffer = vec![0usize; allocated.div_ceil(std::mem::size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    let mut status_block = IO_STATUS_BLOCK::default();
    // The buffer is aligned and includes the complete variable-length UTF-16 name.
    let status = unsafe {
        (*info).Anonymous.ReplaceIfExists = replace;
        (*info).RootDirectory = std::ptr::null_mut();
        (*info).FileNameLength = (name.len() * std::mem::size_of::<u16>()) as u32;
        std::ptr::copy_nonoverlapping(name.as_ptr(), (*info).FileName.as_mut_ptr(), name.len());
        NtSetInformationFile(
            file.as_raw_handle() as _,
            &mut status_block,
            info.cast(),
            length as u32,
            FileRenameInformation,
        )
    };
    if status < 0 {
        return Err(std::io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(())
}
