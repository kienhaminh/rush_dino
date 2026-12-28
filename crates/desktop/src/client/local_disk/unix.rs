//! Unix implementation of owner-selected local Space storage. All disk operations traverse
//! directories by file descriptor.
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::models::canvas::{CanvasDetail, CanvasFrame, CanvasPage, FrameKind};
use crate::models::spaces::{FileBody, FileContent, FileKind, TreeEntry};
use sha2::{Digest, Sha256};

use super::{
    IO, MAX_SCAN_ENTRIES, contains_secret, err, io_err, kind, most_bytes, most_saved, parts,
    revision, start_of, too_large, visible,
};

fn name(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(err)
}

pub(in crate::client) fn dir_identity(path: &Path) -> Result<(u64, u64), String> {
    let meta = path.symlink_metadata().map_err(err)?;
    if !meta.is_dir() {
        return Err("Not a real directory".into());
    }
    Ok((meta.dev(), meta.ino()))
}

fn root_fd(root: &Path) -> Result<File, String> {
    if !root.is_absolute() {
        return Err("Local root must be an absolute path".into());
    }
    #[cfg(target_os = "macos")]
    let strict = libc::O_NOFOLLOW_ANY;
    #[cfg(not(target_os = "macos"))]
    let strict = libc::O_NOFOLLOW;
    File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | strict | libc::O_CLOEXEC)
        .open(root)
        .map_err(err)
}

fn open_at(dir: &File, part: &str, flags: i32) -> Result<File, String> {
    let c = name(part)?;
    // SAFETY: The directory and NUL-terminated name live through openat. The mode
    // argument is always supplied for callers that include O_CREAT.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        return Err(io_err(std::io::Error::last_os_error()));
    }
    // SAFETY: The nonnegative result is a fresh descriptor. Only this File closes it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn mode_at(dir: &File, part: &CStr) -> std::io::Result<libc::mode_t> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: dir and the terminated name stay borrowed. stat is aligned and
    // exclusively writable for the duration of fstatat.
    let rc = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            part.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: Successful fstatat initialized st_mode. No other fields are read.
    Ok(unsafe { (*stat.as_ptr()).st_mode })
}

fn mkdir_at(dir: &File, part: &CStr, mode: libc::mode_t) -> std::io::Result<()> {
    // SAFETY: mkdirat borrows the open directory and the NUL-terminated component.
    if unsafe { libc::mkdirat(dir.as_raw_fd(), part.as_ptr(), mode) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Best-effort cleanup after a failed write. Preserve the original error.
fn unlink_file_at(dir: &File, leaf: &str) {
    if let Ok(c) = name(leaf) {
        // SAFETY: The directory and CString remain live through unlinkat. Zero
        // flags restrict cleanup to non-directory entries.
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0);
        }
    }
}

fn rename_at(from: &File, old: &str, to: &File, new: &str) -> Result<(), String> {
    let old = name(old)?;
    let new = name(new)?;
    // SAFETY: Both directory descriptors and their respective NUL-terminated
    // names stay live until renameat returns, including same-directory renames.
    if unsafe { libc::renameat(from.as_raw_fd(), old.as_ptr(), to.as_raw_fd(), new.as_ptr()) } != 0
    {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

fn dir(root: &Path, components: &[&str]) -> Result<File, String> {
    let mut current = root_fd(root)?;
    for p in components {
        current = open_at(&current, p, libc::O_RDONLY | libc::O_DIRECTORY)?;
    }
    Ok(current)
}

fn parent<'a>(root: &Path, path: &'a str) -> Result<(File, &'a str), String> {
    let p = parts(path)?;
    let (last, ancestors) = p.split_last().ok_or("Cannot modify the local root")?;
    Ok((dir(root, ancestors)?, last))
}

fn existing(root: &Path, path: &str) -> Result<File, String> {
    let p = parts(path)?;
    if p.is_empty() {
        return root_fd(root);
    }
    let (leaf, ancestors) = p.split_last().unwrap();
    let f = open_at(&dir(root, ancestors)?, leaf, libc::O_RDONLY)?;
    let m = f.metadata().map_err(err)?;
    if !(m.is_file() || m.is_dir()) || (m.is_file() && m.nlink() > 1) {
        return Err("Unsupported file or hard link".into());
    }
    Ok(f)
}

struct DirStream(std::ptr::NonNull<libc::DIR>);

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a successful fdopendir result.
        // closedir releases both the stream and the descriptor it adopted.
        unsafe {
            libc::closedir(self.0.as_ptr());
        }
    }
}

fn entries(dir: &File) -> Result<Vec<String>, String> {
    // Open a separate directory description so repeated scans start at the beginning.
    let listing = open_at(dir, ".", libc::O_RDONLY | libc::O_DIRECTORY)?;
    // SAFETY: listing is a fresh readable directory. On failure it still owns
    // the fd. On success we transfer ownership to the stream before any reads.
    let stream = unsafe { libc::fdopendir(listing.as_raw_fd()) };
    let Some(stream) = std::ptr::NonNull::new(stream) else {
        return Err(err(std::io::Error::last_os_error()));
    };
    let _ = listing.into_raw_fd();
    let stream = DirStream(stream);
    let mut out = Vec::new();
    loop {
        // SAFETY: Only this loop accesses the live stream. The errno pointer
        // belongs to this thread, and we read it immediately after readdir
        // to distinguish end-of-directory from an error.
        let (item, code) = unsafe {
            #[cfg(target_os = "macos")]
            let errno = libc::__error();
            #[cfg(not(target_os = "macos"))]
            let errno = libc::__errno_location();
            *errno = 0;
            let item = libc::readdir(stream.0.as_ptr());
            (item, *errno)
        };
        if item.is_null() {
            if code != 0 {
                return Err(err(std::io::Error::from_raw_os_error(code)));
            }
            break;
        }
        // SAFETY: readdir guarantees a NUL-terminated name until the next read
        // or close. Use its raw address because a variable-length dirent can be
        // shorter than the declared d_name array. Copy accepted names below.
        let raw = unsafe { CStr::from_ptr((&raw const (*item).d_name).cast()) };
        let Ok(s) = raw.to_str() else {
            continue;
        };
        if visible(s) {
            out.push(s.to_owned());
        }
    }
    drop(stream);
    out.sort();
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    out.retain(|s| seen.insert(s.to_lowercase()));
    Ok(out)
}

/// Sets `f`'s modification time after `before`'s so `revision()` advances even on coarse filesystems.
fn past(f: &File, before: &fs::Metadata, expected: &str) -> Result<(), String> {
    let base = before.modified().map_err(err)?;
    for delta_ns in [1, 1_000_000, 1_000_000_000] {
        let next = base
            .checked_add(Duration::from_nanos(delta_ns))
            .ok_or("Could not advance file modification time")?;
        f.set_modified(next).map_err(err)?;
        if revision(&f.metadata().map_err(err)?) != expected {
            return Ok(());
        }
    }
    Err("Could not advance file modification time".into())
}

fn entry(path: &str, f: &File) -> Result<TreeEntry, String> {
    let m = f.metadata().map_err(err)?;
    let k = kind(path, &m);
    Ok(TreeEntry {
        path: path.into(),
        kind: k,
        size: m.is_file().then_some(m.len()),
        modified_at: Some(revision(&m)),
        child_count: None,
        last_editor: None,
        ..TreeEntry::default()
    })
}

fn id(m: &fs::Metadata) -> String {
    let mut hash = Sha256::new();
    hash.update(m.dev().to_be_bytes());
    hash.update(m.ino().to_be_bytes());
    if let Ok(created) = m.created().and_then(|t| {
        t.duration_since(std::time::UNIX_EPOCH)
            .map_err(std::io::Error::other)
    }) {
        hash.update(created.as_secs().to_be_bytes());
        hash.update(created.subsec_nanos().to_be_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes).to_string()
}

fn walk(
    dir: &File,
    prefix: &str,
    out: &mut Vec<serde_json::Value>,
    depth: usize,
) -> Result<(), String> {
    if depth > 128 || out.len() >= MAX_SCAN_ENTRIES {
        return Ok(());
    }
    let Ok(names) = entries(dir) else {
        return Ok(());
    };
    for n in names {
        if out.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        let Ok(c) = name(&n) else {
            continue;
        };
        let Ok(mode) = mode_at(dir, &c) else {
            continue;
        };
        if !matches!(mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFDIR) {
            continue;
        }
        let Ok(f) = open_at(dir, &n, libc::O_RDONLY) else {
            continue;
        };
        let Ok(m) = f.metadata() else {
            continue;
        };
        if !(m.is_file() || m.is_dir()) || (m.is_file() && m.nlink() > 1) {
            continue;
        }
        let path = if prefix.is_empty() {
            n.clone()
        } else {
            format!("{prefix}/{n}")
        };
        let Ok(e) = entry(&path, &f) else {
            continue;
        };
        out.push(serde_json::json!({"id": id(&m), "path": path, "kind": e.kind, "size": e.size, "modifiedAt": e.modified_at}));
        if e.kind == FileKind::Folder && out.len() < MAX_SCAN_ENTRIES {
            walk(&f, &path, out, depth + 1)?;
        }
    }
    Ok(())
}

pub(in crate::client) fn scan(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    let mut out = Vec::new();
    walk(&root_fd(root)?, "", &mut out, 0)?;
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(out)
}

pub(in crate::client) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    let _verified = existing(root, path)?;
    let mut resolved = root.to_path_buf();
    for p in parts(path)? {
        resolved.push(p);
    }
    Ok(resolved)
}

pub(in crate::client) fn read(root: &Path, path: &str) -> Result<FileContent, String> {
    let mut file = existing(root, path)?;
    let m = file.metadata().map_err(err)?;
    if !m.is_file() {
        return Err("Not a regular file".into());
    }
    let most = most_bytes(path);
    let mut bytes = Vec::new();
    (&mut file)
        .take(most + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let (content, truncated) = start_of(bytes, most);
    Ok(FileContent {
        kind: kind(path, &m),
        file: FileBody {
            path: path.into(),
            size: m.len(),
            binary: content.is_none(),
            truncated,
            content,
            modified_at: Some(revision(&m)),
        },
    })
}

/// Opens the file at `path` for reading, as [`read_for_bot`] does.
pub(in crate::client) fn file(root: &Path, path: &str) -> Result<File, String> {
    let file = existing(root, path)?;
    if !file.metadata().map_err(err)?.is_file() {
        return Err("Not a regular file".into());
    }
    Ok(file)
}

/// Read bounded text for a bot without exposing private paths, links, or binary data.
pub(in crate::client) fn read_for_bot(root: &Path, path: &str) -> Result<String, String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "mp4"
            | "mov"
            | "m4v"
            | "webm"
            | "mp3"
            | "wav"
            | "aac"
            | "flac"
            | "ogg"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "pdf"
            | "zip"
            | "gz"
            | "tar"
            | "exe"
            | "dmg"
            | "sqlite"
            | "db"
    ) {
        return Err("Not a text file".into());
    }
    let mut file = existing(root, path)?;
    let before = file.metadata().map_err(err)?;
    if !before.is_file() {
        return Err("Not a regular file".into());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(most_bytes(path) + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > most_bytes(path) {
        return Err(too_large(most_bytes(path)));
    }
    if !same_revision(&before, &file.metadata().map_err(err)?)
        || !same_revision(&before, &existing(root, path)?.metadata().map_err(err)?)
    {
        return Err("File changed during read".into());
    }
    if bytes.contains(&0) {
        return Err("Not a UTF-8 text file".into());
    }
    let content = String::from_utf8(bytes).map_err(|_| "Not a UTF-8 text file")?;
    if contains_secret(&content) {
        return Err("File contains private credentials".into());
    }
    Ok(content)
}

/// Snapshot an opened file into private staging and retain its identity and revision.
pub(in crate::client) struct RenderSource {
    path: String,
    metadata: fs::Metadata,
}

fn same_revision(a: &fs::Metadata, b: &fs::Metadata) -> bool {
    a.is_file()
        && b.is_file()
        && a.nlink() == 1
        && b.nlink() == 1
        && a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.len() == b.len()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}

pub(in crate::client) fn stage_render_source(
    root: &Path,
    path: &str,
    dest: &Path,
    max_bytes: Option<u64>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<RenderSource, String> {
    let mut source = existing(root, path)?;
    let metadata = source.metadata().map_err(err)?;
    if !metadata.is_file() {
        return Err("Not a regular file".into());
    }
    if max_bytes.is_some_and(|max| metadata.len() > max) {
        return Err("File is too large".into());
    }
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(err)?;
    let mut buffer = [0u8; 65536];
    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Render cancelled".into());
        }
        let n = source.read(&mut buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n]).map_err(err)?;
        if max_bytes.is_some_and(|max| out.metadata().map(|m| m.len() > max).unwrap_or(true)) {
            return Err("File is too large".into());
        }
    }
    if !same_revision(&metadata, &source.metadata().map_err(err)?)
        || out.metadata().map_err(err)?.len() != metadata.len()
    {
        return Err("Source changed during render".into());
    }
    let staged = RenderSource {
        path: path.into(),
        metadata,
    };
    verify_render_source(root, &staged)?;
    Ok(staged)
}

fn verify_render_source(root: &Path, source: &RenderSource) -> Result<(), String> {
    let current = existing(root, &source.path)?.metadata().map_err(err)?;
    if !same_revision(&source.metadata, &current) {
        return Err("Source changed during render".into());
    }
    Ok(())
}

/// Publish through a pinned root descriptor with exclusive destination creation.
pub(in crate::client) fn publish_render(
    root: &Path,
    path: &str,
    output: &Path,
    sources: &[RenderSource],
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let (dir, leaf) = parent(root, path)?;
    let temp = format!(".rushdino-render-{}.tmp", uuid::Uuid::new_v4());
    let mut dest = open_at(&dir, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let result = (|| {
        let mut source = File::open(output).map_err(err)?;
        let mut buffer = [0u8; 65536];
        loop {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("Render cancelled".into());
            }
            let n = source.read(&mut buffer).map_err(err)?;
            if n == 0 {
                break;
            }
            dest.write_all(&buffer[..n]).map_err(err)?;
        }
        dest.sync_all().map_err(err)?;
        for source in sources {
            verify_render_source(root, source)?;
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Render cancelled".into());
        }
        rename_exclusive(&dir, &temp, &dir, leaf)
    })();
    if result.is_err() {
        unlink_file_at(&dir, &temp);
    }
    result
}

fn checked_parent<'a>(
    root: &Path,
    path: &'a str,
    expected_parent: Option<(&str, &str)>,
) -> Result<(File, &'a str), String> {
    if let Some((folder, expected)) = expected_parent {
        let child = path
            .strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .ok_or("Invalid parent path")?;
        let mut d = dir(root, &parts(folder)?)?;
        if id(&d.metadata().map_err(err)?) != expected {
            return Err("The destination folder changed".into());
        }
        let components = parts(child)?;
        let (leaf, nested) = components.split_last().ok_or("Missing file name")?;
        for segment in nested {
            d = open_at(&d, segment, libc::O_RDONLY | libc::O_DIRECTORY)?;
        }
        Ok((d, *leaf))
    } else {
        parent(root, path)
    }
}

pub(in crate::client) fn folder_output(
    root: &Path,
    path: &str,
    expected_parent: Option<(&str, &str)>,
    create: bool,
) -> Result<(String, u64, String, bool), String> {
    let (d, leaf) = checked_parent(root, path, expected_parent)?;
    if create {
        mkdir_at(&d, &name(leaf)?, 0o755).map_err(err)?;
    }
    let folder = open_at(&d, leaf, libc::O_RDONLY | libc::O_DIRECTORY)?;
    let m = folder.metadata().map_err(err)?;
    Ok((id(&m), m.len(), revision(&m), false))
}

pub(in crate::client) fn create_bytes_identified(
    root: &Path,
    path: &str,
    bytes: impl AsRef<[u8]>,
    expected_parent: Option<(&str, &str)>,
) -> Result<(String, TreeEntry), String> {
    let (d, leaf) = checked_parent(root, path, expected_parent)?;
    let mut f = open_at(&d, leaf, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    if let Err(e) = f.write_all(bytes.as_ref()).and_then(|_| f.sync_all()) {
        unlink_file_at(&d, leaf);
        return Err(err(e));
    }
    Ok((id(&f.metadata().map_err(err)?), entry(path, &f)?))
}

pub(in crate::client) fn write(
    root: &Path,
    path: &str,
    content: impl AsRef<[u8]>,
    modified_at: Option<&str>,
) -> Result<TreeEntry, String> {
    let content = content.as_ref();
    if content.len() as u64 > most_saved(path) {
        return Err("File is too large".into());
    }
    let _lock = IO.lock().map_err(err)?;
    let expected = modified_at.ok_or("A revision is required to save")?;
    let old = existing(root, path)?;
    let before = old.metadata().map_err(err)?;
    if !before.is_file() || revision(&before) != expected {
        return Err("File changed; reload before saving".into());
    }
    let (d, leaf) = parent(root, path)?;
    let temp = format!(".rushdino-{}.tmp", uuid::Uuid::new_v4());
    let mut f = open_at(&d, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let result = (|| {
        f.set_permissions(fs::Permissions::from_mode(before.mode() & 0o777))
            .map_err(err)?;
        f.write_all(content).map_err(err)?;
        f.sync_all().map_err(err)?;
        // A save in the same clock tick as the change it replaces would keep that revision,
        // so a later save from the old revision would pass the check; move it one tick on.
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before, expected)?;
        }
        let current = open_at(&d, leaf, libc::O_RDONLY)?.metadata().map_err(err)?;
        if current.ino() != before.ino()
            || current.dev() != before.dev()
            || revision(&current) != expected
        {
            return Err("File changed; reload before saving".into());
        }
        rename_at(&d, &temp, &d, leaf)?;
        entry(path, &f)
    })();
    if result.is_err() {
        unlink_file_at(&d, &temp);
    }
    result
}

/// Atomically overwrite a file without checking its previous modification time.
pub(in crate::client) fn write_force(
    root: &Path,
    path: &str,
    content: impl AsRef<[u8]>,
) -> Result<TreeEntry, String> {
    let content = content.as_ref();
    if content.len() as u64 > most_saved(path) {
        return Err("File is too large".into());
    }
    let _lock = IO.lock().map_err(err)?;
    let (d, leaf) = parent(root, path)?;
    let before = match open_at(&d, leaf, libc::O_RDONLY) {
        Ok(old) => {
            let m = old.metadata().map_err(err)?;
            if !m.is_file() || m.nlink() > 1 {
                return Err("Unsupported file or hard link".into());
            }
            m
        }
        Err(_) => {
            let c = name(leaf)?;
            return match mode_at(&d, &c) {
                Ok(_) => Err("Unsupported file or hard link".into()),
                Err(e) => Err(io_err(e)),
            };
        }
    };
    let expected = revision(&before);
    let temp = format!(".rushdino-{}.tmp", uuid::Uuid::new_v4());
    let mut f = open_at(&d, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let result = (|| {
        f.set_permissions(fs::Permissions::from_mode(before.mode() & 0o777))
            .map_err(err)?;
        f.write_all(content).map_err(err)?;
        f.sync_all().map_err(err)?;
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before, &expected)?;
        }
        rename_at(&d, &temp, &d, leaf)?;
        entry(path, &f)
    })();
    if result.is_err() {
        unlink_file_at(&d, &temp);
    }
    result
}

pub(in crate::client) fn create_folder(root: &Path, path: &str) -> Result<TreeEntry, String> {
    let (d, leaf) = parent(root, path)?;
    let c = name(leaf)?;
    mkdir_at(&d, &c, 0o755).map_err(err)?;
    entry(
        path,
        &open_at(&d, leaf, libc::O_RDONLY | libc::O_DIRECTORY)?,
    )
}

pub(in crate::client) fn trash(root: &Path, path: &str) -> Result<(), String> {
    let _lock = IO.lock().map_err(err)?;
    let _ = existing(root, path)?;
    let (source, leaf) = parent(root, path)?;
    let root = root_fd(root)?;
    if let Err(e) = mkdir_at(&root, c".rushdino-local-trash", 0o700)
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(err(e));
    }
    let bin = open_at(
        &root,
        ".rushdino-local-trash",
        libc::O_RDONLY | libc::O_DIRECTORY,
    )?;
    rename_at(
        &source,
        leaf,
        &bin,
        &format!("{}-{leaf}", uuid::Uuid::new_v4()),
    )
}

fn frames(d: &File, prefix: &str, page: &str) -> Result<Vec<CanvasFrame>, String> {
    let mut result = Vec::new();
    for n in entries(d)? {
        let Some((stem, ext)) = n.rsplit_once('.') else {
            continue;
        };
        let kind = match ext.to_ascii_lowercase().as_str() {
            "svg" => FrameKind::Svg,
            "html" => FrameKind::Html,
            _ => continue,
        };
        let Ok(f) = open_at(d, &n, libc::O_RDONLY) else {
            continue;
        };
        let m = f.metadata().map_err(err)?;
        if !m.is_file() || m.nlink() > 1 {
            continue;
        }
        result.push(CanvasFrame {
            path: format!("{prefix}/{n}"),
            page: page.into(),
            name: stem.into(),
            kind,
            bytes: m.len(),
            modified_at: Some(revision(&m)),
        });
    }
    Ok(result)
}

pub(in crate::client) fn canvas(root: &Path, path: &str) -> Result<CanvasDetail, String> {
    let d = existing(root, path)?;
    let m = d.metadata().map_err(err)?;
    if !m.is_dir() || !kind(path, &m).holds_frames() {
        return Err("Not a canvas".into());
    }
    let mut pages = Vec::new();
    let root_frames = frames(&d, path, "Frames")?;
    if !root_frames.is_empty() {
        pages.push(CanvasPage {
            folder: String::new(),
            name: "Frames".into(),
            frames: root_frames,
        });
    }
    for n in entries(&d)? {
        let Ok(sub) = open_at(&d, &n, libc::O_RDONLY | libc::O_DIRECTORY) else {
            continue;
        };
        let list = frames(&sub, &format!("{path}/{n}"), &n)?;
        if !list.is_empty() {
            pages.push(CanvasPage {
                folder: n.clone(),
                name: n,
                frames: list,
            });
        }
    }
    Ok(CanvasDetail {
        path: path.into(),
        pages,
        index: Default::default(),
        deck: None,
    })
}

/// Metadata from the verified open file, without reading its contents.
pub(in crate::client) fn inspect(root: &Path, path: &str) -> Result<(String, u64, String), String> {
    let (id, size, revision, is_file) = inspect_created(root, path)?;
    if !is_file {
        return Err("Not a regular file".into());
    }
    Ok((id, size, revision))
}

/// Identity and revision of a created file or directory, opened without following links.
pub(in crate::client) fn inspect_created(
    root: &Path,
    path: &str,
) -> Result<(String, u64, String, bool), String> {
    let f = existing(root, path)?;
    let m = f.metadata().map_err(err)?;
    Ok((id(&m), m.len(), revision(&m), m.is_file()))
}

fn copy_into(source: &File, target: &File, leaf: &str, depth: usize) -> Result<(), String> {
    if depth > 128 {
        return Err("Import nesting is too deep".into());
    }
    let meta = source.metadata().map_err(err)?;
    if meta.is_dir() {
        mkdir_at(target, &name(leaf)?, 0o755).map_err(err)?;
        let dest = open_at(target, leaf, libc::O_RDONLY | libc::O_DIRECTORY)?;
        for child in entries(source)? {
            let component = name(&child)?;
            let mode = mode_at(source, &component).map_err(err)?;
            if !matches!(mode & libc::S_IFMT, libc::S_IFDIR | libc::S_IFREG) {
                continue;
            }
            let f = open_at(source, &child, libc::O_RDONLY)?;
            let m = f.metadata().map_err(err)?;
            if m.is_dir() || (m.is_file() && m.nlink() == 1) {
                copy_into(&f, &dest, &child, depth + 1)?;
            }
        }
    } else if meta.is_file() && meta.nlink() == 1 {
        let mut input = source.try_clone().map_err(err)?;
        let mut output = open_at(target, leaf, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
        let copied = std::io::copy(&mut input, &mut output).map_err(err)?;
        output.sync_all().map_err(err)?;
        let after = source.metadata().map_err(err)?;
        if copied != meta.len() || revision(&after) != revision(&meta) || after.len() != copied {
            return Err("Source changed during import".into());
        }
    } else {
        return Err("Unsupported import source".into());
    }
    Ok(())
}

/// Publishes a complete copy in one rename. Never exposes a short one in the tree.
fn copy_whole(source: &File, target: &File, leaf: &str) -> Result<(), String> {
    let stage = format!(".rushdino-import-{}", uuid::Uuid::new_v4());
    let staged = copy_into(source, target, &stage, 0)
        .and_then(|()| rename_exclusive(target, &stage, target, leaf));
    // An interrupted directory copy stays hidden for manual recovery.
    if staged.is_err() && source.metadata().map_err(err)?.is_file() {
        unlink_file_at(target, &stage);
    }
    staged
}

/// Puts another file or folder like the one at `path` at `to`, where nothing is yet. What is
/// private in a folder is not copied.
pub(in crate::client) fn copy(root: &Path, path: &str, to: &str) -> Result<(), String> {
    let source = existing(root, path)?;
    let (target, leaf) = parent(root, to)?;
    copy_whole(&source, &target, leaf)
}

/// Copy explicit local sources into a folder, choosing a new name for collisions.
pub(in crate::client) fn import(
    root: &Path,
    folder: &str,
    sources: &[PathBuf],
) -> Result<Vec<String>, String> {
    let target = dir(root, &parts(folder)?)?;
    let mut imported = Vec::new();
    for source in sources {
        let leaf = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid import name")?;
        if !visible(leaf) {
            return Err("Cannot import private files".into());
        }
        let f = File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(source)
            .map_err(err)?;
        let meta = f.metadata().map_err(err)?;
        if meta.is_dir() {
            let source_path = source.canonicalize().map_err(err)?;
            let target_path = resolve(root, folder)?;
            if target_path.starts_with(&source_path) {
                return Err("Cannot import a folder into itself".into());
            }
        }
        if !(meta.is_dir() || (meta.is_file() && meta.nlink() == 1)) {
            return Err("Unsupported import source".into());
        }
        let (stem, ext) = leaf.rsplit_once('.').map_or((leaf, ""), |(a, b)| (a, b));
        let mut chosen = leaf.to_owned();
        for suffix in 2..10000 {
            let c = name(&chosen)?;
            match mode_at(&target, &c) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(err(e)),
            }
            chosen = if ext.is_empty() {
                format!("{stem} {suffix}")
            } else {
                format!("{stem} {suffix}.{ext}")
            };
        }
        copy_whole(&f, &target, &chosen)?;
        imported.push(if folder.is_empty() {
            chosen
        } else {
            format!("{folder}/{chosen}")
        });
    }
    Ok(imported)
}

/// Rename or move an entry without overwriting an existing destination.
pub(in crate::client) fn rename(root: &Path, path: &str, to: &str) -> Result<TreeEntry, String> {
    let _lock = IO.lock().map_err(err)?;
    let _source = existing(root, path)?;
    let (a, old) = parent(root, path)?;
    let (b, new) = parent(root, to)?;
    rename_exclusive(&a, old, &b, new)?;
    entry(to, &existing(root, to)?)
}

fn rename_exclusive(a: &File, old: &str, b: &File, new: &str) -> Result<(), String> {
    let old = name(old)?;
    let new = name(new)?;
    #[cfg(target_os = "macos")]
    // SAFETY: Both directories and CStrings live through the call. RENAME_EXCL
    // asks macOS to reject an existing destination atomically.
    let rc = unsafe {
        libc::renameatx_np(
            a.as_raw_fd(),
            old.as_ptr(),
            b.as_raw_fd(),
            new.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    // SAFETY: renameat2 borrows both open directory fds and NUL-terminated
    // names. RENAME_NOREPLACE is a valid stand-alone Linux flag.
    let rc = unsafe {
        libc::renameat2(
            a.as_raw_fd(),
            old.as_ptr(),
            b.as_raw_fd(),
            new.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let rc = -1;
    if rc != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Physical identity used to reconcile atomic replacements in the local catalog.
pub(in crate::client) fn identity(root: &Path, path: &str) -> Result<String, String> {
    Ok(id(&existing(root, path)?.metadata().map_err(err)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_copy_variable_length_names_and_reopen_the_directory()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let dir = File::open(root.path())?;
        let names = [1, 8, 73, 255].map(|len| "x".repeat(len));
        for name in &names {
            File::create(root.path().join(name))?;
        }
        for scan in 1..=2 {
            let found = entries(&dir)?;
            if found != names {
                return Err(format!("unexpected names on directory scan {scan}: {found:?}").into());
            }
        }
        Ok(())
    }

    #[test]
    fn import_rejects_an_overlong_collision_name_before_staging()
    -> Result<(), Box<dyn std::error::Error>> {
        let source = tempfile::tempdir()?;
        let target = tempfile::tempdir()?;
        let root = target.path().canonicalize()?;
        let name = "x".repeat(255);
        let folder = source.path().join(&name);
        fs::create_dir(&folder)?;
        fs::create_dir(root.join(name))?;
        // The collision suffix would exceed the component limit. No copy should start.
        if import(&root, "", &[folder]).is_ok() {
            return Err("import accepted an overlong destination name".into());
        }
        let entries = fs::read_dir(root)?.collect::<std::io::Result<Vec<_>>>()?;
        if entries.len() != 1 {
            return Err(format!("import left staging files behind: {entries:?}").into());
        }
        Ok(())
    }
}
