use std::{fmt::Write as _, path::PathBuf};

use similar::TextDiff;

use super::text::TextFile;

pub(super) const MAX_DIFF_LINES: usize = 160;
pub(super) const MAX_DIFF_BYTES: usize = 12_000;
const MAX_CANDIDATE_LINES: usize = 10;
const MAX_HINT_LINES: usize = 6;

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

/// A finished `edit` or `write`.
#[derive(Debug)]
pub struct Changed {
    pub path: PathBuf,
    pub created: bool,
    pub replacements: usize,
    pub diff: String,
}

/// Applies `edits` in order to `text`, all or nothing. An error names the edit
/// that failed, why, and where similar text is, so the caller can fix it in one try.
#[cfg(test)]
pub fn apply_edits(text: &str, edits: &[Edit]) -> std::result::Result<Applied, String> {
    apply(text, edits, true)
}

/// `apply_edits`; without `quote` an error never repeats the file's text.
pub(super) fn apply(
    text: &str,
    edits: &[Edit],
    quote: bool,
) -> std::result::Result<Applied, String> {
    if edits.is_empty() {
        return Err("edits is empty; pass at least one {old_text, new_text}".to_owned());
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
                "old_text is empty; to create or replace a whole file use write".to_owned(),
            ));
        }
        if edit.old_text == edit.new_text {
            return Err(fail(
                "old_text and new_text are identical, so the edit changes nothing".to_owned(),
            ));
        }
        let starts: Vec<usize> = current
            .match_indices(edit.old_text.as_str())
            .map(|(start, _)| start)
            .collect();
        if !starts.is_empty() {
            if starts.len() > 1 && !edit.replace_all {
                let lines: Vec<String> = starts
                    .iter()
                    .take(MAX_CANDIDATE_LINES)
                    .map(|start| line_of(&current, *start).to_string())
                    .collect();
                let more = if starts.len() > MAX_CANDIDATE_LINES {
                    ", ..."
                } else {
                    ""
                };
                return Err(fail(format!(
                    "old_text matches {} times (at lines {}{more}). Include more surrounding \
                     lines so it matches once, or set replace_all to replace every match.",
                    starts.len(),
                    lines.join(", ")
                )));
            }
            replacements += starts.len();
            current = current.replace(edit.old_text.as_str(), &edit.new_text);
            continue;
        }

        if current.contains("\r\n") {
            let ranges = find_lf_normalized_ranges(&current, &edit.old_text);
            match ranges.len() {
                0 => {}
                count if count > 1 && !edit.replace_all => {
                    let lines: Vec<String> = ranges
                        .iter()
                        .take(MAX_CANDIDATE_LINES)
                        .map(|(start, _)| line_of(&current, *start).to_string())
                        .collect();
                    let more = if count > MAX_CANDIDATE_LINES {
                        ", ..."
                    } else {
                        ""
                    };
                    return Err(fail(format!(
                        "old_text matches {count} times (at lines {}{more}). Include more surrounding \
                         lines so it matches once, or set replace_all to replace every match.",
                        lines.join(", ")
                    )));
                }
                count => {
                    replacements += count;
                    current = replace_ranges_with_line_endings(&current, &ranges, &edit.new_text);
                    continue;
                }
            }
        }

        let reason = if index > 0 && text.contains(edit.old_text.as_str()) {
            "old_text was not found after the earlier edits were applied; it matches the \
             original file, so an earlier edit in this call changed that text"
                .to_owned()
        } else {
            format!(
                "old_text was not found. It must match the file exactly, including \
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
    Ok(Applied {
        text: current,
        replacements,
    })
}

fn find_lf_normalized_ranges(haystack: &str, old_text: &str) -> Vec<(usize, usize)> {
    let old_norm = old_text.replace("\r\n", "\n");
    if old_norm.is_empty() {
        return Vec::new();
    }
    let mut norm = String::with_capacity(haystack.len());
    let mut norm_to_orig = Vec::with_capacity(haystack.len() + 1);
    let mut skip_lf = false;
    for (idx, ch) in haystack.char_indices() {
        if skip_lf {
            skip_lf = false;
            continue;
        }
        if ch == '\r' && haystack[idx + 1..].starts_with('\n') {
            norm.push('\n');
            norm_to_orig.push(idx);
            skip_lf = true;
            continue;
        }
        let start_len = norm.len();
        norm.push(ch);
        let char_bytes = norm.len() - start_len;
        for offset in 0..char_bytes {
            norm_to_orig.push(idx + offset);
        }
    }
    norm_to_orig.push(haystack.len());

    norm.match_indices(old_norm.as_str())
        .map(|(start, matched)| (norm_to_orig[start], norm_to_orig[start + matched.len()]))
        .collect()
}

fn replace_ranges_with_line_endings(
    source: &str,
    ranges: &[(usize, usize)],
    new_text: &str,
) -> String {
    let mut out = String::with_capacity(source.len());
    let mut cursor = 0;
    for &(start, end) in ranges {
        out.push_str(&source[cursor..start]);
        let segment = &source[start..end];
        if segment.contains("\r\n") {
            out.push_str(&new_text.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            out.push_str(&new_text.replace("\r\n", "\n"));
        }
        cursor = end;
    }
    out.push_str(&source[cursor..]);
    out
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
            " Lines that match old_text's first line apart from whitespace:{}",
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
