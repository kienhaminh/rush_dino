use std::path::{Component, Path, PathBuf};

use rushdino_common::{AppError, Result};

pub const DEFAULT_BOOTSTRAP_MAX_CHARS: usize = 20_000;
pub const DEFAULT_BOOTSTRAP_TOTAL_MAX_CHARS: usize = 150_000;
const BOOTSTRAP_HEAD_RATIO: f64 = 0.7;
const BOOTSTRAP_TAIL_RATIO: f64 = 0.2;

/// A bootstrap file with its name, resolved path, and content (`None` = missing).
pub struct BootstrapFile {
    pub name: String,
    pub path: PathBuf,
    pub content: Option<String>,
}

/// A bootstrap file ready for injection into the system prompt.
#[derive(Clone)]
pub struct BootstrapContextFile {
    /// Markdown heading label, e.g. "SOUL.md" or "Daily note (2024-01-15)".
    pub label: String,
    /// Content to inject (may be truncated, or a missing-file marker).
    pub content: String,
    /// Whether the content was truncated due to a per-file or total budget limit.
    pub truncated: bool,
    /// Original content length in bytes before truncation (0 if file is missing).
    pub original_len: usize,
}

/// Resolve `file_name` relative to `base`, rejecting any path that would escape `base`.
/// Returns `Err` for `..` components or absolute inputs. Does not require the file to exist.
pub fn resolve_within_boundary(base: &Path, file_name: &str) -> Result<PathBuf> {
    let normalized = file_name.replace('\\', "/");
    let file_path = Path::new(normalized.as_str());

    if file_path.is_absolute() {
        return Err(AppError::Validation(format!(
            "bootstrap file path must be relative: {file_name}"
        )));
    }

    for component in file_path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(AppError::Validation(format!(
                "bootstrap file path must not escape base directory: {file_name}"
            )));
        }
    }

    Ok(base.join(file_path))
}

/// Apply per-file and total character budgets, producing injection-ready entries.
/// Missing files produce a `[MISSING]` marker entry instead of being silently skipped.
pub fn build_bootstrap_context(
    files: Vec<BootstrapFile>,
    max_chars_per_file: usize,
    max_total_chars: usize,
) -> Vec<BootstrapContextFile> {
    let mut result = Vec::new();
    let mut total_chars = 0usize;

    for file in files {
        let (content, truncated, original_len) = match file.content {
            None => (format!("[MISSING: {} not found]", file.name), false, 0),
            Some(raw) => {
                let original_len = raw.len();
                if total_chars >= max_total_chars {
                    let msg = format!(
                        "[TRUNCATED: total bootstrap budget exhausted, read {} for full content]",
                        file.name
                    );
                    (msg, true, original_len)
                } else {
                    let remaining = max_total_chars - total_chars;
                    let effective_max = max_chars_per_file.min(remaining);
                    let injected = truncate_bootstrap_content(&raw, &file.name, effective_max);
                    let was_truncated = injected.len() < original_len;
                    (injected, was_truncated, original_len)
                }
            }
        };

        total_chars += content.len();
        result.push(BootstrapContextFile {
            label: file.name,
            content,
            truncated,
            original_len,
        });
    }

    result
}

/// Build truncation warning lines matching OpenClaw's format:
/// `SOUL.md: 45000 raw -> 20000 injected (~55% removed; max/file).`
/// Returns an empty vec if nothing was truncated.
pub fn build_truncation_warning_lines(files: &[BootstrapContextFile]) -> Vec<String> {
    let truncated: Vec<&BootstrapContextFile> = files.iter().filter(|f| f.truncated).collect();
    if truncated.is_empty() {
        return Vec::new();
    }

    let mut lines: Vec<String> = truncated
        .iter()
        .map(|f| {
            let injected = f.content.len();
            let pct = std::num::NonZeroUsize::new(f.original_len).map_or(0, |original_len| {
                ((original_len.get() - injected) * 100) / original_len.get()
            });
            format!(
                "{}: {} raw -> {} injected (~{}% removed).",
                f.label, f.original_len, injected, pct
            )
        })
        .collect();

    lines.push(
        "If unintentional, raise bootstrap.max_chars_per_file and/or bootstrap.max_total_chars in config.toml.".to_owned(),
    );
    lines
}

/// Truncate `content` to `max_chars`, keeping 70% head + 20% tail with a marker in between.
/// Returns the content unchanged if it fits within `max_chars`.
pub fn truncate_bootstrap_content(content: &str, name: &str, max_chars: usize) -> String {
    if content.len() <= max_chars {
        return content.to_owned();
    }

    let head_chars = (max_chars as f64 * BOOTSTRAP_HEAD_RATIO) as usize;
    let tail_chars = (max_chars as f64 * BOOTSTRAP_TAIL_RATIO) as usize;

    let head_end = content.floor_char_boundary(head_chars);
    let tail_start_raw = content.len().saturating_sub(tail_chars);
    let tail_start = content.floor_char_boundary(tail_start_raw);

    let head = &content[..head_end];
    let tail = &content[tail_start..];

    format!("{head}\n\n[...truncated, read {name} for full content...]\n\n{tail}")
}

#[cfg(test)]
#[path = "memory_bootstrap_tests.rs"]
mod tests;
