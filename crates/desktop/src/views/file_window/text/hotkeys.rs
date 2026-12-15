//! Notion-style keyboard shortcuts for Space Markdown documents (`FileKind::Doc`).
//!
//! Window-level shortcuts (`Cmd+Shift+T/P/M`, `Cmd+/`) work across the document
//! window, while block and inline formatting shortcuts apply when editing in `BlockEditor`.

use gpui::Keystroke;
use markdown_editor::{BlockKind, EditorCommand, MarkKind};

pub(super) enum DocHotkey {
    Editor(EditorCommand),
    ToggleTaskCheck,
    DuplicateBlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DocWindowHotkey {
    Toolbar,
    Preview,
    SourceMode,
    Shortcuts,
    Outline,
}

pub(super) struct ShortcutGroup {
    pub title: &'static str,
    pub items: &'static [(&'static str, &'static str)],
}

/// Maps keystrokes to `BlockEditor` commands while avoiding conflicts with
/// built-in `BlockEditor` navigation (`Cmd+Shift+Up/Down`, `Cmd+Alt+Arrows`)
/// and app-level `Cmd+1..5` tab shortcuts.
pub(super) fn editor_hotkey(ks: &Keystroke) -> Option<DocHotkey> {
    let m = ks.modifiers;
    let key = ks.key.to_ascii_lowercase();

    // Cmd+Shift+Enter: toggle task checkbox (or convert block into a to-do item).
    if m.platform && m.shift && !m.alt && !m.control && key == "enter" {
        return Some(DocHotkey::ToggleTaskCheck);
    }

    // Move blocks up/down: Ctrl+Shift+Up/Down or Cmd+Alt+Shift+Up/Down.
    if ((m.control && m.shift && !m.platform && !m.alt)
        || (m.platform && m.alt && m.shift && !m.control))
        && matches!(key.as_str(), "up" | "down")
    {
        return Some(DocHotkey::Editor(EditorCommand::MoveBlocks {
            down: key == "down",
        }));
    }

    // Inline marks & block duplication not bound by gpui-kit-markdown-editor.
    if m.platform && !m.alt && !m.control {
        if !m.shift && key == "u" {
            return Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                MarkKind::Underline,
            )));
        }
        if !m.shift && key == "d" {
            return Some(DocHotkey::DuplicateBlock);
        }
        if m.shift {
            return match key.as_str() {
                "s" => Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                    MarkKind::Strikethrough,
                ))),
                "h" => Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                    MarkKind::Highlight,
                ))),
                "7" => Some(DocHotkey::Editor(EditorCommand::ToggleList {
                    ordered: true,
                })),
                "8" => Some(DocHotkey::Editor(EditorCommand::ToggleList {
                    ordered: false,
                })),
                "9" => Some(DocHotkey::Editor(EditorCommand::ToggleBlockquote)),
                _ => None,
            };
        }
    }

    // Notion-style Cmd+Alt+0..9 and Cmd+Alt+T block transforms & insertions.
    if m.platform && m.alt && !m.shift && !m.control {
        return match key.as_str() {
            "0" => Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Paragraph,
            ))),
            "1" => Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Heading { level: 1 },
            ))),
            "2" => Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Heading { level: 2 },
            ))),
            "3" => Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Heading { level: 3 },
            ))),
            "4" => Some(DocHotkey::Editor(EditorCommand::ToggleTask)),
            "5" => Some(DocHotkey::Editor(EditorCommand::ToggleList {
                ordered: false,
            })),
            "6" => Some(DocHotkey::Editor(EditorCommand::ToggleList {
                ordered: true,
            })),
            "7" => Some(DocHotkey::Editor(EditorCommand::ToggleBlockquote)),
            "8" => Some(DocHotkey::Editor(EditorCommand::SetCodeBlock {
                lang: None,
            })),
            "9" => Some(DocHotkey::Editor(EditorCommand::InsertBlock(
                BlockKind::HorizontalRule,
            ))),
            "t" => Some(DocHotkey::Editor(EditorCommand::InsertTable {
                rows: 3,
                cols: 3,
            })),
            _ => None,
        };
    }

    None
}

/// Maps window-level shortcuts for Markdown documents (`FileKind::Doc`).
pub(super) fn window_hotkey(ks: &Keystroke) -> Option<DocWindowHotkey> {
    let m = ks.modifiers;
    let key = ks.key.to_ascii_lowercase();
    if m.platform && !m.alt && !m.control {
        if !m.shift && key == "/" {
            return Some(DocWindowHotkey::Shortcuts);
        }
        if m.shift {
            return match key.as_str() {
                "t" => Some(DocWindowHotkey::Toolbar),
                "p" => Some(DocWindowHotkey::Preview),
                "m" => Some(DocWindowHotkey::SourceMode),
                "o" => Some(DocWindowHotkey::Outline),
                _ => None,
            };
        }
    }
    None
}

pub(super) fn shortcut_groups() -> Vec<ShortcutGroup> {
    #[cfg(target_os = "macos")]
    {
        vec![
            ShortcutGroup {
                title: "Blocks",
                items: &[
                    ("Slash command menu", "/"),
                    ("Normal text", "⌘⌥0"),
                    ("Heading 1 – 3", "⌘⌥1 – 3"),
                    ("To-do list", "⌘⌥4"),
                    ("Bulleted list", "⌘⌥5 / ⌘⇧8"),
                    ("Numbered list", "⌘⌥6 / ⌘⇧7"),
                    ("Quote", "⌘⌥7 / ⌘⇧9"),
                    ("Code block", "⌘⌥8"),
                    ("Divider", "⌘⌥9"),
                    ("Insert 3 × 3 table", "⌘⌥T"),
                ],
            },
            ShortcutGroup {
                title: "Formatting",
                items: &[
                    ("Bold", "⌘B"),
                    ("Italic", "⌘I"),
                    ("Underline", "⌘U"),
                    ("Strikethrough", "⌘⇧S"),
                    ("Inline code", "⌘E"),
                    ("Highlight", "⌘⇧H"),
                    ("Add / edit link", "⌘K"),
                ],
            },
            ShortcutGroup {
                title: "Structure",
                items: &[
                    ("Move block up / down", "⌃⇧↑ / ⌃⇧↓"),
                    ("Duplicate block", "⌘D"),
                    ("Toggle to-do checkbox", "⌘⇧↵"),
                    ("Indent / outdent", "Tab / ⇧Tab"),
                    ("Soft line break", "⇧↵"),
                    ("Exit current block", "⌘↵"),
                ],
            },
            ShortcutGroup {
                title: "View & File",
                items: &[
                    ("Save document", "⌘S"),
                    ("Block outline", "⌘⇧O"),
                    ("Format toolbar", "⌘⇧T"),
                    ("Preview / reading view", "⌘⇧P"),
                    ("Markdown source", "⌘⇧M"),
                    ("Keyboard shortcuts", "⌘/"),
                ],
            },
        ]
    }
    #[cfg(not(target_os = "macos"))]
    {
        vec![
            ShortcutGroup {
                title: "Blocks",
                items: &[
                    ("Slash command menu", "/"),
                    ("Normal text", "Ctrl+Alt+0"),
                    ("Heading 1 – 3", "Ctrl+Alt+1 – 3"),
                    ("To-do list", "Ctrl+Alt+4"),
                    ("Bulleted list", "Ctrl+Alt+5"),
                    ("Numbered list", "Ctrl+Alt+6"),
                    ("Quote", "Ctrl+Alt+7"),
                    ("Code block", "Ctrl+Alt+8"),
                    ("Divider", "Ctrl+Alt+9"),
                    ("Insert 3 × 3 table", "Ctrl+Alt+T"),
                ],
            },
            ShortcutGroup {
                title: "Formatting",
                items: &[
                    ("Bold", "Ctrl+B"),
                    ("Italic", "Ctrl+I"),
                    ("Underline", "Ctrl+U"),
                    ("Strikethrough", "Ctrl+Shift+S"),
                    ("Inline code", "Ctrl+E"),
                    ("Highlight", "Ctrl+Shift+H"),
                    ("Add / edit link", "Ctrl+K"),
                ],
            },
            ShortcutGroup {
                title: "Structure",
                items: &[
                    ("Move block up / down", "Ctrl+Shift+↑/↓"),
                    ("Duplicate block", "Ctrl+D"),
                    ("Toggle to-do checkbox", "Ctrl+Shift+Enter"),
                    ("Indent / outdent", "Tab / Shift+Tab"),
                    ("Soft line break", "Shift+Enter"),
                    ("Exit current block", "Ctrl+Enter"),
                ],
            },
            ShortcutGroup {
                title: "View & File",
                items: &[
                    ("Save document", "Ctrl+S"),
                    ("Block outline", "Ctrl+Shift+O"),
                    ("Format toolbar", "Ctrl+Shift+T"),
                    ("Preview / reading view", "Ctrl+Shift+P"),
                    ("Markdown source", "Ctrl+Shift+M"),
                    ("Keyboard shortcuts", "Ctrl+/"),
                ],
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, platform: bool, alt: bool, shift: bool, control: bool) -> Keystroke {
        Keystroke {
            modifiers: Modifiers {
                platform,
                alt,
                shift,
                control,
                function: false,
            },
            key: key.to_owned(),
            key_char: None,
        }
    }

    #[test]
    fn maps_notion_block_and_inline_hotkeys_without_conflicts() {
        // Cmd+1 without Alt is reserved for app navigation, must not match editor_hotkey.
        assert!(editor_hotkey(&ks("1", true, false, false, false)).is_none());
        // Cmd+Shift+Up without Alt is SelectDocStart, must not match MoveBlocks.
        assert!(editor_hotkey(&ks("up", true, false, true, false)).is_none());

        assert!(matches!(
            editor_hotkey(&ks("1", true, true, false, false)),
            Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Heading { level: 1 }
            )))
        ));
        assert!(matches!(
            editor_hotkey(&ks("0", true, true, false, false)),
            Some(DocHotkey::Editor(EditorCommand::SetBlockKind(
                BlockKind::Paragraph
            )))
        ));
        assert!(matches!(
            editor_hotkey(&ks("t", true, true, false, false)),
            Some(DocHotkey::Editor(EditorCommand::InsertTable {
                rows: 3,
                cols: 3
            }))
        ));
        assert!(matches!(
            editor_hotkey(&ks("s", true, false, true, false)),
            Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                MarkKind::Strikethrough
            )))
        ));
        assert!(matches!(
            editor_hotkey(&ks("u", true, false, false, false)),
            Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                MarkKind::Underline
            )))
        ));
        assert!(matches!(
            editor_hotkey(&ks("h", true, false, true, false)),
            Some(DocHotkey::Editor(EditorCommand::ToggleMark(
                MarkKind::Highlight
            )))
        ));
        assert!(matches!(
            editor_hotkey(&ks("up", false, false, true, true)),
            Some(DocHotkey::Editor(EditorCommand::MoveBlocks { down: false }))
        ));
        assert!(matches!(
            editor_hotkey(&ks("down", true, true, true, false)),
            Some(DocHotkey::Editor(EditorCommand::MoveBlocks { down: true }))
        ));
        assert!(matches!(
            editor_hotkey(&ks("enter", true, false, true, false)),
            Some(DocHotkey::ToggleTaskCheck)
        ));
        assert!(matches!(
            editor_hotkey(&ks("d", true, false, false, false)),
            Some(DocHotkey::DuplicateBlock)
        ));
    }

    #[test]
    fn maps_doc_window_hotkeys() {
        assert_eq!(
            window_hotkey(&ks("t", true, false, true, false)),
            Some(DocWindowHotkey::Toolbar)
        );
        assert_eq!(
            window_hotkey(&ks("p", true, false, true, false)),
            Some(DocWindowHotkey::Preview)
        );
        assert_eq!(
            window_hotkey(&ks("m", true, false, true, false)),
            Some(DocWindowHotkey::SourceMode)
        );
        assert_eq!(
            window_hotkey(&ks("o", true, false, true, false)),
            Some(DocWindowHotkey::Outline)
        );
        assert_eq!(
            window_hotkey(&ks("/", true, false, false, false)),
            Some(DocWindowHotkey::Shortcuts)
        );
        assert_eq!(window_hotkey(&ks("s", true, false, false, false)), None);
    }
}
