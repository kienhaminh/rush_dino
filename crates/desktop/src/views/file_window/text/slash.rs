//! Notion-style `/` slash command menu for inserting or transforming blocks in `BlockEditor`.

use gpui_kit_assets::IconName as KitIcon;
use markdown_editor::{BlockKind, EditorCommand};

pub(super) struct SlashItem {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub icon: KitIcon,
    shortcut_key: &'static str,
    keywords: &'static [&'static str],
    command: fn() -> EditorCommand,
}

impl SlashItem {
    pub(super) fn command(&self) -> EditorCommand {
        (self.command)()
    }

    pub(super) fn shortcut_label(&self) -> String {
        if cfg!(target_os = "macos") {
            format!("⌘⌥{}", self.shortcut_key)
        } else {
            format!("Ctrl+Alt+{}", self.shortcut_key)
        }
    }
}

fn cmd_text() -> EditorCommand {
    EditorCommand::SetBlockKind(BlockKind::Paragraph)
}
fn cmd_h1() -> EditorCommand {
    EditorCommand::SetBlockKind(BlockKind::Heading { level: 1 })
}
fn cmd_h2() -> EditorCommand {
    EditorCommand::SetBlockKind(BlockKind::Heading { level: 2 })
}
fn cmd_h3() -> EditorCommand {
    EditorCommand::SetBlockKind(BlockKind::Heading { level: 3 })
}
fn cmd_bullet() -> EditorCommand {
    EditorCommand::ToggleList { ordered: false }
}
fn cmd_numbered() -> EditorCommand {
    EditorCommand::ToggleList { ordered: true }
}
fn cmd_todo() -> EditorCommand {
    EditorCommand::ToggleTask
}
fn cmd_quote() -> EditorCommand {
    EditorCommand::ToggleBlockquote
}
fn cmd_code() -> EditorCommand {
    EditorCommand::SetCodeBlock { lang: None }
}
fn cmd_table() -> EditorCommand {
    EditorCommand::InsertTable { rows: 3, cols: 3 }
}
fn cmd_divider() -> EditorCommand {
    EditorCommand::InsertBlock(BlockKind::HorizontalRule)
}

const SLASH_ITEMS: &[SlashItem] = &[
    SlashItem {
        id: "text",
        title: "Text",
        hint: "Plain paragraph",
        icon: KitIcon::Type,
        shortcut_key: "0",
        keywords: &["p", "paragraph", "normal"],
        command: cmd_text,
    },
    SlashItem {
        id: "h1",
        title: "Heading 1",
        hint: "Large section heading",
        icon: KitIcon::Hash,
        shortcut_key: "1",
        keywords: &["h1", "title"],
        command: cmd_h1,
    },
    SlashItem {
        id: "h2",
        title: "Heading 2",
        hint: "Medium section heading",
        icon: KitIcon::Hash,
        shortcut_key: "2",
        keywords: &["h2", "subtitle"],
        command: cmd_h2,
    },
    SlashItem {
        id: "h3",
        title: "Heading 3",
        hint: "Small section heading",
        icon: KitIcon::Hash,
        shortcut_key: "3",
        keywords: &["h3", "subheading"],
        command: cmd_h3,
    },
    SlashItem {
        id: "bullet",
        title: "Bulleted list",
        hint: "Simple bulleted list",
        icon: KitIcon::ListFilter,
        shortcut_key: "5",
        keywords: &["ul", "list", "bullets"],
        command: cmd_bullet,
    },
    SlashItem {
        id: "numbered",
        title: "Numbered list",
        hint: "Ordered numbered list",
        icon: KitIcon::ListFilter,
        shortcut_key: "6",
        keywords: &["ol", "ordered", "numbers"],
        command: cmd_numbered,
    },
    SlashItem {
        id: "todo",
        title: "To-do list",
        hint: "Track tasks with checkboxes",
        icon: KitIcon::CircleCheck,
        shortcut_key: "4",
        keywords: &["todo", "task", "check", "checkbox"],
        command: cmd_todo,
    },
    SlashItem {
        id: "quote",
        title: "Quote",
        hint: "Capture a quote",
        icon: KitIcon::MessageSquareText,
        shortcut_key: "7",
        keywords: &["blockquote", "callout"],
        command: cmd_quote,
    },
    SlashItem {
        id: "code",
        title: "Code block",
        hint: "Code snippet",
        icon: KitIcon::FileCode,
        shortcut_key: "8",
        keywords: &["code", "pre", "snippet"],
        command: cmd_code,
    },
    SlashItem {
        id: "table",
        title: "Table",
        hint: "Insert 3 × 3 table",
        icon: KitIcon::Columns3,
        shortcut_key: "T",
        keywords: &["table", "grid"],
        command: cmd_table,
    },
    SlashItem {
        id: "divider",
        title: "Divider",
        hint: "Visual horizontal divider",
        icon: KitIcon::Minus,
        shortcut_key: "9",
        keywords: &["hr", "line", "separator", "rule"],
        command: cmd_divider,
    },
];

/// Returns `(suffix_byte_len, query)` when `prefix` ends with an active `/query`.
/// `/` must begin the block or follow whitespace, and `query` cannot contain whitespace.
pub(super) fn slash_query(prefix: &str) -> Option<(usize, &str)> {
    let slash = prefix.rfind('/')?;
    let query = &prefix[slash + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    let starts_token = prefix[..slash]
        .chars()
        .next_back()
        .is_none_or(char::is_whitespace);
    starts_token.then_some((prefix.len() - slash, query))
}

/// Filters slash commands by case-insensitive substring against title, hint, and keywords.
pub(super) fn filter_commands(query: &str) -> Vec<&'static SlashItem> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return SLASH_ITEMS.iter().collect();
    }
    SLASH_ITEMS
        .iter()
        .filter(|item| {
            item.title.to_ascii_lowercase().contains(&q)
                || item.hint.to_ascii_lowercase().contains(&q)
                || item.keywords.iter().any(|kw| kw.contains(&q))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_slash_query_at_start_or_after_whitespace() {
        assert_eq!(slash_query("/"), Some((1, "")));
        assert_eq!(slash_query("/h2"), Some((3, "h2")));
        assert_eq!(slash_query("Hello /todo"), Some((5, "todo")));
        assert_eq!(slash_query("Xin chào /h1"), Some((3, "h1")));
        assert_eq!(slash_query("https://example.com/path"), None);
        assert_eq!(slash_query("Hello /h1 "), None);
        assert_eq!(slash_query("No slash"), None);
    }

    #[test]
    fn filters_commands_by_title_hint_and_keywords() {
        assert_eq!(filter_commands("").len(), SLASH_ITEMS.len());
        let h2 = filter_commands("h2");
        assert_eq!(h2.len(), 1);
        assert_eq!(h2[0].id, "h2");
        let todo = filter_commands("check");
        assert!(todo.iter().any(|item| item.id == "todo"));
        let hr = filter_commands("hr");
        assert!(hr.iter().any(|item| item.id == "divider"));
    }
}
