//! Unix implementation of owner-selected local Space storage. All disk operations traverse
//! directories by file descriptor.
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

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
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(root.as_os_str());
    let path = CString::new(bytes).map_err(err)?;
    #[cfg(target_os = "macos")]
    let strict = libc::O_NOFOLLOW_ANY;
    #[cfg(not(target_os = "macos"))]
    let strict = libc::O_NOFOLLOW;
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | strict | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn open_at(dir: &File, part: &str, flags: i32) -> Result<File, String> {
    let c = name(part)?;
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
    Ok(unsafe { File::from_raw_fd(fd) })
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

fn entries(dir: &File) -> Result<Vec<String>, String> {
    // Open a separate directory description so repeated scans start at the beginning.
    let dot = name(".")?;
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            dot.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        unsafe {
            libc::close(fd);
        }
        return Err(err(std::io::Error::last_os_error()));
    }
    let mut out = Vec::new();
    loop {
        #[cfg(target_os = "macos")]
        let errno = unsafe { libc::__error() };
        #[cfg(not(target_os = "macos"))]
        let errno = unsafe { libc::__errno_location() };
        unsafe {
            *errno = 0;
        }
        let item = unsafe { libc::readdir(stream) };
        if item.is_null() {
            let code = unsafe { *errno };
            if code != 0 {
                unsafe {
                    libc::closedir(stream);
                }
                return Err(err(std::io::Error::from_raw_os_error(code)));
            }
            break;
        }
        let raw = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) };
        let Ok(s) = raw.to_str() else {
            continue;
        };
        if visible(s) {
            out.push(s.to_owned());
        }
    }
    unsafe {
        libc::closedir(stream);
    }
    out.sort();
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    out.retain(|s| seen.insert(s.to_lowercase()));
    Ok(out)
}

fn set_mtime(f: &File, sec: i64, nsec: i64) -> Result<(), String> {
    let times = [
        libc::timespec {
            tv_sec: 0,
            tv_nsec: libc::UTIME_OMIT,
        },
        libc::timespec {
            tv_sec: sec as libc::time_t,
            tv_nsec: nsec as _,
        },
    ];
    if unsafe { libc::futimens(f.as_raw_fd(), times.as_ptr()) } != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
}

/// Sets `f`'s modification time after `before`'s so `revision()` advances even on coarse filesystems.
fn past(f: &File, before: &fs::Metadata, expected: &str) -> Result<(), String> {
    let base_sec = before.mtime();
    let base_nsec = before.mtime_nsec().clamp(0, 999_999_999);
    for delta_ns in [1_i64, 1_000_000_i64, 1_000_000_000_i64] {
        let total = base_nsec + delta_ns;
        let sec = base_sec + total / 1_000_000_000;
        let nsec = total % 1_000_000_000;
        set_mtime(f, sec, nsec)?;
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
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                c.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            continue;
        }
        let stat = unsafe { stat.assume_init() };
        if !matches!(stat.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFDIR) {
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
    if result.is_err()
        && let Ok(c) = name(&temp)
    {
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), c.as_ptr(), 0);
        }
    }
    result
}

pub(in crate::client) fn create_bytes(
    root: &Path,
    path: &str,
    bytes: impl AsRef<[u8]>,
) -> Result<TreeEntry, String> {
    let (d, leaf) = parent(root, path)?;
    let mut f = open_at(&d, leaf, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    if let Err(e) = f.write_all(bytes.as_ref()).and_then(|_| f.sync_all()) {
        let c = name(leaf)?;
        unsafe {
            libc::unlinkat(d.as_raw_fd(), c.as_ptr(), 0);
        }
        return Err(err(e));
    }
    entry(path, &f)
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
        if unsafe { libc::fchmod(f.as_raw_fd(), (before.mode() & 0o777) as libc::mode_t) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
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
        let a = name(&temp)?;
        let b = name(leaf)?;
        if unsafe { libc::renameat(d.as_raw_fd(), a.as_ptr(), d.as_raw_fd(), b.as_ptr()) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        entry(path, &f)
    })();
    if result.is_err()
        && let Ok(c) = name(&temp)
    {
        unsafe {
            libc::unlinkat(d.as_raw_fd(), c.as_ptr(), 0);
        }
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
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            let rc = unsafe {
                libc::fstatat(
                    d.as_raw_fd(),
                    c.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            };
            if rc == 0 {
                return Err("Unsupported file or hard link".into());
            }
            return Err(io_err(std::io::Error::last_os_error()));
        }
    };
    let expected = revision(&before);
    let temp = format!(".rushdino-{}.tmp", uuid::Uuid::new_v4());
    let mut f = open_at(&d, &temp, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    let result = (|| {
        if unsafe { libc::fchmod(f.as_raw_fd(), (before.mode() & 0o777) as libc::mode_t) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        f.write_all(content).map_err(err)?;
        f.sync_all().map_err(err)?;
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before, &expected)?;
        }
        let a = name(&temp)?;
        let b = name(leaf)?;
        if unsafe { libc::renameat(d.as_raw_fd(), a.as_ptr(), d.as_raw_fd(), b.as_ptr()) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        entry(path, &f)
    })();
    if result.is_err()
        && let Ok(c) = name(&temp)
    {
        unsafe {
            libc::unlinkat(d.as_raw_fd(), c.as_ptr(), 0);
        }
    }
    result
}

pub(in crate::client) fn create_folder(root: &Path, path: &str) -> Result<TreeEntry, String> {
    let (d, leaf) = parent(root, path)?;
    let c = name(leaf)?;
    if unsafe { libc::mkdirat(d.as_raw_fd(), c.as_ptr(), 0o755) } != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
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
    let trash = name(".rushdino-local-trash")?;
    let rc = unsafe { libc::mkdirat(root.as_raw_fd(), trash.as_ptr(), 0o700) };
    if rc != 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::AlreadyExists {
        return Err(err(std::io::Error::last_os_error()));
    }
    let bin = open_at(
        &root,
        ".rushdino-local-trash",
        libc::O_RDONLY | libc::O_DIRECTORY,
    )?;
    let src = name(leaf)?;
    let dst = name(&format!("{}-{leaf}", uuid::Uuid::new_v4()))?;
    if unsafe {
        libc::renameat(
            source.as_raw_fd(),
            src.as_ptr(),
            bin.as_raw_fd(),
            dst.as_ptr(),
        )
    } != 0
    {
        return Err(err(std::io::Error::last_os_error()));
    }
    Ok(())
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
    let c = name(leaf)?;
    if meta.is_dir() {
        if unsafe { libc::mkdirat(target.as_raw_fd(), c.as_ptr(), 0o755) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        let dest = open_at(target, leaf, libc::O_RDONLY | libc::O_DIRECTORY)?;
        for child in entries(source)? {
            let mut raw = std::mem::MaybeUninit::<libc::stat>::uninit();
            let component = name(&child)?;
            if unsafe {
                libc::fstatat(
                    source.as_raw_fd(),
                    component.as_ptr(),
                    raw.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } != 0
            {
                return Err(err(std::io::Error::last_os_error()));
            }
            if !matches!(
                unsafe { raw.assume_init() }.st_mode & libc::S_IFMT,
                libc::S_IFDIR | libc::S_IFREG
            ) {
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
        let name = name(&stage)?;
        unsafe {
            libc::unlinkat(target.as_raw_fd(), name.as_ptr(), 0);
        }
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
        let raw = CString::new(std::os::unix::ffi::OsStrExt::as_bytes(source.as_os_str()))
            .map_err(err)?;
        let fd = unsafe {
            libc::open(
                raw.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        let f = unsafe { File::from_raw_fd(fd) };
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
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            let exists = unsafe {
                libc::fstatat(
                    target.as_raw_fd(),
                    c.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0;
            if !exists {
                break;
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
