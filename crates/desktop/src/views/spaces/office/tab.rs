//! Self-contained Office page editor tab used inside Build's session panel
//! (docs/features/spaces.md, Workspace tabs; docs/features/office.md).

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, Styled, Subscription, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{
    Disableable as _, Sizable as _, h_flex, input::Input, scroll::ScrollableElement as _, v_flex,
};

use crate::client::ApiError;
use crate::models::space_office::{
    Page, PageDrafts, PagePatch, edited_ago, office_team, page_title,
};
use crate::models::space_pages::Load;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, TYPE_HEADING, TYPE_MICRO, TYPE_SECONDARY, secondary_button,
};

use super::blocks::render_blocks;
use super::editor::{
    PageEditorHost, PageEditorState, render_properties, schedule_editor_save, sync_editor,
    wire_editor_subscriptions,
};

type TabCallback = Box<dyn Fn(String, &mut App)>;

pub(crate) struct OfficePageTabView {
    app_state: Entity<AppState>,
    page_id: String,
    page: Load<Page>,
    drafts: PageDrafts,
    busy: bool,
    save_error: Option<String>,
    missing: bool,
    slash: Option<(String, usize)>,
    editor: PageEditorState,
    on_title_update: TabCallback,
    on_missing: TabCallback,
    _subscriptions: Vec<Subscription>,
}

impl OfficePageTabView {
    pub fn new(
        app_state: Entity<AppState>,
        page_id: String,
        on_title_update: impl Fn(String, &mut App) + 'static,
        on_missing: impl Fn(String, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = PageEditorState::new(window, cx);
        let mut view = Self {
            app_state,
            page_id,
            page: Load::Loading,
            drafts: PageDrafts::default(),
            busy: false,
            save_error: None,
            missing: false,
            slash: None,
            editor,
            on_title_update: Box::new(on_title_update),
            on_missing: Box::new(on_missing),
            _subscriptions: Vec::new(),
        };
        let [s1, s2] = wire_editor_subscriptions(&view, window, cx);
        view._subscriptions.extend([s1, s2]);
        view.load(cx);
        view
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
    }

    fn shown_page(&self) -> Option<Page> {
        self.page.ready().map(|p| self.drafts.with_draft(p))
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let id = self.page_id.clone();
        let tab = cx.weak_entity();
        self.app_state.update(cx, |s, cx| {
            s.spawn_tokio(
                cx,
                async move { api.office_page(&id).await },
                move |_, result, cx| {
                    let _ = tab.update(cx, |view, cx| {
                        match result {
                            Ok(page) => {
                                view.missing = false;
                                let title = page_title(&page.summary.title);
                                view.page = Load::Ready(page);
                                (view.on_title_update)(title, cx);
                            }
                            Err(err) => {
                                if is_missing_error(&err) {
                                    view.missing = true;
                                    view.page = Load::Failed(err.message);
                                    (view.on_missing)(view.page_id.clone(), cx);
                                } else {
                                    view.page = Load::Failed(format_tab_error(&err));
                                }
                            }
                        }
                        cx.notify();
                    });
                },
            );
        });
    }

    fn restore_from_trash(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.save_error = None;
        let id = self.page_id.clone();
        let patch = PagePatch {
            trashed: Some(false),
            ..Default::default()
        };
        let tab = cx.weak_entity();
        self.app_state.update(cx, |s, cx| {
            s.spawn_tokio(
                cx,
                async move { api.office_update_page(&id, &patch).await },
                move |_, result, cx| {
                    let _ = tab.update(cx, |view, cx| {
                        view.busy = false;
                        match result {
                            Ok(page) => {
                                let title = page_title(&page.summary.title);
                                view.page = Load::Ready(page);
                                (view.on_title_update)(title, cx);
                            }
                            Err(err) => view.save_error = Some(err.message),
                        }
                        cx.notify();
                    });
                },
            );
        });
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        if self.editor_take_slash(cx).is_some() || self.editor.tags_input.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl PageEditorHost for OfficePageTabView {
    fn editor(&self) -> &PageEditorState {
        &self.editor
    }

    fn editor_mut(&mut self) -> &mut PageEditorState {
        &mut self.editor
    }

    fn editor_shown_page(&self, _cx: &App) -> Option<Page> {
        self.shown_page()
    }

    fn editor_slash(&self, _cx: &App) -> Option<(String, usize)> {
        self.slash.clone()
    }

    fn editor_set_slash(&mut self, slash: Option<(String, usize)>, cx: &mut Context<Self>) {
        self.slash = slash;
        cx.notify();
    }

    fn editor_edit_if_changed(
        &mut self,
        make: impl FnOnce(&Page) -> Option<PagePatch>,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.shown_page() else {
            return;
        };
        if self.editor.editing.as_deref() != Some(page.summary.id.as_str()) {
            return;
        }
        let Some(patch) = make(&page) else {
            return;
        };
        if let Some(title) = &patch.title {
            (self.on_title_update)(page_title(title), cx);
        }
        self.save_error = None;
        self.drafts.edit(&self.page_id, patch);
        schedule_editor_save(self, cx);
        cx.notify();
    }

    fn editor_flush(&mut self, cx: &mut Context<Self>) {
        let Some((id, patch, ticket)) = self.drafts.next_to_send() else {
            return;
        };
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.drafts.failed(ticket);
            return;
        };
        let tab = cx.weak_entity();
        self.app_state.update(cx, |s, cx| {
            s.spawn_tokio(
                cx,
                async move { api.office_update_page(&id, &patch).await },
                move |_, result, cx| {
                    let _ = tab.update(cx, |view, cx| {
                        match result {
                            Ok(page) => {
                                view.save_error = None;
                                view.drafts.saved(ticket);
                                view.page = Load::Ready(page);
                            }
                            Err(err) => {
                                view.drafts.failed(ticket);
                                view.save_error = Some(err.message);
                            }
                        }
                        view.editor_flush(cx);
                        cx.notify();
                    });
                },
            );
        });
    }
}

impl Render for OfficePageTabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let saving = self.drafts.saving(&self.page_id);
        let open_id = self.page_id.clone();

        let body: AnyElement = match self.shown_page() {
            Some(page) => {
                sync_editor(self, &page, window, cx);
                let team = office_team(&self.app_state.read(cx).agents);
                let updated = if saving {
                    "Saving…".to_owned()
                } else {
                    edited_ago(&page.summary.updated_at, chrono::Utc::now())
                };
                let bar = h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(updated))
                    .child(
                        div().ml_auto().child(
                            secondary_button(SharedString::from(format!(
                                "build-office-open-{}",
                                self.page_id
                            )))
                            .small()
                            .label("Open in Office")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let id = open_id.clone();
                                this.app_state.update(cx, |s, cx| s.open_office_page(&id, cx));
                            })),
                        ),
                    );

                let content = v_flex()
                    .w_full()
                    .px_5()
                    .py_4()
                    .when_some(self.save_error.clone(), |this, err| {
                        this.child(
                            div()
                                .mb_2()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.danger)
                                .child(err),
                        )
                    })
                    .when(page.summary.trashed, |this| {
                        this.child(
                            h_flex()
                                .mb_3()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded(RADIUS_MD)
                                .bg(rush.attention_surface)
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.attention)
                                .child("This page is in Trash.")
                                .child(div().flex_1())
                                .child(
                                    secondary_button(SharedString::from(format!(
                                        "build-office-restore-{}",
                                        self.page_id
                                    )))
                                    .small()
                                    .label("Restore")
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.restore_from_trash(cx);
                                    })),
                                ),
                        )
                    })
                    .child(
                        div()
                            .mb_2()
                            .text_size(TYPE_HEADING)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(
                                Input::new(&self.editor.title)
                                    .appearance(false)
                                    .px_0()
                                    .text_size(TYPE_HEADING)
                                    .font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .when_some(page.summary.created_by.clone(), |this, by| {
                        let name = team
                            .iter()
                            .find(|(id, _)| *id == by)
                            .map_or(by.clone(), |(_, n)| n.clone());
                        this.child(
                            div()
                                .mb_1p5()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(format!("Written by {name}")),
                        )
                    })
                    .child(render_properties(self, &page.properties, &team, rush, window, cx))
                    .child(div().mt_1p5().mb_3().h_px().bg(rush.hair))
                    .child(render_blocks(self, &page, rush, window, cx));

                v_flex()
                    .size_full()
                    .child(bar)
                    .child(
                        div()
                            .id(SharedString::from(format!("build-office-scroll-{}", self.page_id)))
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(content),
                    )
                    .into_any_element()
            }
            None => {
                let text = match &self.page {
                    Load::Failed(err) => err.clone(),
                    _ => "Loading page…".to_owned(),
                };
                v_flex()
                    .size_full()
                    .p_4()
                    .gap_3()
                    .items_start()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(if matches!(self.page, Load::Failed(_)) {
                                rush.danger
                            } else {
                                rush.text_subtle
                            })
                            .child(text),
                    )
                    .child(
                        secondary_button(SharedString::from(format!(
                            "build-office-fallback-{}",
                            self.page_id
                        )))
                        .small()
                        .label("Open in Office")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = open_id.clone();
                            this.app_state.update(cx, |s, cx| s.open_office_page(&id, cx));
                        })),
                    )
                    .into_any_element()
            }
        };

        div()
            .id(SharedString::from(format!("build-office-tab-{}", self.page_id)))
            .capture_key_down(cx.listener(Self::on_key))
            .size_full()
            .child(body)
            .into_any_element()
    }
}

fn is_missing_error(err: &ApiError) -> bool {
    err.status_code == Some(404)
}

fn format_tab_error(err: &ApiError) -> String {
    if err.code.as_deref() == Some("space_disabled") {
        return "Office is turned off. Turn on the Office Space to view or edit this page."
            .to_owned();
    }
    err.message.clone()
}
