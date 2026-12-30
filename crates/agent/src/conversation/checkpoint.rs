//! Checkpoints (sandbox plan GĐ3, D5): before a bot's run first runs a command or writes a file
//! in a git repository, the server snapshots that repository's working tree, tracked and
//! untracked files alike (not ignored ones), as a commit kept alive by
//! `refs/rushdino/checkpoints/<id>`. Nothing is blocked; the operator puts the files back with
//! `rushdino security undo <id>`. The repository's index, branches and stash are never touched:
//! the snapshot is built in a throwaway index.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{LazyLock, Mutex},
    time::Duration,
};

use rushdino_common::{
    run_checkpoints::{self, Checkpoint, NewCheckpoint},
    security_log::{self, ActorKind, NewEvent},
    AppError, Result,
};
use serde::Serialize;
use sqlx::SqlitePool;
use tokio::io::AsyncWriteExt;

const SAFE_CONFIG: [(&str, &str); 5] = [
    ("core.hooksPath", "/dev/null"),
    ("core.fsmonitor", "false"),
    ("protocol.ext.allow", "never"),
    ("protocol.fd.allow", "never"),
    ("protocol.file.allow", "never"),
];

/// How long taking a snapshot may hold up the bot's first change.
const TAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long one git command of a snapshot or a restore may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);
/// Untracked files past this size, or this many, are left out of a snapshot: copying build
/// output nobody ignored into the repository's objects costs more than it saves.
const UNTRACKED_MAX_BYTES: u64 = 100 * 1024 * 1024;
const UNTRACKED_MAX_FILES: usize = 20_000;
/// The identity snapshot commits are made with.
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "RushDino"),
    ("GIT_AUTHOR_EMAIL", "checkpoint@rushdino.invalid"),
    ("GIT_COMMITTER_NAME", "RushDino"),
    ("GIT_COMMITTER_EMAIL", "checkpoint@rushdino.invalid"),
];
/// The ref prefix that keeps snapshots alive.
pub const REF_PREFIX: &str = "refs/rushdino/checkpoints/";

/// Folders a run already looked at, so later commands skip even the `git rev-parse`.
static SEEN: LazyLock<Mutex<HashSet<(String, PathBuf)>>> = LazyLock::new(Mutex::default);
const SEEN_MAX: usize = 10_000;

/// [`before_change`] for a file tool about to write in `dir`, in `ctx`'s run.
pub async fn before_tool_change(ctx: &crate::ToolContext, dir: &Path) {
    let (Some(pool), Some(run)) = (ctx.run_pool.as_deref(), ctx.run_id.as_deref()) else {
        return;
    };
    let pinned = match &ctx.space_binding {
        crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. } => {
            if crate::space_binding::ensure_live(ctx.mission_id.as_deref()).is_err() {
                return;
            }
            let Some(root) = ctx.pinned_folder() else {
                return;
            };
            Some(root)
        }
        crate::space_binding::SpaceBinding::DesktopSpace { .. }
        | crate::space_binding::SpaceBinding::None => None,
    };
    before_change(pool, run, ctx.actor(), dir, pinned).await;
}

/// Snapshots the repository holding `dir` (or the nearest folder above it that exists) before
/// `bot`'s run `run` first changes it. Best effort: a folder outside git, a repository whose own
/// config could run a program, or a slow snapshot only skips the checkpoint.
pub async fn before_change(
    pool: &SqlitePool,
    run: &str,
    bot: &str,
    dir: &Path,
    pinned: Option<&Path>,
) {
    if run.trim().is_empty() {
        return;
    }
    let Some(dir) = dir.ancestors().find(|folder| folder.is_dir()) else {
        return;
    };
    {
        let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if seen.len() >= SEEN_MAX {
            seen.clear();
        }
        if !seen.insert((run.to_owned(), dir.to_path_buf())) {
            return;
        }
    }
    match tokio::time::timeout(TAKE_TIMEOUT, take_scoped(pool, run, bot, dir, pinned)).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => {
            tracing::warn!(%error, run, bot, dir = %dir.display(), "no checkpoint taken");
        }
        Err(_) => {
            tracing::warn!(run, bot, dir = %dir.display(), "checkpoint timed out; none taken");
        }
    }
}

/// Takes `run`'s snapshot of the repository holding `dir`, unless it has one or `dir` is not in
/// a repository.
pub async fn take(
    pool: &SqlitePool,
    run: &str,
    bot: &str,
    dir: &Path,
) -> Result<Option<Checkpoint>> {
    take_scoped(pool, run, bot, dir, None).await
}

async fn take_scoped(
    pool: &SqlitePool,
    run: &str,
    bot: &str,
    dir: &Path,
    pinned: Option<&Path>,
) -> Result<Option<Checkpoint>> {
    if let Some(root) = pinned {
        if !dir.canonicalize()?.starts_with(root) {
            return Ok(None);
        }
    }
    let Ok(top) = repo_top(dir).await else {
        return Ok(None);
    };
    // A Space can point at a subfolder or carry a `.git` file pointing outside the Space.
    if let Some(root) = pinned {
        let root = root.canonicalize()?;
        if !top.canonicalize()?.starts_with(&root) {
            return Ok(None);
        }
        for flag in ["--git-dir", "--git-common-dir"] {
            let Ok(raw) = git(
                &top,
                &["rev-parse", "--path-format=absolute", flag],
                &[],
                None,
            )
            .await
            else {
                return Ok(None);
            };
            let raw = String::from_utf8_lossy(&raw).trim().to_owned();
            let Ok(canonical) = Path::new(&raw).canonicalize() else {
                return Ok(None);
            };
            if !canonical.starts_with(&root) {
                return Ok(None);
            }
        }
    }
    let repo = top.display().to_string();
    if run_checkpoints::exists(pool, run, &repo).await? {
        return Ok(None);
    }
    refuse_unsafe_config(&top).await?;
    let snapshot = snapshot(
        &top,
        Untracked::IfSmall,
        &format!("RushDino checkpoint before run {run} of {bot}"),
    )
    .await?;
    let id = uuid::Uuid::new_v4().to_string();
    git(
        &top,
        &["update-ref", &format!("{REF_PREFIX}{id}"), &snapshot.commit],
        &[],
        None,
    )
    .await?;
    let added = run_checkpoints::insert(
        pool,
        NewCheckpoint {
            id: &id,
            run_id: run,
            bot_id: bot,
            repo: &repo,
            commit_id: &snapshot.commit,
            head: snapshot.head.as_deref(),
            untracked_left_out: snapshot.untracked_left_out,
        },
    )
    .await?;
    if !added {
        drop_ref(&top, &id).await;
        return Ok(None);
    }
    for old in run_checkpoints::prune(pool, &repo).await? {
        drop_ref(&top, &old).await;
    }
    security_log::record_or_warn(
        pool,
        NewEvent {
            actor_kind: ActorKind::Bot,
            actor_id: bot.to_owned(),
            kind: "checkpoint_taken".to_owned(),
            subject: repo.clone(),
            detail: serde_json::json!({
                "id": id,
                "run": run,
                "commit": snapshot.commit,
                "untrackedLeftOut": snapshot.untracked_left_out,
            }),
        },
    )
    .await;
    run_checkpoints::get(pool, &id).await
}

/// What a restore did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    pub repo: String,
    /// Files written back as they were.
    pub restored: Vec<String>,
    /// Files the run added, removed.
    pub removed: Vec<String>,
    /// The files just before the restore, as a commit (`git restore --source <it> -- .` brings
    /// them back).
    pub undo_commit: String,
    /// The commit `HEAD` names now, when the run moved it: its commits stay.
    pub head_now: Option<String>,
    pub head_then: Option<String>,
    /// Untracked files were not part of the snapshot, so new untracked files stayed.
    pub untracked_kept: bool,
}

/// Puts the files of checkpoint `id`'s repository back as they were when it was taken: changed
/// and deleted files are written back and files added since are removed. Branches, commits and
/// the index stay as they are; the files just before are kept as a commit first.
pub async fn restore(pool: &SqlitePool, id: &str) -> Result<Restored> {
    let checkpoint = run_checkpoints::get(pool, id)
        .await?
        .ok_or_else(|| AppError::NotFound(format!("checkpoint {id}")))?;
    let top = PathBuf::from(&checkpoint.repo);
    if !top.is_dir() {
        return Err(AppError::Validation(format!(
            "{} is no longer there",
            checkpoint.repo
        )));
    }
    let actual = repo_top(&top).await?;
    if actual != top {
        return Err(AppError::Validation(format!(
            "{} is no longer the top of a git repository",
            checkpoint.repo
        )));
    }
    refuse_unsafe_config(&top).await?;
    let commit = format!("{}^{{commit}}", checkpoint.commit_id);
    if git(&top, &["cat-file", "-e", &commit], &[], None)
        .await
        .is_err()
    {
        return Err(AppError::Validation(format!(
            "the snapshot {} is no longer in {}",
            checkpoint.commit_id, checkpoint.repo
        )));
    }
    let mode = if checkpoint.untracked_left_out {
        Untracked::Never
    } else {
        Untracked::Always
    };
    let now = snapshot(
        &top,
        mode,
        &format!("RushDino: the files before undoing checkpoint {id}"),
    )
    .await?;
    git(
        &top,
        &[
            "update-ref",
            &format!("{REF_PREFIX}{id}-undone"),
            &now.commit,
        ],
        &[],
        None,
    )
    .await?;

    let raw = git(
        &top,
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            &checkpoint.commit_id,
            &now.commit,
        ],
        &[],
        None,
    )
    .await?;
    let mut restored = Vec::new();
    let mut removed = Vec::new();
    for change in parse_raw_diff(&raw) {
        // A submodule is a folder of its own; its files are not this snapshot's.
        if change.old_mode == "160000" || change.new_mode == "160000" {
            continue;
        }
        if change.status == 'A' {
            removed.push(change.path);
        } else {
            restored.push(change.path);
        }
    }
    for path in &removed {
        remove_added(&top, path)?;
    }
    if !restored.is_empty() {
        let index = ScratchIndex::new();
        let env = [("GIT_INDEX_FILE", index.0.as_os_str())];
        git(&top, &["read-tree", &checkpoint.commit_id], &env, None).await?;
        let mut paths = Vec::new();
        for path in &restored {
            paths.extend_from_slice(path.as_bytes());
            paths.push(0);
        }
        git(
            &top,
            &["checkout-index", "-f", "-z", "--stdin"],
            &env,
            Some(paths),
        )
        .await?;
    }
    run_checkpoints::mark_restored(pool, id, &now.commit).await?;
    let head_moved = now.head != checkpoint.head;
    security_log::record_or_warn(
        pool,
        NewEvent {
            actor_kind: ActorKind::Operator,
            actor_id: String::new(),
            kind: "checkpoint_restored".to_owned(),
            subject: checkpoint.repo.clone(),
            detail: serde_json::json!({
                "id": id,
                "bot": checkpoint.bot_id,
                "restored": restored.len(),
                "removed": removed.len(),
                "undoCommit": now.commit,
            }),
        },
    )
    .await;
    Ok(Restored {
        repo: checkpoint.repo,
        restored,
        removed,
        undo_commit: now.commit,
        head_now: head_moved.then(|| now.head.clone()).flatten(),
        head_then: head_moved.then_some(checkpoint.head).flatten(),
        untracked_kept: checkpoint.untracked_left_out,
    })
}

/// Which untracked files a snapshot holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Untracked {
    /// All of them, unless they are too many or too large.
    IfSmall,
    Always,
    Never,
}

struct Snapshot {
    commit: String,
    head: Option<String>,
    untracked_left_out: bool,
}

/// Commits the working tree of the repository at `top` without touching its index: a copy of
/// the index (so unchanged files are not hashed again) takes every change and, per `untracked`,
/// the untracked files `.gitignore` does not exclude.
async fn snapshot(top: &Path, untracked: Untracked, message: &str) -> Result<Snapshot> {
    let head = git(
        top,
        &["rev-parse", "--verify", "-q", "HEAD^{commit}"],
        &[],
        None,
    )
    .await
    .ok()
    .map(|out| String::from_utf8_lossy(&out).trim().to_owned());
    let index = ScratchIndex::new();
    let real_index = git(top, &["rev-parse", "--git-path", "index"], &[], None).await?;
    let real_index = top.join(String::from_utf8_lossy(&real_index).trim());
    let env = [("GIT_INDEX_FILE", index.0.as_os_str())];
    if std::fs::copy(&real_index, &index.0).is_err() {
        let base = head.as_deref().unwrap_or("--empty");
        git(top, &["read-tree", base], &env, None).await?;
    }
    let include_untracked = match untracked {
        Untracked::Always => true,
        Untracked::Never => false,
        Untracked::IfSmall => untracked_is_small(top).await?,
    };
    let add = if include_untracked { "-A" } else { "-u" };
    git(top, &["add", add, "--", "."], &env, None).await?;
    let tree = git(top, &["write-tree"], &env, None).await?;
    let tree = String::from_utf8_lossy(&tree).trim().to_owned();
    let mut args = vec!["commit-tree", "--no-gpg-sign", tree.as_str(), "-m", message];
    if let Some(head) = &head {
        args.extend(["-p", head.as_str()]);
    }
    let commit = git(top, &args, &[], None).await?;
    Ok(Snapshot {
        commit: String::from_utf8_lossy(&commit).trim().to_owned(),
        head,
        untracked_left_out: !include_untracked,
    })
}

async fn untracked_is_small(top: &Path) -> Result<bool> {
    let listed = git(
        top,
        &["ls-files", "-z", "--others", "--exclude-standard"],
        &[],
        None,
    )
    .await?;
    let mut bytes = 0u64;
    let mut files = 0usize;
    for path in listed
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        files += 1;
        if files > UNTRACKED_MAX_FILES {
            return Ok(false);
        }
        let path = top.join(String::from_utf8_lossy(path).as_ref());
        bytes += std::fs::symlink_metadata(path).map_or(0, |meta| meta.len());
        if bytes > UNTRACKED_MAX_BYTES {
            return Ok(false);
        }
    }
    Ok(true)
}

struct Change {
    old_mode: String,
    new_mode: String,
    status: char,
    path: String,
}

/// Parses `git diff-tree -r -z` output: `:<old mode> <new mode> <old> <new> <status>\0<path>\0`.
fn parse_raw_diff(raw: &[u8]) -> Vec<Change> {
    let mut fields = raw.split(|byte| *byte == 0);
    let mut changes = Vec::new();
    while let Some(head) = fields.next() {
        let head = String::from_utf8_lossy(head);
        let Some(head) = head.strip_prefix(':') else {
            continue;
        };
        let Some(path) = fields.next() else {
            break;
        };
        let parts: Vec<&str> = head.split(' ').collect();
        let [old_mode, new_mode, _, _, status] = parts.as_slice() else {
            continue;
        };
        changes.push(Change {
            old_mode: (*old_mode).to_owned(),
            new_mode: (*new_mode).to_owned(),
            status: status.chars().next().unwrap_or('M'),
            path: String::from_utf8_lossy(path).into_owned(),
        });
    }
    changes
}

/// Removes `path` (relative to `top`), a file the run added, and the folders it leaves empty.
/// A path through a link is left alone, so a removal never reaches outside the repository.
fn remove_added(top: &Path, path: &str) -> Result<()> {
    let relative = Path::new(path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        return Ok(());
    }
    let mut folder = top.to_path_buf();
    let parts: Vec<_> = relative.components().collect();
    for part in &parts[..parts.len().saturating_sub(1)] {
        folder.push(part);
        match std::fs::symlink_metadata(&folder) {
            Ok(meta) if meta.is_dir() => {}
            _ => return Ok(()),
        }
    }
    let file = top.join(relative);
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if !meta.is_dir() => std::fs::remove_file(&file)?,
        _ => return Ok(()),
    }
    let mut parent = file.parent();
    while let Some(folder) = parent {
        if folder == top || std::fs::remove_dir(folder).is_err() {
            break;
        }
        parent = folder.parent();
    }
    Ok(())
}

/// A throwaway index file in the temp folder, removed (with its lock) when dropped.
struct ScratchIndex(PathBuf);

impl ScratchIndex {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!(
            "rushdino-checkpoint-{}.index",
            uuid::Uuid::new_v4()
        )))
    }
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        let _ = std::fs::remove_file(lock);
    }
}

async fn drop_ref(top: &Path, id: &str) {
    let name = format!("{REF_PREFIX}{id}");
    let _ = git(top, &["update-ref", "-d", &name], &[], None).await;
}

async fn repo_top(path: &Path) -> Result<PathBuf> {
    let top = git(path, &["rev-parse", "--show-toplevel"], &[], None).await?;
    Ok(PathBuf::from(String::from_utf8_lossy(&top).trim()))
}

/// Checkpoints run outside the shell sandbox. Reject repository settings that could
/// execute programs, load external configuration or redirect requests.
fn unsafe_local_key(key: &str, value: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let section_end = |section: &str, last: &[&str]| {
        key.starts_with(&format!("{section}."))
            && last.iter().any(|name| key.ends_with(&format!(".{name}")))
    };
    // Git LFS sets its own filters in the repositories that use it.
    if (key.starts_with("filter.lfs.")
        && matches!(
            value.trim(),
            "git-lfs clean -- %f" | "git-lfs smudge -- %f" | "git-lfs filter-process"
        ))
        || (key == "filter.lfs.required" && matches!(value.trim(), "true" | "false"))
    {
        return false;
    }
    matches!(
        key.as_str(),
        "core.sshcommand"
            | "core.gitproxy"
            | "core.askpass"
            | "core.pager"
            | "core.editor"
            | "sequence.editor"
            | "diff.external"
            | "gpg.program"
            | "uploadpack.packobjectshook"
            | "include.path"
            | "http.proxy"
            | "http.extraheader"
            | "http.cookiefile"
    ) || key.starts_with("credential.") && key.ends_with("helper")
        || key.starts_with("includeif.")
        || key.starts_with("url.")
        || key.starts_with("protocol.")
        || key.starts_with("filter.")
        || key.starts_with("mergetool.")
        || key.starts_with("difftool.")
        || key.starts_with("pager.")
        || key.starts_with("http.ssl")
        || section_end("http", &["proxy", "extraheader", "cookiefile"])
        || (key.starts_with("http.")
            && key
                .rsplit('.')
                .next()
                .is_some_and(|last| last.starts_with("ssl")))
        || section_end("remote", &["receivepack", "uploadpack", "vcs", "proxy"])
        || section_end("diff", &["textconv", "command"])
        || section_end("merge", &["driver"])
        || section_end("gpg", &["program"])
        || section_end("submodule", &["update"]) && value.trim_start().starts_with('!')
}

/// Refuses a repository whose own config (local or per-worktree) holds an [`unsafe_local_key`].
async fn refuse_unsafe_config(top: &Path) -> Result<()> {
    let raw = git(top, &["config", "--list", "--show-scope"], &[], None).await?;
    let listed = String::from_utf8_lossy(&raw);
    let mut found = Vec::new();
    for line in listed.lines() {
        let Some((scope, entry)) = line.split_once('\t') else {
            continue;
        };
        if scope != "local" && scope != "worktree" {
            continue;
        }
        let (key, value) = entry.split_once('=').unwrap_or((entry, ""));
        if unsafe_local_key(key, value) && !found.contains(&key.to_owned()) {
            found.push(key.to_owned());
        }
    }
    if found.is_empty() {
        return Ok(());
    }
    Err(AppError::Validation(format!(
        "this repository's own git config sets {}, which could run a program with the \
         operator's keys; the server does not run git here until the operator removes it",
        found.join(", ")
    )))
}

/// Runs a local git command in `top` under [`SAFE_CONFIG`] and returns its stdout.
async fn git(
    top: &Path,
    args: &[&str],
    env: &[(&str, &std::ffi::OsStr)],
    stdin: Option<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut command = tokio::process::Command::new("git");
    command
        .args(args)
        .current_dir(top)
        .env_remove(rushdino_common::config::API_SECRET_ENV)
        .env("PATH", crate::shell_runner::shell_path())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_COUNT", SAFE_CONFIG.len().to_string())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (index, (key, value)) in SAFE_CONFIG.iter().enumerate() {
        command
            .env(format!("GIT_CONFIG_KEY_{index}"), key)
            .env(format!("GIT_CONFIG_VALUE_{index}"), value);
    }
    command.envs(IDENTITY);
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .map_err(|error| AppError::Agent(format!("git could not start: {error}")))?;
    if let Some(input) = stdin {
        if let Some(mut pipe) = child.stdin.take() {
            pipe.write_all(&input).await?;
        }
    }
    let output = tokio::time::timeout(GIT_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| AppError::Agent(format!("git {} timed out", args.join(" "))))??;
    if !output.status.success() {
        return Err(AppError::Agent(format!(
            "git {} failed in {}: {}",
            args.join(" "),
            top.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

#[cfg(test)]
#[path = "checkpoint_tests.rs"]
mod tests;
