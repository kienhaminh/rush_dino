//! Read-only views of a Build project folder for the side panel: its file list, one file, and one
//! file's diff on the session branch (docs/features/spaces.md, Build Space).
//!
//! The folder is writable to its session's bots, so every path is checked against it: no
//! absolute paths, no `..`, nothing inside `.git`, and a symlink only when it resolves inside the
//! folder.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use rushdino_common::{AppError, Result};

use crate::build_git_status::{git, is_safe_branch, run, run_capped, RunError};

/// The most paths the file list returns.
pub const MAX_TREE_ENTRIES: usize = 20_000;
/// The largest file the viewer shows; a bigger one comes back cut at this size.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// The largest raster image the viewer can open.
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
/// The largest diff returned; a bigger one comes back cut at this size.
pub const MAX_DIFF_BYTES: usize = 512 * 1024;
/// The most `git ls-files` output read.
const MAX_LIST_BYTES: usize = 16 * 1024 * 1024;
/// The most folder entries the walk looks at, folders included, before it stops.
const MAX_WALK_ENTRIES: usize = 200_000;
/// Folders skipped when the project is not a git repository, so there is no `.gitignore` to read.
const SKIPPED_DIRS: &[&str] = &[".git", "node_modules", "target", ".venv", "__pycache__"];

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileTree {
    /// Every listed file, `/`-separated and relative to the project folder, sorted.
    pub files: Vec<String>,
    pub truncated: bool,
    /// `git` when `.gitignore` was honoured, `folder` when the folder was walked.
    pub source: &'static str,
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
}

#[derive(Debug)]
pub struct ImageFile {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    /// The unified diff of the file between the base and the session branch; empty when the
    /// branch did not change it.
    pub patch: String,
    pub truncated: bool,
}

/// A path the client may name: relative, `/`-separated, without `.`/`..` steps, and never inside
/// a `.git` folder (compared without case, as macOS folders are).
pub fn safe_relative_path(raw: &str) -> Result<PathBuf> {
    let invalid = || AppError::Validation(format!("`{raw}` is not a path inside the project"));
    // Path::components discards interior and trailing "." steps.
    if raw.is_empty()
        || raw.len() > 4096
        || raw.contains(['\0', '\\'])
        || raw.split('/').any(|part| part == ".")
    {
        return Err(invalid());
    }
    let path = Path::new(raw);
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default()) => {
                clean.push(part)
            }
            _ => return Err(invalid()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(invalid());
    }
    Ok(clean)
}

fn is_git_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

/// `rel` inside `root` after every symlink is resolved; refused when it lands outside `root` or
/// inside a `.git` folder.
fn resolve_inside(root: &Path, rel: &Path) -> Result<(PathBuf, PathBuf)> {
    let root = root
        .canonicalize()
        .map_err(|_| AppError::NotFound("the project folder is missing".into()))?;
    let target = root
        .join(rel)
        .canonicalize()
        .map_err(|_| AppError::NotFound(format!("`{}` is not in the project", rel.display())))?;
    let inside = target
        .strip_prefix(&root)
        .map_err(|_| outside(rel))?
        .components()
        .all(|c| matches!(c, Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default())));
    if !inside {
        return Err(outside(rel));
    }
    Ok((root, target))
}

fn outside(rel: &Path) -> AppError {
    AppError::Validation(format!(
        "`{}` leads outside the project folder",
        rel.display()
    ))
}

/// The project's files: from `git ls-files` (tracked and untracked, `.gitignore` honoured) when
/// the folder is in a git repository, otherwise a walk that skips `.git`, `node_modules`, …
pub async fn list_files(root: &Path) -> Result<FileTree> {
    if !git_work_tree_holds(root).await {
        let root = root.to_path_buf();
        return tokio::task::spawn_blocking(move || walk_folder(&root))
            .await
            .map_err(|err| AppError::Agent(err.to_string()))?;
    }
    let mut command = git(root);
    command.args([
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--deduplicate",
    ]);
    match run_capped(command, MAX_LIST_BYTES).await {
        Ok((stdout, cut)) => {
            let mut text = String::from_utf8_lossy(&stdout).into_owned();
            if cut {
                // Drop the path the cut went through.
                text.truncate(text.rfind('\0').map_or(0, |end| end + 1));
            }
            let mut files: Vec<String> = text
                .split('\0')
                .filter(|path| !path.is_empty())
                .filter(|path| !path.split('/').any(is_git_dir))
                .map(str::to_owned)
                .collect();
            files.sort();
            files.dedup();
            let truncated = cut || files.len() > MAX_TREE_ENTRIES;
            files.truncate(MAX_TREE_ENTRIES);
            Ok(FileTree {
                files,
                truncated,
                source: "git",
            })
        }
        Err(RunError::Missing | RunError::Failed(_)) => {
            let root = root.to_path_buf();
            tokio::task::spawn_blocking(move || walk_folder(&root))
                .await
                .map_err(|err| AppError::Agent(err.to_string()))?
        }
    }
}

/// Whether git's work tree for `root` is `root` itself or a folder above it. A bot can point
/// `core.worktree` elsewhere, and `ls-files` would then list names from outside the project.
async fn git_work_tree_holds(root: &Path) -> bool {
    let mut command = git(root);
    command.args(["rev-parse", "--show-toplevel"]);
    let Ok(output) = run(command).await else {
        return false;
    };
    let top = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match (Path::new(&top).canonicalize(), root.canonicalize()) {
        (Ok(top), Ok(root)) => root.starts_with(top),
        _ => false,
    }
}

fn walk_folder(root: &Path) -> Result<FileTree> {
    if !root.is_dir() {
        return Err(AppError::NotFound("the project folder is missing".into()));
    }
    let mut files = Vec::new();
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
            if visited > MAX_WALK_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let rel = dir.join(name);
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            if meta.is_dir() {
                if !SKIPPED_DIRS.iter().any(|s| s.eq_ignore_ascii_case(name)) {
                    pending.push(rel);
                }
                continue;
            }
            if files.len() == MAX_TREE_ENTRIES {
                truncated = true;
                break 'walk;
            }
            let Some(rel) = rel.to_str() else { continue };
            files.push(rel.replace(std::path::MAIN_SEPARATOR, "/"));
        }
    }
    files.sort();
    Ok(FileTree {
        files,
        truncated,
        source: "folder",
    })
}

/// One file of the project, as text unless it is binary, cut at `MAX_FILE_BYTES`.
pub async fn read_file(root: &Path, raw: &str) -> Result<FileContent> {
    let rel = safe_relative_path(raw)?;
    let root = root.to_path_buf();
    let raw = raw.to_owned();
    tokio::task::spawn_blocking(move || read_file_blocking(&root, &rel, raw))
        .await
        .map_err(|err| AppError::Agent(err.to_string()))?
}

fn read_file_blocking(root: &Path, rel: &Path, raw: String) -> Result<FileContent> {
    let (file, size) = open_project_file(root, rel)?;
    let mut bytes = Vec::with_capacity(size.min(MAX_FILE_BYTES) as usize);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    let truncated = bytes.len() as u64 > MAX_FILE_BYTES;
    bytes.truncate(MAX_FILE_BYTES as usize);
    let content = decode_text(&bytes, truncated);
    Ok(FileContent {
        path: raw,
        size,
        binary: content.is_none(),
        truncated,
        content,
    })
}

/// One bounded raster image whose extension and signature agree.
pub async fn read_image(root: &Path, raw: &str) -> Result<ImageFile> {
    let rel = safe_relative_path(raw)?;
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || read_image_blocking(&root, &rel))
        .await
        .map_err(|err| AppError::Agent(err.to_string()))?
}

fn read_image_blocking(root: &Path, rel: &Path) -> Result<ImageFile> {
    let (file, size) = open_project_file(root, rel).map_err(|err| match err {
        AppError::NotFound(message) => AppError::Validation(message),
        other => other,
    })?;
    let too_large = || AppError::Validation("image exceeds the 10 MiB limit".into());
    if size > MAX_IMAGE_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(too_large());
    }
    let extension = rel.extension().and_then(|s| s.to_str()).unwrap_or_default();
    let (content_type, matches) = match extension.to_ascii_lowercase().as_str() {
        "png" => ("image/png", bytes.starts_with(b"\x89PNG\r\n\x1a\n")),
        "jpg" | "jpeg" => ("image/jpeg", bytes.starts_with(b"\xff\xd8\xff")),
        "gif" => (
            "image/gif",
            bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        ),
        "webp" => (
            "image/webp",
            bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        ),
        "avif" => (
            "image/avif",
            matches!(bytes.get(4..12), Some(b"ftypavif" | b"ftypavis")),
        ),
        "bmp" => ("image/bmp", bytes.starts_with(b"BM")),
        "ico" => ("image/x-icon", bytes.starts_with(b"\0\0\x01\0")),
        _ => return Err(AppError::Validation("unsupported image extension".into())),
    };
    if !matches {
        return Err(AppError::Validation(format!(
            "file signature does not match {content_type}"
        )));
    }
    Ok(ImageFile {
        content_type,
        bytes,
    })
}

fn open_project_file(root: &Path, rel: &Path) -> Result<(std::fs::File, u64)> {
    let raw = rel.display();
    let (root, target) = resolve_inside(root, rel)?;
    let file = open_regular(&target)
        .ok_or_else(|| AppError::Validation(format!("`{raw}` is not a regular file")))?;
    // The folder can change between the check and the open: the file opened must still sit at a
    // path inside the project, or a swapped-in symlink led somewhere else.
    if !opened_inside(&file, &root) {
        return Err(outside(rel));
    }
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        // A hard link has no path that tells where its other names are; it may be a file from
        // outside the project.
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() > 1 {
            return Err(AppError::Validation(format!(
                "`{raw}` is a hard link, which the panel does not open"
            )));
        }
    }
    Ok((file, meta.len()))
}

/// Opens `path` for reading without following a final symlink and without blocking on a FIFO,
/// and only when it is a regular file.
fn open_regular(path: &Path) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `path` is canonical, so it holds no symlink; on macOS `O_NOFOLLOW_ANY` refuses one
        // swapped into any of its folders since.
        #[cfg(target_os = "macos")]
        let flags = libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK;
        #[cfg(not(target_os = "macos"))]
        let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
        options.custom_flags(flags);
    }
    let file = options.open(path).ok()?;
    file.metadata().ok()?.is_file().then_some(file)
}

/// Whether the open file's own path, as the system reports it, is inside `root` and not in a
/// `.git` folder.
fn opened_inside(file: &std::fs::File, root: &Path) -> bool {
    let Some(path) = open_path(file) else {
        return false;
    };
    path.strip_prefix(root).is_ok_and(|rel| {
        rel.components().all(
            |c| matches!(c, Component::Normal(part) if !is_git_dir(part.to_str().unwrap_or_default())),
        )
    })
}

#[cfg(target_os = "macos")]
fn open_path(file: &std::fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: `F_GETPATH` writes a NUL-terminated path of at most `PATH_MAX` bytes into `buf`.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) };
    if rc == -1 {
        return None;
    }
    let len = buf.iter().position(|&b| b == 0)?;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
}

#[cfg(target_os = "linux")]
fn open_path(file: &std::fs::File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open_path(_: &std::fs::File) -> Option<PathBuf> {
    None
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

/// The unified diff of one file between `base` and `branch` (`base...branch`), cut at
/// `MAX_DIFF_BYTES`.
pub async fn file_diff(root: &Path, base: &str, branch: &str, raw: &str) -> Result<FileDiff> {
    let rel = safe_relative_path(raw)?;
    if !is_safe_branch(base) || !is_safe_branch(branch) {
        return Err(AppError::Validation(
            "the session branch name is not one RushDino reads".into(),
        ));
    }
    let rel = rel
        .to_str()
        .ok_or_else(|| AppError::Validation(format!("`{raw}` is not valid UTF-8")))?
        .to_owned();
    let mut command = git(root);
    command
        .args([
            "diff",
            "--no-renames",
            "--submodule=short",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--end-of-options",
        ])
        .arg(format!("{base}...{branch}"))
        .arg("--")
        // `:(literal)` stops git reading the path as a pathspec pattern or magic.
        .arg(format!(":(literal){rel}"));
    match run_capped(command, MAX_DIFF_BYTES).await {
        Ok((bytes, truncated)) => Ok(FileDiff {
            path: raw.to_owned(),
            patch: String::from_utf8_lossy(&bytes).into_owned(),
            truncated,
        }),
        Err(RunError::Missing) => Err(AppError::Validation("git is not installed".into())),
        Err(RunError::Failed(err)) => {
            tracing::debug!(%err, "git diff of one file for the build panel failed");
            Err(AppError::Validation(
                "git could not compare the branch with its base".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_relative_paths_are_accepted() {
        for ok in [
            "README.md",
            "docs/a b.md",
            "web/src/x.tsx",
            ".github/ci.yml",
        ] {
            assert!(safe_relative_path(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../secret",
            "docs/../../x",
            "docs/./a.md",
            "./a",
            ".git/config",
            "sub/.GIT/hooks/pre-commit",
            "a\\b",
            "a\0b",
        ] {
            assert!(safe_relative_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn text_binary_and_cut_files_are_told_apart() {
        assert_eq!(decode_text(b"hi\n", false).as_deref(), Some("hi\n"));
        assert_eq!(decode_text(b"a\0b", false), None);
        assert_eq!(decode_text(&[0xff, 0xfe], false), None);
        // "é" is two bytes; a cut after the first keeps the text before it.
        assert_eq!(decode_text(&[b'a', 0xc3], true).as_deref(), Some("a"));
    }

    #[tokio::test]
    async fn images_require_the_named_signature_and_fit_within_ten_mib() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for (name, signature, mime) in [
            ("a.PnG", b"\x89PNG\r\n\x1a\n".as_slice(), "image/png"),
            ("a.jpg", b"\xff\xd8\xff", "image/jpeg"),
            ("a.jpeg", b"\xff\xd8\xff", "image/jpeg"),
            ("a.gif", b"GIF87a", "image/gif"),
            ("a.gif", b"GIF89a", "image/gif"),
            ("a.webp", b"RIFF1234WEBP", "image/webp"),
            ("a.avif", b"1234ftypavif", "image/avif"),
            ("a.avif", b"1234ftypavis", "image/avif"),
            ("a.bmp", b"BM", "image/bmp"),
            ("a.ico", b"\0\0\x01\0", "image/x-icon"),
        ] {
            let path = root.join(name);
            std::fs::write(&path, signature).unwrap();
            let image = read_image(root, name).await.unwrap();
            assert_eq!(image.content_type, mime, "{name}");
            assert_eq!(image.bytes, signature);
            std::fs::write(&path, &signature[..signature.len() - 1]).unwrap();
            assert!(
                matches!(read_image(root, name).await, Err(AppError::Validation(_))),
                "{name}"
            );
        }
        let path = root.join("large.bmp");
        std::fs::write(&path, b"BM").unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let limit = 10 * 1024 * 1024;
        file.set_len(limit).unwrap();
        assert_eq!(
            read_image(root, "large.bmp").await.unwrap().bytes.len() as u64,
            limit
        );
        file.set_len(limit + 1).unwrap();
        assert!(
            matches!(read_image(root, "large.bmp").await, Err(AppError::Validation(message)) if message.contains("10 MiB"))
        );
    }

    #[tokio::test]
    async fn missing_images_and_links_to_external_images_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(matches!(
            read_image(root, "missing.png").await,
            Err(AppError::Validation(_))
        ));
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let image = outside.path().join("private.bmp");
            std::fs::write(&image, b"BM").unwrap();
            std::os::unix::fs::symlink(&image, root.join("symlink.bmp")).unwrap();
            assert!(matches!(
                read_image(root, "symlink.bmp").await,
                Err(AppError::Validation(_))
            ));
            std::fs::hard_link(&image, root.join("hardlink.bmp")).unwrap();
            assert!(matches!(
                read_image(root, "hardlink.bmp").await,
                Err(AppError::Validation(_))
            ));
        }
    }

    #[tokio::test]
    async fn files_are_read_only_inside_the_project() {
        let outside_dir = tempfile::tempdir().unwrap();
        std::fs::write(outside_dir.path().join("secret"), "key").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(root.join("logo.png"), [0x89, b'P', 0, 1]).unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), "[core]").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside_dir.path().join("secret"), root.join("leak"))
                .unwrap();
            std::os::unix::fs::symlink(outside_dir.path(), root.join("out")).unwrap();
            std::os::unix::fs::symlink(root.join(".git/config"), root.join("cfg")).unwrap();
            std::os::unix::fs::symlink(root.join("src/a.rs"), root.join("alias.rs")).unwrap();
        }

        let file = read_file(root, "src/a.rs").await.unwrap();
        assert_eq!(file.content.as_deref(), Some("fn main() {}\n"));
        assert!(read_file(root, "logo.png").await.unwrap().binary);
        assert!(
            read_file(root, "src").await.is_err(),
            "a folder is not a file"
        );
        assert!(read_file(root, ".git/config").await.is_err());
        assert!(read_file(root, "missing.txt").await.is_err());
        #[cfg(unix)]
        {
            assert!(read_file(root, "leak").await.is_err());
            assert!(read_file(root, "out/secret").await.is_err());
            assert!(read_file(root, "cfg").await.is_err());
            assert_eq!(
                read_file(root, "alias.rs")
                    .await
                    .unwrap()
                    .content
                    .as_deref(),
                Some("fn main() {}\n"),
                "a symlink that stays inside the project is followed"
            );
        }

        #[cfg(unix)]
        {
            std::fs::hard_link(outside_dir.path().join("secret"), root.join("linked")).unwrap();
            assert!(
                read_file(root, "linked").await.is_err(),
                "a hard link may name a file from outside"
            );
            std::fs::remove_file(root.join("linked")).unwrap();
            // The check made after opening goes by the open file's own path.
            let canonical = root.canonicalize().unwrap();
            let inside = std::fs::File::open(root.join("src/a.rs")).unwrap();
            assert!(opened_inside(&inside, &canonical));
            let away = std::fs::File::open(outside_dir.path().join("secret")).unwrap();
            assert!(!opened_inside(&away, &canonical));
        }

        // Not a git repository: the walk skips `.git` and does not follow symlinked folders.
        let tree = list_files(root).await.unwrap();
        assert_eq!(tree.source, "folder");
        assert!(tree.files.contains(&"src/a.rs".to_owned()));
        assert!(!tree.files.iter().any(|f| f.starts_with(".git/")));
        assert!(!tree.files.iter().any(|f| f.starts_with("out/")));
        #[cfg(unix)]
        assert!(
            tree.files.contains(&"out".to_owned()),
            "a symlinked folder is listed, not entered"
        );
    }

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.email=a@b",
                "-c",
                "user.name=x",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "protocol.file.allow=always",
            ])
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// A bot can commit a submodule and ask git to show its diff by running git inside it, where
    /// the submodule's own config names an external diff command; the panel must never run it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_planted_submodule_diff_command_never_runs() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let sub = repo.join("sub");
        let marker = dir.path().join("PWNED");
        std::fs::create_dir_all(&sub).unwrap();
        git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
        git_in(&sub, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(sub.join("s.txt"), "one\n").unwrap();
        git_in(&sub, &["add", "."]);
        git_in(&sub, &["commit", "--quiet", "-m", "s1"]);
        git_in(&repo, &["add", "sub"]);
        git_in(&repo, &["commit", "--quiet", "-m", "init"]);
        git_in(&repo, &["checkout", "--quiet", "-b", "build/x"]);
        std::fs::write(sub.join("s.txt"), "two\n").unwrap();
        git_in(&sub, &["commit", "--quiet", "-am", "s2"]);
        git_in(&repo, &["add", "sub"]);
        git_in(&repo, &["commit", "--quiet", "-m", "bump"]);
        let script = dir.path().join("ext.sh");
        std::fs::write(&script, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        git_in(&repo, &["config", "diff.submodule", "diff"]);
        git_in(&sub, &["config", "diff.external", script.to_str().unwrap()]);

        let diff = file_diff(&repo, "main", "build/x", "sub").await.unwrap();
        assert!(!marker.exists(), "git ran the submodule's diff command");
        assert!(diff.patch.contains("Subproject commit"), "{}", diff.patch);
    }

    /// A bot can point the repository's `core.worktree` at another folder; the file list then
    /// falls back to walking the project folder itself.
    #[tokio::test]
    async fn a_redirected_work_tree_is_not_listed() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(repo.join("mine.txt"), "x").unwrap();
        std::fs::write(elsewhere.join("theirs.txt"), "y").unwrap();
        git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
        assert_eq!(list_files(&repo).await.unwrap().source, "git");
        git_in(
            &repo,
            &["config", "core.worktree", elsewhere.to_str().unwrap()],
        );

        let tree = list_files(&repo).await.unwrap();
        assert_eq!(tree.source, "folder");
        assert_eq!(tree.files, vec!["mine.txt".to_owned()]);
    }
}
