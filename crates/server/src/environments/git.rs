//! Git worktrees for environments, created inside the project folder.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use tokio::{io::AsyncWriteExt, process::Command};

use rushdino_common::{AppError, Result};

/// Worktrees live here, relative to the repository root; the path is excluded from Git status.
pub(crate) const WORKTREES_DIR: &str = ".rushdino/worktrees";
const EXCLUDE_LINE: &str = "/.rushdino/worktrees/";
/// Gitignored files to copy into a new worktree, one pattern per line, as Claude Code reads it.
const INCLUDE_FILE: &str = ".worktreeinclude";
/// Run from a new worktree, as committed there, before `[setup] run`.
pub(crate) const SETUP_HOOK: &str = ".rushdino/hooks/worktree-setup";

async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .await
        .map_err(|error| AppError::Agent(format!("cannot run git: {error}")))?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `folder` canonicalized, refused unless it is the root of a Git repository.
pub(crate) async fn repository_root(folder: &Path) -> Result<PathBuf> {
    let folder = folder.canonicalize().map_err(|_| {
        AppError::Validation(format!("{} is not an existing folder", folder.display()))
    })?;
    let top = git(&folder, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(|_| {
            AppError::Validation(format!("{} is not a Git repository", folder.display()))
        })?;
    let top = Path::new(&top).canonicalize()?;
    if top != folder {
        return Err(AppError::Validation(format!(
            "{} is inside the repository {}; link the repository root as the project folder",
            folder.display(),
            top.display()
        )));
    }
    Ok(folder)
}

pub(crate) async fn resolve_commit(root: &Path, base: &str) -> Result<String> {
    if base.starts_with('-') {
        return Err(AppError::Validation(format!("{base:?} is not a Git ref")));
    }
    git(
        root,
        &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
    )
    .await
    .map_err(|_| AppError::Validation(format!("{base:?} does not name a commit")))
}

pub(crate) async fn branch_exists(root: &Path, branch: &str) -> Result<bool> {
    Ok(git(
        root,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await
    .is_ok())
}

/// Adds the worktrees directory to the repository's `info/exclude`, not its `.gitignore`.
pub(crate) async fn exclude_worktrees(root: &Path) -> Result<()> {
    let common = git(root, &["rev-parse", "--git-common-dir"]).await?;
    let common = root.join(common);
    let info = common.join("info");
    std::fs::create_dir_all(&info)?;
    let exclude = info.join("exclude");
    let current = std::fs::read_to_string(&exclude).unwrap_or_default();
    if current.lines().any(|line| line.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    let separator = if current.is_empty() || current.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::write(
        &exclude,
        format!("{current}{separator}# RushDino environments\n{EXCLUDE_LINE}\n"),
    )?;
    Ok(())
}

pub(crate) async fn add_worktree(
    root: &Path,
    path: &Path,
    branch: &str,
    commit: &str,
) -> Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| AppError::Validation("worktree path is not UTF-8".into()))?;
    git(
        root,
        &["worktree", "add", "--quiet", "-b", branch, path, commit],
    )
    .await?;
    Ok(())
}

/// Copies the files that match the root's `.worktreeinclude` and are gitignored into `path`, as
/// `scripts/worktree/create.sh` does. Untracked files of sibling worktrees are never listed:
/// `ls-files` does not descend into another worktree.
pub(crate) async fn copy_included(root: &Path, path: &Path) -> Result<()> {
    if !root.join(INCLUDE_FILE).is_file() {
        return Ok(());
    }
    let matched = git(
        root,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            &format!("--exclude-from={INCLUDE_FILE}"),
        ],
    )
    .await?;
    let matched: Vec<&str> = matched.split('\0').filter(|f| !f.is_empty()).collect();
    if matched.is_empty() {
        return Ok(());
    }
    // `check-ignore` exits 1 when none of the paths is ignored.
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "-z", "--stdin"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| AppError::Agent(format!("cannot run git: {error}")))?;
    let mut input = matched.join("\0");
    input.push('\0');
    // Written beside the read, so a large listing cannot fill both pipes.
    let writer = child
        .stdin
        .take()
        .map(|mut stdin| tokio::spawn(async move { stdin.write_all(input.as_bytes()).await }));
    let output = child.wait_with_output().await?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(AppError::Validation(format!(
            "git check-ignore failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    if let Some(writer) = writer {
        writer
            .await
            .map_err(|error| AppError::Agent(format!("git check-ignore input: {error}")))??;
    }
    for file in String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|f| !f.is_empty())
    {
        let target = path.join(file);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(root.join(file), &target)
            .map_err(|error| AppError::Validation(format!("cannot copy {file}: {error}")))?;
    }
    Ok(())
}

/// Removes the worktree and its administrative files; the branch stays.
pub(crate) async fn remove_worktree(root: &Path, path: &Path) -> Result<()> {
    if path.exists() {
        let text = path
            .to_str()
            .ok_or_else(|| AppError::Validation("worktree path is not UTF-8".into()))?;
        if git(root, &["worktree", "remove", "--force", text])
            .await
            .is_err()
        {
            std::fs::remove_dir_all(path)?;
        }
    }
    git(root, &["worktree", "prune"]).await?;
    Ok(())
}

/// The branch checked out at `dir`, or `None` on a detached HEAD.
pub(crate) async fn current_branch(dir: &Path) -> Result<Option<String>> {
    Ok(git(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"])
        .await
        .ok()
        .filter(|branch| !branch.is_empty()))
}

/// Whether `dir` has uncommitted changes or untracked files (environment worktrees excluded).
pub(crate) async fn is_dirty(dir: &Path) -> Result<bool> {
    Ok(!git(dir, &["status", "--porcelain"]).await?.is_empty())
}

/// Whether `commit` is already contained in `into`.
pub(crate) async fn is_merged(root: &Path, commit: &str, into: &str) -> bool {
    git(root, &["merge-base", "--is-ancestor", commit, into])
        .await
        .is_ok()
}

pub(crate) async fn remote_url(root: &Path, remote: &str) -> Option<String> {
    git(root, &["remote", "get-url", remote]).await.ok()
}

/// Merges `reference` into the branch checked out at `dir`, aborting a merge that stops on a
/// conflict so `dir` is left as it was.
pub(crate) async fn merge(dir: &Path, reference: &str, no_ff: bool) -> Result<()> {
    let mut args = vec!["merge", "--no-edit"];
    if no_ff {
        args.push("--no-ff");
    }
    args.push(reference);
    let merged = git(dir, &args).await;
    if merged.is_err() {
        let _ = git(dir, &["merge", "--abort"]).await;
    }
    merged.map(|_| ())
}

pub(crate) async fn push(root: &Path, remote: &str, branch: &str) -> Result<()> {
    git(root, &["push", "--set-upstream", remote, branch])
        .await
        .map(|_| ())
}

/// `git branch -d`: refuses a branch that is not merged.
pub(crate) async fn delete_merged_branch(root: &Path, branch: &str) -> Result<()> {
    git(root, &["branch", "-d", branch]).await.map(|_| ())
}

pub(crate) async fn subject(root: &Path, commit: &str) -> Result<String> {
    git(root, &["log", "-1", "--format=%s", commit]).await
}
