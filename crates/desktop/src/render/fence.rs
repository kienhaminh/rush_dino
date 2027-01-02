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

    /// Shortest backtick fence that will not collide with any backtick run in `code`.
    pub(crate) fn for_code(code: &str) -> String {
        let mut max_run = 2usize;
        let mut current = 0usize;
        for ch in code.chars() {
            if ch == '`' {
                current += 1;
                max_run = max_run.max(current);
            } else {
                current = 0;
            }
        }
        "`".repeat(max_run + 1)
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

/// Append `line` into `out`, replacing each inline link for which `strip` returns `true`
/// with its label text. Returns `true` when at least one link was stripped.
pub(crate) fn strip_links_where(
    line: &str,
    out: &mut String,
    mut strip: impl FnMut(InlineLink<'_>) -> bool,
) -> bool {
    let mut copied = 0;
    for link in scan_links_in_line(line) {
        if strip(link) {
            out.push_str(&line[copied..link.start]);
            out.push_str(link.label);
            copied = link.end;
        }
    }
    out.push_str(&line[copied..]);
    copied != 0
}

/// Replace all inline `[label](target)` links in `line` with their label text.
pub(crate) fn strip_markdown_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    strip_links_where(line, &mut out, |_| true);
    out
}

/// Parse a whole `[label](target)` span with balanced nested brackets in the label
/// and balanced parentheses in the target.
pub(crate) fn parse_bracket_link(s: &str) -> Option<(&str, &str)> {
    if !s.starts_with('[') || !s.ends_with(')') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut i = 1;
    let mut bracket_depth = 1usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 2;
                continue;
            }
            b'[' => bracket_depth += 1,
            b']' => {
                bracket_depth -= 1;
                if bracket_depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if bracket_depth != 0 || i + 1 >= bytes.len() || bytes[i + 1] != b'(' {
        return None;
    }

    let label = &s[1..i];
    let target = &s[i + 2..s.len() - 1];
    if !has_balanced_parens(target) {
        return None;
    }
    Some((label, target))
}

fn has_balanced_parens(s: &str) -> bool {
    let mut depth = 0i32;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn is_quoted_title(s: &str) -> bool {
    (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
}

/// Extract the destination from a Markdown link/image target (`<path> "title"` or `url "title"`).
pub(crate) fn extract_link_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(inner) = trimmed.strip_prefix('<') {
        let end = inner.find('>')?;
        let path = inner[..end].trim();
        let trailing = inner[end + 1..].trim();
        if path.is_empty() || (!trailing.is_empty() && !is_quoted_title(trailing)) {
            return None;
        }
        return Some(path.to_owned());
    }
    if let Some((first, rest)) = trimmed.split_once(char::is_whitespace) {
        let trailing = rest.trim();
        if !trailing.is_empty() && !is_quoted_title(trailing) {
            return None;
        }
        return (!first.is_empty()).then(|| first.to_owned());
    }
    Some(trimmed.to_owned())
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

    #[test]
    fn bracket_link_target_strip_and_code_fence_helpers() {
        assert_eq!(
            strip_markdown_links(
                "See [Rust](https://en.wikipedia.org/wiki/Rust_(lang)) & [docs](https://a.b)"
            ),
            "See Rust & docs"
        );
        assert_eq!(
            parse_bracket_link("[a [b]](https://x.y/f(1))"),
            Some(("a [b]", "https://x.y/f(1)"))
        );
        assert_eq!(parse_bracket_link("[unbalanced](https://x.y/(1)"), None);
        assert_eq!(
            extract_link_target("<path with spaces.png> \"caption\""),
            Some("path with spaces.png".to_owned())
        );
        assert_eq!(
            extract_link_target("https://example.com/a.png 'title'"),
            Some("https://example.com/a.png".to_owned())
        );
        assert_eq!(extract_link_target("https://example.com/a.png bad"), None);
        assert_eq!(Fence::for_code("let x = 1;"), "```");
        assert_eq!(Fence::for_code("```rust\n```"), "````");
    }
}
