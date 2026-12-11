//! A background process's output: a bounded ring of numbered lines from stdout and stderr.
use std::collections::VecDeque;

use regex::Regex;
use serde::Serialize;

/// Bytes of output kept per process; older lines are dropped first.
pub const OUTPUT_MAX_BYTES: usize = 2 * 1024 * 1024;
/// Lines kept per process.
pub const OUTPUT_MAX_LINES: usize = 20_000;
/// Bytes kept of one line; the rest is cut.
pub const LINE_MAX_BYTES: usize = 4096;
/// Lines one read returns at most.
pub const PAGE_MAX_LINES: usize = 500;
/// Bytes one read returns at most.
pub const PAGE_MAX_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// The line's number in the process's whole output, from 0; a read's cursor.
    pub seq: u64,
    pub stream: Stream,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Output {
    lines: VecDeque<Line>,
    bytes: usize,
    next_seq: u64,
}

/// Which lines a read wants.
#[derive(Debug, Clone, Default)]
pub struct Selection<'a> {
    /// The last `tail` lines (after the filters).
    pub tail: Option<usize>,
    /// Lines from this cursor on.
    pub since: Option<u64>,
    pub grep: Option<&'a Regex>,
    pub stream: Option<Stream>,
}

/// Lines a read returns, the cursor to continue from and what it could not return.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub lines: Vec<Line>,
    /// Pass as `since` to read on from here.
    pub next: u64,
    /// Lines the read asked for that the ring had already dropped.
    pub dropped: u64,
    /// More lines after `next` matched than one read returns.
    pub truncated: bool,
}

impl Output {
    pub fn push(&mut self, stream: Stream, text: &str) {
        let text = cut_line(text);
        self.bytes += text.len();
        self.lines.push_back(Line {
            seq: self.next_seq,
            stream,
            text,
        });
        self.next_seq += 1;
        while self.bytes > OUTPUT_MAX_BYTES || self.lines.len() > OUTPUT_MAX_LINES {
            let Some(old) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= old.text.len();
        }
    }

    /// Iterates kept lines in chronological order.
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> {
        self.lines.iter()
    }

    /// The cursor after the newest line.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    fn first_seq(&self) -> u64 {
        self.lines.front().map_or(self.next_seq, |line| line.seq)
    }

    pub fn select(&self, selection: &Selection<'_>) -> Page {
        let first = self.first_seq();
        let from = selection.since.unwrap_or(first);
        let dropped = selection
            .since
            .map_or(0, |since| first.saturating_sub(since));
        let wanted = |line: &&Line| {
            line.seq >= from
                && selection.stream.is_none_or(|stream| line.stream == stream)
                && selection.grep.is_none_or(|grep| grep.is_match(&line.text))
        };
        let matching: Vec<&Line> = self.lines.iter().filter(wanted).collect();
        if let Some(tail) = selection.tail {
            let start = matching.len().saturating_sub(tail.min(PAGE_MAX_LINES));
            let mut lines = Vec::new();
            let mut bytes = 0;
            for line in matching[start..].iter().rev() {
                bytes += line.text.len();
                if bytes > PAGE_MAX_BYTES && !lines.is_empty() {
                    break;
                }
                lines.push((*line).clone());
            }
            lines.reverse();
            return Page {
                lines,
                next: self.next_seq,
                dropped,
                truncated: false,
            };
        }
        let mut lines = Vec::new();
        let mut bytes = 0;
        for line in &matching {
            bytes += line.text.len();
            if lines.len() == PAGE_MAX_LINES || (bytes > PAGE_MAX_BYTES && !lines.is_empty()) {
                break;
            }
            lines.push((*line).clone());
        }
        let truncated = lines.len() < matching.len();
        let next = match (truncated, lines.last()) {
            (true, Some(last)) => last.seq + 1,
            _ => self.next_seq,
        };
        Page {
            lines,
            next,
            dropped,
            truncated,
        }
    }

    /// The first line at or after `since` that matches `pattern`.
    pub fn find(&self, since: u64, pattern: &Regex) -> Option<Line> {
        self.lines
            .iter()
            .find(|line| line.seq >= since && pattern.is_match(&line.text))
            .cloned()
    }
}

fn cut_line(text: &str) -> String {
    let text = text.strip_suffix('\r').unwrap_or(text);
    if text.len() <= LINE_MAX_BYTES {
        return text.to_owned();
    }
    let mut end = LINE_MAX_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{} [cut {} bytes]", &text[..end], text.len() - end)
}
