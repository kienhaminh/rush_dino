//! Per-block Markdown splitting, joining, reordering, and drag-handle helpers for Notion-style pages.

use gpui::{Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div};
use gpui_kit_assets::IconName as KitIcon;
use markdown::{ParseOptions, mdast::Node, to_mdast};
use markdown_editor::{BlockEditorModel, BlockKind, EditorCommand};

use crate::theme::TypeScale as _;
use crate::theme::{ActiveRushTheme as _, RADIUS_MD, TYPE_SECONDARY};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PageBlock {
    pub id: u64,
    pub markdown: String,
}

#[derive(Clone)]
pub(super) struct DraggedBlock {
    pub index: usize,
    pub preview: String,
}

pub(super) struct DraggedBlockGhost(pub DraggedBlock);

impl Render for DraggedBlockGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        div()
            .px_2p5()
            .py_1p5()
            .rounded(RADIUS_MD)
            .bg(rush.surface)
            .border_1()
            .border_color(rush.accent)
            .shadow(rush.shadow_float())
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text)
            .child(format!("⋮⋮ {}", self.0.preview))
    }
}

pub(super) struct TurnIntoOption {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: KitIcon,
    command: fn() -> EditorCommand,
}

impl TurnIntoOption {
    pub(super) fn command(&self) -> EditorCommand {
        (self.command)()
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

const TURN_INTO_OPTIONS: &[TurnIntoOption] = &[
    TurnIntoOption {
        id: "text",
        label: "Text",
        icon: KitIcon::Type,
        command: cmd_text,
    },
    TurnIntoOption {
        id: "h1",
        label: "Heading 1",
        icon: KitIcon::Hash,
        command: cmd_h1,
    },
    TurnIntoOption {
        id: "h2",
        label: "Heading 2",
        icon: KitIcon::Hash,
        command: cmd_h2,
    },
    TurnIntoOption {
        id: "h3",
        label: "Heading 3",
        icon: KitIcon::Hash,
        command: cmd_h3,
    },
    TurnIntoOption {
        id: "bullet",
        label: "Bulleted list",
        icon: KitIcon::ListFilter,
        command: cmd_bullet,
    },
    TurnIntoOption {
        id: "numbered",
        label: "Numbered list",
        icon: KitIcon::ListFilter,
        command: cmd_numbered,
    },
    TurnIntoOption {
        id: "todo",
        label: "To-do list",
        icon: KitIcon::CircleCheck,
        command: cmd_todo,
    },
    TurnIntoOption {
        id: "quote",
        label: "Quote",
        icon: KitIcon::MessageSquareText,
        command: cmd_quote,
    },
    TurnIntoOption {
        id: "code",
        label: "Code block",
        icon: KitIcon::FileCode,
        command: cmd_code,
    },
];

pub(super) fn turn_into_options() -> &'static [TurnIntoOption] {
    TURN_INTO_OPTIONS
}

/// Splits Markdown body into top-level block slices, always yielding at least one block.
pub(super) fn split_markdown_blocks(markdown: &str) -> Vec<String> {
    let normalized;
    let src = if markdown.contains("\r\n") {
        normalized = markdown.replace("\r\n", "\n");
        normalized.as_str()
    } else {
        markdown
    };
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    let Ok(Node::Root(root)) = to_mdast(src, &options) else {
        return vec![src.to_owned()];
    };
    let mut blocks = Vec::new();
    for child in root.children {
        if let Some(pos) = child.position() {
            let start = pos.start.offset;
            let end = pos.end.offset;
            if start <= end
                && end <= src.len()
                && src.is_char_boundary(start)
                && src.is_char_boundary(end)
            {
                blocks.push(src[start..end].trim_matches('\n').to_owned());
            }
        }
    }
    if blocks.is_empty() {
        blocks.push(String::new());
    }
    blocks
}

/// Splits the active `BlockEditor` buffer into top-level blocks, preserving any trailing
/// empty paragraph created when the user presses `Enter`.
pub(super) fn split_editor_blocks(model: &BlockEditorModel, source: &str) -> Vec<String> {
    let mut blocks = split_markdown_blocks(source);
    let model_count = model.document().root().children().count();
    while blocks.len() < model_count {
        blocks.push(String::new());
    }
    blocks
}

pub(super) fn join_markdown_blocks(blocks: &[PageBlock]) -> String {
    blocks
        .iter()
        .map(|b| b.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn reorder_blocks(blocks: &mut Vec<PageBlock>, from: usize, to: usize) -> bool {
    if from == to || from >= blocks.len() || to >= blocks.len() {
        return false;
    }
    let item = blocks.remove(from);
    blocks.insert(to, item);
    true
}

pub(super) fn block_preview(markdown: &str) -> String {
    let first = markdown
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            line.trim_start_matches(['#', '-', '*', '>', '`', ' '])
                .trim()
        })
        .filter(|line| !line.is_empty());
    match first {
        Some(line) => truncate_preview(line, 40),
        None => "Empty block".to_owned(),
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_joins_top_level_markdown_blocks() {
        let src = "# Tiêu đề\n\nĐoạn một\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```";
        let parts = split_markdown_blocks(src);
        assert_eq!(
            parts,
            vec![
                "# Tiêu đề",
                "Đoạn một",
                "- Một\n- Hai",
                "```rs\nlet x = 1;\n```",
            ]
        );
        let page: Vec<PageBlock> = parts
            .into_iter()
            .enumerate()
            .map(|(ix, markdown)| PageBlock {
                id: ix as u64 + 1,
                markdown,
            })
            .collect();
        assert_eq!(join_markdown_blocks(&page), src);
        assert_eq!(split_markdown_blocks(""), vec![String::new()]);
    }

    #[test]
    fn reorders_blocks_in_both_directions() {
        let mut blocks = vec![
            PageBlock {
                id: 1,
                markdown: "A".into(),
            },
            PageBlock {
                id: 2,
                markdown: "B".into(),
            },
            PageBlock {
                id: 3,
                markdown: "C".into(),
            },
        ];
        assert!(!reorder_blocks(&mut blocks, 1, 1));
        assert!(!reorder_blocks(&mut blocks, 0, 9));
        assert!(reorder_blocks(&mut blocks, 0, 2));
        assert_eq!(
            blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![2, 3, 1]
        );
        assert!(reorder_blocks(&mut blocks, 2, 0));
        assert_eq!(
            blocks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn truncates_unicode_block_preview() {
        assert_eq!(block_preview("# Xin chào thế giới"), "Xin chào thế giới");
        assert_eq!(block_preview("   "), "Empty block");
        assert_eq!(
            truncate_preview("Đây là một đoạn văn bản tiếng Việt khá dài", 12),
            "Đây là một đ…"
        );
    }
}
