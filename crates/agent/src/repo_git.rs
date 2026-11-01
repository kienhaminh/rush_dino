//! A repository's git state for agents: branch, upstream, changed files, diff stat, recent
//! commits and a bounded diff (ADR 0059). Runs read-only `git` commands only.
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use serde::Serialize;

use rushdino_common::{AppError, Result};

/// Files listed per group (staged, unstaged, untracked, conflicted, diff stat).
pub const MAX_LISTED_FILES: usize = 50;
/// Commits listed by `status`.
pub const MAX_COMMITS: usize = 10;
/// Bytes of diff text returned; longer diffs are cut at a line boundary.
pub const MAX_DIFF_BYTES: usize = 64 * 1024;
/// Commits whose files count as recently touched when ranking a repo map.
const RECENT_COMMITS_FOR_RANKING: &str = "30";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// Relative to the repository root.
    pub path: String,
    /// `modified`, `added`, `deleted`, `renamed`, `copied`, `typechange` or `unmerged`.
    pub status: &'static str,
    /// The old path of a rename or copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileGroup {
    pub total: usize,
    /// The first [`MAX_LISTED_FILES`] of `total`.
    pub files: Vec<FileChange>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileStat {
    pub path: String,
    /// `None` for a binary file.
    pub insertions: Option<u64>,
    pub deletions: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffStat {
    pub files: usize,
    pub insertions: u64,
    pub deletions: u64,
    /// The first [`MAX_LISTED_FILES`] files.
    pub per_file: Vec<FileStat>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub hash: String,
    pub author: String,
    /// Relative, as git prints it (`2 hours ago`).
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    /// The repository's top-level folder; every path is relative to it.
    pub root: PathBuf,
    /// `None` when HEAD is detached.
    pub branch: Option<String>,
    /// Short commit id of HEAD; `None` before the first commit.
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u64,
    pub behind: u64,
    pub staged: FileGroup,
    pub unstaged: FileGroup,
    pub untracked: FileGroup,
    pub conflicted: FileGroup,
    pub staged_stat: DiffStat,
    pub unstaged_stat: DiffStat,
    /// Newest first, at most [`MAX_COMMITS`].
    pub recent_commits: Vec<Commit>,
}

impl GitStatus {
    pub fn is_clean(&self) -> bool {
        self.staged.total + self.unstaged.total + self.untracked.total + self.conflicted.total == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    pub root: PathBuf,
    pub path: Option<String>,
    pub staged: bool,
    /// Unified diff, cut to [`MAX_DIFF_BYTES`] at a line boundary.
    pub text: String,
    pub truncated: bool,
    pub total_bytes: usize,
}

/// Runs `git -C dir <args>` without optional locks, so a read never writes the index.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Result<Output> {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| AppError::Validation(format!("git could not run: {error}")))
}

/// Stdout of a git command that must succeed.
fn git_ok(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = git(dir, args)?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(AppError::Validation(format!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

struct Location {
    root: PathBuf,
    /// `dir` relative to `root`, with a trailing `/`, empty at the root.
    prefix: String,
}

fn locate(dir: &Path) -> Result<Location> {
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "{} is not a folder",
            dir.display()
        )));
    }
    let output = git(dir, &["rev-parse", "--show-toplevel", "--show-prefix"])?;
    if !output.status.success() {
        return Err(AppError::Validation(format!(
            "{} is not inside a git repository",
            dir.display()
        )));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut lines = text.lines();
    let root = PathBuf::from(lines.next().unwrap_or_default());
    let prefix = lines.next().unwrap_or_default().to_owned();
    Ok(Location { root, prefix })
}

/// The git state of the repository that holds `dir`.
pub fn status(dir: &Path) -> Result<GitStatus> {
    let location = locate(dir)?;
    let porcelain = git_ok(
        dir,
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=normal",
        ],
    )?;
    let mut status = parse_porcelain_v2(&porcelain);
    status.root = location.root;
    status.staged_stat = parse_numstat(&git_ok(dir, &["diff", "--cached", "--numstat", "-z"])?);
    status.unstaged_stat = parse_numstat(&git_ok(dir, &["diff", "--numstat", "-z"])?);
    if status.head.is_some() {
        let log = git_ok(
            dir,
            &[
                "log",
                "-n",
                &MAX_COMMITS.to_string(),
                "--format=%h%x1f%an%x1f%ar%x1f%s%x1e",
            ],
        )?;
        status.recent_commits = parse_log(&log);
    }
    Ok(status)
}

/// The diff of `path` (relative to `dir`), or of the whole repository: unstaged changes, or
/// staged ones with `staged`. An untracked file is shown as added.
pub fn diff(dir: &Path, path: Option<&str>, staged: bool) -> Result<GitDiff> {
    let location = locate(dir)?;
    let mut args = vec!["diff", "--no-color", "--no-ext-diff"];
    if staged {
        args.push("--cached");
    }
    args.push("--");
    if let Some(path) = path {
        args.push(path);
    }
    let mut text = git_ok(dir, &args)?;
    if text.is_empty() && !staged {
        if let Some(path) = path {
            let tracked = git(dir, &["ls-files", "--error-unmatch", "--", path])?
                .status
                .success();
            if !tracked && dir.join(path).is_file() {
                // `--no-index` exits 1 when the files differ; its stdout is the diff.
                text = git(
                    dir,
                    &[
                        "diff",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-index",
                        "--",
                        "/dev/null",
                        path,
                    ],
                )?
                .stdout;
            }
        }
    }
    let total_bytes = text.len();
    let (text, truncated) = cut_lines(&String::from_utf8_lossy(&text), MAX_DIFF_BYTES);
    Ok(GitDiff {
        root: location.root,
        path: path.map(str::to_owned),
        staged,
        text,
        truncated,
        total_bytes,
    })
}

/// Files under `dir` changed in the working tree or in recent commits, relative to `dir`,
/// for ranking a repo map. `None` outside a repository.
pub(crate) struct Activity {
    pub dirty: HashSet<String>,
    pub recent: HashSet<String>,
}

pub(crate) fn activity(dir: &Path) -> Option<Activity> {
    let location = locate(dir).ok()?;
    let relative = |path: &str| path.strip_prefix(&location.prefix).map(str::to_owned);
    let porcelain = git_ok(dir, &["status", "--porcelain", "-z"]).ok()?;
    let mut dirty = HashSet::new();
    let mut entries = porcelain.split(|byte| *byte == 0);
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        if let Some(path) = relative(&String::from_utf8_lossy(&entry[3..])) {
            dirty.insert(path);
        }
        if matches!(entry[0], b'R' | b'C') {
            entries.next();
        }
    }
    let mut recent = HashSet::new();
    if let Ok(log) = git_ok(
        dir,
        &[
            "log",
            "-n",
            RECENT_COMMITS_FOR_RANKING,
            "--name-only",
            "--format=",
        ],
    ) {
        for line in String::from_utf8_lossy(&log).lines() {
            if let Some(path) = relative(line.trim()) {
                if !path.is_empty() {
                    recent.insert(path);
                }
            }
        }
    }
    Some(Activity { dirty, recent })
}

fn change_status(code: u8) -> &'static str {
    match code {
        b'M' => "modified",
        b'A' => "added",
        b'D' => "deleted",
        b'R' => "renamed",
        b'C' => "copied",
        b'T' => "typechange",
        b'U' => "unmerged",
        _ => "changed",
    }
}

fn push(group: &mut FileGroup, change: FileChange) {
    group.total += 1;
    if group.files.len() < MAX_LISTED_FILES {
        group.files.push(change);
    }
}

/// Parses `git status --porcelain=v2 --branch -z`.
pub(crate) fn parse_porcelain_v2(bytes: &[u8]) -> GitStatus {
    let mut status = GitStatus::default();
    let text = String::from_utf8_lossy(bytes);
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" if value != "(initial)" => {
                    status.head = Some(value.chars().take(7).collect());
                }
                "branch.head" if value != "(detached)" => status.branch = Some(value.to_owned()),
                "branch.upstream" => status.upstream = Some(value.to_owned()),
                "branch.ab" => {
                    for part in value.split_whitespace() {
                        if let Some(n) = part.strip_prefix('+') {
                            status.ahead = n.parse().unwrap_or(0);
                        } else if let Some(n) = part.strip_prefix('-') {
                            status.behind = n.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let mut fields = record.splitn(2, ' ');
        let kind = fields.next().unwrap_or_default();
        let rest = fields.next().unwrap_or_default();
        match kind {
            // 1 XY sub mH mI mW hH hI path
            "1" | "2" => {
                let field_count = if kind == "1" { 8 } else { 9 };
                let parts: Vec<&str> = rest.splitn(field_count, ' ').collect();
                let Some(path) = parts.last().map(|p| (*p).to_owned()) else {
                    continue;
                };
                let from = if kind == "2" {
                    records.next().map(str::to_owned)
                } else {
                    None
                };
                let xy = parts.first().copied().unwrap_or("..").as_bytes();
                let (x, y) = (
                    xy.first().copied().unwrap_or(b'.'),
                    xy.get(1).copied().unwrap_or(b'.'),
                );
                if x != b'.' {
                    push(
                        &mut status.staged,
                        FileChange {
                            path: path.clone(),
                            status: change_status(x),
                            from: from.clone(),
                        },
                    );
                }
                if y != b'.' {
                    push(
                        &mut status.unstaged,
                        FileChange {
                            path,
                            status: change_status(y),
                            from,
                        },
                    );
                }
            }
            // u XY sub m1 m2 m3 mW h1 h2 h3 path
            "u" => {
                if let Some(path) = rest.splitn(10, ' ').nth(9) {
                    push(
                        &mut status.conflicted,
                        FileChange {
                            path: path.to_owned(),
                            status: "unmerged",
                            from: None,
                        },
                    );
                }
            }
            "?" => push(
                &mut status.untracked,
                FileChange {
                    path: rest.to_owned(),
                    status: "untracked",
                    from: None,
                },
            ),
            _ => {}
        }
    }
    status
}

/// Parses `git diff --numstat -z`.
pub(crate) fn parse_numstat(bytes: &[u8]) -> DiffStat {
    let mut stat = DiffStat::default();
    let text = String::from_utf8_lossy(bytes);
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        let mut parts = record.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        // A rename has an empty path field followed by the old and new paths.
        let path = if path.is_empty() {
            records.next();
            records.next().unwrap_or_default().to_owned()
        } else {
            path.to_owned()
        };
        let insertions = added.parse::<u64>().ok();
        let deletions = deleted.parse::<u64>().ok();
        stat.files += 1;
        stat.insertions += insertions.unwrap_or(0);
        stat.deletions += deletions.unwrap_or(0);
        if stat.per_file.len() < MAX_LISTED_FILES {
            stat.per_file.push(FileStat {
                path,
                insertions,
                deletions,
            });
        }
    }
    stat
}

fn parse_log(bytes: &[u8]) -> Vec<Commit> {
    String::from_utf8_lossy(bytes)
        .split('\x1e')
        .filter_map(|record| {
            let mut fields = record.trim_start_matches('\n').splitn(4, '\x1f');
            Some(Commit {
                hash: fields.next().filter(|hash| !hash.is_empty())?.to_owned(),
                author: fields.next()?.to_owned(),
                date: fields.next()?.to_owned(),
                subject: fields.next()?.trim_end().to_owned(),
            })
        })
        .collect()
}

/// `text` cut to at most `max` bytes at a line boundary, and whether it was cut.
pub(crate) fn cut_lines(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_owned(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = text[..end].rfind('\n').map_or(end, |newline| newline + 1);
    (text[..end].to_owned(), true)
}

#[cfg(test)]
#[path = "repo_git_tests.rs"]
pub(crate) mod tests;
