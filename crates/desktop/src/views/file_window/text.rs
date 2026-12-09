//! Docs, code and plain text: the file's text in an editor the user and the bots share. The
//! user's edits save with ⌘S or Save; a change on disk shows when the user has none open.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, Textarea, TextareaState},
    v_flex,
};

use super::{FileWindow, spawn_api};
use crate::models::spaces::{FileKind, ago};
use crate::theme::{
    EmbeddedField, RADIUS_MD, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, ghost_button,
};

pub(super) struct TextState {
    pub input: Option<Entity<TextareaState>>,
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
}

impl TextState {
    pub fn new(kind: FileKind, window: &mut Window, cx: &mut Context<FileWindow>) -> Self {
        let input = matches!(kind, FileKind::Doc | FileKind::Code | FileKind::Text)
            .then(|| cx.new(|cx| TextareaState::new(window, cx).placeholder("Empty file")));
        Self {
            input,
            saved: None,
            modified_at: None,
            note: None,
            error: None,
            saving: false,
            stale: false,
            overwrite: false,
        }
    }

    pub fn subscribe(
        &self,
        window: &mut Window,
        cx: &mut Context<FileWindow>,
    ) -> Option<Subscription> {
        let input = self.input.as_ref()?;
        Some(
            cx.subscribe_in(input, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        )
    }

    pub fn dirty(&self, cx: &gpui::App) -> bool {
        match (&self.input, &self.saved) {
            (Some(input), Some(saved)) => input.read(cx).value().as_ref() != saved.as_str(),
            _ => false,
        }
    }
}

impl FileWindow {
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
                            this.set_input_text(&input, body, cx);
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
                        text.overwrite = false;
                        text.error = None;
                        if this.close_after_save {
                            this.close_confirmed = true;
                            let _ = this
                                .window_handle
                                .update(cx, |_, window, _| window.remove_window());
                        }
                    }
                    Err(err) if err.status_code == Some(409) => {
                        this.close_after_save = false;
                        let text = &mut this.text;
                        text.stale = true;
                        text.overwrite = true;
                        text.error = Some("Someone changed this file since you opened it. Save again to keep your version.".to_owned());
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
        let mono = self.kind != FileKind::Doc;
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
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .max_w(px(820.0))
                    .mx_auto()
                    .px_6()
                    .py_4()
                    .text_size(TYPE_BODY)
                    .when(mono, |this| {
                        this.font_family(crate::fonts::MONO_FONT_FAMILY)
                    })
                    .child(EmbeddedField::new(
                        Textarea::new(&input)
                            .appearance(false)
                            .bordered(false)
                            .h(relative(1.0))
                            .rounded(RADIUS_MD),
                        input,
                    )),
            )
            .into_any_element()
    }
}
