//! Keep the metadata bytes outside the block editor's Markdown serialization.
use crate::models::spaces::{percent_decode, space_file_link, space_relative_path};

pub(crate) fn parts(source: &str) -> (&str, &str) {
    let mut lines = source.split_inclusive('\n');
    if lines.next().map(|s| {
        s.trim_start_matches('\u{feff}')
            .trim_end_matches(['\r', '\n'])
    }) != Some("---")
    {
        return ("", source);
    }
    for line in lines {
        if matches!(line.trim_end_matches(['\r', '\n']), "---" | "...") {
            let end = line.as_ptr() as usize - source.as_ptr() as usize + line.len();
            return source.split_at(end);
        }
    }
    ("", source)
}

pub(super) fn edited(original: &str, edited: &str) -> String {
    let (header, body) = parts(original);
    let mut output = header.to_owned();
    if !header.is_empty() && !header.ends_with('\n') && !edited.trim().is_empty() {
        output.push_str(if header.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        });
    }
    if body.is_empty() && header.contains("\r\n") {
        output.push_str(&edited.replace('\n', "\r\n"));
    } else {
        output.push_str(&super::adapt_line_endings(edited, body));
    }
    output
}

/// Relative links are resolved within the Space, with / relative to the bundle root.
pub(crate) fn link(space: &str, document: &str, href: &str) -> Option<String> {
    if href.starts_with("rushdino://")
        || href.starts_with("https://")
        || href.starts_with("http://")
    {
        return Some(href.into());
    }
    let path = percent_decode(href.split(['?', '#']).next()?)?;
    if path.is_empty()
        || path.starts_with("//")
        || path.contains([':', '\\'])
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let mut parts: Vec<&str> = document.split('/').collect();
    parts.pop();
    // A top-level knowledge/ directory forms its own OKF bundle.
    let floor = usize::from(parts.first() == Some(&"knowledge"));
    if path.starts_with('/') {
        parts.truncate(floor);
    }
    for part in path.trim_start_matches('/').split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.len() <= floor {
                    return None;
                }
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    let result = parts.join("/");
    space_relative_path(&result).then(|| space_file_link(space, &result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preserves_unknown_metadata_and_limits_navigation() {
        let header = "---\r\ntype: note\r\nx-team: [한글, A] # own\r\n---\r\n";
        let source = format!("{header}Old\r\n");
        assert_eq!(edited(&source, "**Mới**\n"), format!("{header}**Mới**\r\n"));
        let page = "knowledge/pages/a.md";
        assert_eq!(
            link("s", page, "../references/b%20c.csv"),
            Some(space_file_link("s", "knowledge/references/b c.csv"))
        );
        assert_eq!(
            link("s", page, "/index.md"),
            Some(space_file_link("s", "knowledge/index.md"))
        );
        assert!(link("s", page, "%2e%2e/../outside").is_none());
        assert!(link("s", page, "file:///private/thing").is_none());
        assert_eq!(parts("---\nunclosed"), ("", "---\nunclosed"));
    }
}
