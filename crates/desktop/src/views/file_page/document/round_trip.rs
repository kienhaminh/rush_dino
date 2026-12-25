use markdown::{ParseOptions, mdast::Node, to_mdast};

/// The block editor may use different Markdown delimiters. Only enter formatted
/// mode if its initial output still describes the same document as the file.
pub(super) fn preserves_document(source: &str, formatted: &str) -> bool {
    if source == formatted {
        return true;
    }
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    let parse = |text: &str| {
        if text.contains("\r\n") {
            to_mdast(&text.replace("\r\n", "\n"), &options)
        } else {
            to_mdast(text, &options)
        }
    };
    let (Ok(mut before), Ok(mut after)) = (parse(source), parse(formatted)) else {
        return false;
    };
    strip_layout(&mut before);
    strip_layout(&mut after);
    before == after
}

fn strip_layout(node: &mut Node) {
    node.position_set(None);
    match node {
        Node::List(list) => list.spread = false,
        Node::ListItem(item) => item.spread = false,
        Node::Text(text) => {
            text.value = collapse_ascii_space_runs(&text.value);
        }
        _ => {}
    }
    if let Some(children) = node.children_mut() {
        for child in children {
            strip_layout(child);
        }
    }
}

/// Collapse runs of 2+ ASCII spaces in prose text nodes (which `BlockEditor` folds
/// on import like HTML), leaving code blocks and hard line breaks (`Node::Break`) intact.
fn collapse_ascii_space_runs(input: &str) -> String {
    if !input.contains("  ") {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == ' ' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_edits_keep_the_files_line_endings_and_trailing_blank_lines() {
        use crate::models::markdown::adapt_line_endings;
        let canonical = "Bản mới\nDòng hai\n";
        assert_eq!(adapt_line_endings(canonical, "A\nB"), "Bản mới\nDòng hai");
        assert_eq!(adapt_line_endings(canonical, "A\nB\n"), canonical);
        assert_eq!(
            adapt_line_endings(canonical, "A\r\nB\r\n\r\n"),
            "Bản mới\r\nDòng hai\r\n\r\n"
        );
    }

    #[test]
    fn ordinary_markdown_can_be_edited_with_different_delimiters() {
        assert!(preserves_document(
            "Tài liệu\r\n=======\r\n\r\n* __Một__\r\n* Hai\r\n",
            "# Tài liệu\n\n- **Một**\n\n- Hai\n",
        ));
        assert!(preserves_document(
            "Một dòng\r\nvà dòng kế.\r\n",
            "Một dòng\nvà dòng kế.\n",
        ));
        assert!(preserves_document(
            "Prose  with  double  spaces.\n",
            "Prose with double spaces.\n",
        ));
    }

    #[test]
    fn semantic_losses_require_source_editing() {
        for (source, serialized) in [
            ("---\ntitle: Ghi chú\n---\n\n# A", "# A"),
            ("[X][id]\n\n[id]: /old", "[X](/new)"),
            ("One\n\n[unused]: /kept", "One"),
            ("~~~rust\nlet x = 2;\n~~~", "~~~\nlet x = 2;\n~~~"),
            ("- [x] X", "- X"),
            ("a  \nb", "a\nb"),
            ("a <!-- metadata --> b", "a  b"),
        ] {
            assert!(!preserves_document(source, serialized), "{source}");
        }
    }
}
