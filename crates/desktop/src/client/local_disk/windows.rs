//! Windows implementation of owner-selected local Space storage.
//!
//! Traverses directories segment-by-segment, rejects NTFS reparse points/symlinks
//! and multi-link files via `GetFileInformationByHandle`, and uses `MoveFileExW`
//! for exclusive or atomic replacement after closing open handles.
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::models::canvas::{CanvasDetail, CanvasFrame, CanvasPage, FrameKind};
use crate::models::spaces::{FileBody, FileContent, FileKind, TreeEntry};
use sha2::{Digest, Sha256};

use super::{
    IO, MAX_SCAN_ENTRIES, contains_secret, err, io_err, kind, most_bytes, most_saved, parts,
    revision, start_of, too_large, visible,
};

const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_SHARING_VIOLATION: i32 = 32;

const FILE_READ_ATTRIBUTES: u32 = 0x0080;
const FILE_SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

#[repr(C)]
struct FileTime {
    low_date_time: u32,
    high_date_time: u32,
}

impl FileTime {
    fn as_u64(&self) -> u64 {
        ((self.high_date_time as u64) << 32) | (self.low_date_time as u64)
    }
}

#[repr(C)]
struct ByHandleFileInformation {
    file_attributes: u32,
    creation_time: FileTime,
    last_access_time: FileTime,
    last_write_time: FileTime,
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileInformationByHandle(handle: *mut c_void, info: *mut ByHandleFileInformation) -> i32;
    fn MoveFileExW(existing: *const u16, new_path: *const u16, flags: u32) -> i32;
}

#[derive(Clone, Copy)]
struct FileInfo {
    attrs: u32,
    device: u64,
    inode: u64,
    size: u64,
    nlink: u32,
    created_ft: u64,
    modified_ft: u64,
}

impl FileInfo {
    fn is_reparse(self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }

    fn is_dir(self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_DIRECTORY) != 0
    }

    fn is_file(self) -> bool {
        !self.is_dir() && !self.is_reparse()
    }
}

fn file_info(file: &File) -> Result<FileInfo, String> {
    let mut raw = std::mem::MaybeUninit::<ByHandleFileInformation>::uninit();
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), raw.as_mut_ptr()) };
    if ok == 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    let raw = unsafe { raw.assume_init() };
    Ok(FileInfo {
        attrs: raw.file_attributes,
        device: raw.volume_serial_number as u64,
        inode: ((raw.file_index_high as u64) << 32) | (raw.file_index_low as u64),
        size: ((raw.file_size_high as u64) << 32) | (raw.file_size_low as u64),
        nlink: raw.number_of_links,
        created_ft: raw.creation_time.as_u64(),
        modified_ft: raw.last_write_time.as_u64(),
    })
}

fn open_handle_nofollow(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(io_err)
}

fn open_file_read_nofollow(path: &Path) -> Result<(File, FileInfo), String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(io_err)?;
    let info = file_info(&file)?;
    if info.is_reparse() || info.is_dir() || info.nlink > 1 {
        return Err("Unsupported file or hard link".into());
    }
    Ok((file, info))
}

fn wide(path: &Path) -> Result<Vec<u16>, String> {
    let mut out = Vec::with_capacity(path.as_os_str().len() + 1);
    for unit in path.as_os_str().encode_wide() {
        if unit == 0 {
            return Err("Path contains NUL byte".into());
        }
        out.push(unit);
    }
    out.push(0);
    Ok(out)
}

fn move_file(src: &Path, dst: &Path, replace: bool) -> Result<(), String> {
    let src_w = wide(src)?;
    let dst_w = wide(dst)?;
    let flags = if replace {
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    } else {
        0
    };
    let mut last_err = None;
    for attempt in 0..5 {
        let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), flags) };
        if ok != 0 {
            return Ok(());
        }
        let io_error = std::io::Error::last_os_error();
        let retryable = matches!(
            io_error.raw_os_error(),
            Some(ERROR_SHARING_VIOLATION | ERROR_ACCESS_DENIED)
        );
        last_err = Some(io_error);
        if !retryable || attempt == 4 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10 << attempt));
    }
    Err(err(last_err.unwrap()))
}

pub(in crate::client) fn dir_identity(path: &Path) -> Result<(u64, u64), String> {
    let h = open_handle_nofollow(path)?;
    let info = file_info(&h)?;
    if info.is_reparse() || !info.is_dir() {
        return Err("Not a real directory".into());
    }
    Ok((info.device, info.inode))
}

fn verify_root(root: &Path) -> Result<FileInfo, String> {
    if !root.is_absolute() {
        return Err("Local root must be an absolute path".into());
    }
    let h = open_handle_nofollow(root)?;
    let info = file_info(&h)?;
    if info.is_reparse() || !info.is_dir() {
        return Err("Local root is not a real directory".into());
    }
    Ok(info)
}

fn walk_dir(root: &Path, components: &[&str]) -> Result<PathBuf, String> {
    verify_root(root)?;
    let mut current = root.to_path_buf();
    for p in components {
        current.push(p);
        let h = open_handle_nofollow(&current)?;
        let info = file_info(&h)?;
        if info.is_reparse() || !info.is_dir() {
            return Err("Not a real directory".into());
        }
    }
    Ok(current)
}

fn parent_dir<'a>(root: &Path, path: &'a str) -> Result<(PathBuf, &'a str), String> {
    let p = parts(path)?;
    let (last, ancestors) = p.split_last().ok_or("Cannot modify the local root")?;
    Ok((walk_dir(root, ancestors)?, last))
}

fn existing_path_and_info(
    root: &Path,
    path: &str,
) -> Result<(PathBuf, FileInfo, fs::Metadata), String> {
    let p = parts(path)?;
    if p.is_empty() {
        let h = open_handle_nofollow(root)?;
        let info = verify_root(root)?;
        let meta = h.metadata().map_err(err)?;
        return Ok((root.to_path_buf(), info, meta));
    }
    let (leaf, ancestors) = p.split_last().unwrap();
    let dir_path = walk_dir(root, ancestors)?;
    let full = dir_path.join(leaf);
    let h = open_handle_nofollow(&full)?;
    let info = file_info(&h)?;
    if info.is_reparse() || !(info.is_file() || info.is_dir()) || (info.is_file() && info.nlink > 1)
    {
        return Err("Unsupported file or hard link".into());
    }
    let meta = h.metadata().map_err(err)?;
    Ok((full, info, meta))
}

fn entries(dir: &Path) -> Result<Vec<String>, String> {
    let h = open_handle_nofollow(dir)?;
    let info = file_info(&h)?;
    if info.is_reparse() || !info.is_dir() {
        return Err("Not a real directory".into());
    }
    drop(h);
    let mut out = Vec::new();
    for item in fs::read_dir(dir).map_err(err)? {
        let Ok(item) = item else {
            continue;
        };
        let Ok(s) = item.file_name().into_string() else {
            continue;
        };
        if visible(&s) {
            out.push(s);
        }
    }
    out.sort();
    let mut seen = std::collections::HashSet::with_capacity(out.len());
    out.retain(|s| seen.insert(s.to_lowercase()));
    Ok(out)
}

/// Sets `f`'s modification time after `before`'s so `revision()` advances.
fn past(f: &File, before: &fs::Metadata, expected: &str) -> Result<(), String> {
    let before_mtime = before.modified().map_err(err)?;
    f.set_modified(before_mtime + Duration::from_nanos(100))
        .map_err(err)?;
    if revision(&f.metadata().map_err(err)?) == expected {
        f.set_modified(before_mtime + Duration::from_millis(1))
            .map_err(err)?;
    }
    Ok(())
}

fn entry(
    path: &str,
    _fs_path: &Path,
    info: &FileInfo,
    m: &fs::Metadata,
) -> Result<TreeEntry, String> {
    let k = kind(path, m);
    Ok(TreeEntry {
        path: path.into(),
        kind: k,
        size: info.is_file().then_some(m.len()),
        modified_at: Some(revision(m)),
        child_count: None,
        last_editor: None,
        ..TreeEntry::default()
    })
}

fn id(info: &FileInfo, m: &fs::Metadata) -> String {
    let mut hash = Sha256::new();
    hash.update(info.device.to_be_bytes());
    hash.update(info.inode.to_be_bytes());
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
    dir_path: &Path,
    prefix: &str,
    out: &mut Vec<serde_json::Value>,
    depth: usize,
) -> Result<(), String> {
    if depth > 128 || out.len() >= MAX_SCAN_ENTRIES {
        return Ok(());
    }
    let Ok(names) = entries(dir_path) else {
        return Ok(());
    };
    for n in names {
        if out.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        let child = dir_path.join(&n);
        let Ok(h) = open_handle_nofollow(&child) else {
            continue;
        };
        let Ok(info) = file_info(&h) else {
            continue;
        };
        if info.is_reparse()
            || !(info.is_file() || info.is_dir())
            || (info.is_file() && info.nlink > 1)
        {
            continue;
        }
        let Ok(m) = h.metadata() else {
            continue;
        };
        drop(h);
        let path = if prefix.is_empty() {
            n.clone()
        } else {
            format!("{prefix}/{n}")
        };
        let Ok(e) = entry(&path, &child, &info, &m) else {
            continue;
        };
        out.push(serde_json::json!({
            "id": id(&info, &m),
            "path": path,
            "kind": e.kind,
            "size": e.size,
            "modifiedAt": e.modified_at
        }));
        if e.kind == FileKind::Folder && out.len() < MAX_SCAN_ENTRIES {
            walk(&child, &path, out, depth + 1)?;
        }
    }
    Ok(())
}

pub(in crate::client) fn scan(root: &Path) -> Result<Vec<serde_json::Value>, String> {
    verify_root(root)?;
    let mut out = Vec::new();
    walk(root, "", &mut out, 0)?;
    out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(out)
}

pub(in crate::client) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    let (resolved, _, _) = existing_path_and_info(root, path)?;
    Ok(resolved)
}

pub(in crate::client) fn read(root: &Path, path: &str) -> Result<FileContent, String> {
    let (verified, info, _) = existing_path_and_info(root, path)?;
    if !info.is_file() {
        return Err("Not a regular file".into());
    }
    let (mut file, read_info) = open_file_read_nofollow(&verified)?;
    if read_info.device != info.device || read_info.inode != info.inode {
        return Err("File changed during read".into());
    }
    let m = file.metadata().map_err(err)?;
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
    let (verified, info, _) = existing_path_and_info(root, path)?;
    if !info.is_file() {
        return Err("Not a regular file".into());
    }
    let (file, opened) = open_file_read_nofollow(&verified)?;
    if opened.device != info.device || opened.inode != info.inode {
        return Err("File changed during read".into());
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
    let (verified, info, _) = existing_path_and_info(root, path)?;
    if !info.is_file() {
        return Err("Not a regular file".into());
    }
    let (mut file, before) = open_file_read_nofollow(&verified)?;
    if before.device != info.device || before.inode != info.inode {
        return Err("File changed during read".into());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(most_bytes(path) + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > most_bytes(path) {
        return Err(too_large(most_bytes(path)));
    }
    let after = file_info(&file)?;
    drop(file);
    let (_, current, _) = existing_path_and_info(root, path)?;
    if !same_revision(&before, &after) || !same_revision(&before, &current) {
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
    info: FileInfo,
}

fn same_revision(a: &FileInfo, b: &FileInfo) -> bool {
    a.is_file()
        && b.is_file()
        && a.nlink == 1
        && b.nlink == 1
        && a.device == b.device
        && a.inode == b.inode
        && a.size == b.size
        && a.modified_ft == b.modified_ft
        && a.created_ft == b.created_ft
}

pub(in crate::client) fn stage_render_source(
    root: &Path,
    path: &str,
    dest: &Path,
    max_bytes: Option<u64>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<RenderSource, String> {
    let (verified, info, _) = existing_path_and_info(root, path)?;
    if !info.is_file() {
        return Err("Not a regular file".into());
    }
    let (mut source, source_info) = open_file_read_nofollow(&verified)?;
    if max_bytes.is_some_and(|max| source_info.size > max) {
        return Err("File is too large".into());
    }
    let mut out = OpenOptions::new()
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
    if !same_revision(&source_info, &file_info(&source)?)
        || out.metadata().map_err(err)?.len() != source_info.size
    {
        return Err("Source changed during render".into());
    }
    drop(source);
    drop(out);
    let staged = RenderSource {
        path: path.into(),
        info: source_info,
    };
    verify_render_source(root, &staged)?;
    Ok(staged)
}

fn verify_render_source(root: &Path, source: &RenderSource) -> Result<(), String> {
    let (_, current, _) = existing_path_and_info(root, &source.path)?;
    if !same_revision(&source.info, &current) {
        return Err("Source changed during render".into());
    }
    Ok(())
}

/// Publish through a verified parent directory with exclusive destination creation.
pub(in crate::client) fn publish_render(
    root: &Path,
    path: &str,
    output: &Path,
    sources: &[RenderSource],
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(), String> {
    let (dir_path, leaf) = parent_dir(root, path)?;
    let temp_path = dir_path.join(format!(".rushdino-render-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut dest = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_ALL)
            .open(&temp_path)
            .map_err(err)?;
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
        drop(dest);
        drop(source);
        for source in sources {
            verify_render_source(root, source)?;
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Render cancelled".into());
        }
        move_file(&temp_path, &dir_path.join(leaf), false)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

fn checked_parent<'a>(
    root: &Path,
    path: &'a str,
    expected_parent: Option<(&str, &str)>,
) -> Result<(PathBuf, &'a str), String> {
    let (dir_path, leaf) = parent_dir(root, path)?;
    if let Some((folder, expected)) = expected_parent {
        let (_, info, meta) = existing_path_and_info(root, folder)?;
        if !info.is_dir() || id(&info, &meta) != expected {
            return Err("The destination folder changed".into());
        }
    }
    Ok((dir_path, leaf))
}

pub(in crate::client) fn folder_output(
    root: &Path,
    path: &str,
    expected_parent: Option<(&str, &str)>,
    create: bool,
) -> Result<(String, u64, String, bool), String> {
    let (dir, leaf) = checked_parent(root, path, expected_parent)?;
    let target = dir.join(leaf);
    if create {
        fs::create_dir(&target).map_err(err)?;
    }
    let folder = open_handle_nofollow(&target)?;
    let info = file_info(&folder)?;
    if info.is_reparse() || !info.is_dir() {
        return Err("Not a real directory".into());
    }
    let m = folder.metadata().map_err(err)?;
    Ok((id(&info, &m), m.len(), revision(&m), false))
}

pub(in crate::client) fn create_bytes_identified(
    root: &Path,
    path: &str,
    bytes: impl AsRef<[u8]>,
    expected_parent: Option<(&str, &str)>,
) -> Result<(String, TreeEntry), String> {
    let (dir_path, leaf) = checked_parent(root, path, expected_parent)?;
    let target = dir_path.join(leaf);
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_ALL)
        .open(&target)
        .map_err(err)?;
    if let Err(e) = f.write_all(bytes.as_ref()).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(&target);
        return Err(err(e));
    }
    let info = file_info(&f)?;
    let m = f.metadata().map_err(err)?;
    drop(f);
    Ok((id(&info, &m), entry(path, &target, &info, &m)?))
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
    let (target_path, before_info, before_meta) = existing_path_and_info(root, path)?;
    if !before_info.is_file() || revision(&before_meta) != expected {
        return Err("File changed; reload before saving".into());
    }
    let (parent_path, _) = parent_dir(root, path)?;
    let temp_path = parent_path.join(format!(".rushdino-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_ALL)
            .open(&temp_path)
            .map_err(err)?;
        f.write_all(content).map_err(err)?;
        f.sync_all().map_err(err)?;
        // A save in the same clock tick as the change it replaces would keep that revision,
        // so a later save from the old revision would pass the check; move it one tick on.
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before_meta, expected)?;
        }
        let temp_info = file_info(&f)?;
        let temp_meta = f.metadata().map_err(err)?;
        drop(f);

        let (current_handle, current_info) = open_file_read_nofollow(&target_path)?;
        let current_meta = current_handle.metadata().map_err(err)?;
        drop(current_handle);
        if current_info.inode != before_info.inode
            || current_info.device != before_info.device
            || revision(&current_meta) != expected
        {
            return Err("File changed; reload before saving".into());
        }
        move_file(&temp_path, &target_path, true)?;
        entry(path, &target_path, &temp_info, &temp_meta)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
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
    let (parent_path, leaf) = parent_dir(root, path)?;
    let target_path = parent_path.join(leaf);
    let before = match existing_path_and_info(root, path) {
        Ok((_, info, meta)) => {
            if !info.is_file() {
                return Err("Unsupported file or hard link".into());
            }
            meta
        }
        Err(_) => match target_path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(io_err(e)),
            Ok(_) => return Err("Unsupported file or hard link".into()),
            Err(e) => return Err(io_err(e)),
        },
    };
    let expected = revision(&before);
    let temp_path = parent_path.join(format!(".rushdino-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_ALL)
            .open(&temp_path)
            .map_err(err)?;
        f.write_all(content).map_err(err)?;
        f.sync_all().map_err(err)?;
        if revision(&f.metadata().map_err(err)?) == expected {
            past(&f, &before, &expected)?;
        }
        let temp_info = file_info(&f)?;
        let temp_meta = f.metadata().map_err(err)?;
        drop(f);
        move_file(&temp_path, &target_path, true)?;
        entry(path, &target_path, &temp_info, &temp_meta)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

pub(in crate::client) fn create_folder(root: &Path, path: &str) -> Result<TreeEntry, String> {
    let (dir_path, leaf) = parent_dir(root, path)?;
    let target = dir_path.join(leaf);
    fs::create_dir(&target).map_err(err)?;
    let h = open_handle_nofollow(&target)?;
    let info = file_info(&h)?;
    let m = h.metadata().map_err(err)?;
    drop(h);
    entry(path, &target, &info, &m)
}

pub(in crate::client) fn trash(root: &Path, path: &str) -> Result<(), String> {
    let _lock = IO.lock().map_err(err)?;
    let (target_path, _, _) = existing_path_and_info(root, path)?;
    let (_, leaf) = parent_dir(root, path)?;
    verify_root(root)?;
    let trash_dir = root.join(".rushdino-local-trash");
    match fs::create_dir(&trash_dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(err(e)),
    }
    let bin = open_handle_nofollow(&trash_dir)?;
    let bin_info = file_info(&bin)?;
    drop(bin);
    if bin_info.is_reparse() || !bin_info.is_dir() {
        return Err("Trash folder is not a real directory".into());
    }
    let dst = trash_dir.join(format!("{}-{leaf}", uuid::Uuid::new_v4()));
    move_file(&target_path, &dst, false)
}

fn frames(dir_path: &Path, prefix: &str, page: &str) -> Result<Vec<CanvasFrame>, String> {
    let mut result = Vec::new();
    for n in entries(dir_path)? {
        let Some((stem, ext)) = n.rsplit_once('.') else {
            continue;
        };
        let kind = match ext.to_ascii_lowercase().as_str() {
            "svg" => FrameKind::Svg,
            "html" => FrameKind::Html,
            _ => continue,
        };
        let child = dir_path.join(&n);
        let Ok(h) = open_handle_nofollow(&child) else {
            continue;
        };
        let info = file_info(&h)?;
        if !info.is_file() || info.nlink > 1 {
            continue;
        }
        let m = h.metadata().map_err(err)?;
        drop(h);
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
    let (canvas_path, info, m) = existing_path_and_info(root, path)?;
    if !info.is_dir() || !kind(path, &m).holds_frames() {
        return Err("Not a canvas".into());
    }
    let mut pages = Vec::new();
    let root_frames = frames(&canvas_path, path, "Frames")?;
    if !root_frames.is_empty() {
        pages.push(CanvasPage {
            folder: String::new(),
            name: "Frames".into(),
            frames: root_frames,
        });
    }
    for n in entries(&canvas_path)? {
        let sub = canvas_path.join(&n);
        let Ok(h) = open_handle_nofollow(&sub) else {
            continue;
        };
        let sub_info = file_info(&h)?;
        drop(h);
        if sub_info.is_reparse() || !sub_info.is_dir() {
            continue;
        }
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
    let (_, info, m) = existing_path_and_info(root, path)?;
    Ok((id(&info, &m), m.len(), revision(&m), info.is_file()))
}

fn copy_into(source: &Path, dest: &Path, depth: usize) -> Result<(), String> {
    if depth > 128 {
        return Err("Import nesting is too deep".into());
    }
    let h = open_handle_nofollow(source)?;
    let info = file_info(&h)?;
    drop(h);
    if info.is_reparse() {
        return Err("Unsupported import source".into());
    }
    if info.is_dir() {
        fs::create_dir(dest).map_err(err)?;
        for child in entries(source)? {
            let child_src = source.join(&child);
            let ch = open_handle_nofollow(&child_src)?;
            let ch_info = file_info(&ch)?;
            drop(ch);
            if !ch_info.is_reparse()
                && (ch_info.is_dir() || (ch_info.is_file() && ch_info.nlink == 1))
            {
                copy_into(&child_src, &dest.join(&child), depth + 1)?;
            }
        }
    } else if info.is_file() && info.nlink == 1 {
        let (mut input, before_info) = open_file_read_nofollow(source)?;
        let before_meta = input.metadata().map_err(err)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_ALL)
            .open(dest)
            .map_err(err)?;
        let copied = std::io::copy(&mut input, &mut output).map_err(err)?;
        output.sync_all().map_err(err)?;
        let after_info = file_info(&input)?;
        let after_meta = input.metadata().map_err(err)?;
        drop(output);
        drop(input);
        if copied != before_meta.len()
            || !same_revision(&before_info, &after_info)
            || after_meta.len() != copied
        {
            return Err("Source changed during import".into());
        }
    } else {
        return Err("Unsupported import source".into());
    }
    Ok(())
}

/// Publishes a complete copy in one rename. Never exposes a short one in the tree.
fn copy_whole(source: &Path, target: &Path) -> Result<(), String> {
    let stage = target.with_file_name(format!(".rushdino-import-{}", uuid::Uuid::new_v4()));
    let staged = copy_into(source, &stage, 0).and_then(|()| move_file(&stage, target, false));
    // An interrupted directory copy stays hidden for manual recovery.
    if staged.is_err() && stage.is_file() {
        let _ = fs::remove_file(&stage);
    }
    staged
}

/// Puts another file or folder like the one at `path` at `to`, where nothing is yet. What is
/// private in a folder is not copied.
pub(in crate::client) fn copy(root: &Path, path: &str, to: &str) -> Result<(), String> {
    let (source, _, _) = existing_path_and_info(root, path)?;
    let (target, leaf) = parent_dir(root, to)?;
    copy_whole(&source, &target.join(leaf))
}

/// Copy explicit local sources into a folder, choosing a new name for collisions.
pub(in crate::client) fn import(
    root: &Path,
    folder: &str,
    sources: &[PathBuf],
) -> Result<Vec<String>, String> {
    let target = walk_dir(root, &parts(folder)?)?;
    let mut imported = Vec::new();
    for source in sources {
        let leaf = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid import name")?;
        if !visible(leaf) {
            return Err("Cannot import private files".into());
        }
        let h = open_handle_nofollow(source)?;
        let info = file_info(&h)?;
        drop(h);
        if info.is_reparse() || !(info.is_dir() || (info.is_file() && info.nlink == 1)) {
            return Err("Unsupported import source".into());
        }
        if info.is_dir() {
            let source_path = source.canonicalize().map_err(err)?;
            let target_path = resolve(root, folder)?.canonicalize().map_err(err)?;
            if target_path.starts_with(&source_path) {
                return Err("Cannot import a folder into itself".into());
            }
        }
        let (stem, ext) = leaf.rsplit_once('.').map_or((leaf, ""), |(a, b)| (a, b));
        let mut chosen = leaf.to_owned();
        for suffix in 2..10000 {
            if target.join(&chosen).symlink_metadata().is_err() {
                break;
            }
            chosen = if ext.is_empty() {
                format!("{stem} {suffix}")
            } else {
                format!("{stem} {suffix}.{ext}")
            };
        }
        copy_whole(source, &target.join(&chosen))?;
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
    let (src_path, _, _) = existing_path_and_info(root, path)?;
    let (dst_parent, dst_leaf) = parent_dir(root, to)?;
    move_file(&src_path, &dst_parent.join(dst_leaf), false)?;
    let (verified, info, meta) = existing_path_and_info(root, to)?;
    entry(to, &verified, &info, &meta)
}

/// Physical identity used to reconcile atomic replacements in the local catalog.
pub(in crate::client) fn identity(root: &Path, path: &str) -> Result<String, String> {
    let (_, info, meta) = existing_path_and_info(root, path)?;
    Ok(id(&info, &meta))
}
