//! The `read`, `edit` and `write` contract (ADR 0057): text decoding, exact-match
//! edits applied all or nothing, line-ending preservation, bounded unified diffs
//! and the stale-write check against what the session last read.
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use similar::TextDiff;
use tokio::fs;

use rushdino_common::{AppError, Result};

use crate::file_state::{FileStateStore, Purpose};

/// Bytes checked for a NUL when deciding a file is binary.
const BINARY_PROBE_BYTES: usize = 8192;
const MAX_DIFF_LINES: usize = 160;
const MAX_DIFF_BYTES: usize = 12_000;
const MAX_CANDIDATE_LINES: usize = 10;
const MAX_HINT_LINES: usize = 6;
const UTF8_BOM: &str = "\u{feff}";

/// How a file ends its lines; `edit` and `write` keep it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    /// No line break at all.
    None,
    Lf,
    Crlf,
    /// Both kinds; text is kept exactly as found.
    Mixed,
}

/// A decoded text file: `text` has LF line breaks (unless `Mixed`) and no BOM.
#[derive(Debug, Clone)]
pub struct TextFile {
    pub text: String,
    pub ending: LineEnding,
    pub bom: bool,
}

impl TextFile {
    /// Decodes UTF-8 text, refusing binary content.
    pub fn decode(bytes: &[u8]) -> std::result::Result<Self, String> {
        let probe = &bytes[..bytes.len().min(BINARY_PROBE_BYTES)];
        if probe.contains(&0) {
            return Err(format!("is a binary file ({} bytes)", bytes.len()));
        }
        let raw = std::str::from_utf8(bytes)
            .map_err(|_| format!("is not UTF-8 text ({} bytes)", bytes.len()))?;
        let (bom, raw) = match raw.strip_prefix(UTF8_BOM) {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let ending = line_ending(raw);
        let text = if ending == LineEnding::Crlf {
            raw.replace("\r\n", "\n")
        } else {
            raw.to_owned()
        };
        Ok(Self { text, ending, bom })
    }

    /// Encodes `text` (LF breaks) back in this file's line ending and BOM.
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let body = match self.ending {
            LineEnding::Crlf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
            LineEnding::Lf => text.replace("\r\n", "\n"),
            LineEnding::None | LineEnding::Mixed => text.to_owned(),
        };
        let mut out = String::with_capacity(body.len() + 3);
        if self.bom {
            out.push_str(UTF8_BOM);
        }
        out.push_str(&body);
        out.into_bytes()
    }

    /// Brings agent-supplied text into this file's LF-normalized form.
    fn normalize(&self, text: &str) -> String {
        if self.ending == LineEnding::Crlf {
            text.replace("\r\n", "\n")
        } else {
            text.to_owned()
        }
    }
}

fn line_ending(text: &str) -> LineEnding {
    let lf = text.matches('\n').count();
    let crlf = text.matches("\r\n").count();
    match (lf, crlf) {
        (0, _) => LineEnding::None,
        (_, 0) => LineEnding::Lf,
        (lf, crlf) if lf == crlf => LineEnding::Crlf,
        _ => LineEnding::Mixed,
    }
}

/// One exact-text replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub old_text: String,
    pub new_text: String,
    pub replace_all: bool,
}

/// The text after every edit, and how many replacements were made.
#[derive(Debug)]
pub struct Applied {
    pub text: String,
    pub replacements: usize,
}

/// Applies `edits` in order to `text`, all or nothing. An error names the edit
/// that failed, why, and where similar text is, so the caller can fix it in one try.
#[cfg(test)]
pub fn apply_edits(text: &str, edits: &[Edit]) -> std::result::Result<Applied, String> {
    apply(text, edits, true)
}

/// `apply_edits`; without `quote` an error never repeats the file's text.
fn apply(text: &str, edits: &[Edit], quote: bool) -> std::result::Result<Applied, String> {
    if edits.is_empty() {
        return Err("edits is empty; pass at least one {oldText, newText}".to_owned());
    }
    let label = |index: usize| {
        if edits.len() == 1 {
            String::new()
        } else {
            format!("edit {} of {}: ", index + 1, edits.len())
        }
    };
    let none_applied = if edits.len() == 1 {
        ""
    } else {
        " No edits were applied."
    };
    let mut current = text.to_owned();
    let mut replacements = 0;
    for (index, edit) in edits.iter().enumerate() {
        let fail = |reason: String| format!("{}{reason}{none_applied}", label(index));
        if edit.old_text.is_empty() {
            return Err(fail(
                "oldText is empty; to create or replace a whole file use write".to_owned(),
            ));
        }
        if edit.old_text == edit.new_text {
            return Err(fail(
                "oldText and newText are identical, so the edit changes nothing".to_owned(),
            ));
        }
        let starts: Vec<usize> = current
            .match_indices(edit.old_text.as_str())
            .map(|(start, _)| start)
            .collect();
        match starts.len() {
            0 => {
                let reason = if index > 0 && text.contains(edit.old_text.as_str()) {
                    "oldText was not found after the earlier edits were applied; it matches the \
                     original file, so an earlier edit in this call changed that text"
                        .to_owned()
                } else {
                    format!(
                        "oldText was not found. It must match the file exactly, including \
                         whitespace and indentation.{}",
                        if quote {
                            near_match_hint(&current, &edit.old_text)
                        } else {
                            String::new()
                        }
                    )
                };
                return Err(fail(reason));
            }
            1 => {}
            count if !edit.replace_all => {
                let lines: Vec<String> = starts
                    .iter()
                    .take(MAX_CANDIDATE_LINES)
                    .map(|start| line_of(&current, *start).to_string())
                    .collect();
                let more = if count > MAX_CANDIDATE_LINES {
                    ", ..."
                } else {
                    ""
                };
                return Err(fail(format!(
                    "oldText matches {count} times (at lines {}{more}). Include more surrounding \
                     lines so it matches once, or set replaceAll to replace every match.",
                    lines.join(", ")
                )));
            }
            _ => {}
        }
        replacements += starts.len();
        current = current.replace(edit.old_text.as_str(), &edit.new_text);
    }
    Ok(Applied {
        text: current,
        replacements,
    })
}

/// 1-based line number of byte offset `at`.
fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// Where `old_text` would match if whitespace were ignored, or failing that the
/// lines holding its first line, quoted so the caller can copy the exact text.
fn near_match_hint(content: &str, old_text: &str) -> String {
    const READ_HINT: &str = " Read the file and copy the exact text.";
    let key: String = old_text.chars().filter(|c| !c.is_whitespace()).collect();
    if key.is_empty() {
        return READ_HINT.to_owned();
    }
    let lines: Vec<&str> = content.lines().collect();
    let mut squashed = String::new();
    let mut line_at = Vec::new();
    for (number, line) in lines.iter().enumerate() {
        for c in line.chars().filter(|c| !c.is_whitespace()) {
            squashed.push(c);
            line_at.extend(std::iter::repeat_n(number, c.len_utf8()));
        }
    }
    let quote = |from: usize, to: usize| {
        let mut out = String::new();
        let last = to.min(from + MAX_HINT_LINES - 1);
        for (number, line) in lines.iter().enumerate().take(last + 1).skip(from) {
            let _ = write!(out, "\n{}: {line}", number + 1);
        }
        if to >= from + MAX_HINT_LINES {
            out.push_str("\n...");
        }
        out
    };
    let matches: Vec<(usize, usize)> = squashed
        .match_indices(key.as_str())
        .map(|(start, _)| (line_at[start], line_at[start + key.len() - 1]))
        .collect();
    if let Some(&(from, to)) = matches.first() {
        let others = if matches.len() > 1 {
            let rest: Vec<String> = matches[1..]
                .iter()
                .take(MAX_CANDIDATE_LINES)
                .map(|(line, _)| (line + 1).to_string())
                .collect();
            format!(" (also at lines {})", rest.join(", "))
        } else {
            String::new()
        };
        return format!(
            " The text matches apart from whitespace at line {}{others}; copy it exactly:{}",
            from + 1,
            quote(from, to)
        );
    }
    let first: String = old_text
        .lines()
        .map(|line| {
            line.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
        })
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let near: Vec<String> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            line.chars()
                .filter(|c| !c.is_whitespace())
                .collect::<String>()
                .contains(&first)
        })
        .take(3)
        .map(|(number, line)| format!("\n{}: {line}", number + 1))
        .collect();
    if near.is_empty() {
        READ_HINT.to_owned()
    } else {
        format!(
            " Lines that match oldText's first line apart from whitespace:{}",
            near.concat()
        )
    }
}

/// A unified diff of `old` to `new` with 3 lines of context, cut to a bounded size.
pub fn unified_diff(label: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    let full = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{label}"), &format!("b/{label}"))
        .to_string();
    let lines: Vec<&str> = full.lines().collect();
    let mut out = String::new();
    for (shown, line) in lines.iter().enumerate() {
        if shown >= MAX_DIFF_LINES || out.len() + line.len() > MAX_DIFF_BYTES {
            let _ = writeln!(
                out,
                "... diff truncated, {} more lines; read the file to see the rest",
                lines.len() - shown
            );
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The bytes `write` puts on disk: over an existing text file it keeps that
/// file's line ending, BOM and final newline.
pub fn prepare_write(existing: Option<&TextFile>, content: &str) -> Vec<u8> {
    let Some(existing) = existing else {
        return content.as_bytes().to_vec();
    };
    let mut text = existing.normalize(content);
    if existing.text.ends_with('\n') && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    existing.encode(&text)
}

/// A finished `edit` or `write`.
#[derive(Debug)]
pub struct Changed {
    pub path: PathBuf,
    pub created: bool,
    pub replacements: usize,
    pub diff: String,
}

/// Files holding private credentials: `read` refuses them, so `edit` and
/// `write` need no prior read and never echo their content.
pub fn is_credentials_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    name == "credentials.toml" || name == ".env" || name.starts_with(".env.")
}

const PROTECTED_READ_STATE: [&str; 6] = [
    "credentials.toml",
    "data.db",
    "data.db-wal",
    "data.db-shm",
    "data.db-journal",
    ".locks",
];

/// Whether `path` points at protected runtime secrets, SQLite state, or lockfiles under `runtime_home`.
pub fn is_protected_runtime_read(path: &Path, runtime_home: &Path) -> bool {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    let candidate = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    PROTECTED_READ_STATE.iter().any(|name| {
        let protected = home.join(name);
        let protected_canon = protected.canonicalize().unwrap_or(protected);
        candidate == protected_canon
            || candidate.starts_with(&protected_canon)
            || path == home.join(name)
            || path.starts_with(home.join(name))
            || same_file(path, &protected_canon)
    })
}

/// Whether in-process file tools (`read`, `grep`, `glob`) must deny access to `path`.
/// Canonicalizes `path` when possible so symlinks cannot disguise credential or runtime files.
pub fn is_read_denied(path: &Path, runtime_home: &Path) -> bool {
    if is_credentials_file(path) || is_protected_runtime_read(path, runtime_home) {
        return true;
    }
    if let Ok(canonical) = path.canonicalize() {
        return is_credentials_file(&canonical)
            || is_protected_runtime_read(&canonical, runtime_home);
    }
    false
}

/// Core files directly under `runtime_home` enforce prompt character limits on save.
pub(crate) fn check_core_file_size(path: &Path, runtime_home: &Path, content: &str) -> Result<()> {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let parent_canon = parent
        .canonicalize()
        .unwrap_or_else(|_| parent.to_path_buf());
    if parent_canon != home && !same_file(parent, &home) {
        return Ok(());
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(());
    };
    rushdino_common::core_files::check_size(name, content)
}

/// Runtime configuration is operator-owned, even when a workspace contains it.
pub(crate) fn protect_runtime_config(path: &Path, runtime_home: &Path) -> Result<()> {
    let home = runtime_home
        .canonicalize()
        .unwrap_or_else(|_| runtime_home.to_path_buf());
    for name in ["config.toml", "config.tmp", "config.lock", "credentials.toml"] {
        let protected = home.join(name);
        if path == protected
            || protected
                .canonicalize()
                .is_ok_and(|resolved| path == resolved)
            || same_file(path, &protected)
        {
            return Err(AppError::Validation(
                "runtime configuration is operator-owned".to_owned(),
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn same_file(first: &Path, second: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(first), std::fs::metadata(second)) {
        (Ok(first), Ok(second)) => first.dev() == second.dev() && first.ino() == second.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn same_file(_first: &Path, _second: &Path) -> bool {
    false
}

const WITHHELD: &str = "(diff withheld: the file holds credentials)\n";

fn refusal(path: &Path, reason: &str, advice: &str) -> AppError {
    AppError::Validation(format!("{} {reason}; {advice}", path.display()))
}

async fn modified(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).await.ok()?.modified().ok()
}

/// Reads a page of a text file with line numbers (`offset` 0-based, `limit`
/// lines) and records the whole file's state for `session`'s later `edit` or
/// `write`.
pub async fn read_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    offset: usize,
    limit: usize,
) -> Result<String> {
    let bytes = fs::read(path).await?;
    let file = TextFile::decode(&bytes).map_err(|reason| {
        refusal(
            path,
            &reason,
            "read opens text only; inspect it with bash (`file`, `xxd | head`)",
        )
    })?;
    let canonical = fs::canonicalize(path).await?;
    states.record(session, &canonical, &bytes, modified(&canonical).await);
    Ok(paginate(&file.text, offset, limit))
}

fn paginate(text: &str, offset: usize, limit: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return "[empty file]".to_owned();
    }
    if offset >= total {
        return format!("[file has {total} lines, offset {offset} is past the end]");
    }
    let end = offset.saturating_add(limit).min(total);
    let width = end.to_string().len();
    let mut out = String::new();
    for (index, line) in lines[offset..end].iter().enumerate() {
        let _ = writeln!(out, "{:>width$}\t{line}", offset + index + 1);
    }
    if end < total {
        let _ = write!(
            out,
            "\n[lines {}-{end} of {total} total; continue with offset {end}]",
            offset + 1
        );
    } else if offset > 0 {
        let _ = write!(out, "\n[lines {}-{end} of {total} total]", offset + 1);
    }
    out
}

/// Applies `edits` to the text file at `path` after checking `session` read its
/// current content; writes once, keeping line endings, BOM and permissions.
#[cfg(test)]
pub async fn edit_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    label: &str,
    edits: &[Edit],
) -> Result<Changed> {
    edit_file_in_home(states, session, path, label, edits, None).await
}

/// Applies `edits` to `path` and enforces core-file size limits when `runtime_home` is given.
pub(crate) async fn edit_file_in_home(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    label: &str,
    edits: &[Edit],
    runtime_home: Option<&Path>,
) -> Result<Changed> {
    let _write = states.lock_writes().await;
    let bytes = match fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(refusal(path, "does not exist", "create it with write"));
        }
        Err(error) => return Err(error.into()),
    };
    let canonical = fs::canonicalize(path).await?;
    let file = TextFile::decode(&bytes)
        .map_err(|reason| refusal(path, &reason, "edit changes text files only"))?;
    let secret = is_credentials_file(&canonical);
    if !secret {
        states
            .check(session, &canonical, &bytes, Purpose::Edit)
            .map_err(AppError::Conflict)?;
    }
    let edits: Vec<Edit> = edits
        .iter()
        .map(|edit| Edit {
            old_text: file.normalize(&edit.old_text),
            new_text: file.normalize(&edit.new_text),
            replace_all: edit.replace_all,
        })
        .collect();
    let applied = apply(&file.text, &edits, !secret).map_err(AppError::Validation)?;
    if let Some(home) = runtime_home {
        check_core_file_size(&canonical, home, &applied.text)?;
    }
    let out = file.encode(&applied.text);
    fs::write(&canonical, &out).await?;
    states.record(session, &canonical, &out, modified(&canonical).await);
    Ok(Changed {
        diff: if secret {
            WITHHELD.to_owned()
        } else {
            unified_diff(label, &file.text, &applied.text)
        },
        path: canonical,
        created: false,
        replacements: applied.replacements,
    })
}

/// Creates or overwrites the file at `path`. Overwriting needs `session` to have
/// read the current content and keeps its line ending, BOM, final newline and
/// permissions; a binary file is never overwritten.
pub async fn write_file(
    states: &FileStateStore,
    session: &str,
    path: &Path,
    label: &str,
    content: &str,
) -> Result<Changed> {
    let _write = states.lock_writes().await;
    let existing = match fs::read(path).await {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let Some(bytes) = existing else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).await?;
        }
        fs::write(path, content).await?;
        let canonical = fs::canonicalize(path).await?;
        states.record(
            session,
            &canonical,
            content.as_bytes(),
            modified(&canonical).await,
        );
        return Ok(Changed {
            path: canonical,
            created: true,
            replacements: 0,
            diff: String::new(),
        });
    };
    let canonical = fs::canonicalize(path).await?;
    let file = TextFile::decode(&bytes).map_err(|reason| {
        refusal(
            path,
            &reason,
            "write replaces text files only; remove it with bash first if you mean to replace it",
        )
    })?;
    let secret = is_credentials_file(&canonical);
    if !secret {
        states
            .check(session, &canonical, &bytes, Purpose::Overwrite)
            .map_err(AppError::Conflict)?;
    }
    let out = prepare_write(Some(&file), content);
    fs::write(&canonical, &out).await?;
    states.record(session, &canonical, &out, modified(&canonical).await);
    let new_text = TextFile::decode(&out).map(|f| f.text).unwrap_or_default();
    Ok(Changed {
        diff: if secret {
            WITHHELD.to_owned()
        } else {
            unified_diff(label, &file.text, &new_text)
        },
        path: canonical,
        created: false,
        replacements: 0,
    })
}

#[cfg(test)]
#[path = "file_edit_ops_tests.rs"]
mod tests;
