//! Markdown fences and inline syntax shared by chat rendering and link checks.

/// Strip Markdown block indentation, rejecting tabs and four or more spaces.
pub fn strip_up_to_three_spaces(line: &str) -> Option<&str> {
    let spaces = line.bytes().take_while(|b| *b == b' ').count();
    if spaces > 3 || line.as_bytes().get(spaces) == Some(&b'\t') {
        return None;
    }
    Some(&line[spaces..])
}

/// The marker and minimum closing width of an open code fence.
#[derive(Clone, Copy)]
pub struct Fence {
    marker: u8,
    width: usize,
}

impl Fence {
    /// Parse an opening fence and borrow its trimmed info string.
    pub fn open(line: &str) -> Option<(Self, &str)> {
        let rest = strip_up_to_three_spaces(line)?;
        let marker = *rest.as_bytes().first()?;
        if !matches!(marker, b'`' | b'~') {
            return None;
        }
        let width = rest.bytes().take_while(|b| *b == marker).count();
        if width < 3 {
            return None;
        }
        let info = rest[width..].trim();
        if marker == b'`' && info.contains('`') {
            return None;
        }
        Some((Self { marker, width }, info))
    }

    /// A closing fence may be longer and may have trailing whitespace.
    pub fn closes(self, line: &str) -> bool {
        let Some(rest) = strip_up_to_three_spaces(line) else {
            return false;
        };
        let width = rest.bytes().take_while(|b| *b == self.marker).count();
        width >= self.width && rest[width..].trim().is_empty()
    }
}

/// Tracks fenced lines for passes that only process prose.
#[derive(Default)]
pub struct FenceTracker(Option<Fence>);

impl FenceTracker {
    /// Consume one line, counting both delimiters as part of the code block.
    pub fn is_fenced(&mut self, line: &str) -> bool {
        if let Some(fence) = self.0 {
            if fence.closes(line) {
                self.0 = None;
            }
            return true;
        }
        self.0 = Fence::open(line).map(|(fence, _)| fence);
        self.0.is_some()
    }
}

/// Given an opening backtick, skip through a matching run of the same width.
/// An unmatched opening run is literal, so resume scanning immediately after it.
pub fn skip_code_span(bytes: &[u8], start: usize) -> usize {
    let run = bytes[start..].iter().take_while(|b| **b == b'`').count();
    let from = start + run;
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let len = bytes[i..].iter().take_while(|b| **b == b'`').count();
            if len == run {
                return i + len;
            }
            i += len;
        } else {
            i += 1;
        }
    }
    from
}

/// A raw inline link. All offsets are byte positions in the original line,
/// with exclusive ends. The target includes any whitespace or title.
#[derive(Debug, Clone, Copy)]
pub struct InlineLink<'a> {
    pub start: usize,
    pub end: usize,
    pub label: &'a str,
    pub target_start: usize,
    pub target_end: usize,
    pub target: &'a str,
}

/// Find an unescaped closing delimiter. Only targets nest parentheses.
fn find_end(bytes: &[u8], mut i: usize, delimiter: u8) -> Option<usize> {
    let mut depth = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'(' if delimiter == b')' => depth += 1,
            b')' if depth > 0 => depth -= 1,
            byte if byte == delimiter => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Scan non-image links on one prose line, skipping escapes and inline code.
/// Stop at an unterminated label or target.
pub fn scan_links_in_line(line: &str) -> impl Iterator<Item = InlineLink<'_>> {
    let bytes = line.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'`' => i = skip_code_span(bytes, i),
                b'!' if bytes.get(i + 1) == Some(&b'[') => i += 2,
                b'[' => {
                    let start = i;
                    let label_end = find_end(bytes, start + 1, b']')?;
                    i = label_end + 1;
                    if bytes.get(i) != Some(&b'(') {
                        continue;
                    }
                    let target_start = i + 1;
                    let target_end = find_end(bytes, target_start, b')')?;
                    i = target_end + 1;
                    return Some(InlineLink {
                        start,
                        end: i,
                        label: &line[start + 1..label_end],
                        target_start,
                        target_end,
                        target: &line[target_start..target_end],
                    });
                }
                _ => i += 1,
            }
        }
        None
    })
    .fuse()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_preserve_raw_text_and_byte_offsets() {
        let line = r#"Đây [a\]b]( x(y(z)\)) "t" )[]()"#;
        let mut links = scan_links_in_line(line);
        let first = links.next().unwrap();
        assert_eq!(first.label, r"a\]b");
        assert_eq!(first.target, r#" x(y(z)\)) "t" "#);
        assert_eq!(&line[first.target_start..first.target_end], first.target);
        assert_eq!(&line[first.start..first.end], r#"[a\]b]( x(y(z)\)) "t" )"#);
        let second = links.next().unwrap();
        assert_eq!(&line[second.start..second.end], "[]()");
        assert!(links.next().is_none());
    }

    #[test]
    fn links_skip_images_escapes_and_only_matched_code_runs() {
        let line = r"![a](x) \[b](y) ``a`[c](z)`` `[d](ok) [ref] [e](bad [f](hidden)";
        assert_eq!(
            scan_links_in_line(line)
                .map(|link| link.target)
                .collect::<Vec<_>>(),
            ["ok"]
        );
    }

    #[test]
    fn fence_open_respects_indentation_and_marker_specific_info() {
        for line in ["    ~~~", "  \t```", "~~", "```a`b", "é```"] {
            assert!(Fence::open(line).is_none(), "{line:?}");
        }
        let (_, info) = Fence::open("   ~~~  ví dụ `x` \r\n").unwrap();
        assert_eq!(info, "ví dụ `x`");
    }

    #[test]
    fn tracker_includes_delimiters_and_unfinished_blocks() {
        let mut tracker = FenceTracker::default();
        for line in [
            "````ui\r\n",
            "~~~~",
            "```",
            "    ````",
            "````text",
            "  `````\t\r\n",
        ] {
            assert!(tracker.is_fenced(line), "{line:?}");
        }
        assert!(!tracker.is_fenced("prose"));
        assert!(tracker.is_fenced("~~~"));
        assert!(tracker.is_fenced("unfinished"));
    }
}
