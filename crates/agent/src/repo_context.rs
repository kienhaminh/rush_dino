//! What a bot learns about a git repository the first time its tools reach into one: the
//! repository's root, `git status --short --branch`, and the instruction files its own coding
//! agents read (`AGENTS.md`, `CLAUDE.md`) from the root down to the folder the tool worked in.
//! The note rides on that tool's result once per repository (and once per instruction file) in a
//! conversation, so a bot that works in a repository follows its rules without being told where
//! they are. Nothing here changes what a tool does.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::runtime_context::ToolExecutionContext;

/// Instruction files read in each folder from the repository root down, in this order.
const INSTRUCTION_FILES: [&str; 2] = ["AGENTS.md", "CLAUDE.md"];
/// Characters kept from one instruction file.
const MAX_FILE_CHARS: usize = 6_000;
/// Characters of instruction text one note carries in all.
const MAX_NOTE_CHARS: usize = 12_000;
/// Lines of `git status` a note keeps.
const MAX_STATUS_LINES: usize = 25;
/// How long `git status` may take before the note goes without it.
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
/// A conversation whose bots touched no repository for this long is forgotten.
const FORGET_AFTER: Duration = Duration::from_secs(12 * 60 * 60);
/// Conversations remembered at once; the oldest are forgotten past this.
const MAX_CONVERSATIONS: usize = 2_000;

/// The repository notes each bot has already been given, per conversation.
#[derive(Debug, Default)]
pub struct RepoContextNotes {
    runtime_home: OnceLock<PathBuf>,
    seen: Mutex<HashMap<String, Seen>>,
}

#[derive(Debug)]
struct Seen {
    at: Instant,
    paths: HashSet<PathBuf>,
}

impl RepoContextNotes {
    pub fn new() -> Self {
        Self::default()
    }

    /// The runtime home: `git status` runs under the same OS guard as a bot's own shell, and
    /// no repository that holds the runtime home is described.
    pub fn set_runtime_home(&self, home: PathBuf) {
        let _ = self.runtime_home.set(home);
    }

    /// The note for a finished `tool` call, when it reached into a repository or an instruction
    /// file this bot has not been shown in this conversation.
    pub async fn note(
        &self,
        tool: &str,
        args: &Value,
        ctx: &ToolExecutionContext,
    ) -> Option<String> {
        let home = self.runtime_home.get()?;
        let target = target_path(tool, args, ctx)?;
        let repo = find_repo(&target, home)?;
        let key = conversation_key(ctx)?;
        let folder = if target.is_dir() {
            target.clone()
        } else {
            target
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| repo.clone())
        };
        let candidates = instruction_files(&repo, &folder);
        let (new_repo, files) = {
            let mut seen = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            forget_old(&mut seen);
            let entry = seen.entry(key).or_insert_with(|| Seen {
                at: Instant::now(),
                paths: HashSet::new(),
            });
            entry.at = Instant::now();
            let new_repo = entry.paths.insert(repo.clone());
            let files: Vec<PathBuf> = candidates
                .into_iter()
                .filter(|file| entry.paths.insert(file.clone()))
                .collect();
            (new_repo, files)
        };
        if !new_repo && files.is_empty() {
            return None;
        }
        let status = if new_repo {
            git_status(&repo, home).await
        } else {
            None
        };
        render(&repo, new_repo, status.as_deref(), &files)
    }
}

/// The folder or file a call worked in, when the call names one: `path` for the file tools,
/// `cwd` (or a leading `cd <dir> &&`) for `bash` and `background_process`, else the turn's own
/// workspace for tools that default to it.
fn target_path(tool: &str, args: &Value, ctx: &ToolExecutionContext) -> Option<PathBuf> {
    let named = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
    };
    let raw = match tool {
        "read" | "write" | "edit" => Some(named("path")?.to_owned()),
        "glob" | "grep" => named("path").map(str::to_owned),
        "bash" => named("cwd")
            .map(str::to_owned)
            .or_else(|| leading_cd(named("command")?)),
        "background_process" => named("cwd").map(str::to_owned),
        _ => return None,
    };
    match raw {
        Some(raw) => resolve(raw.trim(), ctx.workspace_override.as_deref()),
        None => ctx.workspace_override.clone(),
    }
}

/// The folder a command starts with `cd <dir> &&` (or `;`) into.
fn leading_cd(command: &str) -> Option<String> {
    let rest = command.trim_start().strip_prefix("cd ")?.trim_start();
    let (dir, after) = if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        (&quoted[..end], &quoted[end + 1..])
    } else if let Some(quoted) = rest.strip_prefix('\'') {
        let end = quoted.find('\'')?;
        (&quoted[..end], &quoted[end + 1..])
    } else {
        let end = rest.find(|c: char| c.is_whitespace() || c == ';' || c == '&')?;
        (&rest[..end], &rest[end..])
    };
    let after = after.trim_start_matches([' ', '\t']);
    (after.starts_with("&&") || after.starts_with(';') || after.starts_with('\n'))
        .then(|| dir.to_owned())
}

/// An absolute path, a `~/` path, or a path relative to the turn's workspace. A relative path
/// without a workspace of the turn's own starts in the runtime home's `work` folder, which is no
/// repository, so it is skipped.
fn resolve(raw: &str, workspace: Option<&Path>) -> Option<PathBuf> {
    let path = if let Some(rest) = raw.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME")?).join(rest)
    } else if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        workspace?.join(raw)
    };
    Some(normalize(&path))
}

/// `path` without `.` and `..` steps, resolved through symlinks as far as it exists.
fn normalize(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other),
        }
    }
    let mut existing = clean.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        let (Some(parent), Some(name)) = (existing.parent(), existing.file_name()) else {
            return clean;
        };
        rest.push(name.to_os_string());
        existing = parent;
    }
    let mut resolved = existing
        .canonicalize()
        .unwrap_or_else(|_| existing.to_path_buf());
    for name in rest.into_iter().rev() {
        resolved.push(name);
    }
    resolved
}

/// The root of the git work tree holding `path`. A work tree that holds the runtime home or the
/// user's home folder (a dotfiles repository) is not a project and is left out.
fn find_repo(path: &Path, runtime_home: &Path) -> Option<PathBuf> {
    let root = path.ancestors().find(|dir| dir.join(".git").exists())?;
    let runtime_home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    if runtime_home.starts_with(root) {
        return None;
    }
    if let Some(user_home) = std::env::var_os("HOME").map(PathBuf::from) {
        let user_home = user_home.canonicalize().unwrap_or(user_home);
        if user_home.starts_with(root) {
            return None;
        }
    }
    Some(root.to_path_buf())
}

fn conversation_key(ctx: &ToolExecutionContext) -> Option<String> {
    let scope = ctx
        .conversation_id
        .as_deref()
        .or(ctx.session_id.as_deref())
        .or(ctx.run_id.as_deref())?;
    Some(format!("{}\u{1f}{scope}", ctx.actor_id))
}

fn forget_old(seen: &mut HashMap<String, Seen>) {
    seen.retain(|_, entry| entry.at.elapsed() < FORGET_AFTER);
    if seen.len() >= MAX_CONVERSATIONS {
        let mut ages: Vec<(Instant, String)> = seen
            .iter()
            .map(|(key, entry)| (entry.at, key.clone()))
            .collect();
        ages.sort();
        for (_, key) in ages.into_iter().take(seen.len() + 1 - MAX_CONVERSATIONS) {
            seen.remove(&key);
        }
    }
}

/// Instruction files from the repository root down to `folder`, each named once even when one
/// is a link to another.
fn instruction_files(repo: &Path, folder: &Path) -> Vec<PathBuf> {
    let Ok(below) = folder.strip_prefix(repo) else {
        return Vec::new();
    };
    let mut dirs = vec![repo.to_path_buf()];
    let mut current = repo.to_path_buf();
    for component in below.components() {
        current.push(component);
        dirs.push(current.clone());
    }
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for dir in dirs {
        for name in INSTRUCTION_FILES {
            let file = dir.join(name);
            if !file.is_file() {
                continue;
            }
            let canonical = file.canonicalize().unwrap_or_else(|_| file.clone());
            if canonical.starts_with(repo) && seen.insert(canonical) {
                files.push(file);
            }
        }
    }
    files
}

/// `git status --short --branch` in `repo`, run under the bots' shell guard with no optional
/// locks and no file-system monitor, so the repository's own config cannot start a program
/// outside the guard or take the index lock from a bot's own git command.
async fn git_status(repo: &Path, runtime_home: &Path) -> Option<String> {
    let output = crate::shell_runner::run_shell(
        "git --no-optional-locks -c core.fsmonitor=false status --short --branch",
        repo,
        STATUS_TIMEOUT,
        Some(runtime_home),
    )
    .await
    .ok()?;
    if output.status != "exit status: 0" {
        return None;
    }
    let lines: Vec<&str> = output.stdout.lines().collect();
    let mut kept = lines
        .iter()
        .take(MAX_STATUS_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > MAX_STATUS_LINES {
        kept.push_str(&format!(
            "\n… {} more changed paths",
            lines.len() - MAX_STATUS_LINES
        ));
    }
    Some(kept)
}

fn render(repo: &Path, new_repo: bool, status: Option<&str>, files: &[PathBuf]) -> Option<String> {
    let mut note = format!("\n\n[repository context: {}]", repo.display());
    if new_repo {
        match status {
            Some(status) if !status.trim().is_empty() => {
                note.push_str("\ngit status --short --branch:\n");
                note.push_str(status);
            }
            _ => note.push_str(concat!(
                "\n",
                include_str!("../../catalog/prompts/chat/repo-status-unavailable.md")
            )),
        }
    }
    let mut budget = MAX_NOTE_CHARS;
    let mut wrote_heading = false;
    for file in files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if budget == 0 {
            note.push_str(&format!(
                concat!(
                    "\n",
                    include_str!("../../catalog/prompts/chat/repo-more.md")
                ),
                file.display()
            ));
            continue;
        }
        if !wrote_heading {
            note.push_str(concat!(
                "\n",
                include_str!("../../catalog/prompts/chat/repo-instructions.md")
            ));
            wrote_heading = true;
        }
        let name = file
            .strip_prefix(repo)
            .unwrap_or(file)
            .display()
            .to_string();
        let limit = MAX_FILE_CHARS.min(budget);
        let total = text.chars().count();
        let kept: String = text.chars().take(limit).collect();
        budget -= kept.chars().count();
        note.push_str(&format!("\n--- {name} ---\n{kept}"));
        if total > limit {
            note.push_str(&format!(
                concat!(
                    "\n",
                    include_str!("../../catalog/prompts/chat/repo-truncated.md")
                ),
                total - limit,
                file.display()
            ));
        }
    }
    (new_repo || wrote_heading).then_some(note)
}

#[cfg(test)]
#[path = "repo_context_tests.rs"]
mod tests;
