//! Shapes long command output for the model (ADR 0058): the head and tail stay, and from
//! the cut middle the lines that explain a failure (errors, failed tests, panics and the
//! `file:line` locations they point at) are kept with a little context.

/// Characters kept of any one line.
const LINE_MAX: usize = 400;
/// Lines kept after a failure line: a compiler's location and snippet, a test's assertion.
const CONTEXT_AFTER: usize = 4;
/// Characters set aside for each omission marker.
const GAP_COST: usize = 40;

/// `text` within about `max` characters. Short output is returned whole; output with few
/// lines keeps its head and tail by character.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() < 8 {
        return clip_chars(text, max);
    }
    let shaped = clip_lines(&lines, max);
    if shaped.chars().count() <= max {
        shaped
    } else {
        clip_chars(text, max)
    }
}

fn cost(line: &str) -> usize {
    line.chars().count().min(LINE_MAX) + 1
}

fn clip_lines(lines: &[&str], max: usize) -> String {
    let n = lines.len();
    let mut keep = vec![false; n];
    let mut budget = max.saturating_sub(2 * GAP_COST);

    let mut head = 0;
    let mut used = 0;
    while head < n && used + cost(lines[head]) <= max / 4 {
        used += cost(lines[head]);
        keep[head] = true;
        head += 1;
    }
    budget = budget.saturating_sub(used);
    let mut tail = n;
    let mut used = 0;
    while tail > head && used + cost(lines[tail - 1]) <= max * 3 / 8 {
        tail -= 1;
        used += cost(lines[tail]);
        keep[tail] = true;
    }
    budget = budget.saturating_sub(used);

    for wanted in [is_failure as fn(&str) -> bool, is_location] {
        for at in head..tail {
            if keep[at] || !wanted(lines[at]) {
                continue;
            }
            let end = (at + 1 + CONTEXT_AFTER).min(tail);
            let block: usize = (at..end)
                .filter(|i| !keep[*i])
                .map(|i| cost(lines[i]))
                .sum::<usize>()
                + GAP_COST;
            if block > budget {
                continue;
            }
            budget -= block;
            keep[at..end].iter_mut().for_each(|k| *k = true);
        }
    }

    let mut out = String::new();
    let mut at = 0;
    while at < n {
        if keep[at] {
            let line = lines[at];
            if line.chars().count() > LINE_MAX {
                out.extend(line.chars().take(LINE_MAX));
                out.push('…');
            } else {
                out.push_str(line);
            }
            out.push('\n');
            at += 1;
        } else {
            let start = at;
            while at < n && !keep[at] {
                at += 1;
            }
            out.push_str(&format!("[... {} lines omitted ...]\n", at - start));
        }
    }
    out
}

/// A line that says something failed: compiler and linter errors, failed tests, panics,
/// tracebacks.
pub fn is_failure(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    [
        "error",
        "failed",
        "failure",
        "panicked",
        "traceback",
        "exception",
    ]
    .iter()
    .any(|word| lower.contains(word))
        || line.contains("FAIL")
        || line.trim_start().starts_with("✗")
        || line.trim_start().starts_with("× ")
}

/// A line that names a source location: `src/lib.rs:12:5`, `--> app.ts:3`, `File "x.py", line 4`.
pub fn is_location(line: &str) -> bool {
    if line.trim_start().starts_with("--> ") || line.contains("\", line ") {
        return true;
    }
    line.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .any(|word| {
            let mut parts = word.split(':');
            let path = parts.next().unwrap_or("");
            let has_extension = path
                .rsplit_once('.')
                .is_some_and(|(stem, ext)| !stem.is_empty() && (1..=5).contains(&ext.len()));
            has_extension
                && parts
                    .next()
                    .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        })
}

/// Keeps the head and tail of `text` within `max` characters, saying how much was cut.
fn clip_chars(text: &str, max: usize) -> String {
    let total = text.chars().count();
    let keep = max / 2;
    let head_end = text
        .char_indices()
        .nth(keep)
        .map_or(text.len(), |(at, _)| at);
    let tail_start = text
        .char_indices()
        .nth(total - keep)
        .map_or(text.len(), |(at, _)| at);
    format!(
        "{}\n[... {} characters omitted ...]\n{}",
        &text[..head_end],
        total - 2 * keep,
        &text[tail_start..]
    )
}

#[cfg(test)]
#[path = "command_output_tests.rs"]
mod tests;
