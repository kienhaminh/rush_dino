//! Bounded discovery and confined reads for Markdown documents in linked roots.
use std::path::{Component, Path};

use chrono::{DateTime, Utc};
use serde::Serialize;
use walkdir::WalkDir;

use rushdino_common::{AppError, Result};

use super::{index, Root};

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "venv",
    ".cache",
];
const MAX_DOCUMENTS: usize = 2_000;
const MAX_WARNINGS: usize = 32;
const MAX_TRAVERSED_ENTRIES: usize = 100_000;
const MAX_DOCUMENT_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub root: String,
    pub root_name: String,
    pub path: String,
    pub name: String,
    pub bytes: u64,
    pub modified_at: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Listing {
    pub items: Vec<Document>,
    pub warnings: Vec<String>,
    pub truncated: bool,
}

fn push_warning(warnings: &mut Vec<String>, warning: String) {
    if warnings.len() < MAX_WARNINGS {
        warnings.push(warning);
    } else if warnings.len() == MAX_WARNINGS {
        warnings.push("Additional scan warnings omitted.".into());
    }
}

fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown"))
}

fn skipped(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| SKIP_DIRS.contains(&name))
}

pub(super) fn scan(
    root: &Root,
    max_documents: usize,
    max_bytes: u64,
) -> (Vec<Document>, Vec<String>, bool) {
    let mut warnings = Vec::new();
    let canonical_root = match std::fs::canonicalize(&root.path) {
        Ok(path) if path.is_dir() => path,
        Ok(_) => {
            return (
                Vec::new(),
                vec![format!("{} is not a directory", root.path.display())],
                false,
            )
        }
        Err(error) => {
            return (
                Vec::new(),
                vec![format!("{}: {error}", root.path.display())],
                false,
            )
        }
    };
    let tracked = match crate::workspace_fork::git_listed(&canonical_root) {
        Ok(value) => value,
        Err(error) => {
            push_warning(
                &mut warnings,
                format!("{}: Git ignore scan failed: {error}", root.path.display()),
            );
            return (Vec::new(), warnings, false);
        }
    };
    let mut items = Vec::new();
    let mut truncated = false;
    let mut traversed = 0usize;
    let mut total_bytes = 0u64;
    let walker = WalkDir::new(&canonical_root)
        .min_depth(1)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !skipped(entry.path()));
    for result in walker {
        let entry = match result {
            Ok(entry) => entry,
            Err(error) => {
                push_warning(&mut warnings, format!("{}: {error}", root.path.display()));
                continue;
            }
        };
        traversed += 1;
        if traversed > MAX_TRAVERSED_ENTRIES {
            truncated = true;
            break;
        }
        if !entry.file_type().is_file() || !is_markdown(entry.path()) {
            continue;
        }
        if items.len() >= max_documents {
            truncated = true;
            break;
        }
        let relative = match entry
            .path()
            .strip_prefix(&canonical_root)
            .ok()
            .and_then(Path::to_str)
        {
            Some(path) => path.replace(std::path::MAIN_SEPARATOR, "/"),
            None => continue,
        };
        if tracked
            .as_ref()
            .is_some_and(|files| !files.contains(&relative))
        {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(meta) => meta,
            Err(error) => {
                push_warning(
                    &mut warnings,
                    format!("{}: {error}", entry.path().display()),
                );
                continue;
            }
        };
        if metadata.len() > index::MAX_FILE_BYTES {
            push_warning(
                &mut warnings,
                format!("{relative} exceeds the 1 MiB document limit"),
            );
            continue;
        }
        if total_bytes.saturating_add(metadata.len()) > max_bytes {
            truncated = true;
            break;
        }
        total_bytes += metadata.len();
        let modified_at = metadata
            .modified()
            .ok()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(Utc::now)
            .to_rfc3339();
        items.push(Document {
            root: root.name.clone(),
            root_name: root.display_name.clone(),
            name: entry.file_name().to_string_lossy().into_owned(),
            path: relative,
            bytes: metadata.len(),
            modified_at,
        });
    }
    if truncated {
        push_warning(
            &mut warnings,
            format!(
                "{} exceeded the document traversal or listing limit; listing is truncated",
                root.path.display()
            ),
        );
    }
    items.sort_by(|a, b| a.path.cmp(&b.path));
    (items, warnings, truncated)
}

pub fn list(roots: &[Root]) -> Listing {
    let mut result = Listing::default();
    for root in roots.iter().filter(|root| root.name != "managed") {
        let remaining = MAX_DOCUMENTS.saturating_sub(result.items.len());
        let used_bytes: u64 = result.items.iter().map(|item| item.bytes).sum();
        let remaining_bytes = MAX_DOCUMENT_BYTES.saturating_sub(used_bytes);
        if remaining == 0 || remaining_bytes == 0 {
            result.warnings.push(format!(
                "Project Library exceeds {MAX_DOCUMENTS} Markdown documents; listing is truncated"
            ));
            result.truncated = true;
            break;
        }
        let (mut items, warnings, truncated) = scan(root, remaining, remaining_bytes);
        result.items.append(&mut items);
        for warning in warnings {
            push_warning(&mut result.warnings, warning);
        }
        result.truncated |= truncated;
    }
    result
}

pub fn read(root: &Root, relative: &str) -> Result<String> {
    let requested = Path::new(relative);
    if relative.is_empty()
        || requested.is_absolute()
        || requested
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        || !is_markdown(requested)
    {
        return Err(AppError::Validation(
            "path must be a relative Markdown document path".into(),
        ));
    }
    let discovered = scan(root, MAX_DOCUMENTS, MAX_DOCUMENT_BYTES)
        .0
        .into_iter()
        .any(|item| item.path == relative);
    if !discovered {
        return Err(AppError::NotFound("Markdown document not found".into()));
    }
    let secure_root = rushdino_security::workspace_fs::WorkspaceRoot::open(&root.path, &[])
        .map_err(|error| AppError::NotFound(format!("linked root is unavailable: {error:?}")))?;
    let relative = secure_root.relative(relative).map_err(|error| {
        AppError::Validation(format!("invalid Markdown document path: {error:?}"))
    })?;
    let bytes = secure_root
        .read(&relative)
        .map_err(|error| AppError::NotFound(format!("Markdown document not found: {error:?}")))?
        .bytes;
    if bytes.len() as u64 > index::MAX_FILE_BYTES {
        return Err(AppError::Validation(
            "document exceeds the 1 MiB read limit".into(),
        ));
    }
    String::from_utf8(bytes).map_err(|_| AppError::Validation("document is not valid UTF-8".into()))
}

pub fn root_by_id(roots: &[Root], id: &str) -> Option<Root> {
    roots
        .iter()
        .find(|root| root.name == id && root.name != "managed")
        .cloned()
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
