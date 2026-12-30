//! Docs and plain text: Notion-style per-block editing in an editor the user and bots share.
//! Edits save with ⌘S or Save; a change on disk shows when the user has none open.

mod blocks;
mod changes;
mod export;
mod hotkeys;
mod notion;
mod outline;
mod page;
mod reading;
pub mod readonly;
mod round_trip;
#[cfg(target_os = "macos")]
mod running;
mod selection_bar;
mod slash;

pub(super) use page::{history_menu, version_label};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Icon, h_flex,
    input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use markdown_editor::{
    BlockEditor, BlockEditorEvent, BlockEditorState, BlockEditorStyle, BlockKind, BlockSelection,
    EditorCommand, ImagePolicy, MarkKind, MarkState,
};

use super::buffer::FileBuffer;
use super::header::{KindActions, notice_line};
use super::table::{Held, TableState};
use super::{FilePage, spawn_api};
use crate::models::markdown;
use crate::models::spaces::FileKind;
use crate::theme::TypeScale as _;
use crate::theme::{
    EmbeddedField, ICON_MD, ICON_SM, RADIUS_MD, RADIUS_PILL, RushTheme, SmoothHoverExt as _,
    TYPE_BODY, TYPE_HEADING, TYPE_MICRO, TYPE_SECONDARY, TagTone, field_control, floating_surface,
    floating_toolbar, ghost_button, hover_scope, skeleton_text, tag, toolbar_button,
};

pub(super) struct DocumentState {
    pub input: Option<Entity<TextareaState>>,
    /// The cells of a table. They are the text of the file, unless its source is on screen.
    pub(super) table: Option<TableState>,
    rich: Option<Entity<BlockEditorState>>,
    rich_scroll: ScrollHandle,
    places: outline::Places,
    rich_original: String,
    rich_baseline: String,
    page_blocks: Vec<blocks::PageBlock>,
    next_block_id: u64,
    active_block_id: Option<u64>,
    block_menu_id: Option<u64>,
    syncing_rich: bool,
    /// The text as last read or saved, to tell the user's edits from it.
    saved: Option<String>,
    draft: Option<std::sync::Arc<()>>,
    pub(super) buffer: FileBuffer,
    note: Option<String>,
    source_mode: bool,
    reading: reading::Reading,
    preview: bool,
    rich_unavailable: bool,
    shortcuts_open: bool,
    properties_collapsed: bool,
    slash_selected: usize,
    slash_dismissed_prefix: Option<String>,
    selection_toolbar_pos: Option<Point<Pixels>>,
    last_mouse_up: Option<Point<Pixels>>,
    /// What a page keeps beside its text.
    page: page::PageState,
    format_note: Option<String>,
    link_input: Option<Entity<InputState>>,
    link_selection: Option<(BlockSelection, String)>,
}

impl DocumentState {
    pub fn new(kind: FileKind, window: &mut Window, cx: &mut Context<FilePage>) -> Self {
        let input = matches!(kind, FileKind::Doc | FileKind::Text | FileKind::Table)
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
            table: (kind == FileKind::Table).then(|| TableState::new(window, cx)),
            rich,
            rich_scroll,
            places: Default::default(),
            rich_original: String::new(),
            rich_baseline: String::new(),
            page_blocks: Vec::new(),
            next_block_id: 1,
            active_block_id: None,
            block_menu_id: None,
            syncing_rich: false,
            saved: None,
            draft: None,
            buffer: FileBuffer::default(),
            note: None,
            source_mode: false,
            reading: Default::default(),
            preview: false,
            rich_unavailable: false,
            shortcuts_open: false,
            properties_collapsed: false,
            slash_selected: 0,
            slash_dismissed_prefix: None,
            selection_toolbar_pos: None,
            last_mouse_up: None,
            page: page::PageState::default(),
            format_note: None,
            link_input,
            link_selection: None,
        }
    }

    fn alloc_block_id(&mut self) -> u64 {
        let id = self.next_block_id;
        self.next_block_id += 1;
        id
    }

    pub fn subscribe(&self, window: &mut Window, cx: &mut Context<FilePage>) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        if let Some(table) = &self.table {
            subscriptions.push(table.subscribe(cx));
        }
        if let Some(input) = &self.input {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this, _, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.track_markdown_draft(cx);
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
                        if this.document.syncing_rich {
                            return;
                        }
                        let (source, block_count, composing) = {
                            let ed = editor.read(cx);
                            (
                                ed.source(),
                                ed.model().document().root().children().count(),
                                ed.is_composing(),
                            )
                        };
                        if let Some(active_id) = this.document.active_block_id
                            && let Some(active_idx) = this
                                .document
                                .page_blocks
                                .iter()
                                .position(|b| b.id == active_id)
                        {
                            if block_count > 1 && !composing {
                                let parts =
                                    blocks::split_editor_blocks(editor.read(cx).model(), &source);
                                if parts.len() > 1 {
                                    let mut replacement = Vec::with_capacity(parts.len());
                                    for (ix, md) in parts.into_iter().enumerate() {
                                        let id = if ix == 0 {
                                            active_id
                                        } else {
                                            this.document.alloc_block_id()
                                        };
                                        replacement.push(blocks::PageBlock { id, markdown: md });
                                    }
                                    let next_active = replacement.last().map(|b| b.id);
                                    this.document
                                        .page_blocks
                                        .splice(active_idx..=active_idx, replacement);
                                    this.document.active_block_id = next_active;
                                    this.load_active_block_into_rich(false, Some(window), cx);
                                } else {
                                    this.document.page_blocks[active_idx].markdown = source;
                                }
                            } else {
                                this.document.page_blocks[active_idx].markdown = source;
                            }
                        }
                        this.sync_input_from_blocks(window, cx);
                        this.sync_slash_state(editor.read(cx).caret_prefix());
                        cx.notify();
                    }
                    BlockEditorEvent::SelectionChanged => {
                        this.sync_slash_state(editor.read(cx).caret_prefix());
                        let has_selection = matches!(
                            editor.read(cx).selection(),
                            BlockSelection::Text { anchor, head } if anchor != head
                        );
                        if !has_selection {
                            this.document.selection_toolbar_pos = None;
                        } else if this.document.selection_toolbar_pos.is_none()
                            && let Some(mouse) = this.document.last_mouse_up
                        {
                            let bounds = this.document.rich_scroll.bounds();
                            if bounds.size.width > px(0.0) {
                                this.document.selection_toolbar_pos =
                                    Some(selection_bar::place_selection_toolbar(mouse, bounds));
                            }
                        }
                        cx.notify();
                    }
                    BlockEditorEvent::EditLinkRequested { url } => {
                        this.document.selection_toolbar_pos = None;
                        if let Some(input) = &this.document.link_input {
                            this.document.link_selection = Some((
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
                        if let Some(href) = markdown::link(&this.space_id, &this.path, url) {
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
                        && this.document.link_selection.is_some()
                    {
                        this.finish_link(true, window, cx);
                    }
                },
            ));
        }
        subscriptions
    }

    /// When the text on screen was last saved, once it is read.
    pub fn saved_at(&self) -> Option<&str> {
        self.buffer.modified_at.as_deref()
    }

    /// The file left the screen.
    pub(super) fn hidden(&self) {
        self.page.hidden();
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn fill_versions(
        &mut self,
        versions: Vec<crate::models::spaces::PageVersion>,
        earlier: Option<String>,
    ) {
        self.page.fill(versions, earlier);
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn running_page(&self) -> Result<(Option<String>, Vec<String>), String> {
        self.page.snapshot()
    }

    pub fn is_saving(&self) -> bool {
        self.buffer.saving
    }

    pub fn is_loaded(&self) -> bool {
        self.saved.is_some()
    }

    /// The text as it is now, with every edit.
    pub(super) fn text(&self, cx: &gpui::App) -> Option<SharedString> {
        match self.cells() {
            Some(table) => Some(table.text()),
            None => Some(self.input.as_ref()?.read(cx).value()),
        }
    }

    /// The table, while its cells are on screen.
    fn cells(&self) -> Option<&TableState> {
        self.table.as_ref().filter(|table| !table.source)
    }

    /// The text of the earlier version on screen.
    pub(super) fn earlier_text(&self) -> Option<&str> {
        self.page
            .earlier
            .as_ref()
            .map(|earlier| earlier.text.as_str())
    }

    /// Only the start of the file is shown, so saving would cut the rest off.
    pub(super) fn is_partial(&self) -> bool {
        self.note
            .as_deref()
            .is_some_and(|note| note.contains("Saving is off"))
    }

    pub fn dirty(&self, cx: &gpui::App) -> bool {
        match (self.text(cx), &self.saved) {
            // Nothing can be written in it, and the table leaves out its torn last row.
            _ if self.is_partial() => false,
            (Some(text), Some(saved)) => {
                text.as_ref() != saved.as_str()
                    || self.cells().is_some_and(|table| table.is_typing(cx))
            }
            _ => false,
        }
    }

    pub(super) fn has_conflict(&self) -> bool {
        self.buffer.has_conflict()
    }

    pub(super) fn reset_for_retarget(
        &mut self,
        clear_revision: bool,
        clear_saved: bool,
        reset_mdx_mode: bool,
    ) {
        self.draft = None;
        self.buffer.reset_for_retarget(clear_revision);
        self.page = page::PageState::default();
        if clear_saved {
            self.saved = None;
        }
        if reset_mdx_mode {
            self.source_mode = false;
            self.preview = false;
            self.rich_unavailable = false;
            self.format_note = None;
        }
    }
}

impl FilePage {
    pub(super) fn track_markdown_draft(&mut self, cx: &gpui::App) {
        if self.kind != FileKind::Doc || !self.document.dirty(cx) {
            self.document.draft = None;
        } else if self.document.draft.is_none()
            && let Some(api) = self.api(cx)
        {
            self.document.draft = Some(api.mark_markdown_draft(&self.space_id, &self.path));
        }
    }

    pub(super) fn close_doc_overlays(&mut self, cx: &mut Context<Self>) -> bool {
        if self.document.shortcuts_open
            || self.document.block_menu_id.is_some()
            || self.document.selection_toolbar_pos.is_some()
        {
            self.document.shortcuts_open = false;
            self.document.block_menu_id = None;
            self.document.selection_toolbar_pos = None;
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn handle_doc_window_hotkey(
        &mut self,
        ks: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(hotkeys::DocWindowHotkey::Shortcuts) = hotkeys::window_hotkey(ks) else {
            return false;
        };
        self.toggle_shortcuts(cx);
        true
    }

    /// The list of the editor's shortcuts, over the page.
    pub(super) fn toggle_shortcuts(&mut self, cx: &mut Context<Self>) {
        if self.document.is_loaded() {
            self.document.shortcuts_open = !self.document.shortcuts_open;
            self.document.block_menu_id = None;
            cx.notify();
        }
    }

    fn sync_input_from_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let joined = blocks::join_markdown_blocks(&self.document.page_blocks);
        let full = if joined == self.document.rich_baseline {
            self.document.rich_original.clone()
        } else {
            markdown::edited(&self.document.rich_original, &joined)
        };
        if let Some(input) = &self.document.input {
            input.update(cx, |input, cx| input.set_value(full, window, cx));
            self.track_markdown_draft(cx);
        }
    }

    fn commit_active_block(&mut self, cx: &gpui::App) {
        let Some(active_id) = self.document.active_block_id else {
            return;
        };
        let Some(rich) = &self.document.rich else {
            return;
        };
        if let Some(block) = self
            .document
            .page_blocks
            .iter_mut()
            .find(|b| b.id == active_id)
        {
            block.markdown = rich.read(cx).source();
        }
    }

    fn load_active_block_into_rich(
        &mut self,
        at_end: bool,
        focus_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(rich) = self.document.rich.clone() else {
            return;
        };
        let Some(active_id) = self.document.active_block_id else {
            return;
        };
        let md = self
            .document
            .page_blocks
            .iter()
            .find(|b| b.id == active_id)
            .map(|b| b.markdown.clone())
            .unwrap_or_default();
        self.document.syncing_rich = true;
        rich.update(cx, |rich, cx| {
            let _ = rich.set_source(&md, cx);
            let pos = if at_end {
                rich.model().document().last_caret()
            } else {
                rich.model().document().first_caret()
            };
            let _ = rich.set_selection(BlockSelection::caret(pos), cx);
            if let Some(window) = focus_window {
                rich.focus(window, cx);
            }
        });
        self.document.syncing_rich = false;
    }

    fn activate_block(
        &mut self,
        block_id: u64,
        at_end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.document.block_menu_id = None;
        self.document.selection_toolbar_pos = None;
        if self.document.active_block_id == Some(block_id) {
            if let Some(rich) = &self.document.rich {
                rich.update(cx, |rich, cx| rich.focus(window, cx));
            }
            cx.notify();
            return;
        }
        self.commit_active_block(cx);
        self.document.active_block_id = Some(block_id);
        self.load_active_block_into_rich(at_end, Some(window), cx);
        cx.notify();
    }

    fn insert_empty_block_after(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_active_block(cx);
        let id = self.document.alloc_block_id();
        let insert_at = (index + 1).min(self.document.page_blocks.len());
        self.document.page_blocks.insert(
            insert_at,
            blocks::PageBlock {
                id,
                markdown: String::new(),
            },
        );
        self.document.active_block_id = Some(id);
        self.document.block_menu_id = None;
        self.load_active_block_into_rich(false, Some(window), cx);
        self.sync_input_from_blocks(window, cx);
        cx.notify();
    }

    fn duplicate_page_block(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_active_block(cx);
        let Some(source_md) = self
            .document
            .page_blocks
            .get(index)
            .map(|b| b.markdown.clone())
        else {
            return;
        };
        let id = self.document.alloc_block_id();
        self.document.page_blocks.insert(
            index + 1,
            blocks::PageBlock {
                id,
                markdown: source_md,
            },
        );
        self.document.active_block_id = Some(id);
        self.document.block_menu_id = None;
        self.load_active_block_into_rich(false, Some(window), cx);
        self.sync_input_from_blocks(window, cx);
        cx.notify();
    }

    fn delete_page_block(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.document.page_blocks.len() {
            return;
        }
        self.document.page_blocks.remove(index);
        if self.document.page_blocks.is_empty() {
            let id = self.document.alloc_block_id();
            self.document.page_blocks.push(blocks::PageBlock {
                id,
                markdown: String::new(),
            });
        }
        let next_idx = index
            .saturating_sub(1)
            .min(self.document.page_blocks.len() - 1);
        self.document.active_block_id = Some(self.document.page_blocks[next_idx].id);
        self.document.block_menu_id = None;
        self.document.selection_toolbar_pos = None;
        self.load_active_block_into_rich(true, Some(window), cx);
        self.sync_input_from_blocks(window, cx);
        cx.notify();
    }

    fn reorder_page_block(
        &mut self,
        from: usize,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_active_block(cx);
        if !blocks::reorder_blocks(&mut self.document.page_blocks, from, to) {
            return;
        }
        let moved_id = self.document.page_blocks[to].id;
        self.document.active_block_id = Some(moved_id);
        self.document.block_menu_id = None;
        self.load_active_block_into_rich(false, Some(window), cx);
        self.sync_input_from_blocks(window, cx);
        cx.notify();
    }

    fn turn_page_block_into(
        &mut self,
        index: usize,
        cmd: EditorCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(block_id) = self.document.page_blocks.get(index).map(|b| b.id) else {
            return;
        };
        if self.document.active_block_id != Some(block_id) {
            self.commit_active_block(cx);
            self.document.active_block_id = Some(block_id);
            self.load_active_block_into_rich(false, Some(window), cx);
        }
        self.document.block_menu_id = None;
        if let Some(rich) = &self.document.rich {
            rich.update(cx, |rich, cx| {
                let _ = rich.run(cmd, cx);
                rich.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn active_block_index(&self) -> Option<usize> {
        let id = self.document.active_block_id?;
        self.document.page_blocks.iter().position(|b| b.id == id)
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
        match action {
            hotkeys::DocHotkey::DuplicateBlock => {
                if let Some(idx) = self.active_block_index() {
                    self.duplicate_page_block(idx, window, cx);
                    return true;
                }
                false
            }
            hotkeys::DocHotkey::Editor(EditorCommand::MoveBlocks { down }) => {
                if let Some(idx) = self.active_block_index() {
                    let target = if down {
                        (idx + 1).min(self.document.page_blocks.len().saturating_sub(1))
                    } else {
                        idx.saturating_sub(1)
                    };
                    if target != idx {
                        self.reorder_page_block(idx, target, window, cx);
                    }
                    return true;
                }
                false
            }
            hotkeys::DocHotkey::Editor(cmd) => {
                let Some(rich) = &self.document.rich else {
                    return false;
                };
                rich.update(cx, |rich, cx| {
                    let _ = rich.run(cmd, cx);
                    rich.focus(window, cx);
                });
                cx.notify();
                true
            }
            hotkeys::DocHotkey::ToggleTaskCheck => {
                let Some(rich) = &self.document.rich else {
                    return false;
                };
                rich.update(cx, |rich, cx| {
                    let checked = rich.model().caret().and_then(|caret| {
                        let parent = rich.model().document().block(caret.block)?.parent()?;
                        match parent.kind() {
                            BlockKind::ListItem {
                                checked: Some(done),
                            } => Some(done),
                            _ => None,
                        }
                    });
                    let cmd = match checked {
                        Some(done) => EditorCommand::SetTaskChecked(!done),
                        None => EditorCommand::ToggleTask,
                    };
                    let _ = rich.run(cmd, cx);
                    rich.focus(window, cx);
                });
                cx.notify();
                true
            }
        }
    }

    fn try_cross_block_key(
        &mut self,
        key: &str,
        modifiers: gpui::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if modifiers.platform || modifiers.alt || modifiers.control || modifiers.shift {
            return false;
        }
        let Some(active_idx) = self.active_block_index() else {
            return false;
        };
        let Some(rich) = &self.document.rich else {
            return false;
        };
        let ed = rich.read(cx);
        if ed.is_composing() {
            return false;
        }
        match key {
            "up" if active_idx > 0 => {
                let first = ed.model().document().first_caret();
                let at_start = matches!(
                    ed.selection(),
                    BlockSelection::Text { anchor, head }
                        if anchor == head && head.block == first.block && head.offset == 0
                );
                if at_start {
                    let prev_id = self.document.page_blocks[active_idx - 1].id;
                    self.activate_block(prev_id, true, window, cx);
                    return true;
                }
            }
            "down" if active_idx + 1 < self.document.page_blocks.len() => {
                let last = ed.model().document().last_caret();
                let at_end = matches!(
                    ed.selection(),
                    BlockSelection::Text { anchor, head }
                        if anchor == head && head.block == last.block && head.offset == last.offset
                );
                if at_end {
                    let next_id = self.document.page_blocks[active_idx + 1].id;
                    self.activate_block(next_id, false, window, cx);
                    return true;
                }
            }
            "backspace" if self.document.page_blocks.len() > 1 && ed.source().trim().is_empty() => {
                self.delete_page_block(active_idx, window, cx);
                return true;
            }
            _ => {}
        }
        false
    }

    fn sync_slash_state(&mut self, prefix: Option<&str>) {
        let current = prefix.map(str::to_owned);
        if self.document.slash_dismissed_prefix != current {
            self.document.slash_dismissed_prefix = None;
        }
        self.document.slash_selected = 0;
    }

    fn active_slash(&self, cx: &gpui::App) -> Option<(usize, Vec<&'static slash::SlashItem>)> {
        let rich = self.document.rich.as_ref()?;
        let prefix = rich.read(cx).caret_prefix()?;
        if self
            .document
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
        let Some(rich) = &self.document.rich else {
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
        self.document.slash_selected = 0;
        self.document.slash_dismissed_prefix = None;
        cx.notify();
    }

    fn finish_link(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((selection, source)) = self.document.link_selection.take() else {
            return;
        };
        if let Some(rich) = &self.document.rich {
            let url = self
                .document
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

    pub(super) fn load_document(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        if self.document.buffer.saving || self.document.buffer.reading {
            return;
        }
        self.document.buffer.reading = true;
        let seq = self.document.buffer.next_read_seq();
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        let is_table = self.document.table.is_some();
        let known = self.document.buffer.modified_at.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                let result = api.space_read_file(&id, &path).await;
                // A large table takes a while to read, which the page should not wait for.
                let table = match &result {
                    Ok(content)
                        if is_table && (known.is_none() || content.file.modified_at != known) =>
                    {
                        let text = content.file.content.as_deref().unwrap_or_default();
                        Some(Held::open(text, content.file.truncated))
                    }
                    _ => None,
                };
                (result, table)
            },
            move |this, (result, table), cx| {
                if this.path_epoch != path_epoch || !this.document.buffer.is_current_read(seq) {
                    return;
                }
                this.document.buffer.reading = false;
                if this.detached_reason.is_some() || this.document.buffer.saving {
                    return;
                }
                let text = &mut this.document;
                let discarding = text.buffer.reload_pending;
                match result {
                    Ok(content) => {
                        if !discarding
                            && content.file.modified_at.is_some()
                            && content.file.modified_at == text.buffer.modified_at
                        {
                            return;
                        }
                        if !discarding
                            && content.file.modified_at.is_none()
                            && text.buffer.modified_at.is_none()
                            && content.file.content.as_deref() == text.saved.as_deref()
                        {
                            return;
                        }
                        if content.file.binary {
                            text.buffer.take_pending_reload();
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
                        if !discarding && text.dirty(cx) {
                            text.buffer.conflict = true;
                            return;
                        }
                        let body = content.file.content.unwrap_or_default();
                        let changed = text.saved.as_deref().and_then(|old| match this.kind {
                            FileKind::Table => text.table.as_ref()?.change(old, table.as_ref()?),
                            kind => changes::change(old, &body, kind == FileKind::Doc),
                        });
                        this.cursors.note_changes(
                            &this.path,
                            changed.into_iter().collect(),
                            std::time::Instant::now(),
                        );
                        text.buffer.take_pending_reload();
                        text.buffer.modified_at = content.file.modified_at;
                        text.saved = Some(body.clone());
                        text.draft = None;
                        text.buffer.conflict = false;
                        text.buffer.error = None;
                        if this.document.cells().is_some() {
                            let table =
                                table.unwrap_or_else(|| Held::open(&body, content.file.truncated));
                            this.load_table(table, cx);
                        } else if let Some(input) = this.document.input.clone() {
                            this.set_input_text(&input, body.clone(), cx);
                        }
                        this.load_versions(cx);
                        if !content.file.truncated
                            && let Some(rich) = this.document.rich.clone()
                        {
                            this.set_rich_text(&rich, &body, cx);
                        }
                    }
                    Err(err) => {
                        text.buffer.finish_read_err(err.message, false);
                    }
                }
            },
        );
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn preview_document(
        &mut self,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.document.saved = Some(body.into());
        self.load_table(Held::open(body, false), cx);
        if let Some(input) = &self.document.input {
            input.update(cx, |input, cx| input.set_value(body.to_owned(), window, cx));
        }
        if let Some(rich) = self.document.rich.clone() {
            self.set_rich_text(&rich, body, cx);
        }
    }

    /// Marks the lines the bots changed, for their cursors. Laid out after the text it reads.
    fn line_marks(&self, input: Entity<TextareaState>) -> Option<AnyElement> {
        let lines: Vec<(String, usize)> = self
            .cursors
            .cursors
            .iter()
            .filter_map(|cursor| self.cursors.last_change(cursor))
            .flat_map(|change| &change.spots)
            .filter_map(|key| Some((key.clone(), changes::line_of(key)?)))
            .collect();
        if lines.is_empty() {
            return None;
        }
        let marks = self.marks.clone();
        Some(
            gpui::canvas(
                move |area, window, cx| {
                    let input = input.read(cx);
                    let text = input.value();
                    for (key, line) in lines {
                        let start: usize =
                            text.split_inclusive('\n').take(line).map(str::len).sum();
                        let words = text[start..].lines().next().unwrap_or_default();
                        let Some(row) = input.range_to_bounds(&(start..start + words.len())) else {
                            continue;
                        };
                        // A wrapped line ends further left than it starts.
                        let width = if row.size.width > px(0.0) {
                            row.size.width
                        } else {
                            area.right() - row.left()
                        };
                        let row = gpui::Bounds::new(row.origin, gpui::size(width, row.size.height));
                        marks.add(
                            key,
                            String::new(),
                            row,
                            area.intersect(&window.content_mask().bounds),
                        );
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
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
            self.document.source_mode = true;
            self.document.preview = true;
            self.document.rich_unavailable = true;
            self.document.format_note =
                Some("MDX opens for reading. Edit its source to change it.".to_owned());
            return;
        }
        let (_, markdown) = markdown::parts(body);
        self.document.syncing_rich = true;
        let res = rich.update(cx, |rich, cx| rich.set_source(markdown, cx));
        self.document.syncing_rich = false;
        match res {
            Err(err) => {
                self.document.source_mode = true;
                self.document.preview = true;
                self.document.rich_unavailable = true;
                self.document.buffer.error =
                    Some(format!("Could not open formatted editor: {err}"));
            }
            Ok(()) => {
                let canonical = rich.read(cx).source();
                if !round_trip::preserves_document(markdown, &canonical) {
                    self.document.source_mode = true;
                    self.document.preview = true;
                    self.document.rich_unavailable = true;
                    self.document.format_note = Some("This file opens for reading, because the editor can't keep all of its Markdown as it is. Edit its source to change it.".to_owned());
                } else {
                    let parts = blocks::split_markdown_blocks(markdown);
                    self.document.page_blocks = parts
                        .into_iter()
                        .map(|md| {
                            let id = self.document.alloc_block_id();
                            blocks::PageBlock { id, markdown: md }
                        })
                        .collect();
                    self.document.rich_original = body.to_owned();
                    self.document.rich_baseline =
                        blocks::join_markdown_blocks(&self.document.page_blocks);
                    self.document.active_block_id = self.document.page_blocks.first().map(|b| b.id);
                    self.document.block_menu_id = None;
                    self.document.source_mode = false;
                    self.document.preview = false;
                    self.document.rich_unavailable = false;
                    self.document.format_note = None;
                    self.load_active_block_into_rich(false, None, cx);
                }
            }
        }
    }

    pub(super) fn save_document(&mut self, cx: &mut Context<Self>) {
        self.write_document(false, cx);
    }

    fn write_document(&mut self, force: bool, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        self.close_cell(cx);
        let Some(content) = self.document.text(cx).map(|text| text.to_string()) else {
            return;
        };
        if self.document.buffer.saving
            || (!force && !self.document.dirty(cx))
            || (!force && self.document.has_conflict())
            || self.document.is_partial()
        {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let Some((save_gen, expected)) = self.document.buffer.begin_save(true) else {
            return;
        };
        let (id, path) = (self.space_id.clone(), self.path.clone());
        let path_epoch = self.path_epoch;
        let saved = content.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                if force {
                    api.space_write_file_force(&id, &path, content).await
                } else {
                    api.space_write_file(&id, &path, content, expected).await
                }
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                if this.detached_reason.is_some() {
                    this.document.buffer.saving = false;
                    this.stay();
                    return;
                }
                match result {
                    Ok(answer) => {
                        let next_modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        if this.document.buffer.reload_pending {
                            this.document.buffer.saving = false;
                            this.stay();
                            if let Some(rev) = next_modified_at {
                                this.document.buffer.modified_at = Some(rev);
                            }
                            this.load_document(cx);
                            return;
                        }
                        this.document.saved = Some(saved);
                        this.track_markdown_draft(cx);
                        this.load_versions(cx);
                        match this
                            .document
                            .buffer
                            .finish_save_ok(save_gen, next_modified_at, true)
                        {
                            super::buffer::SaveOutcome::Clean => {
                                this.leave_if_saved(cx);
                            }
                            super::buffer::SaveOutcome::RetrySave => {
                                // Typed on while it was saving: the page stays with those edits.
                                this.stay();
                            }
                            super::buffer::SaveOutcome::MissingRevision => {
                                this.document.buffer.error = Some(
                                    "Could not confirm the saved revision. Load the new version before saving again."
                                        .to_owned(),
                                );
                                this.stay();
                            }
                            super::buffer::SaveOutcome::ReloadPending => {
                                this.stay();
                                this.load_document(cx);
                            }
                        }
                    }
                    Err(err) if !force && err.status_code == Some(409) => {
                        this.stay();
                        if this.document.buffer.reload_pending {
                            this.document.buffer.saving = false;
                            this.load_document(cx);
                            return;
                        }
                        let message =
                            "Someone changed this file since you opened it. Keep your version or load the new one."
                                .to_owned();
                        this.document.buffer.finish_save_conflict(message.clone());
                        this.document.buffer.error = Some(message);
                    }
                    Err(err) => {
                        this.stay();
                        if this.document.buffer.reload_pending {
                            this.document.buffer.saving = false;
                            this.load_document(cx);
                            return;
                        }
                        let message = err.message;
                        this.document.buffer.finish_save_err(message.clone());
                        this.document.buffer.error = Some(message);
                    }
                }
            },
        );
    }

    fn discard_document(&mut self, cx: &mut Context<Self>) {
        self.document.buffer.invalidate_reads();
        self.document.buffer.conflict = false;
        self.document.buffer.error = None;
        self.document.buffer.save_error = None;
        if self.document.buffer.request_reload() {
            self.load_document(cx);
        }
    }

    pub(super) fn export_document_copy(&mut self, cx: &mut Context<Self>) {
        self.close_cell(cx);
        let Some(content) = self.document.text(cx) else {
            return;
        };
        let dir = dirs::document_dir().unwrap_or_else(std::env::temp_dir);
        let original = crate::models::spaces::file_name(&self.path);
        let name = match original.rsplit_once('.') {
            Some((stem, ext)) => format!("{stem} (copy).{ext}"),
            None => format!("{original} (copy)"),
        };
        let path_epoch = self.path_epoch;
        let choice = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = choice.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    use std::io::Write as _;
                    std::fs::File::create_new(path)?.write_all(content.as_bytes())
                })
                .await;
            if let Err(err) = result {
                let _ = this.update(cx, |view, cx| {
                    if view.path_epoch != path_epoch {
                        return;
                    }
                    view.document.buffer.error = Some(format!("Could not save copy: {err}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// What the text can be shown as, besides the editor, and Save for what was typed.
    pub(super) fn document_actions(&self, rush: RushTheme, cx: &mut Context<Self>) -> KindActions {
        let tools = self.page_actions(cx);
        let mut named = Vec::new();
        let partial = self.document.is_partial();
        if self.kind == FileKind::Doc
            && self.artifact.is_some()
            && self.document.is_loaded()
            && self.document.earlier_text().is_none()
            && !self.document.rich_unavailable
            && !partial
        {
            let reading = self.artifact.as_ref().is_some_and(|a| a.reading);
            named.push(
                toolbar_button("artifact-edit", &rush)
                    .label(if reading { "Edit" } else { "Reading View" })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(panel) = &mut this.artifact {
                            panel.reading = !panel.reading;
                        }
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if self.kind == FileKind::Doc
            && self.document.is_loaded()
            && (self.document.rich_unavailable || partial)
        {
            let label = match (self.document.preview, partial) {
                (true, true) => "View Source",
                (true, false) => "Edit Source",
                (false, _) => "Reading View",
            };
            named.push(
                toolbar_button("file-text-preview", &rush)
                    .label(label)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.document.link_selection = None;
                        this.document.preview = !this.document.preview;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if self.document.dirty(cx) {
            named.push(
                toolbar_button("file-text-save", &rush)
                    .label("Save")
                    .tooltip("Save  ⌘S")
                    .loading(self.document.is_saving())
                    .on_click(cx.listener(|this, _, _, cx| this.save_document(cx)))
                    .into_any_element(),
            );
        }
        KindActions { tools, named }
    }

    pub(super) fn document_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let text = &self.document;
        let mut actions = Vec::new();
        if text.has_conflict() {
            actions.push(
                ghost_button("file-text-reload")
                    .label("Load the New Version")
                    .on_click(cx.listener(|this, _, _, cx| this.discard_document(cx)))
                    .into_any_element(),
            );
        }
        if let Some(error) = &text.buffer.error {
            return Some(notice_line(error.clone(), true, actions, &rush));
        }
        if text.has_conflict() {
            let changed = "This file changed while you were editing it.";
            return Some(notice_line(changed, false, actions, &rush));
        }
        if let Some(notice) = self.page_notice(&rush, cx) {
            return Some(notice);
        }
        if let Some(notice) = self.table_notice(&rush, cx) {
            return Some(notice);
        }
        let said = text.note.as_ref().or(text.format_note.as_ref())?;
        Some(notice_line(said.clone(), false, actions, &rush))
    }

    pub(super) fn render_document(
        &mut self,
        rush: RushTheme,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(page) = self.render_page(window, cx) {
            return page;
        }
        if self.document.is_loaded() && self.document.cells().is_some() {
            return self.render_table(rush, window, cx);
        }
        let Some(mut input) = self.document.input.clone() else {
            return div().into_any_element();
        };
        let is_doc = self.kind == FileKind::Doc;
        let mut truncated = self.document.is_partial();
        if let Some(earlier) = self.earlier_source(window, cx) {
            (input, truncated) = (earlier, true);
        }
        let preview = is_doc && self.document.preview;
        if is_doc
            && self.document.is_loaded()
            && self.artifact.as_ref().is_some_and(|panel| {
                if self.document.earlier_text().is_some() {
                    true
                } else if self.document.rich_unavailable || truncated {
                    preview
                } else {
                    panel.reading
                }
            })
        {
            return self.read_artifact(input.read(cx).value(), width, rush, cx);
        }
        let rich_mode = is_doc && !self.document.source_mode && !preview && !truncated;
        let loaded = self.document.saved.is_some();
        let raw_text = loaded.then(|| input.read(cx).value().to_string());
        let build_page_header = |raw_text: &Option<String>, cx: &mut Context<Self>| {
            raw_text.as_deref().and_then(|raw| {
                if !is_doc {
                    return None;
                }
                let meta = markdown::frontmatter_meta(raw);
                let (_, markdown) = markdown::parts(raw);
                let title = meta
                    .title
                    .filter(|_| !markdown::body_starts_with_h1(markdown));
                let entity = cx.entity().downgrade();
                notion::render_page_header(
                    title.as_deref(),
                    &meta.properties,
                    self.document.properties_collapsed,
                    Some("file-notion-props-toggle"),
                    Some(Box::new(move |_, cx| {
                        let _ = entity.update(cx, |this, cx| {
                            this.document.properties_collapsed =
                                !this.document.properties_collapsed;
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
            .when(
                !loaded && self.document.note.is_none() && self.document.buffer.error.is_none(),
                |this| this.child(document_skeleton(rush, cx)),
            )
            .when(preview && loaded, |this| {
                let space_id = self.space_id.clone();
                let path = self.path.clone();
                let markdown = markdown::parts(raw_text.as_deref().unwrap_or_default())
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
                                        if let Some(url) = markdown::link(&space_id, &path, href) {
                                            crate::views::links::open_message_link(&url, cx);
                                        }
                                    },
                                )),
                        ),
                )
            })
            .when(rich_mode && loaded, |this| {
                let Some(rich) = self.document.rich.clone() else {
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
                let slash_selected = self.document.slash_selected.min(slash_count.saturating_sub(1));
                let slash_suffix_and_item = slash
                    .as_ref()
                    .and_then(|(len, items)| items.get(slash_selected).map(|item| (*len, *item)));
                let has_text_selection = matches!(
                    rich.read(cx).selection(),
                    BlockSelection::Text { anchor, head } if anchor != head
                );
                let selection_bar_pos = (has_text_selection
                    && self.document.link_selection.is_none()
                    && slash.is_none())
                .then_some(self.document.selection_toolbar_pos)
                .flatten();
                let active_id = self.document.active_block_id;
                let menu_id = self.document.block_menu_id;
                let total_blocks = self.document.page_blocks.len();
                let blocks_snapshot = self.document.page_blocks.clone();
                let space_id = self.space_id.clone();
                let path = self.path.clone();
                let outline = if self.artifact.is_some() {None} else {self.render_outline(rush, width, cx)};
                // Under the block being written, where the reader already looks.
                let mut slash_menu = slash.map(|(suffix_len, items)| {
                                        floating_surface(v_flex(), &rush)
                                            .id("slash-command-menu")
                                            .occlude()
                                            .w(px(280.0))
                                            .max_h(px(300.0))
                                            .overflow_y_scroll()
                                            .p_1p5()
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
                                                    h_flex().rounded(crate::theme::RADIUS_SM)
                                                        .id(SharedString::from(format!(
                                                            "slash-item-{}",
                                                            item.id
                                                        )))
                                                        .w_full()
                                                        .px_2()
                                                        .py_1p5()
                                                        .gap_2p5()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(if active {
                                                            rush.fill
                                                        } else {
                                                            gpui::transparent_black()
                                                        })
                                                        .smooth()
                                                        .transition_bg()
                                                        .hover_bg(rush.fill)
                                                        .active_bg(rush.selection)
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
                                            ))
                        .into_any_element()
                });
                let places = self.document.places.clone();
                let scroll = self.document.rich_scroll.clone();

                this.child(
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .items_stretch()
                        .children(outline)
                        .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .when(self.document.link_selection.is_some(), |this| {
                            let Some(link_input) = self.document.link_input.clone() else {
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
                                            field_control(Input::new(&link_input), &rush)
                                                .aria_label("Link URL"),
                                        ),
                                    )
                                    .child(ghost_button("link-apply").label("Apply").on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.finish_link(true, window, cx)
                                        }),
                                    ))
                                    .child(crate::theme::cancel_button("link-cancel").on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.finish_link(false, window, cx)
                                        }),
                                    )),
                            )
                        })
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.document.selection_toolbar_pos = None;
                                        this.document.block_menu_id = None;
                                        cx.notify();
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, event: &gpui::MouseUpEvent, _, cx| {
                                        this.document.last_mouse_up = Some(event.position);
                                        let has_selection =
                                            this.document.rich.as_ref().is_some_and(|r| {
                                                matches!(
                                                    r.read(cx).selection(),
                                                    BlockSelection::Text { anchor, head }
                                                        if anchor != head
                                                )
                                            });
                                        if has_selection && this.document.link_selection.is_none() {
                                            let bounds = this.document.rich_scroll.bounds();
                                            if bounds.size.width > px(0.0) {
                                                this.document.selection_toolbar_pos = Some(
                                                    selection_bar::place_selection_toolbar(
                                                        event.position,
                                                        bounds,
                                                    ),
                                                );
                                            }
                                        } else {
                                            this.document.selection_toolbar_pos = None;
                                        }
                                        cx.notify();
                                    }),
                                )
                                .capture_key_down(cx.listener(
                                    move |this, event: &gpui::KeyDownEvent, window, cx| {
                                        if this.document.selection_toolbar_pos.is_some()
                                            && event.keystroke.key.as_str() == "escape"
                                        {
                                            this.document.selection_toolbar_pos = None;
                                            cx.notify();
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if this.document.block_menu_id.is_some()
                                            && event.keystroke.key.as_str() == "escape"
                                        {
                                            this.document.block_menu_id = None;
                                            cx.notify();
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if this.document.shortcuts_open
                                            && event.keystroke.key.as_str() == "escape"
                                        {
                                            this.document.shortcuts_open = false;
                                            cx.notify();
                                            cx.stop_propagation();
                                            return;
                                        }
                                        if slash_count > 0 {
                                            let key = event.keystroke.key.as_str();
                                            match key {
                                                "up" => {
                                                    this.document.slash_selected =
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
                                                    this.document.slash_selected =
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
                                                    this.document.slash_dismissed_prefix =
                                                        this.document.rich.as_ref().and_then(|r| {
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
                                            return;
                                        }
                                        if this.try_cross_block_key(
                                            event.keystroke.key.as_str(),
                                            event.keystroke.modifiers,
                                            window,
                                            cx,
                                        ) {
                                            cx.stop_propagation();
                                        }
                                    },
                                ))
                                .child(
                                    div()
                                        .id("file-markdown-scroll")
                                        .size_full()
                                        .overflow_y_scroll()
                                        .track_scroll(&self.document.rich_scroll)
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .max_w(px(768.0))
                                                .min_h_full()
                                                .mx_auto()
                                                .px_6()
                                                .pt_8()
                                                .pb(px(96.0))
                                                .when_some(page_header, |col, hdr| {
                                                    col.child(div().pl(px(48.0)).child(hdr))
                                                })
                                                .children(blocks_snapshot.into_iter().enumerate().map(
                                                    |(ix, block)| {
                                                        let id = block.id;
                                                        let is_active = active_id == Some(id);
                                                        let menu_open = menu_id == Some(id);
                                                        let preview =
                                                            blocks::block_preview(&block.markdown);
                                                        let drag_payload = blocks::DraggedBlock {
                                                            index: ix,
                                                            preview,
                                                        };
                                                        let doc_space = space_id.clone();
                                                        let doc_path = path.clone();

                                                        let add_btn = div()
                                                            .id(SharedString::from(format!(
                                                                "block-add-{id}"
                                                            )))
                                                            .p(px(3.0))
                                                            .rounded(RADIUS_PILL)
                                                            .cursor_pointer()
                                                            .smooth()
                                                            .hover_bg(rush.fill)
                                                            .active_bg(rush.selection)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.insert_empty_block_after(
                                                                        ix, window, cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(
                                                                Icon::new(KitIcon::Plus)
                                                                    .size(ICON_SM)
                                                                    .text_color(rush.icon),
                                                            );
                                                        let handle_btn = div()
                                                            .id(SharedString::from(format!(
                                                                "block-handle-{id}"
                                                            )))
                                                            .px(px(3.0))
                                                            .py(px(1.0))
                                                            .rounded(RADIUS_PILL)
                                                            .cursor_grab()
                                                            .bg(if menu_open {
                                                                rush.fill
                                                            } else {
                                                                gpui::transparent_black()
                                                            })
                                                            .smooth()
                                                            .transition_bg()
                                                            .hover_bg(rush.fill)
                                                            .active_bg(rush.selection)
                                                            .type_size(TYPE_MICRO)
                                                            .text_color(rush.text_subtle)
                                                            .on_drag(
                                                                drag_payload,
                                                                |drag, _, _, cx| {
                                                                    cx.new(|_| {
                                                                        blocks::DraggedBlockGhost(
                                                                            drag.clone(),
                                                                        )
                                                                    })
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    cx.stop_propagation();
                                                                    this.document.block_menu_id =
                                                                        if menu_open {
                                                                            None
                                                                        } else {
                                                                            Some(id)
                                                                        };
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("⋮⋮");

                                                        let slash_el = slash_menu
                                                            .take_if(|_| is_active)
                                                            .map(|menu| {
                                                                div()
                                                                    .absolute()
                                                                    .left(px(48.0))
                                                                    .bottom_0()
                                                                    .child(gpui::deferred(
                                                                        gpui::anchored()
                                                                            .snap_to_window_with_margin(px(8.0))
                                                                            .child(menu),
                                                                    ))
                                                            });
                                                        let above = if ix == 0 {
                                                            px(2.0)
                                                        } else {
                                                            outline::space_above(&block.markdown)
                                                        };
                                                        let probe = outline::heading_level(&block.markdown)
                                                            .map(|_| outline::heading_probe(id, places.clone(), scroll.clone()));
                                                        let body_el = div()
                                                            .relative()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .children(probe)
                                                            .children(self.mark(
                                                                changes::block(ix),
                                                                outline::heading(&block.markdown)
                                                                    .unwrap_or_default(),
                                                            ))
                                                            .when(is_active, |col| {
                                                                col.prose_size(TYPE_BODY)
                                                                    .text_color(rush.text)
                                                                    .child(BlockEditor::new(&rich))
                                                            })
                                                            .when(!is_active, |col| {
                                                                let empty = block
                                                                    .markdown
                                                                    .trim()
                                                                    .is_empty();
                                                                col.child(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!("block-view-{id}"),
                                                                        ))
                                                                        .w_full()
                                                                        .min_h(px(24.0))
                                                                        .cursor_text()
                                                                        .capture_any_mouse_down(
                                                                            cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                                                                if event.button == MouseButton::Left {
                                                                                    this.activate_block(id, false, window, cx);
                                                                                }
                                                                            }),
                                                                        )
                                                                        .when(empty, |d| {
                                                                            d.prose_size(TYPE_BODY)
                                                                                .text_color(
                                                                                    rush.text_subtle,
                                                                                )
                                                                                .child("Type '/' for commands…")
                                                                        })
                                                                        .when(!empty, |d| {
                                                                            d.child(
                                                                                notion::render_notion_markdown_body(
                                                                                    "block-md",
                                                                                    block.markdown,
                                                                                    rush,
                                                                                    move |href, _, cx| {
                                                                                        if let Some(url) = markdown::link(&doc_space, &doc_path, href) {
                                                                                            crate::views::links::open_message_link(&url, cx);
                                                                                        }
                                                                                    },
                                                                                ),
                                                                            )
                                                                        }),
                                                                )
                                                            });

                                                        let drop_handler = cx.listener(
                                                            move |this,
                                                                  dragged: &blocks::DraggedBlock,
                                                                  window,
                                                                  cx| {
                                                                this.reorder_page_block(
                                                                    dragged.index,
                                                                    ix,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        );

                                                        let menu_el = menu_open.then(|| {
                                                            let can_up = ix > 0;
                                                            let can_down = ix + 1 < total_blocks;
                                                            floating_surface(v_flex(), &rush)
                                                                .id(SharedString::from(format!(
                                                                    "block-menu-{id}"
                                                                )))
                                                                .absolute()
                                                                .top(px(26.0))
                                                                .left(px(0.0))
                                                                .w(px(210.0))
                                                                .max_h(px(340.0))
                                                                .overflow_y_scroll()
                                                                .occlude()
                                                                .p_1p5()
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| {
                                                                        cx.stop_propagation();
                                                                    },
                                                                )
                                                                .when(can_up, |m| {
                                                                    m.child(
                                                                        h_flex()
                                                                            .rounded(
                                                                                crate::theme::RADIUS_SM,
                                                                            )
                                                                            .id("block-menu-up")
                                                                            .w_full()
                                                                            .px_2()
                                                                            .py_1p5()
                                                                            .gap_2()
                                                                            .items_center()
                                                                            .cursor_pointer()
                                                                            .smooth()
                                                                            .hover_bg(rush.fill)
                                                                            .active_bg(rush.selection)
                                                                            .on_click(cx.listener(
                                                                                move |this, _, window, cx| {
                                                                                    this.reorder_page_block(ix, ix - 1, window, cx);
                                                                                },
                                                                            ))
                                                                            .child(Icon::new(KitIcon::ArrowUp).size(ICON_MD).text_color(rush.icon))
                                                                            .child(div().type_size(TYPE_SECONDARY).text_color(rush.text).child("Move up")),
                                                                    )
                                                                })
                                                                .when(can_down, |m| {
                                                                    m.child(
                                                                        h_flex()
                                                                            .rounded(
                                                                                crate::theme::RADIUS_SM,
                                                                            )
                                                                            .id("block-menu-down")
                                                                            .w_full()
                                                                            .px_2()
                                                                            .py_1p5()
                                                                            .gap_2()
                                                                            .items_center()
                                                                            .cursor_pointer()
                                                                            .smooth()
                                                                            .hover_bg(rush.fill)
                                                                            .active_bg(rush.selection)
                                                                            .on_click(cx.listener(
                                                                                move |this, _, window, cx| {
                                                                                    this.reorder_page_block(ix, ix + 1, window, cx);
                                                                                },
                                                                            ))
                                                                            .child(Icon::new(KitIcon::ArrowDown).size(ICON_MD).text_color(rush.icon))
                                                                            .child(div().type_size(TYPE_SECONDARY).text_color(rush.text).child("Move down")),
                                                                    )
                                                                })
                                                                .child(
                                                                    h_flex()
                                                                        .rounded(
                                                                            crate::theme::RADIUS_SM,
                                                                        )
                                                                        .id("block-menu-dup")
                                                                        .w_full()
                                                                        .px_2()
                                                                        .py_1p5()
                                                                        .gap_2()
                                                                        .items_center()
                                                                        .cursor_pointer()
                                                                        .smooth()
                                                                        .hover_bg(rush.fill)
                                                                        .active_bg(rush.selection)
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                this.duplicate_page_block(ix, window, cx);
                                                                            },
                                                                        ))
                                                                        .child(Icon::new(KitIcon::Copy).size(ICON_MD).text_color(rush.icon))
                                                                        .child(div().type_size(TYPE_SECONDARY).text_color(rush.text).child("Duplicate")),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .rounded(
                                                                            crate::theme::RADIUS_SM,
                                                                        )
                                                                        .id("block-menu-del")
                                                                        .w_full()
                                                                        .px_2()
                                                                        .py_1p5()
                                                                        .gap_2()
                                                                        .items_center()
                                                                        .cursor_pointer()
                                                                        .smooth()
                                                                        .hover_bg(rush.fill)
                                                                        .active_bg(rush.selection)
                                                                        .on_click(cx.listener(
                                                                            move |this, _, window, cx| {
                                                                                this.delete_page_block(ix, window, cx);
                                                                            },
                                                                        ))
                                                                        .child(Icon::new(KitIcon::Trash).size(ICON_MD).text_color(rush.icon))
                                                                        .child(div().type_size(TYPE_SECONDARY).text_color(rush.text).child("Delete")),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .px_2()
                                                                        .py(px(2.0))
                                                                        .type_size(TYPE_MICRO)
                                                                        .text_color(rush.text_subtle)
                                                                        .child("Turn into"),
                                                                )
                                                                .children(
                                                                    blocks::turn_into_options().iter().map(|opt| {
                                                                        let cmd = opt.command();
                                                                        h_flex()
                                                                            .rounded(crate::theme::RADIUS_SM)
                                                                            .id(SharedString::from(format!("turn-into-{}", opt.id)))
                                                                            .w_full()
                                                                            .px_2()
                                                                            .py_1p5()
                                                                            .gap_2()
                                                                            .items_center()
                                                                            .cursor_pointer()
                                                                            .smooth()
                                                                            .hover_bg(rush.fill)
                                                                            .active_bg(rush.selection)
                                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                                this.turn_page_block_into(ix, cmd.clone(), window, cx);
                                                                            }))
                                                                            .child(Icon::new(opt.icon).size(ICON_MD).text_color(rush.icon))
                                                                            .child(div().type_size(TYPE_SECONDARY).text_color(rush.text).child(opt.label))
                                                                    }),
                                                                )
                                                        });

                                                        let block_id = SharedString::from(format!(
                                                            "page-block-{id}"
                                                        ));
                                                        hover_scope(block_id.clone(), move |progress, _, _| {
                                                            let shown = if is_active || menu_open {
                                                                1.0
                                                            } else {
                                                                progress
                                                            };
                                                            h_flex()
                                                                .id(block_id)
                                                                .relative()
                                                                .w_full()
                                                                .items_start()
                                                                .gap_1p5()
                                                                .pt(above)
                                                                .pb(px(2.0))
                                                                .drag_over::<blocks::DraggedBlock>(
                                                                    move |s, _, _, _| {
                                                                        s.border_t_2().border_color(
                                                                            rush.accent,
                                                                        )
                                                                    },
                                                                )
                                                                .on_drop(drop_handler)
                                                                .child(
                                                                    h_flex()
                                                                        .w(px(42.0))
                                                                        .flex_shrink_0()
                                                                        .pt(px(3.0))
                                                                        .items_center()
                                                                        .justify_end()
                                                                        .gap(px(2.0))
                                                                        .opacity(shown)
                                                                        .when(shown <= 0.01, |g| {
                                                                            g.invisible()
                                                                        })
                                                                        .child(add_btn)
                                                                        .child(handle_btn),
                                                                )
                                                                .child(body_el)
                                                                .children(slash_el)
                                                                .children(menu_el)
                                                        })
                                                    },
                                                )),
                                        ),
                                )
                                .when_some(selection_bar_pos, |wrap, pos| {
                                    let rich_bar = rich.clone();
                                    let model = rich.read(cx).model();
                                    let bold_on = model.mark_state(MarkKind::Bold) == MarkState::On;
                                    let italic_on =
                                        model.mark_state(MarkKind::Italic) == MarkState::On;
                                    let underline_on =
                                        model.mark_state(MarkKind::Underline) == MarkState::On;
                                    let strike_on =
                                        model.mark_state(MarkKind::Strikethrough) == MarkState::On;
                                    let code_on = model.mark_state(MarkKind::Code) == MarkState::On;
                                    let highlight_on =
                                        model.mark_state(MarkKind::Highlight) == MarkState::On;
                                    let link_on = model.mark_state(MarkKind::Link) == MarkState::On;
                                    let mark_btn =
                                        |id: &'static str,
                                         active: bool,
                                         kind: MarkKind,
                                         label: AnyElement| {
                                            let r = rich_bar.clone();
                                            div()
                                                .id(id)
                                                .h(px(26.0))
                                                .min_w(px(26.0))
                                                .px_1p5()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(RADIUS_PILL)
                                                .cursor_pointer()
                                                .bg(if active {
                                                    rush.fill
                                                } else {
                                                    gpui::transparent_black()
                                                })
                                                .text_color(if active {
                                                    rush.accent
                                                } else {
                                                    rush.text
                                                })
                                                .smooth()
                                                .transition_bg()
                                                .transition_text()
                                                .hover_bg(rush.fill)
                                                .active_bg(rush.selection)
                                                .on_click(move |_, window, cx| {
                                                    r.update(cx, |editor, cx| {
                                                        let _ = editor.run(
                                                            EditorCommand::ToggleMark(kind),
                                                            cx,
                                                        );
                                                        editor.focus(window, cx);
                                                    });
                                                })
                                                .child(label)
                                        };
                                    let link_rich = rich.clone();
                                    wrap.child(
                                        floating_toolbar(h_flex()
                                            .id("doc-selection-toolbar")
                                            .h(px(selection_bar::TOOLBAR_HEIGHT))
                                            .px_1p5()
                                            .gap_0p5()
                                            .items_center()
                                            .occlude()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_mouse_up(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .child(mark_btn(
                                                "sel-bold",
                                                bold_on,
                                                MarkKind::Bold,
                                                div()
                                                    .type_size(TYPE_SECONDARY)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("B")
                                                    .into_any_element(),
                                            ))
                                            .child(mark_btn(
                                                "sel-italic",
                                                italic_on,
                                                MarkKind::Italic,
                                                div()
                                                    .type_size(TYPE_SECONDARY)
                                                    .italic()
                                                    .child("I")
                                                    .into_any_element(),
                                            ))
                                            .child(mark_btn(
                                                "sel-underline",
                                                underline_on,
                                                MarkKind::Underline,
                                                div()
                                                    .type_size(TYPE_SECONDARY)
                                                    .underline()
                                                    .child("U")
                                                    .into_any_element(),
                                            ))
                                            .child(mark_btn(
                                                "sel-strike",
                                                strike_on,
                                                MarkKind::Strikethrough,
                                                div()
                                                    .type_size(TYPE_SECONDARY)
                                                    .line_through()
                                                    .child("S")
                                                    .into_any_element(),
                                            ))
                                            .child(mark_btn(
                                                "sel-code",
                                                code_on,
                                                MarkKind::Code,
                                                div()
                                                    .type_size(TYPE_MICRO)
                                                    .font_family(crate::fonts::MONO_FONT_FAMILY)
                                                    .child("<>")
                                                    .into_any_element(),
                                            ))
                                            .child(mark_btn(
                                                "sel-highlight",
                                                highlight_on,
                                                MarkKind::Highlight,
                                                div()
                                                    .type_size(TYPE_SECONDARY)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child("H")
                                                    .into_any_element(),
                                            ))
                                            .child(div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(rush.hair))
                                            .child(
                                                div()
                                                    .id("sel-link")
                                                    .h(px(26.0))
                                                    .min_w(px(26.0))
                                                    .px_1p5()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .rounded(RADIUS_PILL)
                                                    .cursor_pointer()
                                                    .bg(if link_on {
                                                        rush.fill
                                                    } else {
                                                        gpui::transparent_black()
                                                    })
                                                    .smooth()
                                                    .transition_bg()
                                                    .hover_bg(rush.fill)
                                                    .active_bg(rush.selection)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.document.selection_toolbar_pos = None;
                                                        link_rich.update(cx, |editor, cx| {
                                                            editor.request_link_edit(cx);
                                                        });
                                                    }))
                                                    .child(
                                                        Icon::new(KitIcon::Link)
                                                            .size(ICON_SM)
                                                            .text_color(if link_on {
                                                                rush.accent
                                                            } else {
                                                                rush.icon
                                                            }),
                                                    ),
                                            ), &rush, 1.).absolute().left(pos.x).top(pos.y),
                                    )
                                }),
                        ),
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
                        .relative()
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
                            input.clone(),
                        ))
                        .children(self.line_marks(input)),
                )
            })
            .when(is_doc && loaded && self.document.shortcuts_open, |root| {
                root.child(
                    floating_surface(v_flex(), &rush)
                        .id("doc-shortcuts-popover")
                        .absolute()
                        .top(px(44.0))
                        .right(px(16.0))
                        .w(px(340.0))
                        .max_h(px(440.0))
                        .overflow_y_scroll()
                        .occlude()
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
                                        .rounded(RADIUS_PILL)
                                        .cursor_pointer()
                                        .smooth()
                                        .hover_bg(rush.fill)
                                        .active_bg(rush.selection)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.document.shortcuts_open = false;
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

/// A document on its way: a heading and the first lines of a page.
fn document_skeleton(rush: RushTheme, cx: &gpui::App) -> AnyElement {
    let line = |ix: usize, width: f32| {
        skeleton_text(("document-line", ix), relative(width), TYPE_BODY, &rush, cx)
    };
    v_flex()
        .w_full()
        .max_w(notion::NOTION_PAGE_MAX_WIDTH)
        .mx_auto()
        .px(px(40.0))
        .pt(px(40.0))
        .gap_3()
        .child(skeleton_text(
            "document-title",
            relative(0.45),
            TYPE_HEADING,
            &rush,
            cx,
        ))
        .child(div().h(px(8.0)))
        .children([0.96, 0.9, 0.98, 0.62].map({
            let mut ix = 0;
            move |width| {
                ix += 1;
                line(ix, width)
            }
        }))
        .into_any_element()
}
