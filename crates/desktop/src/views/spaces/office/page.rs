//! The Office center: Home, Trash, or the open page (breadcrumb header, title, writer,
//! properties and blocks).

use gpui::{
    Anchor, AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex,
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::OfficeSpaceView;
use super::blocks::render_blocks;
use super::editor::{render_properties, sync_editor};
use crate::models::space_office::{
    OfficeView, Page, ancestors, edited_ago, is_live, office_team, page_title, recent_pages,
    section_label, trashed_pages,
};
use crate::models::space_pages::Load;
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_MD, RushTheme, TYPE_BODY, TYPE_HEADING, TYPE_MICRO, TYPE_SECONDARY, ghost_button,
    icon_button, primary_button, secondary_button,
};

/// The page column's width, as on the web.
const PAGE_MAX_WIDTH: f32 = 760.0;

impl OfficeSpaceView {
    pub(crate) fn render_center(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.app_state.read(cx).space_pages.office.clone();
        // A failed first read shows only the error and Try again, as Build does, never "No pages yet".
        if let Some(err) = page.error.clone().filter(|_| page.pages.is_empty()) {
            return column(
                "office-failed",
                vec![
                    v_flex()
                        .gap_3()
                        .items_start()
                        .child(error_note(err, rush))
                        .child(secondary_button("office-retry").label("Try again").on_click(cx.listener(|this, _, _, cx| {
                            this.app_state.update(cx, |s, cx| s.load_office(cx));
                        })))
                        .into_any_element(),
                ],
            );
        }
        let error = page.action_error.clone().or(page.save_error.clone()).or(page.error.clone());
        match page.view {
            OfficeView::Home => self.render_home(&page.pages, page.loaded, error, page.busy, rush, cx),
            OfficeView::Trash => self.render_trash(&page.pages, error, page.busy, rush, cx),
            OfficeView::Page => match page.shown_page() {
                Some(shown) => self.render_page(shown, &page.pages, page.drafts.saving(&page.open_id.clone().unwrap_or_default()), error, rush, window, cx),
                None => {
                    let text = match &page.page {
                        Load::Failed(err) => err.clone(),
                        _ => "Loading page…".to_owned(),
                    };
                    column("office-loading", vec![div().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text).into_any_element()])
                }
            },
        }
    }

    fn render_home(&mut self, pages: &[crate::models::space_office::PageSummary], loaded: bool, error: Option<String>, busy: bool, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let recent = recent_pages(pages);
        let now = chrono::Utc::now();
        let mut body = vec![heading("Home", rush)];
        body.extend(error.map(|e| error_note(e, rush)));
        if !loaded {
            body.push(muted("Loading pages…", rush));
        } else if recent.is_empty() {
            body.push(
                v_flex()
                    .items_center()
                    .gap_2()
                    .py_10()
                    .child(div().text_size(TYPE_BODY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child("No pages yet"))
                    .child(muted("Start a page for release notes, a roadmap or meeting notes.", rush))
                    .child(
                        primary_button("office-home-new")
                            .label("New page")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.office_create("team".to_owned(), None, cx)))),
                    )
                    .into_any_element(),
            );
        } else {
            body.push(div().text_size(TYPE_MICRO).font_weight(FontWeight::MEDIUM).text_color(rush.text_subtle).child("Recently edited").into_any_element());
            let cards = recent.into_iter().map(|p| {
                let id = p.id.clone();
                v_flex()
                    .id(ElementId::Name(format!("office-recent-{}", p.id).into()))
                    .h(px(96.0))
                    .p_3()
                    .justify_between()
                    .rounded(RADIUS_MD)
                    .bg(rush.item)
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&id, cx)))
                    .child(Icon::new(KitIcon::FileText).size(px(16.0)).text_color(rush.icon))
                    .child(div().truncate().text_size(TYPE_SECONDARY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(page_title(&p.title)))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(edited_ago(&p.updated_at, now)))
                    .into_any_element()
            });
            body.push(div().grid().grid_cols(4).gap_3().children(cards).into_any_element());
        }
        column("office-home", body)
    }

    fn render_trash(&mut self, pages: &[crate::models::space_office::PageSummary], error: Option<String>, busy: bool, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let items = trashed_pages(pages);
        let mut body = vec![heading("Trash", rush)];
        body.extend(error.map(|e| error_note(e, rush)));
        if items.is_empty() {
            body.push(muted("Trash is empty.", rush));
        }
        for p in items {
            let (restore, delete, confirm) = (p.id.clone(), p.id.clone(), p.id.clone());
            let confirming = self.confirm_delete.as_deref() == Some(p.id.as_str());
            let title = page_title(&p.title);
            body.push(
                h_flex()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(rush.hair)
                    .text_size(TYPE_SECONDARY)
                    .child(Icon::new(KitIcon::FileText).size(px(16.0)).text_color(rush.icon))
                    .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(if confirming {
                        format!("Delete “{title}” and its pages for good? This cannot be undone.")
                    } else {
                        title.clone()
                    }))
                    .when(!confirming, |this| {
                        this.child(
                            ghost_button(SharedString::from(format!("office-restore-{}", p.id)))
                                .small()
                                .label("Restore")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = restore.clone();
                                    this.app_state.update(cx, |s, cx| s.office_set_trashed(id, false, cx));
                                })),
                        )
                        .child(
                            ghost_button(SharedString::from(format!("office-delete-{}", p.id)))
                                .small()
                                .label("Delete")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_delete = Some(confirm.clone());
                                    cx.notify();
                                })),
                        )
                    })
                    .when(confirming, |this| {
                        this.child(ghost_button("office-delete-cancel").small().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        })))
                        .child(
                            crate::theme::destructive_button("office-delete-confirm")
                                .small()
                                .label("Delete for good")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_delete = None;
                                    let id = delete.clone();
                                    this.app_state.update(cx, |s, cx| s.office_delete(id, cx));
                                })),
                        )
                    })
                    .into_any_element(),
            );
        }
        column("office-trash-list", body)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_page(
        &mut self,
        page: Page,
        pages: &[crate::models::space_office::PageSummary],
        saving: bool,
        error: Option<String>,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        sync_editor(self, &page, window, cx);
        let in_trash = !is_live(pages, &page.summary.id);
        let team = office_team(&self.app_state.read(cx).agents);
        let id = page.summary.id.clone();

        let mut crumbs: Vec<AnyElement> = vec![div().child(section_label(&page.summary.section)).into_any_element()];
        for a in ancestors(pages, &page.summary.id) {
            let target = a.id.clone();
            crumbs.push(div().text_color(rush.text_subtle).child("/").into_any_element());
            crumbs.push(
                crate::shell::stops_window_drag(div().id(ElementId::Name(format!("office-crumb-{}", a.id).into())))
                    .max_w(px(160.0))
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.text_color(rush.text))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&target, cx)))
                    .child(page_title(&a.title))
                    .into_any_element(),
            );
        }
        crumbs.push(div().text_color(rush.text_subtle).child("/").into_any_element());
        crumbs.push(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(page_title(&page.summary.title)).into_any_element());

        let trash_id = id.clone();
        let header = window_drag(div().id("office-page-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl_4()
            .pr_3()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(TYPE_SECONDARY)
            .text_color(rush.text_subtle)
            .child(h_flex().min_w_0().gap_1p5().children(crumbs))
            .child(
                h_flex()
                    .ml_auto()
                    .flex_shrink_0()
                    .gap_1()
                    .child(div().mr_1p5().text_size(TYPE_MICRO).child(if saving { "Saving…".to_owned() } else { edited_ago(&page.summary.updated_at, chrono::Utc::now()) }))
                    .when(!in_trash, |this| {
                        let view = cx.entity().downgrade();
                        this.child(
                            icon_button("office-page-more")
                                .tooltip("More")
                                .child(Icon::new(IconName::Ellipsis).size(px(15.0)))
                                .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                    let (view, id) = (view.clone(), trash_id.clone());
                                    menu.item(PopupMenuItem::new("Move to Trash").icon(Icon::new(KitIcon::Trash)).on_click(move |_, _, cx| {
                                        let id = id.clone();
                                        let _ = view.update(cx, |v, cx| v.app_state.update(cx, |s, cx| s.office_set_trashed(id, true, cx)));
                                    }))
                                }),
                        )
                    }),
            );

        let restore_id = id.clone();
        let editor = v_flex()
            .w_full()
            .max_w(px(PAGE_MAX_WIDTH))
            .mx_auto()
            .px(px(56.0))
            .pt_6()
            .pb(px(64.0))
            .children(error.map(|e| div().mb_3().child(error_note(e, rush))))
            .when(in_trash, |this| {
                this.child(
                    h_flex()
                        .mb_3()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(RADIUS_MD)
                        .bg(rush.attention_surface)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.attention)
                        .child("This page is in Trash.")
                        .child(div().flex_1())
                        .child(secondary_button("office-page-restore").small().label("Restore").on_click(cx.listener(move |this, _, _, cx| {
                            let id = restore_id.clone();
                            this.app_state.update(cx, |s, cx| s.office_set_trashed(id, false, cx));
                        }))),
                )
            })
            .child(
                div()
                    .mb_1p5()
                    .text_size(TYPE_HEADING)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text)
                    .child(Input::new(&self.editor.title).appearance(false).px_0().text_size(TYPE_HEADING).font_weight(FontWeight::SEMIBOLD)),
            )
            .when_some(page.summary.created_by.clone(), |this, by| {
                let name = team.iter().find(|(id, _)| *id == by).map_or(by.clone(), |(_, n)| n.clone());
                this.child(div().mb_1p5().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(format!("Written by {name}")))
            })
            .child(render_properties(self, &page.properties, &team, rush, window, cx))
            .child(div().mt_1p5().mb(px(14.0)).h_px().bg(rush.hair))
            .child(render_blocks(self, &page, rush, window, cx));

        v_flex()
            .size_full()
            .child(header)
            .child(
                div().id("office-page-scroll").flex_1().min_h_0().overflow_y_scrollbar().child(editor),
            )
            .into_any_element()
    }
}

fn column(id: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scrollbar()
        .child(v_flex().w_full().max_w(px(PAGE_MAX_WIDTH)).mx_auto().px(px(56.0)).pt_6().pb_10().gap_4().children(children))
        .into_any_element()
}

fn heading(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_HEADING).font_weight(FontWeight::SEMIBOLD).text_color(rush.text).child(text).into_any_element()
}

fn muted(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text).into_any_element()
}

fn error_note(text: String, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(text).into_any_element()
}
