//! Docs, code and plain text: the file's text in an editor the user and the bots share. The
//! user's edits save with ⌘S or Save; a change on disk shows when the user has none open.

mod document;
#[cfg(target_os = "macos")]
mod html;
pub(crate) use document::{link as markdown_link, parts as markdown_body};
mod round_trip;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    h_flex,
    highlighter::HighlightTheme,
    input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
    text::{TextView, TextViewStyle},
    v_flex,
};

use markdown_editor::{
    BlockEditor, BlockEditorEvent, BlockEditorState, BlockSelection, EditorToolbar, ImagePolicy,
};

use super::{FileWindow, spawn_api};
use crate::models::spaces::{FileKind, ago};
use crate::theme::{
    EmbeddedField, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, field_control,
    ghost_button,
};

pub(super) struct TextState {
    pub input: Option<Entity<TextareaState>>,
    rich: Option<Entity<BlockEditorState>>,
    rich_scroll: ScrollHandle,
    rich_original: String,
    rich_baseline: String,
    knowledge_revision: Option<String>,
    /// The text as last read or saved, to tell the user's edits from it.
    saved: Option<String>,
    modified_at: Option<String>,
    note: Option<String>,
    error: Option<String>,
    saving: bool,
    /// The file changed on disk while the user had edits open.
    stale: bool,
    /// The user was told a save would overwrite a newer version; the next save does.
    overwrite: bool,
    source_mode: bool,
    preview: bool,
    #[cfg(target_os = "macos")]
    html_window: Option<html::Preview>,
    format_note: Option<String>,
    link_input: Option<Entity<InputState>>,
    link_selection: Option<(BlockSelection, String)>,
}

impl TextState {
    pub fn new(kind: FileKind, window: &mut Window, cx: &mut Context<FileWindow>) -> Self {
        let input = matches!(kind, FileKind::Doc | FileKind::Code | FileKind::Text)
            .then(|| cx.new(|cx| TextareaState::new(window, cx).placeholder("Empty file")));
        let rich_scroll = ScrollHandle::new();
        let rich = (kind == FileKind::Doc).then(|| {
            cx.new(|cx| {
                let mut editor = BlockEditorState::new(window, cx);
                editor.set_scroll_handle(rich_scroll.clone());
                editor.set_image_policy(ImagePolicy::Placeholder, cx);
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
            knowledge_revision: None,
            saved: None,
            modified_at: None,
            note: None,
            error: None,
            saving: false,
            stale: false,
            overwrite: false,
            source_mode: false,
            preview: false,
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
                        text.knowledge_revision = content.file.knowledge_revision;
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
            self.text.format_note =
                Some("MDX files use Markdown source editing to preserve their syntax.".to_owned());
            return;
        }
        let (_, markdown) = document::parts(body);
        match rich.update(cx, |rich, cx| rich.set_source(markdown, cx)) {
            Err(err) => {
                self.text.source_mode = true;
                self.text.error = Some(format!("Could not open formatted editor: {err}"));
            }
            Ok(()) => {
                let canonical = rich.read(cx).source();
                // Guard against source constructs the editor cannot round-trip.
                if !round_trip::preserves_document(markdown, &canonical) {
                    self.text.source_mode = true;
                    self.text.format_note = Some("Formatted editing is unavailable for this Markdown because it could change its source. Edit the Markdown source instead.".to_owned());
                } else {
                    self.text.rich_original = body.to_owned();
                    self.text.rich_baseline = canonical;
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
        let expected = if self.text.overwrite {
            None
        } else {
            self.text.modified_at.clone()
        };
        let (id, path) = (self.space_id.clone(), self.path.clone());
        let revision = self.text.knowledge_revision.clone();
        self.text.saving = true;
        let saved = content.clone();
        spawn_api(
            &self.app_state,
            cx,
            async move {
                if let Some(parent) = revision {
                    api.edit_knowledge(&id, &path, &content, &parent).await
                } else {
                    api.space_write_file(&id, &path, content, expected).await
                }
            },
            move |this, result, cx| {
                this.text.saving = false;
                match result {
                    Ok(answer) => {
                        let text = &mut this.text;
                        text.saved = Some(saved);
                        text.knowledge_revision = answer["revision"].as_str().map(str::to_owned);
                        text.modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        text.stale = false;
                        text.overwrite = false;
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
                        text.overwrite = text.knowledge_revision.is_none();
                        text.error = Some(if text.overwrite {"Someone changed this file since you opened it. Save again to keep your version."} else {"This Knowledge page has a newer revision. Copy your edits before loading it."}.to_owned());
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
        self.text.overwrite = false;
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
        let status = if self.text.saving {
            "Saving…".to_owned()
        } else if dirty {
            "Edited · ⌘S to save".to_owned()
        } else {
            self.text
                .modified_at
                .as_deref()
                .map_or_else(String::new, |at| {
                    format!("Saved · {}", ago(at, chrono::Utc::now()))
                })
        };
        let is_doc = self.kind == FileKind::Doc;
        let truncated = self
            .text
            .note
            .as_deref()
            .is_some_and(|note| note.contains("Saving is off"));
        let preview = is_doc && self.text.preview;
        let rich_mode = is_doc && !self.text.source_mode && !preview && !truncated;
        let loaded = self.text.saved.is_some();
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .h(px(40.0))
                    .flex_shrink_0()
                    .px_4()
                    .gap_2()
                    .items_center()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(
                        div()
                            .flex_1()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(status),
                    )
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
                    .when(is_doc && loaded && !truncated, |this| {
                        this.child(
                            ghost_button("file-text-mode")
                                .label(if !self.text.source_mode {
                                    "Markdown source"
                                } else {
                                    "Formatted"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.text.link_selection = None;
                                    this.text.preview = false;
                                    if this.text.source_mode {
                                        if let (Some(input), Some(rich)) =
                                            (this.text.input.clone(), this.text.rich.clone())
                                        {
                                            let body = input.read(cx).value().to_string();
                                            this.text.source_mode = false;
                                            this.set_rich_text(&rich, &body, cx);
                                        }
                                    } else {
                                        this.text.source_mode = true;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .when(is_doc && loaded, |this| {
                        this.child(
                            ghost_button("file-text-preview")
                                .label(if preview && truncated {
                                    "View source"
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
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(note),
                )
            })
            .when_some(self.text.format_note.clone(), |this, note| {
                this.child(
                    div()
                        .px_4()
                        .pt_2()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(note),
                )
            })
            .when_some(self.text.error.clone(), |this, error| {
                this.child(
                    div()
                        .px_4()
                        .pt_2()
                        .text_size(TYPE_SECONDARY)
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
                let style = TextViewStyle {
                    is_dark: rush.is_dark,
                    highlight_theme: if rush.is_dark {
                        HighlightTheme::default_dark()
                    } else {
                        HighlightTheme::default_light()
                    },
                    ..Default::default()
                };
                this.child(
                    div()
                        .id("file-preview-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(820.0))
                                .mx_auto()
                                .px_6()
                                .py_4()
                                .text_size(TYPE_BODY)
                                .text_color(rush.text)
                                .line_height(relative(1.5))
                                .child(
                                    TextView::markdown(
                                        "file-markdown",
                                        document::parts(&input.read(cx).value()).1.to_owned(),
                                    )
                                    .on_link_click(move |href, _, _, cx| {
                                        if let Some(url) = document::link(&space_id, &path, href) {
                                            crate::views::links::open_message_link(&url, cx);
                                        }
                                    })
                                    .selectable(true)
                                    .style(style),
                                ),
                        ),
                )
            })
            .when(rich_mode && loaded, |this| {
                let Some(rich) = self.text.rich.clone() else {
                    return this;
                };
                this.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            div()
                                .px_4()
                                .border_b_1()
                                .border_color(rush.hair)
                                .child(EditorToolbar::new(&rich)),
                        )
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
                            div()
                                .id("file-markdown-scroll")
                                .flex_1()
                                .min_h_0()
                                .w_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.text.rich_scroll)
                                .child(
                                    div()
                                        .w_full()
                                        .max_w(px(820.0))
                                        .min_h_full()
                                        .mx_auto()
                                        .text_size(TYPE_BODY)
                                        .text_color(rush.text)
                                        .child(BlockEditor::new(&rich).min_h_full().px_6().py_4()),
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
                        .max_w(px(820.0))
                        .mx_auto()
                        .px_6()
                        .py_4()
                        .text_size(TYPE_BODY)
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
