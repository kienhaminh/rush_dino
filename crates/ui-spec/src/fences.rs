//! Widget fences in Markdown text: a ```` ```ui ```` or ```` ```rushui ```` code block whose
//! body is a widget spec.

/// A line that opens or closes a Markdown code fence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FenceLine<'a> {
    /// The fence character, `` ` `` or `~`.
    pub mark: char,
    /// How many fence characters the line starts with, three or more.
    pub len: usize,
    /// The info string after the fence characters, trimmed.
    pub info: &'a str,
}

impl FenceLine<'_> {
    /// Whether this line closes a fence that `open` opened.
    pub fn closes(&self, open: &FenceLine<'_>) -> bool {
        self.mark == open.mark && self.len >= open.len && self.info.is_empty()
    }

    /// Whether the fence this line opens holds a widget spec.
    pub fn is_widget(&self) -> bool {
        self.info.split_whitespace().next().is_some_and(|lang| {
            lang.eq_ignore_ascii_case("ui") || lang.eq_ignore_ascii_case("rushui")
        })
    }
}

/// The fence `line` opens or closes, if it is a fence line.
pub fn fence_line(line: &str) -> Option<FenceLine<'_>> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let mark = trimmed
        .chars()
        .next()
        .filter(|ch| matches!(ch, '`' | '~'))?;
    let len = trimmed.chars().take_while(|c| *c == mark).count();
    (len >= 3).then(|| FenceLine {
        mark,
        len,
        info: trimmed[len..].trim(),
    })
}

/// Whether `text` opens a widget fence outside any other code block. A widget shown inside a
/// ```` ```markdown ```` example does not count.
pub fn has_widget_fence(text: &str) -> bool {
    let mut open: Option<FenceLine<'_>> = None;
    for line in text.lines() {
        let Some(fence) = fence_line(line) else {
            continue;
        };
        match &open {
            Some(outer) if fence.closes(outer) => open = None,
            Some(_) => {}
            None if fence.is_widget() => return true,
            None => open = Some(fence),
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widget_fences_are_found_outside_other_code_blocks() {
        assert!(has_widget_fence("Plan:\n```ui\ntitle: Plan\n```\n"));
        assert!(has_widget_fence("~~~RushUI\nblocks: []\n~~~"));
        assert!(has_widget_fence("```ui\ntitle: still being written\n"));
        assert!(has_widget_fence(
            "```rust\nfn main() {}\n```\n```ui\ntitle: Plan\n```"
        ));
        assert!(!has_widget_fence("```rust\nfn main() {}\n```"));
        assert!(!has_widget_fence(
            "````markdown\n```ui\ntitle: Example\n```\n````"
        ));
        assert!(!has_widget_fence(
            "Write `ui` blocks like ```ui on their own line."
        ));
        assert!(!has_widget_fence("    ```ui\n    indented code\n"));
    }
}
