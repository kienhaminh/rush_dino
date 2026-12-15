//! Docs and plain text: the file's text in an editor the user and the bots share. The
//! user's edits save with ⌘S or Save; a change on disk shows when the user has none open.

mod blocks;
mod document;
mod hotkeys;
#[cfg(target_os = "macos")]
mod html;
mod notion;
pub(crate) use document::{frontmatter_meta, link as markdown_link, parts as markdown_body};
pub(crate) use notion::{NOTION_PAGE_MAX_WIDTH, render_notion_markdown_body, render_page_header};
mod round_trip;
mod slash;

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Icon, h_flex,
    input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use markdown_editor::{
    BlockEditor, BlockEditorEvent, BlockEditorState, BlockEditorStyle, BlockKind, BlockPosition,
    BlockSelection, EditorCommand, EditorToolbar, ImagePolicy,
};

use super::{FileWindow, spawn_api};
use crate::models::spaces::{FileKind, ago};
use crate::theme::TypeScale as _;
use crate::theme::{
    EmbeddedField, ICON_MD, ICON_SM, RADIUS_LG, RADIUS_MD, RADIUS_SM, RushTheme, TYPE_BODY,
    TYPE_MICRO, TYPE_SECONDARY, TagTone, action_icon, field_control, ghost_button, tag,
};

pub(super) struct TextState {
    pub input: Option<Entity<TextareaState>>,
    rich: Option<Entity<BlockEditorState>>,
    rich_scroll: ScrollHandle,
    rich_original: String,
    rich_baseline: String,
    /// The text as last read or saved, to tell the user's edits from it.
    saved: Option<String>,
    modified_at: Option<String>,
    note: Option<String>,
    error: Option<String>,
    saving: bool,
    /// The file changed on disk while the user had edits open.
    stale: bool,
    source_mode: bool,
    preview: bool,
    rich_unavailable: bool,
    toolbar_open: bool,
    shortcuts_open: bool,
    outline_open: bool,
    turn_into_open: bool,
    properties_collapsed: bool,
    slash_selected: usize,
    slash_dismissed_prefix: Option<String>,
    #[cfg(target_os = "macos")]
    html_window: Option<html::Preview>,
    format_note: Option<String>,
    link_input: Option<Entity<InputState>>,
    link_selection: Option<(BlockSelection, String)>,
}

impl TextState {
    pub fn new(kind: FileKind, window: &mut Window, cx: &mut Context<FileWindow>) -> Self {
        let input = matches!(kind, FileKind::Doc | FileKind::Text)
            .then(|| cx.new(|cx| TextareaState::new(window, cx).placeholder("Empty file")));
        let rich_scroll = ScrollHandle::new();
        let rich = (kind == FileKind::Doc).then(|| {
            cx.new(|cx| {
                let mut editor = BlockEditorState::new(window, cx);
                editor.set_scroll_handle(rich_scroll.clone());
                editor.set_image_policy(ImagePolicy::Placeholder, cx);
                editor.set_toolbar_hidden(true, cx);
                editor
            })
        });
        let link_input = (kind == FileKind::Doc)
            .then(|| cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com")));
        Self {
            input,
            rich,
            rich_scroll,
            rich_original: String::new(),
            rich_baseline: String::new(),
            saved: None,
            modified_at: None,
            note: None,
            error: None,
            saving: false,
            stale: false,
            source_mode: false,
            preview: false,
            rich_unavailable: false,
            toolbar_open: false,
            shortcuts_open: false,
            outline_open: false,
            turn_into_open: false,
            properties_collapsed: false,
            slash_selected: 0,
            slash_dismissed_prefix: None,
            #[cfg(target_os = "macos")]
            html_window: None,
            format_note: None,
            link_input,
            link_selection: None,
        }
    }

    pub fn subscribe(
        &self,
        window: &mut Window,
        cx: &mut Context<FileWindow>,
    ) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        if let Some(input) = &self.input {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |_, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
        }
        if let Some(rich) = &self.rich {
            subscriptions.push(cx.subscribe_in(
                rich,
                window,
                |this, editor, event: &BlockEditorEvent, window, cx| match event {
                    BlockEditorEvent::Changed { .. } => {
                        let source = editor.read(cx).source();
                        let source = if source == this.text.rich_baseline {
                            this.text.rich_original.clone()
                        } else {
                            document::edited(&this.text.rich_original, &source)
                        };
                        if let Some(input) = &this.text.input {
                            input.update(cx, |input, cx| input.set_value(source, window, cx));
                        }
                        this.sync_slash_state(editor.read(cx).caret_prefix());
                        cx.notify();
                    }
                    BlockEditorEvent::SelectionChanged => {
                        this.sync_slash_state(editor.read(cx).caret_prefix());
                        cx.notify();
                    }
                    BlockEditorEvent::EditLinkRequested { url } => {
                        if let Some(input) = &this.text.link_input {
                            this.text.link_selection = Some((
                                editor.read(cx).selection().clone(),
                                editor.read(cx).source(),
                            ));
                            input.update(cx, |input, cx| {
                                input.set_value(url.as_deref().unwrap_or_default(), window, cx)
                            });
                            window.focus(&input.read(cx).focus_handle(cx), cx);
                            cx.notify();
                        }
                    }
                    BlockEditorEvent::LinkClicked { url } => {
                        if let Some(href) = document::link(&this.space_id, &this.path, url) {
                            crate::views::links::open_message_link(&href, cx);
                        }
                    }
                    _ => {}
                },
            ));
        }
        if let Some(input) = &self.link_input {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. })
                        && this.text.link_selection.is_some()
                    {
                        this.finish_link(true, window, cx);
                    }
                },
            ));
        }
        subscriptions
    }

    pub fn dirty(&self, cx: &gpui::App) -> bool {
        match (&self.input, &self.saved) {
            (Some(input), Some(saved)) => input.read(cx).value().as_ref() != saved.as_str(),
            _ => false,
        }
    }
}

impl FileWindow {
    pub(super) fn toggle_format_toolbar(&mut self, cx: &mut Context<Self>) {
        if self.kind != FileKind::Doc || self.text.source_mode || self.text.preview {
            return;
        }
        self.text.toolbar_open = !self.text.toolbar_open;
        if let Some(rich) = &self.text.rich {
            let hidden = !self.text.toolbar_open;
            rich.update(cx, |rich, cx| rich.set_toolbar_hidden(hidden, cx));
        }
        cx.notify();
    }

    pub(super) fn close_doc_overlays(&mut self, cx: &mut Context<Self>) -> bool {
        if self.text.shortcuts_open || self.text.turn_into_open {
            self.text.shortcuts_open = false;
            self.text.turn_into_open = false;
            cx.notify();
            return true;
        }
        false
    }

    fn toggle_source_mode(&mut self, cx: &mut Context<Self>) {
        if self.text.saved.is_none()
            || self
                .text
                .note
                .as_deref()
                .is_some_and(|note| note.contains("Saving is off"))
            || self.text.rich_unavailable
        {
            return;
        }
        self.text.link_selection = None;
        self.text.shortcuts_open = false;
        self.text.preview = false;
        if self.text.source_mode {
            if let (Some(input), Some(rich)) = (self.text.input.clone(), self.text.rich.clone()) {
                let body = input.read(cx).value().to_string();
                self.text.source_mode = false;
                self.set_rich_text(&rich, &body, cx);
            }
        } else {
            self.text.source_mode = true;
        }
        cx.notify();
    }

    pub(super) fn handle_doc_window_hotkey(
        &mut self,
        ks: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = hotkeys::window_hotkey(ks) else {
            return false;
        };
        match action {
            hotkeys::DocWindowHotkey::Toolbar => self.toggle_format_toolbar(cx),
            hotkeys::DocWindowHotkey::Preview => {
                if self.text.saved.is_some() {
                    self.text.link_selection = None;
                    self.text.shortcuts_open = false;
                    self.text.preview = !self.text.preview;
                    cx.notify();
                }
            }
            hotkeys::DocWindowHotkey::SourceMode => self.toggle_source_mode(cx),
            hotkeys::DocWindowHotkey::Shortcuts => {
                if self.text.saved.is_some() {
                    self.text.shortcuts_open = !self.text.shortcuts_open;
                    self.text.turn_into_open = false;
                    cx.notify();
                }
            }
            hotkeys::DocWindowHotkey::Outline => {
                if self.text.saved.is_some() {
                    self.text.outline_open = !self.text.outline_open;
                    cx.notify();
                }
            }
        }
        true
    }

    fn focus_block(
        &mut self,
        block: &blocks::BlockSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        let Some(leaf) = block.first_leaf else {
            return;
        };
        rich.update(cx, |rich, cx| {
            let _ = rich.set_selection(BlockSelection::caret(BlockPosition::new(leaf, 0)), cx);
            rich.reveal_caret(cx);
            rich.focus(window, cx);
        });
        cx.notify();
    }

    fn turn_block_into(
        &mut self,
        block: &blocks::BlockSummary,
        cmd: EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        self.text.turn_into_open = false;
        rich.update(cx, |rich, cx| {
            if let Some(leaf) = block.first_leaf {
                let _ = rich.set_selection(BlockSelection::caret(BlockPosition::new(leaf, 0)), cx);
            }
            let _ = rich.run(cmd, cx);
            rich.focus(window, cx);
        });
        cx.notify();
    }

    fn move_block(
        &mut self,
        block: &blocks::BlockSummary,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        rich.update(cx, |rich, cx| {
            let _ = rich.set_selection(
                BlockSelection::Blocks {
                    anchor: block.id,
                    head: block.id,
                },
                cx,
            );
            let _ = rich.run(EditorCommand::MoveBlocks { down }, cx);
            if let Some(leaf) = block.first_leaf {
                let _ = rich.set_selection(BlockSelection::caret(BlockPosition::new(leaf, 0)), cx);
            }
            rich.reveal_caret(cx);
            rich.focus(window, cx);
        });
        cx.notify();
    }

    fn insert_block_below(
        &mut self,
        block: &blocks::BlockSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        rich.update(cx, |rich, cx| {
            if let Some((leaf, len)) = block.last_leaf {
                let _ =
                    rich.set_selection(BlockSelection::caret(BlockPosition::new(leaf, len)), cx);
            }
            rich.paste(ClipboardItem::new_string("\n".to_owned()), true, cx);
            rich.reveal_caret(cx);
            rich.focus(window, cx);
        });
        cx.notify();
    }

    fn duplicate_block_at(
        &mut self,
        block_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = self.text.rich.clone() else {
            return;
        };
        let current = rich.read(cx).source();
        let Some(updated) = blocks::duplicate_block_markdown(&current, block_index) else {
            return;
        };
        let edited_full = if updated == self.text.rich_baseline {
            self.text.rich_original.clone()
        } else {
            document::edited(&self.text.rich_original, &updated)
        };
        if let Some(input) = &self.text.input {
            input.update(cx, |input, cx| input.set_value(edited_full, window, cx));
        }
        rich.update(cx, |rich, cx| {
            if rich.set_source(&updated, cx).is_ok() {
                let (list, _) = blocks::summarize_blocks(rich.model());
                if let Some(leaf) = list.get(block_index + 1).and_then(|b| b.first_leaf) {
                    let _ =
                        rich.set_selection(BlockSelection::caret(BlockPosition::new(leaf, 0)), cx);
                }
                rich.reveal_caret(cx);
                rich.focus(window, cx);
            }
        });
        cx.notify();
    }

    fn delete_block(
        &mut self,
        block: &blocks::BlockSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        rich.update(cx, |rich, cx| {
            let _ = rich.set_selection(
                BlockSelection::Blocks {
                    anchor: block.id,
                    head: block.id,
                },
                cx,
            );
            let _ = rich.run(EditorCommand::DeleteSelection, cx);
            rich.focus(window, cx);
        });
        cx.notify();
    }

    fn handle_editor_hotkey(
        &mut self,
        ks: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = hotkeys::editor_hotkey(ks) else {
            return false;
        };
        if matches!(action, hotkeys::DocHotkey::DuplicateBlock) {
            if let Some(rich) = &self.text.rich {
                let (_, active_idx) = blocks::summarize_blocks(rich.read(cx).model());
                if let Some(idx) = active_idx {
                    self.duplicate_block_at(idx, window, cx);
                    return true;
                }
            }
            return false;
        }
        let Some(rich) = &self.text.rich else {
            return false;
        };
        rich.update(cx, |rich, cx| {
            let cmd = match action {
                hotkeys::DocHotkey::Editor(cmd) => cmd,
                hotkeys::DocHotkey::ToggleTaskCheck => {
                    let checked = rich.model().caret().and_then(|caret| {
                        let parent = rich.model().document().block(caret.block)?.parent()?;
                        match parent.kind() {
                            BlockKind::ListItem {
                                checked: Some(done),
                            } => Some(done),
                            _ => None,
                        }
                    });
                    match checked {
                        Some(done) => EditorCommand::SetTaskChecked(!done),
                        None => EditorCommand::ToggleTask,
                    }
                }
                hotkeys::DocHotkey::DuplicateBlock => unreachable!(),
            };
            let _ = rich.run(cmd, cx);
            rich.focus(window, cx);
        });
        cx.notify();
        true
    }

    fn sync_slash_state(&mut self, prefix: Option<&str>) {
        let current = prefix.map(str::to_owned);
        if self.text.slash_dismissed_prefix != current {
            self.text.slash_dismissed_prefix = None;
        }
        self.text.slash_selected = 0;
    }

    fn active_slash(&self, cx: &gpui::App) -> Option<(usize, Vec<&'static slash::SlashItem>)> {
        let rich = self.text.rich.as_ref()?;
        let prefix = rich.read(cx).caret_prefix()?;
        if self
            .text
            .slash_dismissed_prefix
            .as_deref()
            .is_some_and(|dismissed| dismissed == prefix)
        {
            return None;
        }
        let (suffix_len, query) = slash::slash_query(prefix)?;
        let items = slash::filter_commands(query);
        (!items.is_empty()).then_some((suffix_len, items))
    }

    fn apply_slash_command(
        &mut self,
        suffix_len: usize,
        item: &'static slash::SlashItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = &self.text.rich else {
            return;
        };
        let command = item.command();
        rich.update(cx, |rich, cx| {
            if let Ok(mut captured) = rich.capture_suffix(suffix_len) {
                let _ = rich.replace_captured(&mut captured, "", cx);
            }
            let _ = rich.run(command, cx);
            rich.focus(window, cx);
        });
        self.text.slash_selected = 0;
        self.text.slash_dismissed_prefix = None;
        cx.notify();
    }

    fn finish_link(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((selection, source)) = self.text.link_selection.take() else {
            return;
        };
        if let Some(rich) = &self.text.rich {
            let url = self
                .text
                .link_input
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            rich.update(cx, |rich, cx| {
                if rich.source() == source && rich.set_selection(selection, cx).is_ok() && apply {
                    rich.set_link(Some(&url), cx);
                }
                rich.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn load_text(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        if self.text.saving {
            return;
        }
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&id, &path).await },
            |this, result, cx| {
                let text = &mut this.text;
                match result {
                    Ok(content) => {
                        if content.file.modified_at.is_some()
                            && content.file.modified_at == text.modified_at
                        {
                            return;
                        }
                        if content.file.binary {
                            text.note = Some(
                                "This file is not text, so it opens in its own app.".to_owned(),
                            );
                            return;
                        }
                        text.note = content.file.truncated.then(|| {
                            "Only the start of this large file is shown. Saving is off.".to_owned()
                        });
                        if content.file.truncated {
                            text.preview = true;
                            text.source_mode = true;
                        }
                        if text.dirty(cx) {
                            text.stale = true;
                            return;
                        }
                        let body = content.file.content.unwrap_or_default();
                        text.modified_at = content.file.modified_at;
                        text.saved = Some(body.clone());
                        text.stale = false;
                        text.error = None;
                        if let Some(input) = text.input.clone() {
                            this.set_input_text(&input, body.clone(), cx);
                        }
                        if !content.file.truncated
                            && let Some(rich) = this.text.rich.clone()
                        {
                            this.set_rich_text(&rich, &body, cx);
                        }
                    }
                    Err(err) => text.error = Some(err.message),
                }
            },
        );
    }

    fn set_input_text(
        &mut self,
        input: &Entity<TextareaState>,
        body: String,
        cx: &mut Context<Self>,
    ) {
        let input = input.clone();
        let _ = self.window_handle.update(cx, |_, window, cx| {
            input.update(cx, |input, cx| input.set_value(body, window, cx));
        });
    }

    fn set_rich_text(
        &mut self,
        rich: &Entity<BlockEditorState>,
        body: &str,
        cx: &mut Context<Self>,
    ) {
        if self.path.to_ascii_lowercase().ends_with(".mdx") {
            self.text.source_mode = true;
            self.text.preview = true;
            self.text.rich_unavailable = true;
            self.text.format_note = Some(
                "Showing Notion reading view — MDX files use Markdown source to edit.".to_owned(),
            );
            return;
        }
        let (_, markdown) = document::parts(body);
        match rich.update(cx, |rich, cx| rich.set_source(markdown, cx)) {
            Err(err) => {
                self.text.source_mode = true;
                self.text.preview = true;
                self.text.rich_unavailable = true;
                self.text.error = Some(format!("Could not open formatted editor: {err}"));
            }
            Ok(()) => {
                let canonical = rich.read(cx).source();
                // Guard against source constructs the editor cannot round-trip.
                if !round_trip::preserves_document(markdown, &canonical) {
                    self.text.source_mode = true;
                    self.text.preview = true;
                    self.text.rich_unavailable = true;
                    self.text.format_note = Some("Showing Notion reading view — this Markdown uses syntax the block editor cannot preserve. Switch to Edit source to modify it.".to_owned());
                } else {
                    self.text.rich_original = body.to_owned();
                    self.text.rich_baseline = canonical;
                    self.text.rich_unavailable = false;
                    self.text.format_note = None;
                }
            }
        }
    }

    pub(super) fn save_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.text.input.clone() else {
            return;
        };
        if self.text.saving
            || !self.text.dirty(cx)
            || self
                .text
                .note
                .as_deref()
                .is_some_and(|n| n.contains("Saving is off"))
        {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let content = input.read(cx).value().to_string();
        let expected = self.text.modified_at.clone();
        let (id, path) = (self.space_id.clone(), self.path.clone());
        self.text.saving = true;
        let saved = content.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_write_file(&id, &path, content, expected).await },
            move |this, result, cx| {
                this.text.saving = false;
                match result {
                    Ok(answer) => {
                        let text = &mut this.text;
                        text.saved = Some(saved);
                        text.modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        text.stale = false;
                        text.error = None;
                        if this.close_after_save && !this.text.dirty(cx) {
                            this.close_confirmed = true;
                            let _ = this
                                .window_handle
                                .update(cx, |_, window, _| window.remove_window());
                        } else {
                            this.close_after_save = false;
                        }
                    }
                    Err(err) if err.status_code == Some(409) => {
                        this.close_after_save = false;
                        let text = &mut this.text;
                        text.stale = true;
                        text.error = Some(
                            "The file changed on disk. Copy your edits before reloading.".into(),
                        );
                    }
                    Err(err) => {
                        this.close_after_save = false;
                        this.text.error = Some(err.message);
                    }
                }
            },
        );
    }

    fn discard_text(&mut self, cx: &mut Context<Self>) {
        self.text.modified_at = None;
        self.text.saved = None;
        self.text.stale = false;
        self.text.error = None;
        if let Some(input) = self.text.input.clone() {
            self.set_input_text(&input, String::new(), cx);
        }
        self.load_text(cx);
    }

    pub(super) fn render_text(
        &mut self,
        rush: RushTheme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(input) = self.text.input.clone() else {
            return div().into_any_element();
        };
        let dirty = self.text.dirty(cx);
        let is_doc = self.kind == FileKind::Doc;
        let truncated = self
            .text
            .note
            .as_deref()
            .is_some_and(|note| note.contains("Saving is off"));
        let preview = is_doc && self.text.preview;
        let rich_mode = is_doc && !self.text.source_mode && !preview && !truncated;
        let loaded = self.text.saved.is_some();
        let status = if self.text.saving {
            "Saving…".to_owned()
        } else if dirty {
            "Edited · ⌘S to save".to_owned()
        } else if rich_mode && loaded {
            "Type / for commands".to_owned()
        } else {
            self.text
                .modified_at
                .as_deref()
                .map_or_else(String::new, |at| {
                    format!("Saved · {}", ago(at, chrono::Utc::now()))
                })
        };
        let raw_text = loaded.then(|| input.read(cx).value().to_string());
        let build_page_header = |raw_text: &Option<String>, cx: &mut Context<Self>| {
            raw_text.as_deref().and_then(|raw| {
                if !is_doc {
                    return None;
                }
                let meta = document::frontmatter_meta(raw);
                let (_, markdown) = document::parts(raw);
                let title = meta
                    .title
                    .filter(|_| !document::body_starts_with_h1(markdown));
                let entity = cx.entity().downgrade();
                notion::render_page_header(
                    title.as_deref(),
                    &meta.properties,
                    self.text.properties_collapsed,
                    Some("file-notion-props-toggle"),
                    Some(Box::new(move |_, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.text.properties_collapsed = !this.text.properties_collapsed;
                            cx.notify();
                        });
                    })),
                    rush,
                )
            })
        };
        v_flex()
            .relative()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .px_4()
                    .gap_2()
                    .items_center()
                    .when(
                        !is_doc || self.text.toolbar_open || self.text.source_mode,
                        |row| row.border_b_1().border_color(rush.hair),
                    )
                    .child(
                        div()
                            .flex_1()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(status),
                    )
                    .when(is_doc && loaded, |bar| {
                        let shortcuts_label = if cfg!(target_os = "macos") {
                            "Shortcuts · ⌘/"
                        } else {
                            "Shortcuts · Ctrl+/"
                        };
                        bar.child(
                            div()
                                .id("file-text-shortcuts")
                                .px_2()
                                .py(px(3.0))
                                .rounded(RADIUS_SM)
                                .cursor_pointer()
                                .when(self.text.shortcuts_open, |s| s.bg(rush.fill))
                                .hover(|s| s.bg(rush.fill))
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.text.shortcuts_open = !this.text.shortcuts_open;
                                    cx.notify();
                                }))
                                .child(shortcuts_label),
                        )
                    })
                    .map(|bar| {
                        #[cfg(target_os = "macos")]
                        let bar = bar.when(
                            loaded && self.text.note.is_none() && html::supports(&self.path),
                            |bar| {
                                bar.child(
                                    ghost_button("file-html-preview").label("Preview").on_click(
                                        cx.listener(|this, _, _, cx| this.preview_html(cx)),
                                    ),
                                )
                            },
                        );
                        bar
                    })
                    .when(rich_mode && loaded, |this| {
                        this.child(
                            ghost_button("file-text-toolbar")
                                .label(if self.text.toolbar_open {
                                    "Hide toolbar"
                                } else {
                                    "Format"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_format_toolbar(cx);
                                })),
                        )
                    })
                    .when(
                        is_doc && loaded && !truncated && !self.text.rich_unavailable,
                        |this| {
                            this.child(
                                ghost_button("file-text-mode")
                                    .label(if !self.text.source_mode {
                                        "Markdown source"
                                    } else {
                                        "Formatted"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_source_mode(cx);
                                    })),
                            )
                        },
                    )
                    .when(is_doc && loaded, |this| {
                        this.child(
                            ghost_button("file-text-preview")
                                .label(if self.text.rich_unavailable || truncated {
                                    if preview {
                                        if truncated {
                                            "View source"
                                        } else {
                                            "Edit source"
                                        }
                                    } else {
                                        "Reading view"
                                    }
                                } else if preview {
                                    "Edit"
                                } else {
                                    "Preview"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.text.link_selection = None;
                                    this.text.preview = !this.text.preview;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(self.text.stale, |this| {
                        this.child(
                            ghost_button("file-text-reload")
                                .label("Load the new version")
                                .on_click(cx.listener(|this, _, _, cx| this.discard_text(cx))),
                        )
                    })
                    .when(dirty, |this| {
                        this.child(ghost_button("file-text-save").label("Save").on_click(
                            cx.listener(|this, _, window, cx| this.save_text(window, cx)),
                        ))
                    }),
            )
            .when_some(self.text.note.clone(), |this, note| {
                this.child(
                    div()
                        .px_4()
                        .pt_2()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(note),
                )
            })
            .when_some(self.text.format_note.clone(), |this, note| {
                this.child(
                    div()
                        .px_4()
                        .pt_2()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(note),
                )
            })
            .when_some(self.text.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_4()
                        .pt_2()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child(error),
                )
            })
            .when(
                !loaded && self.text.note.is_none() && self.text.error.is_none(),
                |this| {
                    this.child(
                        div()
                            .px_4()
                            .py_4()
                            .text_color(rush.text_muted)
                            .child("Loading…"),
                    )
                },
            )
            .when(preview && loaded, |this| {
                let space_id = self.space_id.clone();
                let path = self.path.clone();
                let markdown = document::parts(raw_text.as_deref().unwrap_or_default())
                    .1
                    .to_owned();
                let page_header = build_page_header(&raw_text, cx);
                this.child(
                    div()
                        .id("file-preview-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .child(
                            v_flex()
                                .w_full()
                                .max_w(notion::NOTION_PAGE_MAX_WIDTH)
                                .mx_auto()
                                .px(px(40.0))
                                .pt(px(32.0))
                                .pb(px(96.0))
                                .children(page_header)
                                .child(notion::render_notion_markdown_body(
                                    "file-markdown",
                                    markdown,
                                    rush,
                                    move |href, _, cx| {
                                        if let Some(url) = document::link(&space_id, &path, href) {
                                            crate::views::links::open_message_link(&url, cx);
                                        }
                                    },
                                )),
                        ),
                )
            })
            .when(rich_mode && loaded, |this| {
                let Some(rich) = self.text.rich.clone() else {
                    return this;
                };
                let page_header = build_page_header(&raw_text, cx);
                rich.update(cx, |rich, cx| {
                    rich.set_editor_style(
                        BlockEditorStyle::default()
                            .with_foreground(rush.text)
                            .with_muted_foreground(rush.text_subtle)
                            .with_caret(rush.accent),
                        cx,
                    );
                });
                let slash = self.active_slash(cx);
                let slash_count = slash.as_ref().map_or(0, |(_, items)| items.len());
                let slash_selected = self.text.slash_selected.min(slash_count.saturating_sub(1));
                let slash_suffix_and_item = slash
                    .as_ref()
                    .and_then(|(len, items)| items.get(slash_selected).map(|item| (*len, *item)));
                let (block_list, active_idx) = blocks::summarize_blocks(rich.read(cx).model());
                let active_block = active_idx.and_then(|ix| block_list.get(ix).cloned());
                let block_count = block_list.len();
                this.child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .when_some(active_block.clone(), |col, active| {
                            let idx = active.index;
                            let can_up = idx > 0;
                            let can_down = idx + 1 < block_count;
                            let up_block = active.clone();
                            let down_block = active.clone();
                            let ins_block = active.clone();
                            let del_block = active.clone();
                            col.child(
                                h_flex()
                                    .h(px(34.0))
                                    .flex_shrink_0()
                                    .px_4()
                                    .gap_1p5()
                                    .items_center()
                                    .border_b_1()
                                    .border_color(rush.hair)
                                    .child(
                                        h_flex()
                                            .id("file-blocks-outline")
                                            .px_2()
                                            .py(px(3.0))
                                            .gap_1p5()
                                            .items_center()
                                            .rounded(RADIUS_SM)
                                            .cursor_pointer()
                                            .when(self.text.outline_open, |s| s.bg(rush.fill))
                                            .hover(|s| s.bg(rush.fill))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.text.outline_open = !this.text.outline_open;
                                                cx.notify();
                                            }))
                                            .child(
                                                Icon::new(KitIcon::ListFilter)
                                                    .size(ICON_SM)
                                                    .text_color(if self.text.outline_open {
                                                        rush.accent
                                                    } else {
                                                        rush.icon
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .type_size(TYPE_MICRO)
                                                    .text_color(rush.text_subtle)
                                                    .child(format!("Blocks ({block_count})")),
                                            ),
                                    )
                                    .child(div().w(px(1.0)).h(px(14.0)).bg(rush.hair))
                                    .child(
                                        h_flex()
                                            .id("active-block-turn-into")
                                            .px_2()
                                            .py(px(3.0))
                                            .gap_1p5()
                                            .items_center()
                                            .rounded(RADIUS_SM)
                                            .cursor_pointer()
                                            .when(self.text.turn_into_open, |s| s.bg(rush.fill))
                                            .hover(|s| s.bg(rush.fill))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.text.turn_into_open =
                                                    !this.text.turn_into_open;
                                                this.text.shortcuts_open = false;
                                                cx.notify();
                                            }))
                                            .child(
                                                Icon::new(active.icon)
                                                    .size(ICON_SM)
                                                    .text_color(rush.accent),
                                            )
                                            .child(
                                                div()
                                                    .type_size(TYPE_MICRO)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rush.text)
                                                    .child(active.label),
                                            )
                                            .child(
                                                Icon::new(KitIcon::ChevronDown)
                                                    .size(ICON_SM)
                                                    .text_color(rush.icon),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child(format!("{} / {}", idx + 1, block_count)),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        action_icon(
                                            "block-move-up",
                                            KitIcon::ArrowUp,
                                            "Move block up (⌃⇧↑)",
                                        )
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                if can_up {
                                                    this.move_block(&up_block, false, window, cx);
                                                }
                                            },
                                        )),
                                    )
                                    .child(
                                        action_icon(
                                            "block-move-down",
                                            KitIcon::ArrowDown,
                                            "Move block down (⌃⇧↓)",
                                        )
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                if can_down {
                                                    this.move_block(&down_block, true, window, cx);
                                                }
                                            },
                                        )),
                                    )
                                    .child(
                                        action_icon(
                                            "block-insert-below",
                                            KitIcon::Plus,
                                            "Insert block below",
                                        )
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                this.insert_block_below(&ins_block, window, cx);
                                            },
                                        )),
                                    )
                                    .child(
                                        action_icon(
                                            "block-duplicate",
                                            KitIcon::Copy,
                                            "Duplicate block (⌘D)",
                                        )
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                this.duplicate_block_at(idx, window, cx);
                                            },
                                        )),
                                    )
                                    .child(
                                        action_icon(
                                            "block-delete",
                                            KitIcon::Trash,
                                            "Delete block",
                                        )
                                        .on_click(cx.listener(
                                            move |this, _, window, cx| {
                                                this.delete_block(&del_block, window, cx);
                                            },
                                        )),
                                    ),
                            )
                        })
                        .when(self.text.toolbar_open, |col| {
                            col.child(
                                div()
                                    .px_4()
                                    .border_b_1()
                                    .border_color(rush.hair)
                                    .child(EditorToolbar::new(&rich)),
                            )
                        })
                        .when(self.text.link_selection.is_some(), |this| {
                            let Some(link_input) = self.text.link_input.clone() else {
                                return this;
                            };
                            this.child(
                                h_flex()
                                    .px_4()
                                    .py_2()
                                    .gap_2()
                                    .items_center()
                                    .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                                        this.finish_link(false, window, cx);
                                        cx.stop_propagation();
                                    }))
                                    .child(
                                        div().flex_1().child(
                                            field_control(Input::new(&link_input))
                                                .aria_label("Link URL"),
                                        ),
                                    )
                                    .child(ghost_button("link-apply").label("Apply").on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.finish_link(true, window, cx)
                                        }),
                                    ))
                                    .child(ghost_button("link-cancel").label("Cancel").on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.finish_link(false, window, cx)
                                        }),
                                    )),
                            )
                        })
                        .child(
                            h_flex()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .when(self.text.outline_open, |row| {
                                    row.child(
                                        v_flex()
                                            .w(px(236.0))
                                            .flex_shrink_0()
                                            .h_full()
                                            .border_r_1()
                                            .border_color(rush.hair)
                                            .child(
                                                h_flex()
                                                    .px_3()
                                                    .py_2()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .type_size(TYPE_MICRO)
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rush.text_subtle)
                                                            .child("Blocks"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .id("file-blocks-outline-list")
                                                    .flex_1()
                                                    .min_h_0()
                                                    .overflow_y_scroll()
                                                    .px_2()
                                                    .pb_4()
                                                    .child(v_flex().gap(px(2.0)).children(
                                                        block_list.into_iter().map(|block| {
                                                            let is_active =
                                                                active_idx == Some(block.index);
                                                            let can_up = block.index > 0;
                                                            let can_down =
                                                                block.index + 1 < block_count;
                                                            let click_block = block.clone();
                                                            let up_block = block.clone();
                                                            let down_block = block.clone();
                                                            let del_block = block.clone();
                                                            h_flex()
                                                                .id(SharedString::from(format!(
                                                                    "outline-block-{}",
                                                                    block.index
                                                                )))
                                                                .w_full()
                                                                .px_2()
                                                                .py_1p5()
                                                                .gap_1p5()
                                                                .items_center()
                                                                .rounded(RADIUS_SM)
                                                                .cursor_pointer()
                                                                .when(is_active, |r| {
                                                                    r.bg(rush.fill)
                                                                })
                                                                .hover(|r| r.bg(rush.fill))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.focus_block(
                                                                            &click_block,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    Icon::new(block.icon)
                                                                        .size(ICON_SM)
                                                                        .text_color(if is_active {
                                                                            rush.accent
                                                                        } else {
                                                                            rush.icon
                                                                        }),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .truncate()
                                                                        .type_size(TYPE_SECONDARY)
                                                                        .text_color(rush.text)
                                                                        .child(block.preview),
                                                                )
                                                                .when(is_active, |r| {
                                                                    r.when(can_up, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .id(SharedString::from(format!("outline-up-{}", block.index)))
                                                                                .p(px(2.0))
                                                                                .rounded(RADIUS_SM)
                                                                                .hover(|s| s.bg(rush.item))
                                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.move_block(&up_block, false, window, cx);
                                                                                }))
                                                                                .child(Icon::new(KitIcon::ArrowUp).size(ICON_SM).text_color(rush.icon)),
                                                                        )
                                                                    })
                                                                    .when(can_down, |r| {
                                                                        r.child(
                                                                            div()
                                                                                .id(SharedString::from(format!("outline-down-{}", block.index)))
                                                                                .p(px(2.0))
                                                                                .rounded(RADIUS_SM)
                                                                                .hover(|s| s.bg(rush.item))
                                                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                                                    cx.stop_propagation();
                                                                                    this.move_block(&down_block, true, window, cx);
                                                                                }))
                                                                                .child(Icon::new(KitIcon::ArrowDown).size(ICON_SM).text_color(rush.icon)),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .id(SharedString::from(format!("outline-del-{}", block.index)))
                                                                            .p(px(2.0))
                                                                            .rounded(RADIUS_SM)
                                                                            .hover(|s| s.bg(rush.item))
                                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                                cx.stop_propagation();
                                                                                this.delete_block(&del_block, window, cx);
                                                                            }))
                                                                            .child(Icon::new(KitIcon::Trash).size(ICON_SM).text_color(rush.icon)),
                                                                    )
                                                                })
                                                        }),
                                                    )),
                                            ),
                                    )
                                })
                                .child(
                                    div()
                                        .relative()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .capture_key_down(cx.listener(
                                            move |this, event: &gpui::KeyDownEvent, window, cx| {
                                                if this.text.turn_into_open
                                                    && event.keystroke.key.as_str() == "escape"
                                                {
                                                    this.text.turn_into_open = false;
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                    return;
                                                }
                                                if this.text.shortcuts_open
                                                    && event.keystroke.key.as_str() == "escape"
                                                {
                                                    this.text.shortcuts_open = false;
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                    return;
                                                }
                                        if slash_count > 0 {
                                            let key = event.keystroke.key.as_str();
                                            match key {
                                                "up" => {
                                                    this.text.slash_selected =
                                                        if slash_selected == 0 {
                                                            slash_count - 1
                                                        } else {
                                                            slash_selected - 1
                                                        };
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                    return;
                                                }
                                                "down" => {
                                                    this.text.slash_selected =
                                                        (slash_selected + 1) % slash_count;
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                    return;
                                                }
                                                "enter" | "tab" => {
                                                    if let Some((len, item)) = slash_suffix_and_item
                                                    {
                                                        this.apply_slash_command(
                                                            len, item, window, cx,
                                                        );
                                                        cx.stop_propagation();
                                                    }
                                                    return;
                                                }
                                                "escape" => {
                                                    this.text.slash_dismissed_prefix =
                                                        this.text.rich.as_ref().and_then(|r| {
                                                            r.read(cx)
                                                                .caret_prefix()
                                                                .map(str::to_owned)
                                                        });
                                                    cx.notify();
                                                    cx.stop_propagation();
                                                    return;
                                                }
                                                _ => {}
                                            }
                                        }
                                        if this.handle_editor_hotkey(&event.keystroke, window, cx) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(
                                    div()
                                        .id("file-markdown-scroll")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.text.rich_scroll)
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .max_w(notion::NOTION_PAGE_MAX_WIDTH)
                                                .min_h_full()
                                                .mx_auto()
                                                .px(px(40.0))
                                                .pt(px(32.0))
                                                .pb(px(96.0))
                                                .children(page_header)
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex_1()
                                                        .prose_size(TYPE_BODY)
                                                        .text_color(rush.text)
                                                        .child(
                                                            BlockEditor::new(&rich).min_h_full(),
                                                        ),
                                                ),
                                        ),
                                )
                                .when_some(slash, |wrap, (suffix_len, items)| {
                                    wrap.child(
                                        v_flex()
                                            .id("slash-command-menu")
                                            .absolute()
                                            .top(px(12.0))
                                            .left(px(40.0))
                                            .w(px(280.0))
                                            .max_h(px(300.0))
                                            .overflow_y_scroll()
                                            .bg(rush.surface)
                                            .border_1()
                                            .border_color(rush.hair)
                                            .rounded(crate::theme::RADIUS_LG)
                                            .shadow(rush.shadow_float())
                                            .p_1p5()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .type_size(TYPE_MICRO)
                                                    .text_color(rush.text_subtle)
                                                    .child("Insert block"),
                                            )
                                            .children(items.into_iter().enumerate().map(
                                                |(ix, item)| {
                                                    let active = ix == slash_selected;
                                                    h_flex()
                                                        .id(gpui::SharedString::from(format!(
                                                            "slash-item-{}",
                                                            item.id
                                                        )))
                                                        .w_full()
                                                        .px_2()
                                                        .py_1p5()
                                                        .gap_2p5()
                                                        .items_center()
                                                        .rounded(RADIUS_SM)
                                                        .cursor_pointer()
                                                        .when(active, |row| row.bg(rush.fill))
                                                        .hover(|row| row.bg(rush.fill))
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.apply_slash_command(
                                                                    suffix_len, item, window, cx,
                                                                );
                                                            },
                                                        ))
                                                        .child(
                                                            Icon::new(item.icon)
                                                                .size(ICON_MD)
                                                                .text_color(if active {
                                                                    rush.accent
                                                                } else {
                                                                    rush.icon
                                                                }),
                                                        )
                                                        .child(
                                                            v_flex()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .type_size(TYPE_SECONDARY)
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(rush.text)
                                                                        .child(item.title),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .type_size(TYPE_MICRO)
                                                                        .text_color(
                                                                            rush.text_subtle,
                                                                        )
                                                                        .child(item.hint),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .type_size(TYPE_MICRO)
                                                                .text_color(rush.text_subtle)
                                                                .child(item.shortcut_label()),
                                                        )
                                                },
                                            )),
                                    )
                                }),
                        ),
                )
                .when_some(
                    active_block.filter(|_| self.text.turn_into_open),
                    |wrap, active| {
                        wrap.child(
                            v_flex()
                                .id("active-block-turn-into-menu")
                                .absolute()
                                .top(px(38.0))
                                .left(px(108.0))
                                .w(px(210.0))
                                .occlude()
                                .bg(rush.surface)
                                .border_1()
                                .border_color(rush.hair)
                                .rounded(RADIUS_LG)
                                .shadow(rush.shadow_float())
                                .p_1p5()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_subtle)
                                        .child("Turn into"),
                                )
                                .children(blocks::turn_into_options().iter().map(|opt| {
                                    let target = active.clone();
                                    let cmd = opt.command();
                                    h_flex()
                                        .id(SharedString::from(format!("turn-into-{}", opt.id)))
                                        .w_full()
                                        .px_2()
                                        .py_1p5()
                                        .gap_2()
                                        .items_center()
                                        .rounded(RADIUS_SM)
                                        .cursor_pointer()
                                        .hover(|r| r.bg(rush.fill))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.turn_block_into(&target, cmd.clone(), window, cx);
                                        }))
                                        .child(
                                            Icon::new(opt.icon)
                                                .size(ICON_MD)
                                                .text_color(rush.icon),
                                        )
                                        .child(
                                            div()
                                                .type_size(TYPE_SECONDARY)
                                                .text_color(rush.text)
                                                .child(opt.label),
                                        )
                                })),
                        )
                    },
                ),
                )
            })
            .when(!rich_mode && !preview && loaded, |this| {
                this.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .max_w(notion::NOTION_PAGE_MAX_WIDTH)
                        .mx_auto()
                        .px(px(40.0))
                        .py_6()
                        .type_size(TYPE_BODY)
                        .when(!is_doc, |this| {
                            this.font_family(crate::fonts::MONO_FONT_FAMILY)
                        })
                        .child(EmbeddedField::new(
                            Textarea::new(&input)
                                .readonly(truncated)
                                .appearance(false)
                                .bordered(false)
                                .h(relative(1.0))
                                .rounded(RADIUS_MD),
                            input,
                        )),
                )
            })
            .when(is_doc && loaded && self.text.shortcuts_open, |root| {
                root.child(
                    v_flex()
                        .id("doc-shortcuts-popover")
                        .absolute()
                        .top(px(44.0))
                        .right(px(16.0))
                        .w(px(340.0))
                        .max_h(px(440.0))
                        .overflow_y_scroll()
                        .occlude()
                        .bg(rush.surface)
                        .border_1()
                        .border_color(rush.hair)
                        .rounded(RADIUS_LG)
                        .shadow(rush.shadow_float())
                        .p_4()
                        .gap_3()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rush.text)
                                        .child("Keyboard shortcuts"),
                                )
                                .child(
                                    div()
                                        .id("doc-shortcuts-close")
                                        .p_1()
                                        .rounded(RADIUS_SM)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rush.fill))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.text.shortcuts_open = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(KitIcon::X)
                                                .size(ICON_SM)
                                                .text_color(rush.icon),
                                        ),
                                ),
                        )
                        .children(hotkeys::shortcut_groups().into_iter().map(|group| {
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rush.text_subtle)
                                        .child(group.title),
                                )
                                .children(group.items.iter().map(|(label, keys)| {
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .py(px(2.0))
                                        .child(
                                            div()
                                                .type_size(TYPE_SECONDARY)
                                                .text_color(rush.text)
                                                .child(*label),
                                        )
                                        .child(tag(*keys, TagTone::Neutral, &rush))
                                }))
                        })),
                )
            })
            .into_any_element()
    }
}

/// Preserve the source file's line-ending convention across formatted edits.
fn adapt_line_endings(source: &str, original: &str) -> String {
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
