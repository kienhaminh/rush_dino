//! Isolated, retained worktrees for delegated assignments.
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationWorktree {
    pub assignment_id: String,
    #[serde(default)]
    pub owner: String,
    pub path: PathBuf,
    pub branch: String,
    #[serde(default)]
    pub baseline_commit: String,
    #[serde(skip)]
    _lease: Option<Arc<File>>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelegationWorktreeStatus {
    pub worktree: DelegationWorktree,
    pub dirty: bool,
    pub merged: bool,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub active: bool,
}
#[derive(Serialize, Deserialize)]
struct Record {
    worktree: DelegationWorktree,
    #[serde(default)]
    source_commit: String,
    files: BTreeMap<PathBuf, String>,
    baseline_dirty_paths: BTreeSet<PathBuf>,
    #[serde(default = "ready_default")]
    ready: bool,
}
fn ready_default() -> bool {
    true
}

fn error(message: impl Into<String>) -> AppError {
    AppError::Agent(message.into())
}
fn git(repo: &Path, args: &[&OsStr]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(error(format!(
            "git failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}
fn run(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    git(repo, &args.iter().map(OsStr::new).collect::<Vec<_>>())
}
fn bounded_git(repo: &Path, args: &[&str], limit: u64) -> Result<Vec<u8>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut output = Vec::new();
    let read = child
        .stdout
        .take()
        .ok_or_else(|| error("missing Git stdout"))?
        .take(limit + 1)
        .read_to_end(&mut output);
    if read.is_err() || output.len() as u64 > limit {
        let _ = child.kill();
        let _ = child.wait();
        read?;
        return Err(error("Git output exceeds the snapshot limit"));
    }
    if !child.wait()?.success() {
        return Err(error("Git failed while capturing snapshot"));
    }
    Ok(output)
}
fn string(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes)
        .map(|s| s.trim().to_owned())
        .map_err(|_| error("Git returned a non-UTF-8 value"))
}
fn common(repo: &Path) -> Result<PathBuf> {
    Ok(PathBuf::from(string(run(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?)?))
}
struct Lock(File);
impl Lock {
    fn acquire(common: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(common.join("rushdino-delegation.lock"))?;
        file.lock()?;
        Ok(Self(file))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
fn exclude_worktrees(common: &Path) -> Result<()> {
    let info = common.join("info");
    fs::create_dir_all(&info)?;
    let path = info.join("exclude");
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if !meta.is_file() {
            return Err(error("Git info/exclude is not a regular file"));
        }
    }
    let existing = match fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    if !existing
        .split(|b| *b == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == b"/.rushdino/worktrees/")
    {
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        if !existing.is_empty() && !existing.ends_with(b"\n") {
            file.write_all(b"\n")?;
        }
        file.write_all(b"/.rushdino/worktrees/\n")?;
    }
    Ok(())
}
fn assignment_lease(common: &Path, name: &str) -> Result<Arc<File>> {
    let dir = common.join("rushdino-delegations").join("leases");
    fs::create_dir_all(&dir)?;
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(name))?;
    if let Err(error) = file.try_lock() {
        return Err(match error {
            std::fs::TryLockError::WouldBlock => {
                AppError::Conflict("worktree is held by an active assignment".into())
            }
            std::fs::TryLockError::Error(error) => error.into(),
        });
    }
    Ok(Arc::new(file))
}
fn worktrees(repo: &Path) -> Result<Vec<PathBuf>> {
    let data = run(repo, &["worktree", "list", "--porcelain", "-z"])?;
    Ok(data
        .split(|b| *b == 0)
        .filter_map(|field| field.strip_prefix(b"worktree "))
        .map(rushdino_common::platform_fs::path_from_bytes)
        .collect::<std::io::Result<Vec<_>>>()?)
}
fn files(repo: &Path, exclude_ignored: bool) -> Result<Vec<PathBuf>> {
    let mut args = vec!["ls-files", "--cached", "--others", "-z"];
    if exclude_ignored {
        args.push("--exclude-standard");
    }
    let output = bounded_git(repo, &args, 16 * 1024 * 1024)?;
    Ok(output
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(rushdino_common::platform_fs::path_from_bytes)
        .collect::<std::io::Result<Vec<_>>>()?)
}
fn safe_path(root: &Path, path: &Path) -> Result<()> {
    let mut parent = root.to_path_buf();
    let components: Vec<_> = path.components().collect();
    if components
        .iter()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(error("unsafe worktree path"));
    }
    for component in components.iter().take(components.len().saturating_sub(1)) {
        parent.push(component.as_os_str());
        if let Ok(meta) = fs::symlink_metadata(&parent) {
            if meta.file_type().is_symlink() {
                return Err(error(format!("symlink parent: {}", parent.display())));
            }
        }
    }
    Ok(())
}
fn manifest(root: &Path) -> Result<BTreeMap<PathBuf, String>> {
    let mut result = BTreeMap::new();
    let paths = files(root, true)?;
    if paths.len() > 50_000 {
        return Err(error("snapshot exceeds 50000 files"));
    }
    let mut total_bytes = 0u64;
    let mut read_bytes = 0u64;
    for path in paths {
        safe_path(root, &path)?;
        let full = root.join(&path);
        let meta = match fs::symlink_metadata(&full) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        total_bytes = total_bytes
            .checked_add(meta.len())
            .ok_or_else(|| error("snapshot size overflow"))?;
        if total_bytes > 512 * 1024 * 1024 {
            return Err(error("snapshot exceeds 512 MiB"));
        }
        let mut hash = Sha256::new();
        let kind;
        if meta.file_type().is_symlink() {
            kind = "link";
            hash.update(b"link");
            hash.update(fs::read_link(full)?.as_os_str().as_encoded_bytes());
        } else if meta.is_file() {
            kind = "file";
            hash.update(b"file");
            hash.update((rushdino_common::platform_fs::mode(&meta) & 0o111).to_le_bytes());
            let mut file = File::open(full)?;
            let mut buffer = [0u8; 65536];
            loop {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                read_bytes = read_bytes
                    .checked_add(count as u64)
                    .ok_or_else(|| error("snapshot size overflow"))?;
                if read_bytes > 512 * 1024 * 1024 {
                    return Err(error("snapshot exceeds 512 MiB"));
                }
                hash.update(&buffer[..count]);
            }
        } else {
            return Err(error(format!("unsupported file: {}", full.display())));
        }
        result.insert(path, format!("{kind}:{:x}", hash.finalize()));
    }
    Ok(result)
}
fn record_path(common: &Path, name: &str) -> PathBuf {
    common
        .join("rushdino-delegations")
        .join(format!("{name}.json"))
}

fn write_record(common: &Path, name: &str, record: &Record) -> Result<()> {
    let dir = common.join("rushdino-delegations");
    fs::create_dir_all(&dir)?;
    let temp = TemporaryIndex(dir.join(format!(".{name}-{}.tmp", Uuid::new_v4())));
    fs::write(
        &temp.0,
        serde_json::to_vec(record).map_err(|e| error(e.to_string()))?,
    )?;
    fs::rename(&temp.0, record_path(common, name))?;
    Ok(())
}

/// Verify that the linked directory itself is the root of a non-bare checkout.
pub fn eligible(repo: &Path) -> Result<bool> {
    let canonical = fs::canonicalize(repo)?;
    let root = match run(&canonical, &["rev-parse", "--show-toplevel"]) {
        Ok(root) => root,
        Err(_) => return Ok(false),
    };
    let root =
        rushdino_common::platform_fs::path_from_bytes(root.strip_suffix(b"\n").unwrap_or(&root))?;
    Ok(fs::canonicalize(root)? == canonical)
}

pub fn worktree_limit(repo: &Path) -> Result<Option<usize>> {
    let path = repo.join(".rushdino/delegation-worktrees.toml");
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value: toml::Value = toml::from_str(&text).map_err(|error| {
        AppError::Validation(format!("invalid delegation worktree policy: {error}"))
    })?;
    let limit = value
        .get("max_linked_worktrees")
        .and_then(toml::Value::as_integer)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| {
            AppError::Validation("max_linked_worktrees must be a non-negative integer".into())
        })?;
    Ok(Some(limit))
}

pub fn format_list_line(item: &DelegationWorktreeStatus) -> String {
    let owner = if item.worktree.owner.is_empty() {
        "-"
    } else {
        &item.worktree.owner
    };
    let assignment_id = if item.worktree.assignment_id.is_empty() {
        "-"
    } else {
        &item.worktree.assignment_id
    };
    let branch = if item.worktree.branch.is_empty() {
        "-"
    } else {
        &item.worktree.branch
    };
    let dirty = if item.dirty { "dirty" } else { "clean" };
    let merged = if item.merged { "merged" } else { "unmerged" };
    format!(
        "{owner}  {assignment_id}  {branch}  {dirty}  {merged}  {}",
        item.worktree.path.display()
    )
}

/// Reclaim a retained assignment after its owning process stopped.
pub fn resume(repo: &Path, saved: &DelegationWorktree) -> Result<DelegationWorktree> {
    let common = common(repo)?;
    let _lock = Lock::acquire(&common)?;
    let name = saved
        .path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| error("invalid worktree path"))?;
    let record: Record = serde_json::from_slice(&fs::read(record_path(&common, name))?)
        .map_err(|e| error(e.to_string()))?;
    if !record.ready
        || record.worktree.assignment_id != saved.assignment_id
        || record.worktree.path != saved.path
        || record.worktree.branch != saved.branch
        || record.worktree.baseline_commit != saved.baseline_commit
        || !worktrees(repo)?.contains(&saved.path)
        || string(run(&saved.path, &["rev-parse", "HEAD"])?)? != saved.baseline_commit
        || string(run(&saved.path, &["branch", "--show-current"])?)? != saved.branch
    {
        return Err(AppError::Conflict(
            "delegation worktree changed since suspension".into(),
        ));
    }
    let mut resumed = record.worktree;
    let lease = assignment_lease(&common, name)?;
    lease.set_len(0)?;
    (&*lease).write_all(resumed.assignment_id.as_bytes())?;
    resumed._lease = Some(lease);
    Ok(resumed)
}

/// Reuses the worktree already created for `assignment_id`. An unfinished
/// record is not replaced with a second branch.
pub fn claim(
    repo: &Path,
    assignment_id: &str,
    max_linked_worktrees: Option<usize>,
    owner: &str,
) -> Result<DelegationWorktree> {
    if let Some(existing) = find_assignment(repo, assignment_id)? {
        if !existing.ready {
            return Err(AppError::Conflict(
                "delegation worktree creation did not finish; it was not retried".into(),
            ));
        }
        return resume(repo, &existing.worktree);
    }
    create(repo, assignment_id, max_linked_worktrees, owner)
}

fn find_assignment(repo: &Path, assignment_id: &str) -> Result<Option<Record>> {
    let common = common(repo)?;
    let _lock = Lock::acquire(&common)?;
    let dir = common.join("rushdino-delegations");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension() != Some(OsStr::new("json")) {
            continue;
        }
        let record: Record =
            serde_json::from_slice(&fs::read(path)?).map_err(|parse| error(parse.to_string()))?;
        if record.worktree.assignment_id == assignment_id {
            return Ok(Some(record));
        }
    }
    Ok(None)
}

pub fn create(
    repo: &Path,
    assignment_id: &str,
    max_linked_worktrees: Option<usize>,
    owner: &str,
) -> Result<DelegationWorktree> {
    if assignment_id.trim().is_empty() {
        return Err(error("assignment ID is empty"));
    }
    if !eligible(repo)? {
        return Err(error("linked directory must be a Git checkout root"));
    }
    let root = fs::canonicalize(repo)?;
    let common = common(&root)?;
    let _lock = Lock::acquire(&common)?;
    exclude_worktrees(&common)?;
    let linked = worktrees(&root)?;
    if max_linked_worktrees.is_some_and(|max| linked.len().saturating_sub(1) >= max) {
        return Err(AppError::Conflict(
            "repository has reached its linked worktree limit".into(),
        ));
    }
    let flags = run(&root, &["ls-files", "-v", "-z"])?;
    if flags.split(|b| *b == 0).any(|entry| {
        entry
            .first()
            .is_some_and(|flag| flag.is_ascii_lowercase() || *flag == b'S')
    }) {
        return Err(error(
            "cannot safely snapshot files marked assume-unchanged or skip-worktree",
        ));
    }
    if !run(&root, &["ls-files", "-u", "-z"])?.is_empty() {
        return Err(error("cannot snapshot unmerged files"));
    }
    if run(&root, &["ls-files", "--stage", "-z"])?
        .split(|b| *b == 0)
        .any(|entry| entry.starts_with(b"160000 "))
    {
        return Err(error("cannot safely snapshot a repository with submodules"));
    }
    let main = linked
        .first()
        .ok_or_else(|| error("repository has no main checkout"))?;
    let dir = main.join(".rushdino/worktrees");
    safe_path(main, Path::new(".rushdino/worktrees/placeholder"))?;
    fs::create_dir_all(&dir)?;
    let id = Uuid::new_v4().to_string();
    let name = format!("delegation-{id}");
    let path = dir.join(&name);
    let branch = format!("delegation/{id}");
    let baseline_commit = string(run(&root, &["rev-parse", "HEAD^{commit}"])?)?;
    let lease = assignment_lease(&common, &name)?;
    lease.set_len(0)?;
    (&*lease).write_all(assignment_id.as_bytes())?;
    let worktree = DelegationWorktree {
        assignment_id: assignment_id.to_owned(),
        owner: owner.to_owned(),
        path: path.clone(),
        branch: branch.clone(),
        baseline_commit,
        _lease: Some(lease),
    };
    let source_manifest = manifest(&root)?;
    let diff = bounded_git(
        &root,
        &[
            "diff",
            "--binary",
            "--no-ext-diff",
            "HEAD",
            "--",
            ".",
            ":(exclude).rushdino/worktrees",
        ],
        512 * 1024 * 1024,
    )?;
    if diff.len() > 512 * 1024 * 1024 {
        return Err(error("snapshot diff exceeds 512 MiB"));
    }
    let untracked = run(&root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let dirty_tracked = run(
        &root,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            "HEAD",
            "--",
            ".",
            ":(exclude).rushdino/worktrees",
        ],
    )?;
    let staged = run(
        &root,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "-z",
            "HEAD",
        ],
    )?;
    let baseline_dirty_paths: BTreeSet<PathBuf> = dirty_tracked
        .split(|b| *b == 0)
        .chain(staged.split(|b| *b == 0))
        .chain(untracked.split(|b| *b == 0))
        .filter(|p| !p.is_empty())
        .map(rushdino_common::platform_fs::path_from_bytes)
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .filter(|p| !p.starts_with(".rushdino/worktrees"))
        .collect();
    let mut record = Record {
        source_commit: worktree.baseline_commit.clone(),
        worktree: worktree.clone(),
        files: source_manifest.clone(),
        baseline_dirty_paths,
        ready: false,
    };
    write_record(&common, &name, &record)?;
    git(
        &root,
        &[
            OsStr::new("-c"),
            OsStr::new("core.hooksPath=/dev/null"),
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("-b"),
            OsStr::new(&branch),
            path.as_os_str(),
            OsStr::new(&worktree.baseline_commit),
        ],
    )
    .map_err(|e| {
        error(format!(
            "worktree creation failed; inspect {} (branch {}): {e}",
            path.display(),
            branch
        ))
    })?;
    let setup = (|| -> Result<()> {
        if !diff.is_empty() {
            let mut child = Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(["apply", "--binary", "--whitespace=nowarn", "-"])
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            child
                .stdin
                .take()
                .ok_or_else(|| error("missing git stdin"))?
                .write_all(&diff)?;
            let output = child.wait_with_output()?;
            if !output.status.success() {
                return Err(error(format!(
                    "git apply failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                )));
            }
        }
        for bytes in untracked.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let relative_path = rushdino_common::platform_fs::path_from_bytes(bytes)?;
            let relative = relative_path.as_path();
            if relative.starts_with(".rushdino/worktrees") {
                continue;
            }
            safe_path(&root, relative)?;
            safe_path(&path, relative)?;
            let src = root.join(relative);
            let dst = path.join(relative);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)?;
            }
            if fs::symlink_metadata(&dst).is_ok() {
                return Err(error(format!(
                    "snapshot destination already exists: {}",
                    dst.display()
                )));
            }
            let meta = fs::symlink_metadata(&src)?;
            if meta.file_type().is_symlink() {
                rushdino_common::platform_fs::symlink(fs::read_link(src)?, dst)?;
            } else if meta.is_file() {
                fs::copy(src, dst)?;
            } else {
                return Err(error(format!(
                    "unsupported untracked file: {}",
                    relative.display()
                )));
            }
        }
        let snapshot = manifest(&path)?;
        if snapshot != source_manifest || manifest(&root)? != source_manifest {
            return Err(error(
                "source changed during snapshot or cannot be reproduced safely",
            ));
        }
        record.files = snapshot;
        record.ready = true;
        write_record(&common, &name, &record)?;
        Ok(())
    })();
    if let Err(e) = setup {
        return Err(error(format!(
            "worktree retained at {} (branch {}) after snapshot failed: {e}",
            path.display(),
            branch
        )));
    }
    Ok(worktree)
}

pub fn list(repo: &Path) -> Result<Vec<DelegationWorktreeStatus>> {
    let common = common(repo)?;
    let _lock = Lock::acquire(&common)?;
    let dir = common.join("rushdino-delegations");
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let linked = worktrees(repo)?;
    let main = linked
        .first()
        .ok_or_else(|| error("repository has no main checkout"))?;
    let main_head = string(run(main, &["rev-parse", "HEAD"])?)?;
    let mut result = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension() != Some(OsStr::new("json")) {
            continue;
        }
        let record: Record =
            serde_json::from_slice(&fs::read(path)?).map_err(|e| error(e.to_string()))?;
        let dirty = !record.ready
            || string(run(&record.worktree.path, &["rev-parse", "HEAD"])?)?
                != record.worktree.baseline_commit
            || manifest(&record.worktree.path)? != record.files;
        // Merged iff the assignment made commits beyond the original source snapshot and that HEAD is an ancestor of the main checkout HEAD.
        let merged = !record.source_commit.is_empty()
            && run(&record.worktree.path, &["rev-parse", "HEAD"])
                .and_then(string)
                .is_ok_and(|head| head != record.source_commit)
            && run(
                &record.worktree.path,
                &["merge-base", "--is-ancestor", "HEAD", &main_head],
            )
            .is_ok();
        let name = record
            .worktree
            .path
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| error("invalid worktree path"))?;
        let active = match assignment_lease(&common, name) {
            Ok(_lease) => false,
            Err(AppError::Conflict(_)) => true,
            Err(e) => return Err(e),
        };
        result.push(DelegationWorktreeStatus {
            worktree: record.worktree,
            dirty,
            merged,
            ready: record.ready,
            active,
        });
    }
    result.sort_by(|a, b| a.worktree.path.cmp(&b.worktree.path));
    Ok(result)
}

pub fn gc(repo: &Path) -> Result<Vec<DelegationWorktree>> {
    let mut removed = Vec::new();
    for item in list(repo)? {
        if !item.dirty && !item.active && item.ready && item.merged {
            remove(repo, &item.worktree.path)?;
            removed.push(item.worktree);
        }
    }
    Ok(removed)
}

struct TemporaryIndex(PathBuf);
impl Drop for TemporaryIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn index_git(repo: &Path, index: &Path, args: &[OsString]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .env("GIT_INDEX_FILE", index)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(error(format!(
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

fn index_has_changes(path: &Path) -> Result<bool> {
    if !run(path, &["diff", "--cached", "--name-only", "-z"])?.is_empty() {
        return Ok(true);
    }
    let debug = run(path, &["ls-files", "--debug", "-z"])?;
    for line in debug.split(|b| *b == b'\n') {
        if let Some(offset) = line.windows(7).position(|part| part == b"flags: ") {
            let flags = std::str::from_utf8(&line[offset + 7..])
                .map_err(|_| error("invalid Git index flags"))?;
            let flags = u32::from_str_radix(flags.trim(), 16)
                .map_err(|_| error("invalid Git index flags"))?;
            if flags & 0x20000000 != 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Commit changes made after the snapshot, refusing edits to pre-existing dirty paths.
pub fn finish(repo: &Path, path: &Path, message: &str) -> Result<Option<String>> {
    if message.trim().is_empty() {
        return Err(error("commit message is empty"));
    }
    let common = common(repo)?;
    let _lock = Lock::acquire(&common)?;
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| error("invalid worktree path"))?;
    let mut record: Record = serde_json::from_slice(&fs::read(record_path(&common, name))?)
        .map_err(|e| error(e.to_string()))?;
    if !record.ready {
        return Err(AppError::Conflict(
            "worktree snapshot did not complete".into(),
        ));
    }
    if path != record.worktree.path || !worktrees(repo)?.contains(&path.to_path_buf()) {
        return Err(error("not a registered delegation worktree"));
    }
    if string(run(path, &["rev-parse", "HEAD"])?)? != record.worktree.baseline_commit {
        return Err(AppError::Conflict(
            "worktree HEAD changed since its snapshot".into(),
        ));
    }
    if string(run(path, &["symbolic-ref", "--short", "HEAD"])?)? != record.worktree.branch {
        return Err(AppError::Conflict(
            "worktree branch changed since its snapshot".into(),
        ));
    }
    let real_index = PathBuf::from(string(run(
        path,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?)?);
    let mut lock_name = real_index.as_os_str().to_os_string();
    lock_name.push(".lock");
    let lock_path = PathBuf::from(lock_name);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)?;
    let index_lock = TemporaryIndex(lock_path);
    if index_has_changes(path)? {
        return Err(AppError::Conflict(
            "worktree index contains staged changes".into(),
        ));
    }
    let current = manifest(path)?;
    let changed: BTreeSet<PathBuf> = record
        .files
        .keys()
        .chain(current.keys())
        .filter(|p| record.files.get(*p) != current.get(*p))
        .cloned()
        .collect();
    if let Some(conflict) = changed.intersection(&record.baseline_dirty_paths).next() {
        return Err(AppError::Conflict(format!(
            "assignment changed a pre-existing dirty path: {}",
            conflict.display()
        )));
    }
    if changed.is_empty() {
        return Ok(None);
    }
    if changed.iter().any(|p| {
        record
            .files
            .get(p)
            .is_some_and(|value| value.starts_with("link:"))
            || current
                .get(p)
                .is_some_and(|value| value.starts_with("link:"))
    }) {
        return Err(AppError::Conflict(
            "assignment changed a symbolic link".into(),
        ));
    }
    let index = TemporaryIndex(common.join(format!("rushdino-index-{}", Uuid::new_v4())));
    index_git(path, &index.0, &["read-tree".into(), "HEAD".into()])?;
    let mut args: Vec<OsString> = ["--literal-pathspecs", "add", "-A", "--"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.extend(changed.iter().map(|p| p.as_os_str().to_owned()));
    index_git(path, &index.0, &args)?;
    if manifest(path)? != current {
        return Err(AppError::Conflict("worktree changed during handoff".into()));
    }
    let tree = string(index_git(path, &index.0, &["write-tree".into()])?)?;
    if tree == string(run(path, &["rev-parse", "HEAD^{tree}"])?)? {
        return Ok(None);
    }
    let commit = string(run(
        path,
        &[
            "commit-tree",
            &tree,
            "-p",
            &record.worktree.baseline_commit,
            "-m",
            message,
        ],
    )?)?;
    let updated_index =
        TemporaryIndex(common.join(format!("rushdino-updated-index-{}", Uuid::new_v4())));
    fs::copy(&real_index, &updated_index.0)?;
    index_git(
        path,
        &updated_index.0,
        &[
            "read-tree".into(),
            "-m".into(),
            record.worktree.baseline_commit.clone().into(),
            commit.clone().into(),
        ],
    )?;
    fs::copy(&updated_index.0, &index_lock.0)?;
    let reference = format!("refs/heads/{}", record.worktree.branch);
    run(
        path,
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "update-ref",
            "-m",
            "delegation handoff",
            &reference,
            &commit,
            &record.worktree.baseline_commit,
        ],
    )?;
    if let Err(e) = fs::rename(&index_lock.0, &real_index) {
        return Err(error(format!(
            "commit {commit} was created, but the worktree index could not be refreshed: {e}"
        )));
    }
    record.worktree.baseline_commit = commit.clone();
    record.files = current;
    if let Err(e) = write_record(&common, name, &record) {
        return Err(error(format!(
            "commit {commit} was created, but its baseline could not be recorded: {e}"
        )));
    }
    Ok(Some(commit))
}

pub fn remove(repo: &Path, path: &Path) -> Result<()> {
    let common = common(repo)?;
    let _lock = Lock::acquire(&common)?;
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| error("invalid worktree path"))?;
    let record_path = record_path(&common, name);
    let record: Record =
        serde_json::from_slice(&fs::read(&record_path)?).map_err(|e| error(e.to_string()))?;
    if !record.ready {
        return Err(AppError::Conflict(
            "worktree snapshot did not complete; inspect it before recovery".into(),
        ));
    }
    if path != record.worktree.path || !worktrees(repo)?.contains(&path.to_path_buf()) {
        return Err(error("not a registered delegation worktree"));
    }
    let _lease = assignment_lease(&common, name)?;
    if string(run(path, &["rev-parse", "HEAD"])?)? != record.worktree.baseline_commit
        || manifest(path)? != record.files
    {
        return Err(AppError::Conflict(format!(
            "worktree has assignment changes: {}",
            path.display()
        )));
    }
    if !run(
        path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    )?
    .is_empty()
    {
        return Err(AppError::Conflict("worktree contains ignored files".into()));
    }
    // Git refuses removal of the initial overlay when it is dirty. Keep it rather than force removal.
    git(
        repo,
        &[
            OsStr::new("-c"),
            OsStr::new("core.hooksPath=/dev/null"),
            OsStr::new("worktree"),
            OsStr::new("remove"),
            path.as_os_str(),
        ],
    )?;
    fs::remove_file(record_path)?;
    Ok(())
}
#[cfg(test)]
#[path = "delegation_worktrees_tests.rs"]
mod tests;
