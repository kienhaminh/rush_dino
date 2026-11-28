//! Per-session working copies for Build projects (docs/features/spaces.md, Build Space).
//!
//! A session on a project that is a repository's top level with its own `.git` directory works in
//! `<project>/.rushdino/worktrees/<name>`: a `git clone --shared` of the project on its own
//! branch, with its own `.git` inside the folder. The clone reads the project's objects through
//! `objects/info/alternates` and writes only its own, so everything a session's bots write,
//! commits included, stays inside the folder the fence allows; the project's `.git` is never
//! writable to them. The server brings the session branch into the project without any git
//! transport (see [`sync_branch`]) and never runs a git command that reads the clone's own config,
//! which the bots can rewrite. Keep it that way: the clone's `origin` is the project's upstream
//! URL, for the bots' own pushes, and must never be fetched by the server.

use std::path::{Component, Path, PathBuf};
use std::process::Command;

use rushdino_common::{AppError, Result};

/// Where session worktrees live, relative to the project folder.
const WORKTREES_DIR: [&str; 2] = [".rushdino", "worktrees"];
/// The exclude line that keeps the worktrees out of the project's `git status`.
const EXCLUDE_LINE: &str = "/.rushdino/";

/// `git -C <repo>` with the repository's hooks and fsmonitor off, no prompt and no lazy fetch.
pub(crate) fn git(repo: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .arg("-C")
        .arg(repo);
    command
}

fn git_ok(command: &mut Command) -> Result<String> {
    let output = command
        .output()
        .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(AppError::Agent(format!(
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// A session's working copy inside its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionWorktree {
    /// The working copy, a direct child of `<project>/.rushdino/worktrees`.
    pub path: PathBuf,
    /// The project's own `.git` directory.
    pub project_git: PathBuf,
}

/// The project's own `.git` directory, when `project` (canonical) is a repository's top level
/// that holds it. A linked worktree (a `.git` file) or a folder inside a repository has none.
pub fn own_git_dir(project: &Path) -> Option<PathBuf> {
    let dot_git = project.join(".git");
    let meta = std::fs::symlink_metadata(&dot_git).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let top = git_ok(git(project).args(["rev-parse", "--show-toplevel"])).ok()?;
    let top = Path::new(top.trim()).canonicalize().ok()?;
    (top == project)
        .then(|| dot_git.canonicalize().ok())
        .flatten()
}

fn worktrees_parent(project: &Path) -> PathBuf {
    WORKTREES_DIR
        .iter()
        .fold(project.to_path_buf(), |acc, part| acc.join(part))
}

/// Creates the session's working copy on a new `branch` from the project's `HEAD`, or returns
/// `None` for a folder that has no `.git` directory of its own (its sessions work in place).
pub fn create(project: &Path, name: &str, branch: &str) -> Result<Option<SessionWorktree>> {
    let Some(project_git) = own_git_dir(project) else {
        return Ok(None);
    };
    refuse_filter_drivers(project)?;
    if !valid_name(name) {
        return Err(AppError::Validation(format!(
            "`{name}` is not a valid worktree name"
        )));
    }
    let parent = worktrees_parent(project);
    std::fs::create_dir_all(&parent).map_err(|error| {
        AppError::Agent(format!("could not create `{}`: {error}", parent.display()))
    })?;
    if parent.canonicalize()? != parent {
        return Err(AppError::Validation(format!(
            "`{}` leads outside the project",
            parent.display()
        )));
    }
    ensure_excluded(&project_git)?;
    let path = parent.join(name);
    if std::fs::symlink_metadata(&path).is_ok() {
        return Err(AppError::Validation(format!(
            "`{}` already exists",
            path.display()
        )));
    }
    let head = git_ok(git(project).args(["rev-parse", "--verify", "HEAD^{commit}"]))?;
    let head = head.trim().to_owned();
    // The clone is new and its config is git's own, so the checkout below runs no bot code; it
    // runs outside the fence, which is why filter drivers are refused above.
    git_ok(
        git(project)
            .args(["clone", "--quiet", "--shared", "--no-checkout", "--no-tags"])
            .arg(project)
            .arg(&path),
    )?;
    let worktree = SessionWorktree {
        path: path.canonicalize()?,
        project_git,
    };
    git_ok(git(&worktree.path).args(["checkout", "--quiet", "--no-track", "-b", branch, &head]))?;
    // `origin` is where the project pushes, so a bot can push its branch when asked; the project
    // folder itself stays reachable as `project`.
    let upstream = git_ok(git(project).args(["config", "--get", "remote.origin.url"]))
        .map(|url| url.trim().to_owned())
        .ok()
        .filter(|url| !url.is_empty());
    if let Some(url) = upstream {
        git_ok(git(&worktree.path).args(["remote", "rename", "origin", "project"]))?;
        git_ok(git(&worktree.path).args(["remote", "add", "origin", &url]))?;
    }
    Ok(Some(worktree))
}

/// The working copy a session recorded, checked again against its project: a real directory (not
/// a link) that is a direct child of `<project>/.rushdino/worktrees`, in a project that still
/// holds its own `.git`.
pub fn locate(project: &Path, recorded: &Path) -> Result<SessionWorktree> {
    let project_git = own_git_dir(project).ok_or_else(|| {
        AppError::Validation(format!(
            "project `{}` no longer holds its own `.git`",
            project.display()
        ))
    })?;
    let name = recorded
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| valid_name(name))
        .ok_or_else(|| AppError::Validation("invalid session worktree path".into()))?;
    let path = worktrees_parent(project).join(name);
    let real_dir = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
    if !real_dir || path.canonicalize().ok().as_deref() != Some(path.as_path()) {
        return Err(AppError::Validation(format!(
            "this session's worktree `{}` is not available",
            recorded.display()
        )));
    }
    Ok(SessionWorktree { path, project_git })
}

/// Brings the working copy's `branch` into the project as `refs/heads/<branch>`, fast-forward
/// only. Returns `false` when the working copy has no such branch or the project's branch has
/// moved elsewhere.
///
/// No git transport runs: the branch tip is read from the working copy's ref files, its new
/// objects are packed by the project's own git (which reads them through a one-off alternate)
/// and `index-pack --strict` hashes every one before it lands, so no URL rewrite, protocol or
/// command from any config is consulted.
pub fn sync_branch(project: &Path, worktree: &SessionWorktree, branch: &str) -> Result<bool> {
    let Some(tip) = branch_tip(&worktree.path.join(".git"), branch) else {
        return Ok(false);
    };
    let reference = format!("refs/heads/{branch}");
    let current = git_ok(git(project).args(["rev-parse", "--verify", "--quiet", &reference]))
        .ok()
        .map(|sha| sha.trim().to_owned());
    if current.as_deref() == Some(tip.as_str()) {
        return Ok(true);
    }
    let clone_objects = worktree.path.join(".git").join("objects");
    let mut revs = format!("{tip}\n");
    let head = git_ok(git(project).args(["rev-parse", "--verify", "--quiet", "HEAD"]));
    for known in head.iter().chain(current.iter()) {
        revs.push_str(&format!("^{}\n", known.trim()));
    }
    let pack = run_with_input(
        git(project)
            .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &clone_objects)
            // The clone's index files are the bots'; read objects only, not their graphs.
            .args([
                "-c",
                "core.commitGraph=false",
                "-c",
                "core.multiPackIndex=false",
                "-c",
                "pack.useBitmaps=false",
                "pack-objects",
                "--revs",
                "--stdout",
                "--quiet",
            ]),
        revs.as_bytes(),
    )?;
    run_with_input(
        git(project).args(["index-pack", "--stdin", "--strict", "--fix-thin"]),
        &pack,
    )?;
    if let Some(current) = current.as_deref() {
        let ancestor = git(project)
            .args(["merge-base", "--is-ancestor", current, &tip])
            .status()
            .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
        if !ancestor.success() {
            return Ok(false);
        }
    }
    git_ok(git(project).args([
        "update-ref",
        &reference,
        &tip,
        current.as_deref().unwrap_or(""),
    ]))?;
    Ok(true)
}

/// The commit `refs/heads/<branch>` names in a git directory the bots can write: its loose ref
/// file, else its line in `packed-refs`. Only a full hex object name is accepted.
fn branch_tip(git_dir: &Path, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}");
    let loose = read_small(&git_dir.join(&reference));
    let tip = if loose.trim().is_empty() {
        let packed = read_small(&git_dir.join("packed-refs"));
        packed
            .lines()
            .find_map(|line| {
                let (sha, name) = line.split_once(' ')?;
                (name == reference).then(|| sha.to_owned())
            })
            .unwrap_or_default()
    } else {
        loose.trim().to_owned()
    };
    let hex = tip.len() == 40 || tip.len() == 64;
    (hex && tip.chars().all(|ch| ch.is_ascii_hexdigit())).then(|| tip.to_ascii_lowercase())
}

fn run_with_input(command: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
    let mut stdin = child.stdin.take().expect("piped stdin");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let output = child
        .wait_with_output()
        .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
    let _ = writer.join();
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(AppError::Agent(format!(
            "git failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// Whether the working copy has work its `branch` does not hold: edited tracked files, new files
/// git would not ignore, or a `HEAD` moved off the branch. Syncs the branch first and compares
/// through the project's own `.git` with a throwaway index, never the working copy's config.
pub fn has_uncommitted_changes(
    project: &Path,
    worktree: &SessionWorktree,
    branch: &str,
) -> Result<bool> {
    refuse_filter_drivers(project)?;
    let head = read_small(&worktree.path.join(".git").join("HEAD"));
    if head.trim() != format!("ref: refs/heads/{branch}")
        || !sync_branch(project, worktree, branch)?
    {
        return Ok(true);
    }
    let reference = format!("refs/heads/{branch}");
    let index = tempfile::NamedTempFile::new()?;
    let in_tree = || {
        let mut command = git(project);
        command
            .env("GIT_DIR", &worktree.project_git)
            .env("GIT_WORK_TREE", &worktree.path)
            .env("GIT_INDEX_FILE", index.path())
            .args(["-c", "core.untrackedCache=false"]);
        command
    };
    git_ok(in_tree().args(["read-tree", &reference]))?;
    let _ = in_tree().args(["update-index", "-q", "--refresh"]).output();
    let tracked = in_tree()
        .args(["diff-index", "--quiet", &reference, "--"])
        .status()
        .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
    if !tracked.success() {
        return Ok(true);
    }
    let untracked =
        git_ok(in_tree().args(["ls-files", "--others", "--exclude-standard", "--directory"]))?;
    Ok(!untracked.trim().is_empty())
}

/// Removes the working copy (never following a link out of it). Its branch stays in the project
/// when [`sync_branch`] brought it there.
pub fn remove(worktree: &SessionWorktree) -> Result<()> {
    let parent = worktree.path.parent().unwrap_or(&worktree.path);
    if parent.canonicalize().ok().as_deref() != Some(parent) {
        return Err(AppError::Validation(format!(
            "`{}` now leads somewhere else; remove the worktree yourself",
            parent.display()
        )));
    }
    std::fs::remove_dir_all(&worktree.path).map_err(|error| {
        AppError::Agent(format!(
            "could not remove `{}`: {error}",
            worktree.path.display()
        ))
    })
}

/// At most 4 KiB of a file the bots may have written, as text.
fn read_small(path: &Path) -> String {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let Ok(file) = options.open(path) else {
        return String::new();
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return String::new();
    }
    let mut buf = Vec::new();
    let _ = file.take(4096).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

/// Bytes the folder takes on disk, links not followed. A folder that is gone measures zero.
pub fn disk_usage(folder: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            total = total.saturating_add(allocated(&meta));
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

#[cfg(unix)]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn allocated(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

/// A worktree name: one plain path component of ASCII letters, digits and `-`.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        && matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
}

/// Refuses a repository whose own config (`.git/config` and what it includes) defines a filter
/// driver: checking files out or comparing them would run it outside the fence. Drivers in the
/// operator's global or system config (such as Git LFS) are the operator's own and stay allowed.
fn refuse_filter_drivers(project: &Path) -> Result<()> {
    let output = git(project)
        .args([
            "config",
            "--local",
            "--includes",
            "--name-only",
            "--get-regexp",
            r"^filter\.",
        ])
        .output()
        .map_err(|error| AppError::Agent(format!("could not run git: {error}")))?;
    let names = String::from_utf8_lossy(&output.stdout);
    if let Some(first) = names.lines().find(|line| !line.trim().is_empty()) {
        return Err(AppError::Validation(format!(
            "this repository's git config defines a filter driver (`{first}`), which RushDino will not run outside the fence; Build Sessions need a repository without one"
        )));
    }
    Ok(())
}

/// Adds the worktrees folder to the repository's own `info/exclude`, once.
fn ensure_excluded(common_dir: &Path) -> Result<()> {
    let info = common_dir.join("info");
    std::fs::create_dir_all(&info)?;
    let exclude = info.join("exclude");
    let current = std::fs::read_to_string(&exclude).unwrap_or_default();
    if current.lines().any(|line| line.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(EXCLUDE_LINE);
    next.push('\n');
    std::fs::write(&exclude, next)?;
    Ok(())
}

#[cfg(test)]
#[path = "build_worktrees_tests.rs"]
mod tests;
