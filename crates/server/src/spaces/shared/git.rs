//! Shared hardened git process helpers for Spaces.

use std::path::{Path, PathBuf};

pub(crate) const SAFE_GIT_ENV_REMOVALS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
];

pub(crate) const SAFE_GIT_BASE_ARGS: &[&str] = &[
    "--no-lazy-fetch",
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];

pub(crate) fn safe_git_command(repo: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_LAZY_FETCH", "1");
    for var in SAFE_GIT_ENV_REMOVALS {
        command.env_remove(var);
    }
    command.args(SAFE_GIT_BASE_ARGS).arg("-C").arg(repo);
    command
}

pub(crate) fn git_repo_toplevel(folder: &Path) -> Option<PathBuf> {
    let output = safe_git_command(folder)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty())
        .then(|| Path::new(&text).canonicalize().ok())
        .flatten()
}

pub(crate) fn is_git_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case(".git")
}

pub(crate) fn current_git_branch(folder: &Path) -> String {
    let Ok(output) = safe_git_command(folder)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
    else {
        return "main".to_owned();
    };
    if !output.status.success() {
        return "main".to_owned();
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if text.is_empty() || text == "HEAD" {
        "main".to_owned()
    } else {
        text
    }
}

/// Async wrapper around [`current_git_branch`] so git never blocks a Tokio worker thread.
pub(crate) async fn current_git_branch_async(folder: PathBuf) -> String {
    tokio::task::spawn_blocking(move || current_git_branch(&folder))
        .await
        .unwrap_or_else(|_| "main".to_owned())
}
