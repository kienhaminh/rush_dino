//! A Markdown document of My Space: its front matter, the title it shows, and the files its links
//! name. The metadata bytes stay outside the block editor's Markdown serialization.
use crate::models::spaces::{percent_decode, space_file_link, space_relative_path};

pub fn parts(source: &str) -> (&str, &str) {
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

pub fn edited(original: &str, edited: &str) -> String {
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
        output.push_str(&adapt_line_endings(edited, body));
    }
    output
}

/// Preserve the source file's line-ending convention across formatted edits.
pub fn adapt_line_endings(source: &str, original: &str) -> String {
    let suffix = &original[original.trim_end_matches(['\r', '\n']).len()..];
    let source = source.trim_end_matches(['\r', '\n']);
    let mut output = if original.contains("\r\n") && !original.replace("\r\n", "").contains('\n') {
        source.replace('\n', "\r\n")
    } else {
        source.to_owned()
    };
    output.push_str(suffix);
    output
}

pub fn link(space: &str, document: &str, href: &str) -> Option<String> {
    if href.starts_with("rushdino://")
        || href.starts_with("https://")
        || href.starts_with("http://")
    {
        return Some(href.into());
    }
    linked_file(document, href).map(|path| space_file_link(space, &path))
}

/// The file of the Space a document names. Relative links are resolved within the Space, with /
/// relative to the bundle root.
pub fn linked_file(document: &str, href: &str) -> Option<String> {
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
    // A top-level knowledge/ directory forms its own policy bundle.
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
    space_relative_path(&result).then_some(result)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrontmatterValue {
    Text(String),
    Tags(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrontmatterProp {
    pub key: String,
    pub value: FrontmatterValue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontmatterMeta {
    pub title: Option<String>,
    pub properties: Vec<FrontmatterProp>,
}

/// Read-only YAML frontmatter extraction for Notion-style page headers.
/// Never modifies the raw frontmatter bytes preserved by `edited()`.
pub fn frontmatter_meta(source: &str) -> FrontmatterMeta {
    let (header, _) = parts(source);
    if header.is_empty() {
        return FrontmatterMeta::default();
    }
    let mut lines = header
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .peekable();
    // Skip opening `---`.
    let _ = lines.next();

    let mut meta = FrontmatterMeta::default();
    let mut pending_key: Option<String> = None;
    let mut pending_list: Vec<String> = Vec::new();

    let flush_list = |meta: &mut FrontmatterMeta,
                      pending_key: &mut Option<String>,
                      pending_list: &mut Vec<String>| {
        if let Some(key) = pending_key.take()
            && !pending_list.is_empty()
        {
            meta.properties.push(FrontmatterProp {
                key,
                value: FrontmatterValue::Tags(std::mem::take(pending_list)),
            });
        } else {
            pending_list.clear();
        }
    };

    for raw in lines {
        let trimmed = raw.trim();
        if matches!(trimmed, "---" | "...") {
            break;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if indent > 0 || trimmed.starts_with("- ") {
            if pending_key.is_some()
                && let Some(item) = trimmed.strip_prefix("- ")
            {
                let item = clean_yaml_scalar(item);
                if !item.is_empty() {
                    pending_list.push(item);
                }
            }
            continue;
        }

        flush_list(&mut meta, &mut pending_key, &mut pending_list);

        let Some((key_raw, value_raw)) = raw.split_once(':') else {
            continue;
        };
        let key = key_raw.trim().to_owned();
        if key.is_empty() {
            continue;
        }
        let value = strip_yaml_comment(value_raw).trim();
        if value.is_empty() {
            pending_key = Some(key);
            continue;
        }
        if let Some(inner) = value.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let items: Vec<String> = split_yaml_inline_list(inner)
                .into_iter()
                .map(|s| clean_yaml_scalar(&s))
                .filter(|s| !s.is_empty())
                .collect();
            if !items.is_empty() {
                meta.properties.push(FrontmatterProp {
                    key,
                    value: FrontmatterValue::Tags(items),
                });
            }
            continue;
        }
        let scalar = clean_yaml_scalar(value);
        if scalar.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("title") {
            meta.title = Some(scalar);
        } else {
            meta.properties.push(FrontmatterProp {
                key,
                value: FrontmatterValue::Text(scalar),
            });
        }
    }
    flush_list(&mut meta, &mut pending_key, &mut pending_list);
    meta
}

/// The title a document shows above its text, and the text.
pub fn titled(source: &str) -> (Option<String>, &str) {
    let (_, text) = parts(source);
    let title = frontmatter_meta(source).title;
    (title.filter(|_| !body_starts_with_h1(text)), text)
}

/// Whether the Markdown body already begins with an H1 heading (`# ...` or `===` setext).
pub fn body_starts_with_h1(markdown: &str) -> bool {
    let mut non_empty = markdown
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty());
    let Some(first) = non_empty.next() else {
        return false;
    };
    if first.trim_start().starts_with("# ") {
        return true;
    }
    non_empty.next().is_some_and(|second| {
        let t = second.trim();
        !t.is_empty() && t.chars().all(|c| c == '=')
    })
}

fn strip_yaml_comment(input: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote == Some('"') && ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' if idx == 0 || input[..idx].ends_with(char::is_whitespace) => {
                return &input[..idx];
            }
            _ => {}
        }
    }
    input
}

fn split_yaml_inline_list(inner: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if quote == Some('"') && ch == '\\' {
            escaped = true;
            current.push(ch);
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            current.push(ch);
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            ',' => {
                items.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    items.push(current);
    items
}

fn clean_yaml_scalar(raw: &str) -> String {
    let trimmed = strip_yaml_comment(raw).trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        trimmed[1..trimmed.len() - 1].to_owned()
    } else {
        trimmed.to_owned()
    }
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
        assert_eq!(
            link("s", "docs/a.md", "/VAI-1.3.md"),
            Some(space_file_link("s", "VAI-1.3.md"))
        );
        assert_eq!(
            link("s", "docs/a.md", "../VAI-1.3.md"),
            Some(space_file_link("s", "VAI-1.3.md"))
        );
        assert!(link("s", "docs/a.md", "../../outside.md").is_none());
        assert_eq!(link("s", "knowledge/pages/a.md", "../../outside.md"), None);
        assert!(link("s", page, "%2e%2e/../outside").is_none());
        assert!(link("s", page, "file:///private/thing").is_none());
        assert_eq!(parts("---\nunclosed"), ("", "---\nunclosed"));
    }

    #[test]
    fn extracts_frontmatter_title_and_properties() {
        let doc = "---\r\ntitle: \"Release Plan #1\"\r\ntype: Decision\r\ntags: [\"roadmap\", q4] # inline\r\nowners:\r\n  - Dino\r\n  - Architect\r\n---\r\nBody text\r\n";
        let meta = frontmatter_meta(doc);
        assert_eq!(meta.title.as_deref(), Some("Release Plan #1"));
        assert_eq!(
            meta.properties,
            vec![
                FrontmatterProp {
                    key: "type".into(),
                    value: FrontmatterValue::Text("Decision".into()),
                },
                FrontmatterProp {
                    key: "tags".into(),
                    value: FrontmatterValue::Tags(vec!["roadmap".into(), "q4".into()]),
                },
                FrontmatterProp {
                    key: "owners".into(),
                    value: FrontmatterValue::Tags(vec!["Dino".into(), "Architect".into()]),
                },
            ]
        );
        assert_eq!(
            frontmatter_meta("# Plain doc\n"),
            FrontmatterMeta::default()
        );
        assert!(body_starts_with_h1("\n# Heading\nBody"));
        assert!(body_starts_with_h1("Title\r\n=====\r\n\r\nBody"));
        assert!(!body_starts_with_h1("## Subheading\nBody"));
        assert!(!body_starts_with_h1("Just a paragraph."));
    }
}
