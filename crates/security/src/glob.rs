//! Glob patterns over `/`-separated relative paths.

/// Check if a path matches a glob pattern.
///
/// Supports: `*` (single segment), `**` (recursive), `?` (single char),
/// `{a,b}` (alternation), `[abc]` (character class).
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let alternatives = expand_braces(pattern);
    alternatives.iter().any(|alt| glob_match_single(alt, path))
}

/// Expand `{a,b,c}` brace patterns into all alternatives.
fn expand_braces(pattern: &str) -> Vec<String> {
    if let Some(open) = pattern.find('{') {
        if let Some(close) = pattern[open..].find('}') {
            let close = open + close;
            let prefix = &pattern[..open];
            let suffix = &pattern[close + 1..];
            let alternatives = &pattern[open + 1..close];
            return alternatives
                .split(',')
                .flat_map(|alt| expand_braces(&format!("{prefix}{alt}{suffix}")))
                .collect();
        }
    }
    vec![pattern.to_owned()]
}

fn glob_match_single(pattern: &str, path: &str) -> bool {
    let pat_segments: Vec<&str> = pattern.split('/').collect();
    let path_segments: Vec<&str> = path.split('/').collect();
    match_segments(&pat_segments, &path_segments)
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    if pat.is_empty() {
        return path.is_empty();
    }

    if pat[0] == "**" {
        // `**` matches zero or more path segments.
        if match_segments(&pat[1..], path) {
            return true;
        }
        if !path.is_empty() {
            return match_segments(pat, &path[1..]);
        }
        return false;
    }

    if path.is_empty() {
        return false;
    }

    if match_segment(pat[0], path[0]) {
        return match_segments(&pat[1..], &path[1..]);
    }

    false
}

/// Match a single path segment against a glob segment pattern.
/// Supports `*`, `?`, and `[abc]` character classes.
fn match_segment(pattern: &str, segment: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let seg: Vec<char> = segment.chars().collect();
    match_chars(&pat, &seg)
}

fn match_chars(pat: &[char], seg: &[char]) -> bool {
    if pat.is_empty() {
        return seg.is_empty();
    }

    match pat[0] {
        '*' => {
            // `*` matches zero or more characters within a segment.
            if match_chars(&pat[1..], seg) {
                return true;
            }
            if !seg.is_empty() {
                return match_chars(pat, &seg[1..]);
            }
            false
        }
        '?' => {
            if seg.is_empty() {
                return false;
            }
            match_chars(&pat[1..], &seg[1..])
        }
        '[' => {
            if seg.is_empty() {
                return false;
            }
            if let Some(close) = pat.iter().position(|&c| c == ']') {
                let class = &pat[1..close];
                let matches_class = class.iter().any(|&c| c == seg[0]);
                if matches_class {
                    return match_chars(&pat[close + 1..], &seg[1..]);
                }
            }
            false
        }
        c => {
            if seg.is_empty() || seg[0] != c {
                return false;
            }
            match_chars(&pat[1..], &seg[1..])
        }
    }
}
