//! Workspace file search behind the `glob` and `grep` tools: where a search starts, which
//! folders it skips, which files a bot may not read, and how matches are collected.

use std::{
    fs,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

use regex::Regex;
use walkdir::{DirEntry, WalkDir};

use rushdino_common::{AppError, Result};
use rushdino_security::glob::glob_matches;

use crate::file_edit_ops;

/// Folders no search walks into: version control, build output and dependency caches.
const SKIPPED_FOLDERS: &[&str] = &[
    ".git",
    ".locks",
    "node_modules",
    "target",
    ".next",
    "dist",
    "__pycache__",
    ".venv",
];

/// Bytes read from the start of a file to tell text from binary.
const BINARY_SNIFF_BYTES: usize = 512;

/// The folder a search runs in. A turn with its own workspace searches there; otherwise the
/// runtime home, or its `work` folder for bots without a workspace of their own. A relative
/// `path` is joined to that folder, an absolute one is used as given. When `workspace_fenced`
/// is `true`, searching outside `turn_workspace` is forbidden (no fallback to `runtime_home`,
/// rejects escaping absolute paths and `..`).
pub(crate) fn search_root_fenced(
    runtime_home: &Path,
    start_in_work: bool,
    turn_workspace: Option<&Path>,
    workspace_fenced: bool,
    path: Option<&str>,
) -> Result<PathBuf> {
    if workspace_fenced {
        let workspace = turn_workspace
            .ok_or_else(|| AppError::Validation("Missing pinned Space workspace".into()))?;
        let candidate = match path.map(str::trim).filter(|p| !p.is_empty()) {
            Some(p) if Path::new(p).is_absolute() => PathBuf::from(p),
            Some(p) => workspace.join(p),
            None => workspace.to_path_buf(),
        };
        let resolved = rushdino_security::validation::validate_path(
            &candidate,
            std::slice::from_ref(&workspace.to_path_buf()),
        )
        .map_err(|e| {
            AppError::Validation(format!("search path is outside the pinned Space: {e}"))
        })?;
        if !resolved.is_dir() {
            return Err(AppError::Validation(format!(
                "search path '{}' is not a directory",
                resolved.display()
            )));
        }
        return Ok(resolved);
    }
    let base = match turn_workspace {
        Some(workspace) => workspace.to_path_buf(),
        None if start_in_work => rushdino_common::init::work_dir(runtime_home),
        None => runtime_home.to_path_buf(),
    };
    let root = match path {
        Some(p) if Path::new(p).is_absolute() => PathBuf::from(p),
        Some(p) => base.join(p),
        None => base,
    };
    if !root.is_dir() {
        return Err(AppError::Validation(format!(
            "search path '{}' is not a directory",
            root.display()
        )));
    }
    Ok(root)
}

/// Files under `root` a bot may read, in walk order, outside the skipped folders.
fn readable_files<'a>(root: &Path, runtime_home: &'a Path) -> impl Iterator<Item = DirEntry> + 'a {
    WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry
                .file_name()
                .to_str()
                .is_none_or(|name| !SKIPPED_FOLDERS.contains(&name))
        })
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter(move |entry| !file_edit_ops::is_read_denied(entry.path(), runtime_home))
}

/// Files whose path relative to the search root matches a glob pattern.
pub(crate) struct GlobHits {
    /// Every match, before the limit.
    pub total: usize,
    /// At most `limit` matches, newest first.
    pub files: Vec<PathBuf>,
}

pub(crate) fn glob_files(
    root: &Path,
    runtime_home: &Path,
    pattern: &str,
    limit: usize,
) -> GlobHits {
    let mut matches: Vec<(PathBuf, SystemTime)> = readable_files(root, runtime_home)
        .filter(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .is_ok_and(|rel| glob_matches(pattern, &rel.to_string_lossy()))
        })
        .map(|entry| {
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            (entry.path().to_path_buf(), modified)
        })
        .collect();
    matches.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    GlobHits {
        total: matches.len(),
        files: matches
            .into_iter()
            .take(limit)
            .map(|(path, _)| path)
            .collect(),
    }
}

pub(crate) struct GrepQuery<'a> {
    pub pattern: &'a str,
    pub case_insensitive: bool,
    /// Only files whose name matches this glob are searched.
    pub file_glob: Option<&'a str>,
    /// Lines kept before and after each match.
    pub context_lines: usize,
    /// The search stops after this many matching lines.
    pub max_matches: usize,
}

#[derive(Debug)]
pub(crate) struct GrepMatch {
    pub path: PathBuf,
    /// 1-based.
    pub line_number: usize,
    pub text: String,
    pub context_before: Vec<String>,
    pub context_after: Vec<String>,
}

/// Matching lines in readable text files, in walk order; one file's matches are adjacent.
pub(crate) fn grep_files(
    root: &Path,
    runtime_home: &Path,
    query: &GrepQuery<'_>,
) -> Result<Vec<GrepMatch>> {
    let regex_pattern = if query.case_insensitive {
        format!("(?i){}", query.pattern)
    } else {
        query.pattern.to_owned()
    };
    let regex = Regex::new(&regex_pattern).map_err(|e| {
        AppError::Validation(format!("invalid regex pattern '{}': {e}", query.pattern))
    })?;

    let mut matches = Vec::new();
    for entry in readable_files(root, runtime_home) {
        if matches.len() >= query.max_matches {
            break;
        }
        if query
            .file_glob
            .is_some_and(|glob| !glob_matches(glob, &entry.file_name().to_string_lossy()))
        {
            continue;
        }
        if is_binary(entry.path()) {
            continue;
        }
        let remaining = query.max_matches - matches.len();
        matches.extend(search_file(
            entry.path(),
            &regex,
            query.context_lines,
            remaining,
        ));
    }
    Ok(matches)
}

fn is_binary(path: &Path) -> bool {
    fs::read(path).is_ok_and(|data| data[..data.len().min(BINARY_SNIFF_BYTES)].contains(&0))
}

fn search_file(
    path: &Path,
    regex: &Regex,
    context_lines: usize,
    max_matches: usize,
) -> Vec<GrepMatch> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let lines: Vec<String> = BufReader::new(file)
        .lines()
        .map_while(std::result::Result::ok)
        .collect();
    let mut matches = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if matches.len() >= max_matches {
            break;
        }
        if regex.is_match(line) {
            let start = i.saturating_sub(context_lines);
            let end = (i + context_lines + 1).min(lines.len());
            matches.push(GrepMatch {
                path: path.to_path_buf(),
                line_number: i + 1,
                text: line.clone(),
                context_before: lines[start..i].to_vec(),
                context_after: lines
                    .get(i + 1..end)
                    .map(<[String]>::to_vec)
                    .unwrap_or_default(),
            });
        }
    }
    matches
}

#[cfg(test)]
mod fenced_tests {
    use super::*;

    #[test]
    fn search_root_fenced_blocks_escape_and_home_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let space = dir.path().join("space");
        let outside = dir.path().join("outside");
        fs::create_dir_all(home.join("docs")).unwrap();
        fs::create_dir_all(space.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let space = space.canonicalize().unwrap();

        let inside = search_root_fenced(&home, true, Some(&space), true, Some("sub")).unwrap();
        assert_eq!(inside, space.join("sub"));

        assert!(search_root_fenced(&home, true, None, true, None).is_err());
        assert!(search_root_fenced(&home, true, Some(&space), true, Some("../outside")).is_err());
        assert!(search_root_fenced(
            &home,
            true,
            Some(&space),
            true,
            Some(outside.to_str().unwrap())
        )
        .is_err());
        assert!(search_root_fenced(&home, false, Some(&space), true, Some("docs")).is_err());
    }
}
