//! Pre-write git repository snapshots and non-destructive working-tree restore.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use chrono::Utc;
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use uuid::Uuid;

use super::{
    store::{SandboxCheckpoint, SandboxStore},
    zones::canonicalize_path,
};

/// Result returned after restoring a git checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub restored: Vec<String>,
    pub removed: Vec<String>,
    pub head_now: Option<String>,
}

/// Manages pre-write git checkpoints (at most one snapshot per `(run_id, repo)`).
#[derive(Clone)]
pub struct CheckpointManager {
    store: SandboxStore,
}

impl CheckpointManager {
    pub fn new(store: SandboxStore) -> Self {
        Self { store }
    }

    /// Captures a snapshot of the git repository containing `target_path` if this `run_id`
    /// has not already snapshotted that repo. Never mutates the user's working tree or `.git/index`.
    pub async fn snapshot_if_needed(
        &self,
        run_id: &str,
        bot_id: &str,
        target_path: &Path,
    ) -> Result<Option<SandboxCheckpoint>> {
        let Some(probe_dir) = existing_dir_ancestor(target_path) else {
            return Ok(None);
        };

        let Some(repo_root) = git_repo_root(&probe_dir).await else {
            return Ok(None);
        };
        let repo_str = repo_root.display().to_string();

        if let Some(existing) = self
            .store
            .find_checkpoint_for_run_repo(run_id, &repo_str)
            .await?
        {
            return Ok(Some(existing));
        }

        let head_before = git_head_sha(&repo_root).await;
        let snapshot_ref = write_snapshot_tree(&repo_root).await?;
        let untracked = list_untracked_files(&repo_root).await?;

        let checkpoint = SandboxCheckpoint {
            id: Uuid::new_v4().to_string(),
            run_id: run_id.trim().to_owned(),
            bot_id: bot_id.trim().to_owned(),
            repo: repo_str.clone(),
            snapshot_ref,
            head_before,
            untracked,
            created_at: Utc::now().to_rfc3339(),
            restored_at: None,
        };

        self.store.insert_checkpoint(&checkpoint).await?;
        // Re-fetch in case a concurrent write won the `(run_id, repo)` unique index.
        let stored = self
            .store
            .find_checkpoint_for_run_repo(run_id, &repo_str)
            .await?
            .unwrap_or(checkpoint);
        Ok(Some(stored))
    }

    /// Restores tracked files back to the checkpoint's snapshot tree and removes files
    /// created after the snapshot, while keeping any new commits intact.
    pub async fn restore(&self, checkpoint_id: &str) -> Result<RestoreResult> {
        let Some(checkpoint) = self.store.get_checkpoint(checkpoint_id).await? else {
            return Err(AppError::NotFound(format!(
                "sandbox checkpoint '{checkpoint_id}' not found"
            )));
        };

        let repo_root = PathBuf::from(&checkpoint.repo);
        if !repo_root.is_dir() {
            return Err(AppError::NotFound(format!(
                "checkpoint repository '{}' no longer exists",
                checkpoint.repo
            )));
        }

        let pre_untracked: HashSet<String> = checkpoint.untracked.iter().cloned().collect();
        let snapshot_files: HashSet<String> = list_tree_files(&repo_root, &checkpoint.snapshot_ref)
            .await?
            .into_iter()
            .collect();

        // 1. Load snapshot tree into a temporary index so we never clobber `.git/index` or `HEAD`.
        let temp_index = TempFileGuard::new(
            std::env::temp_dir().join(format!("rushdino-restore-idx-{}", Uuid::new_v4())),
        );
        run_git_with_index(
            &repo_root,
            temp_index.path(),
            &["read-tree", &checkpoint.snapshot_ref],
        )
        .await?;

        // 2. Compare snapshot tree against current working tree.
        let diff_raw = run_git_with_index(
            &repo_root,
            temp_index.path(),
            &["diff-files", "--name-only", "-z"],
        )
        .await?;
        let mut to_restore: Vec<String> = split_nul_paths(&diff_raw);
        to_restore.sort();
        to_restore.dedup();

        // Restore each modified or deleted file from the snapshot tree into the working tree.
        if !to_restore.is_empty() {
            let mut args: Vec<String> = vec![
                "checkout-index".to_owned(),
                "-f".to_owned(),
                "--".to_owned(),
            ];
            args.extend(to_restore.iter().cloned());
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run_git_with_index(&repo_root, temp_index.path(), &arg_refs).await?;
        }

        // 3. Identify files added after the snapshot (both newly tracked in HEAD/index and newly untracked).
        let current_tracked: Vec<String> = list_tracked_files(&repo_root).await?;
        let current_untracked: Vec<String> = list_untracked_files(&repo_root).await?;

        let mut removed = Vec::new();
        let mut removed_set = HashSet::new();

        for rel in current_tracked.into_iter().chain(current_untracked) {
            if snapshot_files.contains(&rel) || pre_untracked.contains(&rel) {
                continue;
            }
            if !removed_set.insert(rel.clone()) {
                continue;
            }
            let abs = repo_root.join(&rel);
            if abs.exists() || abs.symlink_metadata().is_ok() {
                if abs.is_dir() {
                    let _ = fs::remove_dir_all(&abs);
                } else {
                    let _ = fs::remove_file(&abs);
                    prune_empty_parents(&abs, &repo_root);
                }
                removed.push(rel);
            }
        }

        to_restore.sort();
        removed.sort();

        // 4. Keep commits intact; report `headNow` if HEAD moved since `head_before`.
        let current_head = git_head_sha(&repo_root).await;
        let head_now = if current_head != checkpoint.head_before {
            current_head
        } else {
            None
        };

        let restored_at = Utc::now().to_rfc3339();
        self.store
            .mark_checkpoint_restored(&checkpoint.id, &restored_at)
            .await?;

        Ok(RestoreResult {
            restored: to_restore,
            removed,
            head_now,
        })
    }
}

fn existing_dir_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.is_dir() {
            return Some(canonicalize_path(p));
        }
        cur = p.parent();
    }
    None
}

async fn git_repo_root(dir: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(dir)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if text.is_empty() {
        return None;
    }
    Some(canonicalize_path(Path::new(&text)))
}

async fn git_head_sha(repo_root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["rev-parse", "--verify", "HEAD"])
        .current_dir(repo_root)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!sha.is_empty()).then_some(sha)
}

async fn write_snapshot_tree(repo_root: &Path) -> Result<String> {
    let temp_index = TempFileGuard::new(
        std::env::temp_dir().join(format!("rushdino-snap-idx-{}", Uuid::new_v4())),
    );

    // Resolve the repository's real index path (handles normal repos and git worktrees).
    let index_out = Command::new("git")
        .args(["rev-parse", "--git-path", "index"])
        .current_dir(repo_root)
        .output()
        .await?;
    if index_out.status.success() {
        let rel_idx = String::from_utf8_lossy(&index_out.stdout).trim().to_owned();
        if !rel_idx.is_empty() {
            let real_index = if Path::new(&rel_idx).is_absolute() {
                PathBuf::from(rel_idx)
            } else {
                repo_root.join(rel_idx)
            };
            if real_index.exists() {
                fs::copy(&real_index, temp_index.path())?;
            }
        }
    }

    // Stage tracked working-tree modifications/deletions into the temporary index only.
    let _ = run_git_with_index(repo_root, temp_index.path(), &["add", "-u"]).await?;
    let tree_bytes = run_git_with_index(repo_root, temp_index.path(), &["write-tree"]).await?;
    let tree_sha = String::from_utf8_lossy(&tree_bytes).trim().to_owned();
    if tree_sha.is_empty() {
        return Err(AppError::Agent("git write-tree returned empty ref".into()));
    }
    Ok(tree_sha)
}

async fn list_untracked_files(repo_root: &Path) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .current_dir(repo_root)
        .output()
        .await?;
    if !out.status.success() {
        return Err(AppError::Agent(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(split_nul_paths(&out.stdout))
}

async fn list_tracked_files(repo_root: &Path) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(repo_root)
        .output()
        .await?;
    if !out.status.success() {
        return Err(AppError::Agent(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(split_nul_paths(&out.stdout))
}

async fn list_tree_files(repo_root: &Path, tree_ref: &str) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-tree", "-r", "--name-only", "-z", tree_ref])
        .current_dir(repo_root)
        .output()
        .await?;
    if !out.status.success() {
        return Err(AppError::Agent(format!(
            "git ls-tree failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(split_nul_paths(&out.stdout))
}

async fn run_git_with_index(repo_root: &Path, index_path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo_root)
        .env("GIT_INDEX_FILE", index_path)
        .output()
        .await?;
    if !out.status.success() {
        return Err(AppError::Agent(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(out.stdout)
}

fn split_nul_paths(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

fn prune_empty_parents(file_path: &Path, repo_root: &Path) {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == repo_root || !dir.starts_with(repo_root) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

struct TempFileGuard(PathBuf);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
