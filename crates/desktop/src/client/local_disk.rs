//! Owner-selected local Space storage. All disk operations traverse directories by descriptor.
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::models::canvas::{CanvasDetail, CanvasFrame, CanvasPage, FrameKind};
use crate::models::spaces::{FileBody, FileContent, FileKind, NewFileKind, TreeEntry};
use chrono::{DateTime, SecondsFormat, Utc};
use sha2::{Digest, Sha256};

const MAX_BYTES: u64 = 1024 * 1024;
static IO: Mutex<()> = Mutex::new(());

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn name(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(err)
}
fn visible(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    !s.is_empty()
        && !s.starts_with('.')
        && !matches!(
            lower.as_str(),
            "node_modules"
                | "vendor"
                | "target"
                | "__pycache__"
                | "cache"
                | "caches"
                | "credentials"
                | "credentials.json"
                | "secrets"
                | "secret"
                | "password"
                | "passwords"
                | "secrets.json"
                | "id_rsa"
                | "id_ed25519"
        )
        && ![
            "credentials.",
            "secrets.",
            "secret.",
            "password.",
            "passwords.",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        && !lower.ends_with(".pem")
        && !lower.ends_with(".key")
        && !lower.ends_with(".p12")
        && !lower.ends_with(".pfx")
}
fn parts(path: &str) -> Result<Vec<&str>, String> {
    if path == "@local" {
        return Ok(vec![]);
    }
    let rest = path
        .strip_prefix("@local/")
        .ok_or("Expected a local path")?;
    let parts: Vec<_> = rest.split('/').collect();
    if parts
        .iter()
        .any(|p| *p == "." || *p == ".." || !visible(p) || p.contains('\\') || p.contains('\0'))
    {
        return Err("Invalid or private local path".into());
    }
    Ok(parts)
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
        return Err(err(std::io::Error::last_os_error()));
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
        let s = match raw.to_str() {
            Ok(s) => s,
            Err(e) => {
                unsafe {
                    libc::closedir(stream);
                }
                return Err(err(e));
            }
        };
        if visible(s) {
            out.push(s.to_owned());
        }
    }
    unsafe {
        libc::closedir(stream);
    }
    out.sort();
    Ok(out)
}
fn revision(m: &fs::Metadata) -> String {
    DateTime::<Utc>::from(m.modified().unwrap_or(std::time::UNIX_EPOCH))
        .to_rfc3339_opts(SecondsFormat::Nanos, true)
}
/// Sets `f`'s modification time one nanosecond after `before`'s, leaving its access time.
fn past(f: &File, before: &fs::Metadata) -> Result<(), String> {
    let (sec, nsec) = match before.mtime_nsec() {
        n if n >= 999_999_999 => (before.mtime() + 1, 0),
        n => (before.mtime(), n + 1),
    };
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
fn kind(path: &str, m: &fs::Metadata) -> FileKind {
    if m.is_dir() {
        if path.to_ascii_lowercase().ends_with(".canvas") {
            FileKind::Canvas
        } else {
            FileKind::Folder
        }
    } else {
        FileKind::from_name(path)
    }
}
fn entry(path: &str, f: &File) -> Result<TreeEntry, String> {
    let m = f.metadata().map_err(err)?;
    let k = kind(path, &m);
    Ok(TreeEntry {
        path: path.into(),
        kind: k,
        size: m.is_file().then_some(m.len()),
        modified_at: Some(revision(&m)),
        child_count: if k == FileKind::Folder {
            Some(entries(f)?.len() as u64)
        } else {
            None
        },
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
    if depth > 128 {
        return Err("Local folder nesting is too deep".into());
    }
    for n in entries(dir)? {
        let c = name(&n)?;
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
            return Err(err(std::io::Error::last_os_error()));
        }
        let stat = unsafe { stat.assume_init() };
        if !matches!(stat.st_mode & libc::S_IFMT, libc::S_IFREG | libc::S_IFDIR) {
            continue;
        }
        let f = open_at(dir, &n, libc::O_RDONLY)?;
        let m = f.metadata().map_err(err)?;
        if !(m.is_file() || m.is_dir()) || (m.is_file() && m.nlink() > 1) {
            continue;
        }
        let path = format!("{prefix}/{n}");
        let e = entry(&path, &f)?;
        out.push(serde_json::json!({"id": id(&m), "path": path, "kind": e.kind, "size": e.size, "modifiedAt": e.modified_at, "childCount": e.child_count}));
        if e.kind == FileKind::Folder {
            walk(&f, &path, out, depth + 1)?;
        }
    }
    Ok(())
}
pub(super) fn scan(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    let mut out = Vec::new();
    walk(&root_fd(root)?, "@local", &mut out, 0)?;
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(out)
}
pub(super) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    let _verified = existing(root, path)?;
    let mut resolved = root.to_path_buf();
    for p in parts(path)? {
        resolved.push(p);
    }
    Ok(resolved)
}
pub(super) fn read(root: &Path, path: &str) -> Result<FileContent, String> {
    let mut file = existing(root, path)?;
    let m = file.metadata().map_err(err)?;
    if !m.is_file() {
        return Err("Not a regular file".into());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let truncated = bytes.len() as u64 > MAX_BYTES;
    bytes.truncate(MAX_BYTES as usize);
    let content = if bytes.contains(&0) {
        None
    } else {
        String::from_utf8(bytes).ok()
    };
    Ok(FileContent {
        kind: kind(path, &m),
        file: FileBody {
            path: path.into(),
            size: m.len(),
            binary: content.is_none(),
            truncated,
            content,
            knowledge_revision: None,
            modified_at: Some(revision(&m)),
        },
    })
}
/// Read bounded text for a bot without exposing private paths, links, or binary data.
pub(super) fn read_for_bot(root: &Path, path: &str) -> Result<String, String> {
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
        .take(32769)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > 32768 {
        return Err("File exceeds 32768 bytes".into());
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
fn contains_secret(content: &str) -> bool {
    content.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key-----") {
            return true;
        }
        if lower.contains("bearer ") {
            return true;
        }
        let Some((key, value)) = lower.split_once(['=', ':']) else {
            return false;
        };
        let key = key.trim().trim_matches(['"', '\'']);
        let value = value.trim().trim_matches(['"', '\'', ',', ';']);
        !value.is_empty()
            && (key.contains("api_key")
                || key.contains("api-key")
                || key.contains("apikey")
                || key.contains("token")
                || key.contains("secret_key")
                || key.contains("client_secret")
                || key.contains("password"))
    })
}

/// Snapshot an opened file into private staging and retain its identity and revision.
pub(super) struct RenderSource {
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
pub(super) fn stage_render_source(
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
pub(super) fn verify_render_source(root: &Path, source: &RenderSource) -> Result<(), String> {
    let current = existing(root, &source.path)?.metadata().map_err(err)?;
    if !same_revision(&source.metadata, &current) {
        return Err("Source changed during render".into());
    }
    Ok(())
}
/// Publish through a pinned root descriptor with exclusive destination creation.
pub(super) fn publish_render(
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

fn create_bytes(root: &Path, path: &str, text: &str) -> Result<TreeEntry, String> {
    let (d, leaf) = parent(root, path)?;
    let mut f = open_at(&d, leaf, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    if let Err(e) = f.write_all(text.as_bytes()).and_then(|_| f.sync_all()) {
        let c = name(leaf)?;
        unsafe {
            libc::unlinkat(d.as_raw_fd(), c.as_ptr(), 0);
        }
        return Err(err(e));
    }
    entry(path, &f)
}
pub(super) fn write(
    root: &Path,
    path: &str,
    content: &str,
    modified_at: Option<&str>,
) -> Result<TreeEntry, String> {
    if content.len() as u64 > MAX_BYTES {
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
        f.write_all(content.as_bytes()).map_err(err)?;
        f.sync_all().map_err(err)?;
        // A save in the same clock tick as the change it replaces would keep that revision,
        // so a later save from the old revision would pass the check; move it one tick on.
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before)?;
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
pub(super) fn create_folder(root: &Path, path: &str) -> Result<TreeEntry, String> {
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
pub(super) fn create_file(root: &Path, path: &str, k: NewFileKind) -> Result<TreeEntry, String> {
    let leaf = parts(path)?.last().ok_or("Invalid path")?.to_string();
    let title = leaf.rsplit_once('.').map_or(leaf.as_str(), |(s, _)| s);
    match k {
        NewFileKind::Canvas => { if !leaf.to_ascii_lowercase().ends_with(".canvas") { return Err("Canvas must end in .canvas".into()); } create_folder(root, path) }
        NewFileKind::SvgFrame => create_bytes(root, path, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"960\" height=\"640\" viewBox=\"0 0 960 640\">\n</svg>\n"),
        NewFileKind::File => create_bytes(root, path, ""),
        NewFileKind::Doc => create_bytes(root, path, &format!("# {title}\n")),
        NewFileKind::Song => create_bytes(root, path, &format!("{}\n", serde_json::to_string_pretty(&serde_json::json!({"format":"rushdino.song","version":1,"title":title,"language":"vi","key":"C major","meter":"4/4","tempo":90,"sections":[],"notes":[],"chords":[],"style":null,"tracks":[{"part":"melody","instrument":0,"volume":1.0,"mute":false,"solo":false}]})).map_err(err)?)),
        NewFileKind::Video => create_bytes(root, path, &serde_json::to_string_pretty(&rushdino_video::Project::new(title)).map_err(err)?),
    }
}
pub(super) fn trash(root: &Path, path: &str) -> Result<(), String> {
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
pub(super) fn canvas(root: &Path, path: &str) -> Result<CanvasDetail, String> {
    let d = existing(root, path)?;
    let m = d.metadata().map_err(err)?;
    if !m.is_dir() || kind(path, &m) != FileKind::Canvas {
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
    })
}

/// Metadata from the verified open file, without reading its contents.
pub(super) fn inspect(root: &Path, path: &str) -> Result<(String, u64, String), String> {
    let (id, size, revision, is_file) = inspect_created(root, path)?;
    if !is_file {
        return Err("Not a regular file".into());
    }
    Ok((id, size, revision))
}

/// Identity and revision of a created file or directory, opened without following links.
pub(super) fn inspect_created(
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
/// Copy explicit local sources into a folder, choosing a new name for collisions.
pub(super) fn import(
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
        // Publish a complete item in one rename. Never expose a short copy in the tree.
        let stage = format!(".rushdino-import-{}", uuid::Uuid::new_v4());
        let staged = copy_into(&f, &target, &stage, 0)
            .and_then(|()| rename_exclusive(&target, &stage, &target, &chosen));
        if let Err(error) = staged {
            // An interrupted directory copy stays hidden for manual recovery.
            if meta.is_file() {
                let name = name(&stage)?;
                unsafe {
                    libc::unlinkat(target.as_raw_fd(), name.as_ptr(), 0);
                }
            }
            return Err(error);
        }
        imported.push(format!("{folder}/{chosen}"));
    }
    Ok(imported)
}

/// Export only after an explicit user request; the destination must not exist.
pub(super) fn export(root: &Path, path: &str, destination: &Path) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut source = existing(root, path)?;
    let before = source.metadata().map_err(err)?;
    if !before.is_file() {
        return Err("Not a regular file".into());
    }
    if before.len() > super::uploads::MAX_TOTAL_BYTES {
        return Err("This file exceeds the 4 GiB upload limit".into());
    }
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(destination)
        .map_err(err)?;
    let result = (|| {
        std::io::copy(&mut source, &mut out).map_err(err)?;
        out.sync_all().map_err(err)?;
        let after = source.metadata().map_err(err)?;
        if before.len() != after.len()
            || before.mtime() != after.mtime()
            || before.mtime_nsec() != after.mtime_nsec()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err("File changed during export".into());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}
/// Rename or move an entry without overwriting an existing destination.
pub(super) fn rename(root: &Path, path: &str, to: &str) -> Result<TreeEntry, String> {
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
pub(super) fn identity(root: &Path, path: &str) -> Result<String, String> {
    Ok(id(&existing(root, path)?.metadata().map_err(err)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bot_reads_bounded_text_and_rejects_private_and_links() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::write(t.path().join("ok.txt"), vec![b'a'; 32768]).unwrap();
        assert_eq!(
            read_for_bot(t.path(), "@local/ok.txt").unwrap().len(),
            32768
        );
        fs::write(t.path().join("ok.txt"), vec![b'a'; 32769]).unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("ok.txt"), [0xff]).unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("ok.txt"), "API_KEY=abc123").unwrap();
        assert!(read_for_bot(t.path(), "@local/ok.txt").is_err());
        fs::write(t.path().join("movie.mp4"), "text").unwrap();
        assert!(read_for_bot(t.path(), "@local/movie.mp4").is_err());
        fs::write(t.path().join("secret.txt"), "private").unwrap();
        assert!(read_for_bot(t.path(), "@local/secret.txt").is_err());
        std::os::unix::fs::symlink(t.path().join("secret.txt"), t.path().join("link.txt")).unwrap();
        assert!(read_for_bot(t.path(), "@local/link.txt").is_err());
    }
    #[test]
    fn render_publication_rejects_changed_sources_and_existing_output() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let staging = tempfile::tempdir().unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        fs::write(t.path().join("source.mp4"), "original").unwrap();
        let source = stage_render_source(
            t.path(),
            "@local/source.mp4",
            &staging.path().join("source"),
            None,
            &cancel,
        )
        .unwrap();
        let output = staging.path().join("result");
        fs::write(&output, "result").unwrap();
        fs::write(t.path().join("source.mp4"), "changed").unwrap();
        assert!(
            publish_render(t.path(), "@local/Render.mp4", &output, &[source], &cancel).is_err()
        );
        assert!(!t.path().join("Render.mp4").exists());
        fs::write(t.path().join("Render.mp4"), "keep").unwrap();
        assert!(publish_render(t.path(), "@local/Render.mp4", &output, &[], &cancel).is_err());
        assert_eq!(
            fs::read_to_string(t.path().join("Render.mp4")).unwrap(),
            "keep"
        );
    }
    #[test]
    fn scan_filters_and_canvas_is_atomic() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::create_dir(t.path().join("Art.canvas")).unwrap();
        fs::write(t.path().join("Art.canvas/Frame.svg"), "<svg/>").unwrap();
        fs::write(t.path().join(".env"), "secret").unwrap();
        fs::write(t.path().join("password.pem"), "secret").unwrap();
        fs::write(t.path().join("credentials.toml"), "secret").unwrap();
        fs::create_dir(t.path().join("docs")).unwrap();
        fs::write(t.path().join("docs/hello.md"), "hello").unwrap();
        std::os::unix::fs::symlink("/etc", t.path().join("link")).unwrap();
        let found = scan(t.path()).unwrap();
        let paths: Vec<_> = found.iter().map(|x| x["path"].as_str().unwrap()).collect();
        assert_eq!(
            paths,
            ["@local/Art.canvas", "@local/docs", "@local/docs/hello.md"]
        );
        assert!(resolve(t.path(), "@local/link/passwd").is_err());
        assert!(resolve(t.path(), "@local/../etc").is_err());
        assert_eq!(
            canvas(t.path(), "@local/Art.canvas").unwrap().pages[0]
                .frames
                .len(),
            1
        );
        assert_eq!(scan(t.path()).unwrap(), found);
    }
    #[test]
    fn saves_conflict_and_trash_is_recoverable() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        create_file(t.path(), "@local/a.md", NewFileKind::Doc).unwrap();
        let revision = read(t.path(), "@local/a.md")
            .unwrap()
            .file
            .modified_at
            .unwrap();
        write(t.path(), "@local/a.md", "new", Some(&revision)).unwrap();
        assert!(write(t.path(), "@local/a.md", "stale", Some(&revision)).is_err());
        assert_eq!(
            read(t.path(), "@local/a.md")
                .unwrap()
                .file
                .content
                .as_deref(),
            Some("new")
        );
        trash(t.path(), "@local/a.md").unwrap();
        assert!(!t.path().join("a.md").exists());
        assert_eq!(
            fs::read_dir(t.path().join(".rushdino-local-trash"))
                .unwrap()
                .count(),
            1
        );
    }
    #[test]
    fn rename_and_export_do_not_overwrite() {
        let t = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::write(t.path().join("a.txt"), "source").unwrap();
        fs::write(t.path().join("b.txt"), "existing").unwrap();
        let id_before = identity(t.path(), "@local/a.txt").unwrap();
        assert!(rename(t.path(), "@local/a.txt", "@local/b.txt").is_err());
        rename(t.path(), "@local/a.txt", "@local/c.txt").unwrap();
        assert_eq!(identity(t.path(), "@local/c.txt").unwrap(), id_before);
        assert!(export(t.path(), "@local/c.txt", &t.path().join("b.txt")).is_err());
        export(t.path(), "@local/c.txt", &t.path().join("copy.txt")).unwrap();
        assert_eq!(
            fs::read_to_string(t.path().join("copy.txt")).unwrap(),
            "source"
        );
        let root_link = t.path().with_extension("link");
        std::os::unix::fs::symlink(t.path(), &root_link).unwrap();
        assert!(scan(&root_link).is_err());
        fs::remove_file(root_link).unwrap();
    }
    #[test]
    fn import_collision_and_private_entries() {
        let source = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        let dest = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
        fs::create_dir(source.path().join("Folder")).unwrap();
        fs::write(source.path().join("Folder/good.txt"), "data").unwrap();
        fs::write(source.path().join("Folder/.env"), "private").unwrap();
        fs::create_dir(dest.path().join("Folder")).unwrap();
        assert_eq!(
            import(dest.path(), "@local", &[source.path().join("Folder")]).unwrap(),
            ["@local/Folder 2"]
        );
        assert!(dest.path().join("Folder 2/good.txt").exists());
        assert!(!dest.path().join("Folder 2/.env").exists());
        assert!(import(dest.path(), "@local", &[dest.path().to_path_buf()]).is_err());
    }
}
