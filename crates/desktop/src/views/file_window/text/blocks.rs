//! Block-level inspection, turn-into options, and duplication helpers for `BlockEditorModel`.

use gpui_kit_assets::IconName as KitIcon;
use markdown::{ParseOptions, mdast::Node, to_mdast};
use markdown_editor::{
    BlockEditorModel, BlockId, BlockKind, BlockRef, BlockSelection, EditorCommand,
};

#[derive(Clone)]
pub(super) struct BlockSummary {
    pub id: BlockId,
    pub index: usize,
    pub label: &'static str,
    pub icon: KitIcon,
    pub preview: String,
    pub first_leaf: Option<BlockId>,
    pub last_leaf: Option<(BlockId, usize)>,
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

/// Summarizes every top-level block in document order and returns the active block index.
pub(super) fn summarize_blocks(model: &BlockEditorModel) -> (Vec<BlockSummary>, Option<usize>) {
    let doc = model.document();
    let root = doc.root();
    let mut blocks = Vec::new();
    for (index, child) in root.children().enumerate() {
        let (label, icon) = block_meta(&child);
        let mut first_leaf = None;
        let mut last_leaf = None;
        let mut first_line = None;
        collect_leaf_info(&child, &mut first_leaf, &mut last_leaf, &mut first_line);
        let preview = match first_line {
            Some(line) => truncate_preview(&line, 44),
            None => match child.kind() {
                BlockKind::HorizontalRule => "Divider".to_owned(),
                BlockKind::Table => "Table".to_owned(),
                _ => "Empty block".to_owned(),
            },
        };
        blocks.push(BlockSummary {
            id: child.id(),
            index,
            label,
            icon,
            preview,
            first_leaf,
            last_leaf,
        });
    }

    let head_block = match model.selection() {
        BlockSelection::Text { head, .. } => head.block,
        BlockSelection::Blocks { head, .. } | BlockSelection::Cells { head, .. } => *head,
    };
    let active_top = top_level_ancestor(&doc, root.id(), head_block);
    let active_idx = active_top.and_then(|id| blocks.iter().position(|b| b.id == id));
    (blocks, active_idx)
}

fn top_level_ancestor(
    doc: &markdown_editor::DocumentRef<'_>,
    root_id: BlockId,
    mut id: BlockId,
) -> Option<BlockId> {
    loop {
        let block = doc.block(id)?;
        let parent = block.parent()?;
        if parent.id() == root_id {
            return Some(block.id());
        }
        id = parent.id();
    }
}

fn block_meta(block: &BlockRef<'_>) -> (&'static str, KitIcon) {
    match block.kind() {
        BlockKind::Paragraph => ("Text", KitIcon::Type),
        BlockKind::Heading { level } => match level {
            1 => ("Heading 1", KitIcon::Hash),
            2 => ("Heading 2", KitIcon::Hash),
            3 => ("Heading 3", KitIcon::Hash),
            4 => ("Heading 4", KitIcon::Hash),
            5 => ("Heading 5", KitIcon::Hash),
            _ => ("Heading 6", KitIcon::Hash),
        },
        BlockKind::List { ordered: false } => {
            let is_task = block.children().next().is_some_and(|item| {
                matches!(item.kind(), BlockKind::ListItem { checked: Some(_) })
            });
            if is_task {
                ("To-do list", KitIcon::CircleCheck)
            } else {
                ("Bulleted list", KitIcon::ListFilter)
            }
        }
        BlockKind::List { ordered: true } => ("Numbered list", KitIcon::ListFilter),
        BlockKind::Blockquote => ("Quote", KitIcon::MessageSquareText),
        BlockKind::CodeBlock => ("Code block", KitIcon::FileCode),
        BlockKind::Table => ("Table", KitIcon::Columns3),
        BlockKind::HorizontalRule => ("Divider", KitIcon::Minus),
        _ => ("Block", KitIcon::FileText),
    }
}

fn collect_leaf_info(
    block: &BlockRef<'_>,
    first_leaf: &mut Option<BlockId>,
    last_leaf: &mut Option<(BlockId, usize)>,
    first_line: &mut Option<String>,
) {
    let mut has_children = false;
    for child in block.children() {
        has_children = true;
        collect_leaf_info(&child, first_leaf, last_leaf, first_line);
    }
    if !has_children {
        if first_leaf.is_none() {
            *first_leaf = Some(block.id());
        }
        let len = block.text().map_or(1, str::len);
        *last_leaf = Some((block.id(), len));
        if first_line.is_none()
            && let Some(text) = block.text()
            && let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty())
        {
            *first_line = Some(line.to_owned());
        }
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

/// Duplicates the top-level Markdown block at `block_index` right below itself.
pub(super) fn duplicate_block_markdown(source: &str, block_index: usize) -> Option<String> {
    let mut options = ParseOptions::gfm();
    options.constructs.frontmatter = true;
    options.constructs.math_flow = true;
    options.constructs.math_text = true;
    let ast = to_mdast(source, &options).ok()?;
    let Node::Root(root) = ast else {
        return None;
    };
    let node = root.children.get(block_index)?;
    let pos = node.position()?;
    let start = pos.start.offset;
    let end = pos.end.offset;
    if start > end
        || end > source.len()
        || !source.is_char_boundary(start)
        || !source.is_char_boundary(end)
    {
        return None;
    }
    let prefix = source[..end].trim_end_matches('\n');
    let block_text = source[start..end].trim_matches('\n');
    let suffix = source[end..].trim_start_matches('\n');
    if suffix.is_empty() {
        Some(format!("{prefix}\n\n{block_text}"))
    } else {
        Some(format!("{prefix}\n\n{block_text}\n\n{suffix}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_top_level_blocks_cleanly() {
        let src = "# Tiêu đề\n\nĐoạn văn bản mẫu\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```";
        assert_eq!(
            duplicate_block_markdown(src, 0).as_deref(),
            Some(
                "# Tiêu đề\n\n# Tiêu đề\n\nĐoạn văn bản mẫu\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```"
            )
        );
        assert_eq!(
            duplicate_block_markdown(src, 1).as_deref(),
            Some(
                "# Tiêu đề\n\nĐoạn văn bản mẫu\n\nĐoạn văn bản mẫu\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```"
            )
        );
        assert_eq!(
            duplicate_block_markdown(src, 2).as_deref(),
            Some(
                "# Tiêu đề\n\nĐoạn văn bản mẫu\n\n- Một\n- Hai\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```"
            )
        );
        assert_eq!(
            duplicate_block_markdown(src, 3).as_deref(),
            Some(
                "# Tiêu đề\n\nĐoạn văn bản mẫu\n\n- Một\n- Hai\n\n```rs\nlet x = 1;\n```\n\n```rs\nlet x = 1;\n```"
            )
        );
        assert!(duplicate_block_markdown(src, 4).is_none());
    }

    #[test]
    fn truncates_long_unicode_preview_on_char_boundary() {
        let long = "Đây là một đoạn văn bản tiếng Việt khá dài để kiểm tra";
        let truncated = truncate_preview(long, 12);
        assert_eq!(truncated, "Đây là một đ…");
        assert_eq!(truncate_preview("Ngắn", 12), "Ngắn");
    }
}
