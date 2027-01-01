//! Minimal HTML-to-text extraction helper used by [`crate::tools::web_fetch`].

/// Strips `<script>`, `<style>`, and HTML tags, decodes common entities, and collapses blank lines.
pub fn strip_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let lower_bytes = lower.as_bytes();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(skip) =
                skip_raw_block(&lower, i, "script").or_else(|| skip_raw_block(&lower, i, "style"))
            {
                out.push(' ');
                i = skip;
                continue;
            }
            if let Some(rel_end) = lower_bytes[i..].iter().position(|&b| b == b'>') {
                out.push(' ');
                i += rel_end + 1;
                continue;
            }
        }
        let ch = html[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut lines = Vec::new();
    for line in decoded.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            lines.push(collapsed);
        }
    }
    lines.join("\n")
}

fn skip_raw_block(lower: &str, start: usize, tag: &str) -> Option<usize> {
    let open = format!("<{tag}");
    let rest = &lower[start..];
    if !rest.starts_with(&open) {
        return None;
    }
    let after = rest.as_bytes().get(open.len()).copied();
    if !matches!(after, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
        return None;
    }
    let close = format!("</{tag}");
    let close_pos = rest.find(&close)?;
    let close_end = rest[close_pos..].find('>')?;
    Some(start + close_pos + close_end + 1)
}
