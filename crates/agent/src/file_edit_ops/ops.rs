use std::{fmt::Write as _, path::Path};

use tokio::fs;

use rushdino_common::{AppError, Result};

use crate::file_state::{FileStateStore, Purpose};

use super::{
    edits::{apply, prepare_write, unified_diff, Changed, Edit},
    guards::{check_core_file_size, is_credentials_file},
    text::TextFile,
};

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
