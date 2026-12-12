//! The files of a Space folder: listing the tree, reading and writing one file, and the operator's
//! file operations (new folder, new file of a kind, import, move or rename, move to trash).
//!
//! The folder is writable to the bots working in it, so every path is checked against it: no
//! absolute paths, no `..`, nothing inside `.git` or RushDino's own `.rushdino` folder, and a
//! symlink is never followed out of the folder.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

use rushdino_common::{AppError, Result};

use super::git::{git, run, run_capped, RunError};
use super::kinds::{self, FileKind, NewFileKind};

/// The most entries the tree returns.
pub const MAX_TREE_ENTRIES: usize = 20_000;
/// The largest file a read returns; a bigger one comes back cut at this size.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// The largest text a write accepts.
pub const MAX_WRITE_BYTES: usize = 8 * 1024 * 1024;
/// RushDino's own folder inside a Space (trash); never listed and never named by a request.
pub const RUNTIME_DIR: &str = ".rushdino";
/// The most `git ls-files` output read.
const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;
/// The most folder entries the walk looks at, folders included, before it stops.
const MAX_WALK_ENTRIES: usize = 200_000;
/// Dependency and build folders skipped in a linked working directory without a Git listing.
const LINKED_SKIPPED_DIRS: &[&str] = &["node_modules", "target", ".venv", "__pycache__"];

// Serialize version checks, publication and renames in this server. Readers can run together.
static FILE_IO: RwLock<()> = RwLock::new(());

pub(crate) fn is_git_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

/// One entry of a Space's tree. A `*.canvas` bundle is one entry of kind canvas.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TreeEntry {
    /// Relative to the Space folder, `/`-separated.
    pub path: String,
    pub kind: FileKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_at: Option<String>,
    /// Direct children of a folder in this listing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_count: Option<usize>,
    /// Who last wrote the entry through RushDino: a bot id, or `operator`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_editor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub entries: Vec<TreeEntry>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    pub size: u64,
    pub binary: bool,
    pub truncated: bool,
    /// `None` for a binary file.
    pub content: Option<String>,
    pub modified_at: Option<String>,
}

fn invalid(raw: &str) -> AppError {
    AppError::Validation(format!("`{raw}` is not a path inside the Space"))
}

/// A path a client or bot may name: relative, `/`-separated, without `.`/`..` steps, never inside
/// a `.git` folder (compared without case, as macOS folders are) nor RushDino's `.rushdino`.
pub fn safe_relative_path(raw: &str) -> Result<PathBuf> {
    // Path::components discards interior and trailing "." steps.
    if raw.is_empty()
        || raw.len() > 4096
        || raw.contains(['\0', '\\'])
        || raw.split('/').any(|part| part == ".")
    {
        return Err(invalid(raw));
    }
    let mut clean = PathBuf::new();
    for component in Path::new(raw).components() {
        match component {
            Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default()) => {
                clean.push(part)
            }
            _ => return Err(invalid(raw)),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid(raw));
    }
    if clean
        .components()
        .next()
        .is_some_and(|first| first.as_os_str().eq_ignore_ascii_case(RUNTIME_DIR))
    {
        return Err(AppError::Validation(format!(
            "`{raw}` is inside RushDino's own folder"
        )));
    }
    Ok(clean)
}

/// A relative path as stored and returned: checked by [`safe_relative_path`], `/`-separated.
pub fn clean_path(raw: &str) -> Result<String> {
    let rel = safe_relative_path(raw.trim().trim_end_matches('/'))?;
    Ok(rel
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/"))
}

/// A parent folder path, where empty (or `/`) means the Space folder itself.
fn clean_parent(raw: &str) -> Result<Option<String>> {
    let raw = raw.trim().trim_matches('/');
    if raw.is_empty() {
        Ok(None)
    } else {
        clean_path(raw).map(Some)
    }
}

/// One entry name: no separators, not `.`/`..`, not `.git`, not hidden RushDino state.
fn clean_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty()
        || name.len() > 255
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || is_git_dir(name)
        || name.eq_ignore_ascii_case(RUNTIME_DIR)
    {
        return Err(AppError::Validation(format!("`{raw}` is not a valid name")));
    }
    Ok(name.to_owned())
}

fn join_rel(parent: Option<&str>, name: &str) -> String {
    match parent {
        Some(parent) => format!("{parent}/{name}"),
        None => name.to_owned(),
    }
}

fn outside(rel: &str) -> AppError {
    AppError::Validation(format!("`{rel}` leads outside the Space folder"))
}

fn canonical_root(root: &Path) -> Result<PathBuf> {
    root.canonicalize()
        .map_err(|_| AppError::NotFound("the Space folder is missing".into()))
}

/// `rel` inside `root` after every symlink is resolved; refused when it lands outside `root`, in a
/// `.git` folder or in `.rushdino`.
fn resolve_inside(root: &Path, rel: &str) -> Result<PathBuf> {
    let target = root
        .join(rel)
        .canonicalize()
        .map_err(|_| AppError::NotFound(format!("`{rel}` is not in the Space")))?;
    let inside = target.strip_prefix(root).map_err(|_| outside(rel))?;
    let ok = inside.components().enumerate().all(|(index, c)| {
        matches!(c, Component::Normal(part)
            if !(is_git_dir(part.to_str().unwrap_or_default())
                || (index == 0 && part.eq_ignore_ascii_case(RUNTIME_DIR))))
    });
    if !ok {
        return Err(outside(rel));
    }
    Ok(target)
}

/// The resolved folder `parent` (or the root) inside `root`, which must be a directory.
fn resolve_dir(root: &Path, parent: Option<&str>) -> Result<PathBuf> {
    let dir = match parent {
        Some(rel) => resolve_inside(root, rel)?,
        None => root.to_path_buf(),
    };
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "`{}` is not a folder",
            parent.unwrap_or("/")
        )));
    }
    Ok(dir)
}

/// The resolved parent folder of `rel` and `rel`'s last name; the entry itself is not resolved,
/// so a symlink there is seen as a symlink.
fn resolve_parent(root: &Path, rel: &str) -> Result<(PathBuf, String)> {
    let (parent, name) = match rel.rsplit_once('/') {
        Some((parent, name)) => (Some(parent), name),
        None => (None, rel),
    };
    Ok((resolve_dir(root, parent)?, clean_name(name)?))
}

fn iso(time: std::time::SystemTime) -> String {
    DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn modified_at(meta: &std::fs::Metadata) -> Option<String> {
    meta.modified().ok().map(iso)
}

fn same_file_revision(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if a.dev() != b.dev() || a.ino() != b.ino() {
            return false;
        }
    }
    a.len() == b.len() && modified_at(a) == modified_at(b)
}

/// Publish a staged file relative to the verified directory descriptor, so swapping a parent
/// path for a symlink cannot redirect the final rename outside the Space.
#[cfg(unix)]
fn publish_staged(
    staged: tempfile::NamedTempFile,
    dir: &std::fs::File,
    name: &str,
    replace: bool,
) -> Result<std::fs::File> {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let source =
        CString::new(staged.path().file_name().unwrap().as_bytes()).map_err(|_| invalid(name))?;
    let dest = CString::new(name).map_err(|_| invalid(name))?;
    let fd = dir.as_raw_fd();
    let meta = staged.as_file().metadata()?;
    // SAFETY: stat is initialized by fstatat and the descriptor and name are live.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(fd, source.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) } != 0
        || i128::from(stat.st_dev) != i128::from(meta.dev())
        || stat.st_ino != meta.ino()
    {
        return Err(AppError::Conflict(format!(
            "the folder for `{name}` changed while saving"
        )));
    }
    let (file, _) = staged.keep().map_err(|err| AppError::Io(err.error))?;
    // SAFETY: both names are NUL-terminated and fd is a live directory descriptor.
    let status = unsafe {
        if replace {
            libc::renameat(fd, source.as_ptr(), fd, dest.as_ptr())
        } else {
            libc::linkat(fd, source.as_ptr(), fd, dest.as_ptr(), 0)
        }
    };
    let err = (status != 0).then(std::io::Error::last_os_error);
    if status != 0 || !replace {
        // SAFETY: fd and source remain valid; this removes only the staging name.
        unsafe { libc::unlinkat(fd, source.as_ptr(), 0) };
    }
    if let Some(err) = err {
        return Err(if err.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::Conflict(format!("`{name}` already exists"))
        } else {
            AppError::Io(err)
        });
    }
    Ok(file)
}

#[cfg(not(unix))]
fn publish_staged(
    staged: tempfile::NamedTempFile,
    dir: &std::fs::File,
    name: &str,
    replace: bool,
) -> Result<std::fs::File> {
    let _ = (staged, dir, replace);
    Err(AppError::Validation(format!(
        "atomic file saves are not supported for `{name}` on this platform"
    )))
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| AppError::Agent(err.to_string()))?
}

/// The Space's tree: folders and files, a `*.canvas` bundle as one entry, `.rushdino` left out.
/// Linked folders use Git's listing when available. Managed Spaces show their own directory tree.
pub async fn list_tree(root: &Path, linked: bool) -> Result<Tree> {
    let root = canonical_root(root)?;
    let git_listing = if linked { list_git(&root).await } else { None };
    let (paths, dirs, truncated) = match git_listing {
        Some(listing) => listing,
        None => {
            let walk_root = root.clone();
            blocking(move || walk_folder(&walk_root, linked)).await?
        }
    };
    blocking(move || Ok(build_tree(&root, paths, dirs, truncated))).await
}

type Listing = (Vec<String>, Vec<String>, bool);

async fn list_git(root: &Path) -> Option<Listing> {
    if !git_work_tree_holds(root).await {
        return None;
    }
    let mut files = git(root);
    files.args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--deduplicate",
    ]);
    let (stdout, cut) = match run_capped(files, MAX_LIST_BYTES).await {
        Ok(output) => output,
        Err(RunError::Missing | RunError::Failed) => return None,
    };
    let mut text = String::from_utf8_lossy(&stdout).into_owned();
    if cut {
        // Drop the path the cut went through.
        text.truncate(text.rfind('\0').map_or(0, |end| end + 1));
    }
    let paths: Vec<String> = text
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    // Untracked folders, empty ones included, so a folder just made shows up.
    let mut folders = git(root);
    folders.args([
        "ls-files",
        "-z",
        "--others",
        "--exclude-standard",
        "--directory",
    ]);
    let dirs = match run_capped(folders, MAX_LIST_BYTES).await {
        Ok((stdout, _)) => String::from_utf8_lossy(&stdout)
            .split('\0')
            .filter_map(|path| path.strip_suffix('/'))
            .map(str::to_owned)
            .collect(),
        Err(_) => Vec::new(),
    };
    Some((paths, dirs, cut))
}

/// Whether git's work tree for `root` is `root` itself or a folder above it. A bot can point
/// `core.worktree` elsewhere, and `ls-files` would then list names from outside the Space.
async fn git_work_tree_holds(root: &Path) -> bool {
    let mut command = git(root);
    command.args(["rev-parse", "--show-toplevel"]);
    let Ok(output) = run(command).await else {
        return false;
    };
    let top = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match Path::new(&top).canonicalize() {
        Ok(top) => root.starts_with(top),
        Err(_) => false,
    }
}

fn walk_folder(root: &Path, linked: bool) -> Result<Listing> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut truncated = false;
    let mut visited = 0usize;
    // Depth-first over `read_dir`, by `symlink_metadata`, so a symlinked folder is listed as a
    // file and never entered.
    let mut pending = vec![PathBuf::new()];
    'walk: while let Some(dir) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_WALK_ENTRIES || files.len() + dirs.len() >= MAX_TREE_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let rel = dir.join(name);
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            let Some(rel_str) = rel.to_str() else {
                continue;
            };
            let rel_str = rel_str.replace(std::path::MAIN_SEPARATOR, "/");
            if meta.is_dir() {
                if is_git_dir(name)
                    || (dir.as_os_str().is_empty() && name.eq_ignore_ascii_case(RUNTIME_DIR))
                    || (linked
                        && LINKED_SKIPPED_DIRS
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(name)))
                {
                    continue;
                }
                dirs.push(rel_str);
                pending.push(rel);
                continue;
            }
            files.push(rel_str);
        }
    }
    Ok((files, dirs, truncated))
}

/// Whether a listed name is shown: a plain relative path (git's index can hold `../x` or an
/// absolute name) outside `.git` and the runtime folder.
fn listed(path: &str) -> bool {
    let first = path.split('/').next().unwrap_or_default();
    !first.eq_ignore_ascii_case(RUNTIME_DIR) && safe_relative_path(path).is_ok()
}

fn build_tree(root: &Path, paths: Vec<String>, dirs: Vec<String>, truncated: bool) -> Tree {
    use std::collections::{BTreeMap, BTreeSet};
    let mut folders: BTreeSet<String> = BTreeSet::new();
    let mut entries: BTreeMap<String, FileKind> = BTreeMap::new();
    let add_ancestors = |path: &str, folders: &mut BTreeSet<String>| {
        let mut parent = path;
        while let Some((up, _)) = parent.rsplit_once('/') {
            folders.insert(up.to_owned());
            parent = up;
        }
    };
    // A canvas bundle is a folder: a listed folder named `*.canvas`, or one above a listed file.
    // A file that is itself named `*.canvas` is an ordinary file.
    let bundle_of = |path: &str, is_file: bool| {
        kinds::canvas_root(path).filter(|root| !(is_file && root == path))
    };
    let listed_paths = paths
        .iter()
        .map(|p| (p, true))
        .chain(dirs.iter().map(|d| (d, false)));
    for (path, is_file) in listed_paths {
        if !listed(path) {
            continue;
        }
        if let Some(canvas) = bundle_of(path, is_file) {
            add_ancestors(&canvas, &mut folders);
            entries.insert(canvas, FileKind::Canvas);
            continue;
        }
        add_ancestors(path, &mut folders);
    }
    for path in &paths {
        if listed(path) && bundle_of(path, true).is_none() {
            entries.insert(path.clone(), kinds::kind_of_file(path));
        }
    }
    for dir in dirs
        .iter()
        .filter(|dir| listed(dir) && kinds::canvas_root(dir).is_none())
    {
        folders.insert(dir.clone());
    }
    for folder in folders {
        entries.entry(folder).or_insert(FileKind::Folder);
    }
    let mut child_counts: BTreeMap<String, usize> = BTreeMap::new();
    for path in entries.keys() {
        let parent = path.rsplit_once('/').map(|(up, _)| up).unwrap_or("");
        *child_counts.entry(parent.to_owned()).or_default() += 1;
    }
    let truncated = truncated || entries.len() > MAX_TREE_ENTRIES;
    let entries = entries
        .into_iter()
        .take(MAX_TREE_ENTRIES)
        .map(|(path, kind)| {
            let meta = std::fs::symlink_metadata(root.join(&path)).ok();
            let is_dir = matches!(kind, FileKind::Folder | FileKind::Canvas);
            TreeEntry {
                size: meta.as_ref().filter(|_| !is_dir).map(|meta| meta.len()),
                modified_at: meta.as_ref().and_then(modified_at),
                child_count: (kind == FileKind::Folder)
                    .then(|| child_counts.get(&path).copied().unwrap_or(0)),
                last_editor: None,
                kind,
                path,
            }
        })
        .collect();
    Tree { entries, truncated }
}

/// One entry's tree row, read from disk now.
pub async fn entry(root: &Path, rel: &str) -> Result<TreeEntry> {
    let root = canonical_root(root)?;
    let rel = clean_path(rel)?;
    blocking(move || {
        let (dir, name) = resolve_parent(&root, &rel)?;
        let meta = std::fs::symlink_metadata(dir.join(&name))
            .map_err(|_| AppError::NotFound(format!("no `{rel}` in this Space")))?;
        let kind = if meta.is_dir() && !kinds::is_canvas_name(&name) {
            FileKind::Folder
        } else if meta.is_dir() {
            kinds::kind_of(&rel)
        } else {
            kinds::kind_of_file(&rel)
        };
        let child_count = (kind == FileKind::Folder).then(|| {
            std::fs::read_dir(dir.join(&name))
                .map(|read| read.count())
                .unwrap_or(0)
        });
        Ok(TreeEntry {
            size: (!meta.is_dir()).then_some(meta.len()),
            modified_at: modified_at(&meta),
            child_count,
            last_editor: None,
            kind,
            path: rel,
        })
    })
    .await
}

/// One file of the Space, as text unless it is binary, cut at [`MAX_FILE_BYTES`].
pub async fn read_file(root: &Path, raw: &str) -> Result<FileContent> {
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    blocking(move || {
        let _guard = FILE_IO.read().unwrap_or_else(|err| err.into_inner());
        let target = resolve_inside(&root, &rel)?;
        let (file, size) = super::safe_fs::open_verified_file_inside(&root, &target, &rel, true)?;
        let modified = file.metadata().ok().as_ref().and_then(modified_at);
        let mut bytes = Vec::with_capacity(size.min(MAX_FILE_BYTES) as usize);
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        let truncated = bytes.len() as u64 > MAX_FILE_BYTES;
        bytes.truncate(MAX_FILE_BYTES as usize);
        let content = decode_text(&bytes, truncated);
        Ok(FileContent {
            path: rel,
            size,
            binary: content.is_none(),
            truncated,
            content,
            modified_at: modified,
        })
    })
    .await
}

/// Stage a coherent group of verified files outside the async executor. RushDino's own
/// file operations share the read lock; a second pass also catches observed external edits.
pub async fn stage_snapshot(
    root: &Path,
    paths: Vec<String>,
    max_bytes: u64,
) -> Result<Vec<(String, std::fs::File, String, u64)>> {
    use sha2::{Digest, Sha256};
    use std::io::{Seek, SeekFrom};
    let root = canonical_root(root)?;
    let paths = paths
        .into_iter()
        .map(|path| clean_path(&path))
        .collect::<Result<Vec<_>>>()?;
    blocking(move || {
        let _guard = FILE_IO.read().unwrap_or_else(|err| err.into_inner());
        let mut staged = Vec::new();
        let mut total = 0u64;
        let mut buffer = vec![0; crate::context_hub::PIECE_MAX];
        for path in &paths {
            let target = resolve_inside(&root, path)?;
            let (mut file, size) =
                super::safe_fs::open_verified_file_inside(&root, &target, path, true)?;
            total = total
                .checked_add(size)
                .ok_or_else(|| AppError::Validation("Result too large".into()))?;
            if total > max_bytes {
                return Err(AppError::Validation(
                    "Result snapshots are limited to 4 GiB total; publish smaller groups".into(),
                ));
            }
            let mut temp = tempfile::tempfile()?;
            let mut hash = Sha256::new();
            let mut seen = 0u64;
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                seen += n as u64;
                if seen > size {
                    return Err(AppError::Conflict("file changed during snapshot".into()));
                }
                temp.write_all(&buffer[..n])?;
                hash.update(&buffer[..n]);
            }
            if seen != size {
                return Err(AppError::Conflict("file changed during snapshot".into()));
            }
            temp.seek(SeekFrom::Start(0))?;
            staged.push((path.clone(), temp, hex::encode(hash.finalize()), size));
        }
        for (path, _, digest, expected_size) in &staged {
            let target = resolve_inside(&root, path)?;
            let (mut file, size) =
                super::safe_fs::open_verified_file_inside(&root, &target, path, true)?;
            if size != *expected_size {
                return Err(AppError::Conflict("file changed during snapshot".into()));
            }
            let mut hash = Sha256::new();
            let mut seen = 0u64;
            loop {
                let n = file.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                seen += n as u64;
                if seen > size {
                    return Err(AppError::Conflict("file changed during snapshot".into()));
                }
                hash.update(&buffer[..n]);
            }
            if seen != size || hex::encode(hash.finalize()) != *digest {
                return Err(AppError::Conflict("file changed during snapshot".into()));
            }
        }
        Ok(staged)
    })
    .await
}

/// One file of the Space opened for sending as it is, with its size; the same checks as
/// [`read_file`], without its cut.
pub async fn open_raw(root: &Path, raw: &str) -> Result<(std::fs::File, u64)> {
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    blocking(move || {
        let _guard = FILE_IO.read().unwrap_or_else(|err| err.into_inner());
        let target = resolve_inside(&root, &rel)?;
        super::safe_fs::open_verified_file_inside(&root, &target, &rel, true)
    })
    .await
}

/// Create a Markdown sibling containing the exact bytes of a UTF-8 text file.
pub async fn markdown_copy(root: &Path, raw: &str) -> Result<TreeEntry> {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return Err(AppError::Validation(
            "Creating a Markdown copy requires a macOS or Linux Space server".into(),
        ));
    }
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    let path = Path::new(&rel);
    if !path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
        || kinds::canvas_root(&rel).is_some()
    {
        return Err(AppError::Validation(
            "only text files outside canvases can be copied as Markdown".into(),
        ));
    }
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| invalid(&rel))?
        .to_owned();
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let (dir, _) = resolve_parent(&root, &rel)?;
        let source = resolve_inside(&root, &rel)?;
        let source_rel = source
            .strip_prefix(&root)
            .map_err(|_| outside(&rel))?
            .to_string_lossy();
        if kinds::canvas_root(&source_rel).is_some() {
            return Err(AppError::Validation(
                "text inside a canvas cannot be copied as Markdown".into(),
            ));
        }
        let (file, size) = super::safe_fs::open_verified_file_inside(&root, &source, &rel, true)?;
        let original = file.metadata()?;
        if size > MAX_WRITE_BYTES as u64 {
            return Err(AppError::Validation("the text is over 8 MB".into()));
        }
        let mut bytes = Vec::with_capacity(size as usize);
        (&file)
            .take(MAX_WRITE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() > MAX_WRITE_BYTES {
            return Err(AppError::Validation("the text is over 8 MB".into()));
        }
        if bytes.len() as u64 != size || !same_file_revision(&original, &file.metadata()?) {
            return Err(AppError::Conflict(format!(
                "`{rel}` changed while copying; try again"
            )));
        }
        if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
            return Err(AppError::Validation("the file is not UTF-8 text".into()));
        }
        let directory = std::fs::File::open(&dir)?;
        if !super::safe_fs::opened_inside(&directory, &root, true) {
            return Err(outside(&rel));
        }
        let parent = rel.rsplit_once('/').map(|(parent, _)| parent);
        for attempt in 1u64.. {
            let name = if attempt == 1 {
                format!("{stem}.md")
            } else {
                format!("{stem} {attempt}.md")
            };
            let name = clean_name(&name)?;
            match std::fs::symlink_metadata(dir.join(&name)) {
                Ok(_) => continue,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
            let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
            if !super::safe_fs::opened_inside(staged.as_file(), &root, true) {
                return Err(outside(&rel));
            }
            staged.write_all(&bytes)?;
            staged.as_file().sync_all()?;
            match publish_staged(staged, &directory, &name, false) {
                Ok(file) => {
                    let meta = file.metadata()?;
                    return Ok(TreeEntry {
                        path: join_rel(parent, &name),
                        kind: FileKind::Doc,
                        size: Some(meta.len()),
                        modified_at: modified_at(&meta),
                        child_count: None,
                        last_editor: None,
                    });
                }
                Err(err @ AppError::Conflict(_)) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        let expected = directory.metadata()?;
                        let same_directory = std::fs::metadata(&dir).is_ok_and(|actual| {
                            expected.dev() == actual.dev() && expected.ino() == actual.ino()
                        });
                        if same_directory && std::fs::symlink_metadata(dir.join(&name)).is_ok() {
                            continue;
                        }
                    }
                    return Err(err);
                }
                Err(err) => return Err(err),
            }
        }
        unreachable!("the copy name space is exhausted")
    })
    .await
}

/// Text when the bytes are UTF-8 without NUL bytes; a cut file may end inside a character.
fn decode_text(bytes: &[u8], truncated: bool) -> Option<String> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return None;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Some(text.to_owned()),
        Err(err) if truncated && err.error_len().is_none() => {
            Some(String::from_utf8_lossy(&bytes[..err.valid_up_to()]).into_owned())
        }
        Err(_) => None,
    }
}

/// Opens `dir/name` for writing without following a symlink there.
/// The opened file must be a single-named regular file whose real path is inside `root`, so a
/// hard link to a file elsewhere, or a parent folder swapped for a symlink after the checks,
/// never gets written.
fn open_for_write(root: &Path, dir: &Path, name: &str, create_new: bool) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if create_new {
        options.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK: a FIFO swapped in after the checks fails instead of hanging the open.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(dir.join(name))
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::AlreadyExists => {
                AppError::Conflict(format!("`{name}` already exists"))
            }
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::NotFound => {
                AppError::Validation(format!("`{name}` cannot be written: {err}"))
            }
            _ => AppError::from(err),
        })?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(AppError::Validation(format!(
            "`{name}` is not a regular file"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(AppError::Validation(format!(
                "`{name}` is a hard link, which a Space does not write"
            )));
        }
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if !super::safe_fs::opened_inside(&file, root, true) {
        return Err(AppError::Validation(format!(
            "`{name}` leads outside the Space folder"
        )));
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    let _ = root;
    Ok(file)
}

/// Who writes a file, which decides how an existing file may be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// The operator's editor: with `expected_modified_at`, refused when the file changed since.
    Operator,
    /// A bot: an existing file only with the `modifiedAt` of its last read, and never a file
    /// larger than a read returns (the bot saw only its start, so rewriting it would cut it).
    Bot,
    /// Validated typed video edit.
    VideoEdit,
}

/// Atomically compare a full file digest and publish the supplied bytes. An identical existing
/// file is an idempotent replay, including when the expected revision is absent.
pub async fn write_cas(
    root: &Path,
    raw: &str,
    content: String,
    expected: Option<String>,
) -> Result<(TreeEntry, String)> {
    use sha2::{Digest, Sha256};
    if content.len() as u64 > MAX_FILE_BYTES {
        return Err(AppError::Validation(
            "a revisioned file is limited to 1 MiB".into(),
        ));
    }
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let (dir, name) = resolve_parent(&root, &rel)?;
        let target = dir.join(&name);
        let existing = match std::fs::symlink_metadata(&target) {
            Ok(meta) => Some(meta),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        let digest = hex::encode(Sha256::digest(content.as_bytes()));
        if let Some(meta) = &existing {
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                return Err(AppError::Validation(
                    "existing file is not a readable revisioned file".into(),
                ));
            }
            let (mut file, size) =
                super::safe_fs::open_verified_file_inside(&root, &target, &rel, true)?;
            let mut old = Vec::new();
            std::io::Read::by_ref(&mut file)
                .take(MAX_FILE_BYTES + 1)
                .read_to_end(&mut old)?;
            if size != old.len() as u64 {
                return Err(AppError::Conflict("file changed while reading".into()));
            }
            let old_digest = hex::encode(Sha256::digest(&old));
            if old != content.as_bytes() && expected.as_deref() != Some(old_digest.as_str()) {
                return Err(AppError::Conflict("file revision changed".into()));
            }
            if old == content.as_bytes() {
                return Ok((
                    TreeEntry {
                        kind: kinds::kind_of_file(&rel),
                        path: rel,
                        size: Some(size),
                        modified_at: modified_at(meta),
                        child_count: None,
                        last_editor: None,
                    },
                    digest,
                ));
            }
            open_for_write(&root, &dir, &name, false)?;
        } else if expected.is_some() {
            return Err(AppError::Conflict("file revision was removed".into()));
        }
        let directory = std::fs::File::open(&dir)?;
        if !super::safe_fs::opened_inside(&directory, &root, true) {
            return Err(outside(&rel));
        }
        let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
        if !super::safe_fs::opened_inside(staged.as_file(), &root, true) {
            return Err(outside(&rel));
        }
        if let Some(meta) = &existing {
            staged.as_file().set_permissions(meta.permissions())?;
        }
        staged.write_all(content.as_bytes())?;
        staged.as_file().sync_all()?;
        if let Some(original) = &existing {
            let current = std::fs::symlink_metadata(&target)
                .map_err(|_| AppError::Conflict("file changed while saving".into()))?;
            if !current.is_file() || !same_file_revision(&current, original) {
                return Err(AppError::Conflict("file changed while saving".into()));
            }
            open_for_write(&root, &dir, &name, false)?;
        }
        let file = publish_staged(staged, &directory, &name, existing.is_some())?;
        let meta = file.metadata()?;
        Ok((
            TreeEntry {
                kind: kinds::kind_of_file(&rel),
                path: rel,
                size: Some(meta.len()),
                modified_at: modified_at(&meta),
                child_count: None,
                last_editor: None,
            },
            digest,
        ))
    })
    .await
}

/// Writes `content` to the text file `raw`, creating it if needed. With `expected_modified_at`
/// the write is refused when the file changed since that time (someone else saved it).
pub async fn write_file(
    root: &Path,
    raw: &str,
    content: String,
    expected_modified_at: Option<String>,
    writer: Writer,
) -> Result<TreeEntry> {
    write_file_inner(root, raw, content, expected_modified_at, writer, None).await
}

/// Publish a typed edit only against the exact bytes that were previewed.
pub async fn write_video_edit(
    root: &Path,
    raw: &str,
    content: String,
    modified_at: String,
    digest: String,
) -> Result<TreeEntry> {
    write_file_inner(
        root,
        raw,
        content,
        Some(modified_at),
        Writer::VideoEdit,
        Some(digest),
    )
    .await
}

async fn write_file_inner(
    root: &Path,
    raw: &str,
    content: String,
    expected_modified_at: Option<String>,
    writer: Writer,
    expected_digest: Option<String>,
) -> Result<TreeEntry> {
    if content.len() > MAX_WRITE_BYTES {
        return Err(AppError::Validation("the text is over 8 MB".into()));
    }
    let root_canonical = canonical_root(root)?;
    let rel_for_write = clean_path(raw)?;
    let is_video = rel_for_write.to_ascii_lowercase().ends_with(".rdvideo");
    if is_video {
        if writer == Writer::Bot {
            return Err(AppError::Validation(
                "video projects must be changed with typed video edits".into(),
            ));
        }
        if content.len() as u64 > MAX_FILE_BYTES {
            return Err(AppError::Validation(
                "video projects are limited to 1 MiB".into(),
            ));
        }
        if !cfg!(any(target_os = "macos", target_os = "linux")) {
            return Err(AppError::Validation(
                "atomic video saves require macOS or Linux".into(),
            ));
        }
        rushdino_video::Project::parse(&content).map_err(AppError::Validation)?;
    }
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let (dir, name) = resolve_parent(&root_canonical, &rel_for_write)?;
        let target = dir.join(&name);
        let existing = match std::fs::symlink_metadata(&target) {
            Ok(meta) => Some(meta),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        if writer == Writer::VideoEdit && (!is_video || existing.is_none()) {
            return Err(AppError::Validation(
                "typed edits require an existing video project".into(),
            ));
        }
        if existing.is_none() && expected_modified_at.is_some() {
            return Err(AppError::Conflict(format!(
                "`{rel_for_write}` was removed since it was read; read it again before writing"
            )));
        }
        if let Some(meta) = existing.as_ref() {
            if !meta.is_file() {
                return Err(AppError::Validation(format!(
                    "`{rel_for_write}` is not a regular file"
                )));
            }
            if writer == Writer::Bot || is_video {
                if meta.len() > MAX_FILE_BYTES {
                    return Err(AppError::Validation(format!(
                        "`{rel_for_write}` is larger than a read returns (1 MiB), so it cannot be \
                         rewritten from a read without cutting it"
                    )));
                }
                if expected_modified_at.is_none() {
                    return Err(AppError::Conflict(format!(
                        "`{rel_for_write}` already exists; read it and pass its modifiedAt to \
                         replace it"
                    )));
                }
            }
            if let Some(expected) = expected_modified_at.as_deref() {
                if modified_at(meta).as_deref() != Some(expected) {
                    return Err(AppError::Conflict(format!(
                        "`{rel_for_write}` changed since it was read; read it again before writing"
                    )));
                }
            }
        }
        if is_video {
            if let Some(meta) = existing.as_ref() {
                let (mut file, size) = super::safe_fs::open_verified_file_inside(
                    &root_canonical,
                    &target,
                    &rel_for_write,
                    true,
                )?;
                let mut old = String::new();
                (&mut file)
                    .take(MAX_FILE_BYTES + 1)
                    .read_to_string(&mut old)
                    .map_err(|_| {
                        AppError::Validation("existing video project is not UTF-8".into())
                    })?;
                if old.len() as u64 != size || !same_file_revision(meta, &file.metadata()?) {
                    return Err(AppError::Conflict(
                        "video project changed while reading".into(),
                    ));
                }
                rushdino_video::Project::parse(&old).map_err(AppError::Validation)?;
                if let Some(expected) = expected_digest.as_deref() {
                    use sha2::{Digest, Sha256};
                    if hex::encode(Sha256::digest(old.as_bytes())) != expected {
                        return Err(AppError::Conflict("video project revision changed".into()));
                    }
                }
            }
        }
        let kind = kinds::kind_of_file(&rel_for_write);
        let canvas_svg = kind == FileKind::Canvas && name.to_ascii_lowercase().ends_with(".svg");
        let atomic_save = cfg!(any(target_os = "macos", target_os = "linux"))
            && (kind == FileKind::Song || is_video || kind == FileKind::Doc || canvas_svg);
        let file = if atomic_save {
            // Stage editable files alongside the target, then publish the complete file in one rename.
            // Verify existing targets with the same write permission, symlink and hard-link checks.
            if existing.is_some() {
                open_for_write(&root_canonical, &dir, &name, false)?;
            }
            let directory = std::fs::File::open(&dir)?;
            if !super::safe_fs::opened_inside(&directory, &root_canonical, true) {
                return Err(outside(&rel_for_write));
            }
            let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
            if !super::safe_fs::opened_inside(staged.as_file(), &root_canonical, true) {
                return Err(outside(&rel_for_write));
            }
            if let Some(meta) = existing.as_ref() {
                staged.as_file().set_permissions(meta.permissions())?;
            }
            staged.write_all(content.as_bytes())?;
            staged.as_file().sync_all()?;
            if let Some(original) = existing.as_ref() {
                let current = std::fs::symlink_metadata(&target).map_err(|_| {
                    AppError::Conflict(format!("`{rel_for_write}` changed while saving"))
                })?;
                if !current.is_file() || !same_file_revision(&current, original) {
                    return Err(AppError::Conflict(format!(
                        "`{rel_for_write}` changed while saving; read it again before writing"
                    )));
                }
                open_for_write(&root_canonical, &dir, &name, false)?;
                publish_staged(staged, &directory, &name, true)?
            } else {
                publish_staged(staged, &directory, &name, false)?
            }
        } else {
            let mut file = open_for_write(&root_canonical, &dir, &name, existing.is_none())?;
            if existing.is_some() {
                file.set_len(0)?;
            }
            file.write_all(content.as_bytes())?;
            file.sync_all()?;
            file
        };
        let meta = file.metadata()?;
        Ok(TreeEntry {
            kind,
            path: rel_for_write,
            size: Some(meta.len()),
            modified_at: modified_at(&meta),
            child_count: None,
            last_editor: None,
        })
    })
    .await
}

/// Makes the folder `name` inside `parent` (empty: the Space folder).
pub async fn create_folder(root: &Path, parent: &str, name: &str) -> Result<TreeEntry> {
    let root_canonical = canonical_root(root)?;
    let parent = clean_parent(parent)?;
    let name = clean_name(name)?;
    let rel = join_rel(parent.as_deref(), &name);
    blocking(move || {
        let dir = resolve_dir(&root_canonical, parent.as_deref())?;
        std::fs::create_dir(dir.join(&name)).map_err(|err| match err.kind() {
            std::io::ErrorKind::AlreadyExists => {
                AppError::Conflict(format!("`{name}` already exists"))
            }
            _ => AppError::from(err),
        })
    })
    .await?;
    entry(root, &rel).await
}

/// Makes a new file of `kind` named `name` (the kind's extension added) inside `parent`: an empty
/// canvas bundle, a `.song` with no notes, or a doc with its title.
pub async fn create_file(
    root: &Path,
    parent: &str,
    name: &str,
    kind: NewFileKind,
) -> Result<TreeEntry> {
    let root_canonical = canonical_root(root)?;
    let parent = clean_parent(parent)?;
    let title = clean_name(name)?;
    let name = clean_name(&kinds::with_extension(&title, kind))?;
    let title = kind
        .extension()
        .and_then(|ext| title.strip_suffix(&format!(".{ext}")))
        .unwrap_or(&title)
        .to_owned();
    let rel = join_rel(parent.as_deref(), &name);
    if kind == NewFileKind::SvgFrame {
        let canvas = parent.as_deref().and_then(kinds::canvas_root);
        let valid = canvas
            .as_deref()
            .zip(parent.as_deref())
            .is_some_and(|(canvas, parent)| {
                parent == canvas
                    || parent
                        .strip_prefix(canvas)
                        .is_some_and(|suffix| suffix.starts_with('/') && !suffix[1..].contains('/'))
            });
        if !valid {
            return Err(AppError::Validation(
                "SVG frames must be created in a canvas or one of its pages".into(),
            ));
        }
        return blocking(move || {
            let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
            let dir = resolve_dir(&root_canonical, parent.as_deref())?;
            let file = if cfg!(any(target_os = "macos", target_os = "linux")) {
                let directory = std::fs::File::open(&dir)?;
                if !super::safe_fs::opened_inside(&directory, &root_canonical, true) {
                    return Err(outside(&rel));
                }
                let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
                if !super::safe_fs::opened_inside(staged.as_file(), &root_canonical, true) {
                    return Err(outside(&rel));
                }
                staged.write_all(kinds::EMPTY_SVG_FRAME.as_bytes())?;
                staged.as_file().sync_all()?;
                publish_staged(staged, &directory, &name, false)?
            } else {
                let mut file = open_for_write(&root_canonical, &dir, &name, true)?;
                file.write_all(kinds::EMPTY_SVG_FRAME.as_bytes())?;
                file.sync_all()?;
                file
            };
            let meta = file.metadata()?;
            Ok(TreeEntry {
                kind: FileKind::Canvas,
                path: rel,
                size: Some(meta.len()),
                modified_at: modified_at(&meta),
                child_count: None,
                last_editor: None,
            })
        })
        .await;
    }
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let dir = resolve_dir(&root_canonical, parent.as_deref())?;
        match kind {
            NewFileKind::Canvas => {
                std::fs::create_dir(dir.join(&name)).map_err(|err| match err.kind() {
                    std::io::ErrorKind::AlreadyExists => {
                        AppError::Conflict(format!("`{name}` already exists"))
                    }
                    _ => AppError::from(err),
                })
            }
            NewFileKind::SvgFrame => Err(AppError::Validation(
                "SVG frame creation could not be initialized".into(),
            )),
            NewFileKind::File | NewFileKind::Song | NewFileKind::Video | NewFileKind::Doc => {
                if kind == NewFileKind::File && name.to_ascii_lowercase().ends_with(".rdvideo") {
                    return Err(AppError::Validation(
                        "create video projects with kind video".into(),
                    ));
                }
                let text = match kind {
                    NewFileKind::File => String::new(),
                    NewFileKind::Song => kinds::empty_song(&title),
                    NewFileKind::Video => {
                        serde_json::to_string_pretty(&rushdino_video::Project::new(&title))
                            .expect("video template serializes")
                    }
                    _ => kinds::empty_doc(&title),
                };
                let mut file = open_for_write(&root_canonical, &dir, &name, true)?;
                file.write_all(text.as_bytes())?;
                Ok(())
            }
        }
    })
    .await?;
    entry(root, &rel).await
}

/// `name` in `dir`, or `stem 2.ext`, `stem 3.ext`, … when that is taken.
pub(crate) fn free_name(dir: &Path, name: &str) -> String {
    if std::fs::symlink_metadata(dir.join(name)).is_err() {
        return name.to_owned();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{stem} {n}{ext}"))
        .find(|candidate| std::fs::symlink_metadata(dir.join(candidate)).is_err())
        .expect("a free name exists")
}

/// Caps on one import, so a huge or very deep folder cannot fill the disk or exhaust the stack.
const MAX_IMPORT_DEPTH: usize = 64;
const MAX_IMPORT_ENTRIES: usize = 50_000;
const MAX_IMPORT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Copies a single bot-produced regular file. Publish the complete file without overwriting an
/// existing deliverable. The operator's broader folder-import permissions are not used here.
pub async fn copy_artifact(
    root: &Path,
    parent: &str,
    source: PathBuf,
    allowed: PathBuf,
) -> Result<TreeEntry> {
    use std::io::Read as _;

    let dest = canonical_root(root)?;
    let parent = clean_parent(parent)?;
    let name = clean_name(source.file_name().and_then(|n| n.to_str()).unwrap_or(""))?;
    let rel = join_rel(parent.as_deref(), &name);
    blocking(move || {
        let (input, len) =
            super::safe_fs::open_verified_file_inside(&allowed, &source, &name, true)?;
        if len > MAX_IMPORT_BYTES {
            return Err(AppError::Validation(
                "artifact exceeds the import size limit".into(),
            ));
        }
        let dir = resolve_dir(&dest, parent.as_deref())?;
        let mut staged = tempfile::NamedTempFile::new_in(&dir)?;
        if !super::safe_fs::opened_inside(staged.as_file(), &dest, true) {
            return Err(outside(&name));
        }
        if std::io::copy(&mut input.take(MAX_IMPORT_BYTES + 1), staged.as_file_mut())?
            > MAX_IMPORT_BYTES
        {
            return Err(AppError::Validation(
                "artifact exceeds the import size limit".into(),
            ));
        }
        staged.persist_noclobber(dir.join(&name)).map_err(|err| {
            if err.error.kind() == std::io::ErrorKind::AlreadyExists {
                AppError::Conflict(format!("`{name}` already exists"))
            } else {
                AppError::Io(err.error)
            }
        })?;
        Ok(())
    })
    .await?;
    entry(root, &rel).await
}

struct ImportBudget<'a> {
    root: &'a Path,
    refused: &'a Path,
    entries: usize,
    bytes: u64,
}

impl ImportBudget<'_> {
    fn take(&mut self, bytes: u64) -> Result<()> {
        self.entries += 1;
        self.bytes = self.bytes.saturating_add(bytes);
        if self.entries > MAX_IMPORT_ENTRIES || self.bytes > MAX_IMPORT_BYTES {
            return Err(AppError::Validation(format!(
                "the import is over {MAX_IMPORT_ENTRIES} files or 4 GB; copy it in parts"
            )));
        }
        Ok(())
    }
}

/// Copies plain files and folders (symlinks, `.git` and RushDino's runtime home skipped) from
/// `from` into `dir/name`.
fn copy_into(
    from: &Path,
    dir: &Path,
    name: &str,
    depth: usize,
    budget: &mut ImportBudget<'_>,
) -> Result<()> {
    if from == budget.refused {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_file() {
        budget.take(meta.len())?;
        let mut source = std::fs::File::open(from)?;
        let mut target = open_for_write(budget.root, dir, name, true)?;
        std::io::copy(&mut source, &mut target)?;
        return Ok(());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    if depth >= MAX_IMPORT_DEPTH {
        return Err(AppError::Validation(format!(
            "the import is over {MAX_IMPORT_DEPTH} folders deep"
        )));
    }
    budget.take(0)?;
    let target = dir.join(name);
    std::fs::create_dir(&target)?;
    for child in std::fs::read_dir(from)?.flatten() {
        let Some(child_name) = child.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if is_git_dir(&child_name) {
            continue;
        }
        copy_into(&child.path(), &target, &child_name, depth + 1, budget)?;
    }
    Ok(())
}

/// Copies the operator's local files or folders `sources` into `parent`, renaming on a name
/// clash. Sources inside `refused` (RushDino's runtime home) are refused, and a source holding it
/// is copied without it. Returns the new paths.
pub async fn import(
    root: &Path,
    parent: &str,
    sources: Vec<String>,
    refused: PathBuf,
) -> Result<Vec<String>> {
    let root_canonical = canonical_root(root)?;
    let parent = clean_parent(parent)?;
    if sources.is_empty() {
        return Err(AppError::Validation("no files to import".into()));
    }
    blocking(move || {
        let dir = resolve_dir(&root_canonical, parent.as_deref())?;
        let refused = refused.canonicalize().unwrap_or(refused);
        let mut budget = ImportBudget {
            root: &root_canonical,
            refused: &refused,
            entries: 0,
            bytes: 0,
        };
        let mut made = Vec::new();
        for raw in sources {
            let source = PathBuf::from(raw.trim());
            if !source.is_absolute() {
                return Err(AppError::Validation(format!(
                    "`{raw}` must be an absolute path"
                )));
            }
            let canonical = source
                .canonicalize()
                .map_err(|_| AppError::NotFound(format!("`{raw}` does not exist")))?;
            if canonical.starts_with(&refused) {
                return Err(AppError::Validation(format!(
                    "`{raw}` is inside RushDino's runtime home"
                )));
            }
            if dir.starts_with(&canonical) {
                return Err(AppError::Validation(format!(
                    "`{raw}` holds the Space folder itself"
                )));
            }
            made.push(copy_named(
                &canonical,
                &dir,
                parent.as_deref(),
                &mut budget,
            )?);
        }
        Ok(made)
    })
    .await
}

/// Copies `source` into `dir` under its own name, renamed on a clash; returns its new path.
fn copy_named(
    source: &Path,
    dir: &Path,
    parent: Option<&str>,
    budget: &mut ImportBudget<'_>,
) -> Result<String> {
    let base = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AppError::Validation(format!("`{}` has no name", source.display())))?;
    let name = free_name(dir, &clean_name(base)?);
    copy_into(source, dir, &name, 0, budget)?;
    Ok(join_rel(parent, &name))
}

/// Copies files the desktop sent to the server (`staged`, each a file or folder the server
/// wrote itself) into `parent`, renaming on a name clash, with the same caps as [`import`].
/// Returns the new paths.
pub async fn import_staged(root: &Path, parent: &str, staged: Vec<PathBuf>) -> Result<Vec<String>> {
    let root_canonical = canonical_root(root)?;
    let parent = clean_parent(parent)?;
    if staged.is_empty() {
        return Err(AppError::Validation("no files to import".into()));
    }
    blocking(move || {
        let dir = resolve_dir(&root_canonical, parent.as_deref())?;
        let mut budget = ImportBudget {
            root: &root_canonical,
            refused: Path::new(""),
            entries: 0,
            bytes: 0,
        };
        staged
            .iter()
            .map(|source| copy_named(source, &dir, parent.as_deref(), &mut budget))
            .collect()
    })
    .await
}

/// Moves or renames `from` to `to` (both relative). The target must not exist.
pub async fn move_entry(root: &Path, from: &str, to: &str) -> Result<TreeEntry> {
    let root_canonical = canonical_root(root)?;
    let from = clean_path(from)?;
    let to = clean_path(to)?;
    if to == from || to.starts_with(&format!("{from}/")) {
        return Err(AppError::Validation(format!(
            "`{from}` cannot move into itself"
        )));
    }
    let (from_rel, to_rel) = (from.clone(), to.clone());
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let (from_dir, from_name) = resolve_parent(&root_canonical, &from_rel)?;
        let (to_dir, to_name) = resolve_parent(&root_canonical, &to_rel)?;
        let source = from_dir.join(&from_name);
        std::fs::symlink_metadata(&source)
            .map_err(|_| AppError::NotFound(format!("no `{from_rel}` in this Space")))?;
        rename_no_replace(&source, &to_dir.join(&to_name), &to_rel)
    })
    .await?;
    entry(root, &to).await
}

/// Renames `source` to `target`, refused with `409` when `target` exists. Where the system has an
/// exclusive rename, nothing made at `target` between a check and the rename is replaced.
fn rename_no_replace(source: &Path, target: &Path, shown: &str) -> Result<()> {
    let taken = || AppError::Conflict(format!("`{shown}` already exists"));
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let c_path = |path: &Path| {
            CString::new(path.as_os_str().as_bytes())
                .map_err(|_| AppError::Validation(format!("`{shown}` holds a NUL byte")))
        };
        let (from, to) = (c_path(source)?, c_path(target)?);
        // SAFETY: both pointers come from live CStrings for the length of the call.
        #[cfg(target_os = "linux")]
        let done = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } == 0;
        // SAFETY: as above.
        #[cfg(target_os = "macos")]
        let done = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) } == 0;
        if done {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EEXIST) | Some(libc::ENOTEMPTY) => return Err(taken()),
            // A file system without an exclusive rename: check, then rename, below.
            Some(libc::EINVAL) | Some(libc::ENOSYS) | Some(libc::ENOTSUP) => {}
            _ => return Err(err.into()),
        }
    }
    if std::fs::symlink_metadata(target).is_ok() {
        return Err(taken());
    }
    std::fs::rename(source, target)?;
    Ok(())
}

/// Makes `dir` if missing and checks it is a real folder (not a link), so nothing is created
/// through a link a bot left in the Space's `.rushdino`.
fn ensure_real_dir(dir: &Path) -> Result<bool> {
    let made = match std::fs::create_dir(dir) {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(err) => return Err(err.into()),
    };
    if !std::fs::symlink_metadata(dir)?.is_dir() {
        return Err(AppError::Validation(format!(
            "`{}` in the Space is not a folder",
            dir.file_name().unwrap_or_default().to_string_lossy()
        )));
    }
    Ok(made)
}

/// Moves `raw` into the Space's `.rushdino/trash/<time>/`, so a delete can be undone by hand.
/// Returns where it went, relative to the Space folder.
pub async fn trash_entry(root: &Path, raw: &str) -> Result<String> {
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    blocking(move || {
        let _guard = FILE_IO.write().unwrap_or_else(|err| err.into_inner());
        let (dir, name) = resolve_parent(&root, &rel)?;
        let source = dir.join(&name);
        std::fs::symlink_metadata(&source)
            .map_err(|_| AppError::NotFound(format!("no `{rel}` in this Space")))?;
        let runtime = root.join(RUNTIME_DIR);
        if ensure_real_dir(&runtime)? {
            // Keep the trash out of a git repository's status.
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(runtime.join(".gitignore"))
                .and_then(|mut file| file.write_all(b"*\n"));
        }
        let trash = runtime.join("trash");
        ensure_real_dir(&trash)?;
        // One new folder per trashing, even for two in the same millisecond.
        let stamp = Utc::now().format("%Y%m%dT%H%M%S%3fZ").to_string();
        let mut bin_name = stamp.clone();
        let mut attempt = 1;
        let bin = loop {
            let bin = trash.join(&bin_name);
            match std::fs::create_dir(&bin) {
                Ok(()) => break bin,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => {
                    attempt += 1;
                    bin_name = format!("{stamp}-{attempt}");
                }
                Err(err) => return Err(err.into()),
            }
        };
        // `bin` was made just now under the checked root; refuse if anything redirected it.
        if !bin.canonicalize()?.starts_with(&root) {
            return Err(outside(&rel));
        }
        rename_no_replace(&source, &bin.join(&name), &rel)?;
        Ok(format!("{RUNTIME_DIR}/trash/{bin_name}/{name}"))
    })
    .await
}

/// The resolved folder of the `*.canvas` bundle `raw`.
pub async fn canvas_folder(root: &Path, raw: &str) -> Result<(String, PathBuf)> {
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    if kinds::canvas_root(&rel).as_deref() != Some(rel.as_str()) {
        return Err(AppError::Validation(format!("`{rel}` is not a canvas")));
    }
    let folder = resolve_inside(&root, &rel)?;
    if !folder.is_dir() {
        return Err(AppError::NotFound(format!(
            "no canvas `{rel}` in this Space"
        )));
    }
    Ok((rel, folder))
}

/// Whether `raw` names an existing entry inside the Space (checked without following a symlink
/// out of it).
pub async fn exists(root: &Path, raw: &str) -> Result<bool> {
    let root = canonical_root(root)?;
    let rel = clean_path(raw)?;
    blocking(move || {
        let (dir, name) = match resolve_parent(&root, &rel) {
            Ok(found) => found,
            Err(AppError::NotFound(_)) => return Ok(false),
            Err(err) => return Err(err),
        };
        Ok(std::fs::symlink_metadata(dir.join(name)).is_ok())
    })
    .await
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
