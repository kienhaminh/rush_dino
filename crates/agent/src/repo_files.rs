//! The files of a folder that repository context looks at (ADR 0059): what git tracks plus
//! untracked files it does not ignore, or a bounded walk outside a repository, never build
//! output or dependency folders.
use std::path::{Path, PathBuf};

use regex::Regex;

use rushdino_common::{AppError, Result};

use crate::repo_git;

/// Files listed per folder; a larger folder is cut and marked truncated.
pub const MAX_FILES: usize = 50_000;
/// Files larger than this are listed but never read.
pub const MAX_READ_BYTES: u64 = 512 * 1024;

/// Folders that hold build output, dependencies or caches, skipped wherever they appear.
const GENERATED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".cache",
    "coverage",
    "__pycache__",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".tox",
    ".gradle",
    ".build",
    "DerivedData",
    "Pods",
];

/// Generated or bulky file names never read for symbols or references.
const SKIPPED_SUFFIXES: &[&str] = &[
    ".min.js", ".min.css", ".map", ".lock", ".lockb", ".snap", ".pb.go", ".g.dart",
];

#[derive(Debug, Clone)]
pub struct RepoFiles {
    /// The folder asked about, canonical; every path is relative to it.
    pub root: PathBuf,
    /// True when the list came from git (tracked plus untracked, not ignored).
    pub git: bool,
    /// Relative paths with `/` separators, sorted.
    pub files: Vec<String>,
    /// More than [`MAX_FILES`] files were found.
    pub truncated: bool,
}

/// Lists the files under `dir`. Inside a git repository this is `git ls-files` (tracked and
/// untracked files, honoring every `.gitignore`); elsewhere a walk that skips hidden folders
/// and the patterns of `dir/.gitignore`. Build output and dependency folders are skipped in
/// both.
pub fn list(dir: &Path) -> Result<RepoFiles> {
    let root = dir.canonicalize().map_err(|error| {
        AppError::Validation(format!("{} is not a folder: {error}", dir.display()))
    })?;
    if !root.is_dir() {
        return Err(AppError::Validation(format!(
            "{} is not a folder",
            dir.display()
        )));
    }
    let (mut files, git) = match git_files(&root) {
        Some(files) => (files, true),
        None => (walk_files(&root), false),
    };
    files.sort();
    files.dedup();
    let truncated = files.len() > MAX_FILES;
    files.truncate(MAX_FILES);
    Ok(RepoFiles {
        root,
        git,
        files,
        truncated,
    })
}

fn git_files(root: &Path) -> Option<Vec<String>> {
    let output = repo_git::git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(
        output
            .stdout
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .filter_map(|path| std::str::from_utf8(path).ok())
            .filter(|path| !path.split('/').any(is_generated_dir))
            // Deleted-but-tracked files and submodules are not files to read.
            .filter(|path| root.join(path).is_file())
            .map(str::to_owned)
            .collect(),
    )
}

fn walk_files(root: &Path) -> Vec<String> {
    let ignore = Gitignore::load(root);
    let mut files = Vec::new();
    let walker = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            if entry.file_type().is_dir() && (name.starts_with('.') || is_generated_dir(&name)) {
                return false;
            }
            let Ok(relative) = entry.path().strip_prefix(root) else {
                return false;
            };
            !ignore.matches(&slash_path(relative), entry.file_type().is_dir())
        });
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        if let Ok(relative) = entry.path().strip_prefix(root) {
            files.push(slash_path(relative));
            if files.len() > MAX_FILES {
                break;
            }
        }
    }
    files
}

fn slash_path(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn is_generated_dir(name: &str) -> bool {
    GENERATED_DIRS.contains(&name)
}

/// The text of a file worth reading: not over [`MAX_READ_BYTES`], not binary, not minified,
/// not a lockfile or source map.
pub(crate) fn read_text(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    if SKIPPED_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)) {
        return None;
    }
    if std::fs::metadata(path).ok()?.len() > MAX_READ_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let head = &bytes[..bytes.len().min(16 * 1024)];
    if head.contains(&0) {
        return None;
    }
    // Minified or generated: kilobytes of text on a couple of lines.
    if head.len() >= 8 * 1024 && head.iter().filter(|byte| **byte == b'\n').count() < 3 {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The patterns of one `.gitignore`, for folders outside a repository. Negations are ignored.
struct Gitignore {
    patterns: Vec<(Regex, bool)>,
}

impl Gitignore {
    fn load(root: &Path) -> Self {
        let text = std::fs::read_to_string(root.join(".gitignore")).unwrap_or_default();
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        let patterns = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('!'))
            .filter_map(|line| {
                let dir_only = line.ends_with('/');
                let line = line.trim_end_matches('/');
                let anchored = line.contains('/');
                let line = line.trim_start_matches('/');
                let body = glob_regex(line);
                let pattern = if anchored {
                    format!("^{body}(/.*)?$")
                } else {
                    format!("(^|/){body}(/.*)?$")
                };
                Regex::new(&pattern).ok().map(|regex| (regex, dir_only))
            })
            .collect();
        Self { patterns }
    }

    fn matches(&self, path: &str, is_dir: bool) -> bool {
        // A `dir/` pattern never matches a file: the walk prunes the folder before its files.
        self.patterns
            .iter()
            .any(|(regex, dir_only)| (is_dir || !dir_only) && regex.is_match(path))
    }
}

fn glob_regex(glob: &str) -> String {
    let mut out = String::new();
    let mut chars = glob.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                if chars.peek() == Some(&'/') {
                    chars.next();
                    out.push_str("(.*/)?");
                } else {
                    out.push_str(".*");
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '[' => {
                out.push('[');
                for c in chars.by_ref() {
                    if c == ']' {
                        break;
                    }
                    if c == '\\' {
                        out.push_str("\\\\");
                    } else {
                        out.push(c);
                    }
                }
                out.push(']');
            }
            other => out.push_str(&regex::escape(&other.to_string())),
        }
    }
    out
}

#[cfg(test)]
#[path = "repo_files_tests.rs"]
mod tests;
