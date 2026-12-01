//! The Office center: Home, Trash, or the open page (breadcrumb header, title, writer,
//! properties and blocks).

use gpui::{
    Anchor, AnyElement, AppContext as _, Context, Focusable as _, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::OfficeSpaceView;
use crate::models::space_office::{
    OfficeView, Page, PagePatch, PageProperties, STATUSES, ancestors, edited_ago, is_live,
    office_team, page_title, parse_tags, recent_pages, section_label, status_label, trashed_pages,
};
use crate::models::space_pages::Load;
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
    field_control, ghost_button, icon_button, primary_button, secondary_button,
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
                    blank_header(),
                    v_flex()
                        .pt_6()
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
                    column("office-loading", vec![blank_header(), div().pt_6().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text).into_any_element()])
                }
            },
        }
    }

    fn render_home(&mut self, pages: &[crate::models::space_office::PageSummary], loaded: bool, error: Option<String>, busy: bool, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let recent = recent_pages(pages);
        let now = chrono::Utc::now();
        let mut body = vec![blank_header(), heading("Home", rush)];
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
        let mut body = vec![blank_header(), heading("Trash", rush)];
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
                                .label("Restore")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = restore.clone();
                                    this.app_state.update(cx, |s, cx| s.office_set_trashed(id, false, cx));
                                })),
                        )
                        .child(
                            ghost_button(SharedString::from(format!("office-delete-{}", p.id)))
                                .label("Delete")
                                .disabled(busy)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.confirm_delete = Some(confirm.clone());
                                    cx.notify();
                                })),
                        )
                    })
                    .when(confirming, |this| {
                        this.child(ghost_button("office-delete-cancel").label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        })))
                        .child(
                            crate::theme::destructive_button("office-delete-confirm")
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

    /// Points the editor inputs at `page` when another page opens; afterwards a refetch updates
    /// only the fields the operator is not typing in.
    fn sync_editor(&mut self, page: &Page, window: &mut Window, cx: &mut Context<Self>) {
        let id = page.summary.id.clone();
        if self.editing.as_deref() != Some(id.as_str()) {
            self.editing = Some(id);
            self.block_inputs.clear();
            self.cell_inputs.clear();
            self.input_subs.clear();
            self.tags_input = None;
            if self.slash(cx).is_some_and(|(block, _)| !page.blocks.iter().any(|b| b.id == block)) {
                self.set_slash(None, cx);
            }
            self.ship_error = None;
            let title = page.summary.title.clone();
            self.title.update(cx, |t, cx| t.set_value(title, window, cx));
            let ship = page.properties.ship_date.clone().unwrap_or_default();
            self.ship_input.update(cx, |t, cx| t.set_value(ship, window, cx));
            return;
        }
        for (input, value) in [(&self.title, page.summary.title.clone()), (&self.ship_input, page.properties.ship_date.clone().unwrap_or_default())] {
            if !input.read(cx).focus_handle(cx).is_focused(window) && input.read(cx).value() != value {
                input.update(cx, |t, cx| t.set_value(value, window, cx));
            }
        }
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
        self.sync_editor(&page, window, cx);
        let in_trash = !is_live(pages, &page.summary.id);
        let team = office_team(&self.app_state.read(cx).agents);
        let id = page.summary.id.clone();

        let mut crumbs: Vec<AnyElement> = vec![div().child(section_label(&page.summary.section)).into_any_element()];
        for a in ancestors(pages, &page.summary.id) {
            let target = a.id.clone();
            crumbs.push(div().opacity(0.5).child("/").into_any_element());
            crumbs.push(
                div()
                    .id(ElementId::Name(format!("office-crumb-{}", a.id).into()))
                    .max_w(px(160.0))
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.text_color(rush.text))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_page(&target, cx)))
                    .child(page_title(&a.title))
                    .into_any_element(),
            );
        }
        crumbs.push(div().opacity(0.5).child("/").into_any_element());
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
                                    menu.item(PopupMenuItem::new("Move to Trash").icon(IconName::Delete).on_click(move |_, _, cx| {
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
            .pb(px(64.0))
            .child(
                div()
                    .mt(px(-26.0))
                    .size(px(52.0))
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(KitIcon::FileText).size(px(26.0)).text_color(rush.accent)),
            )
            .children(error.map(|e| div().mt_3().child(error_note(e, rush))))
            .when(in_trash, |this| {
                this.child(
                    h_flex()
                        .mt_3()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(RADIUS_MD)
                        .bg(rush.attention_surface)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.attention)
                        .child("This page is in Trash.")
                        .child(div().flex_1())
                        .child(
                            secondary_button("office-page-restore")
                                .label("Restore")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = restore_id.clone();
                                    this.app_state
                                        .update(cx, |s, cx| s.office_set_trashed(id, false, cx));
                                })),
                        ),
                )
            })
            .child(
                div()
                    .mt(px(14.0))
                    .mb_1p5()
                    .text_size(px(30.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rush.text)
                    .child(Input::new(&self.title).appearance(false).px_0().text_size(px(30.0)).font_weight(FontWeight::BOLD)),
            )
            .when_some(page.summary.created_by.clone(), |this, by| {
                let name = team.iter().find(|(id, _)| *id == by).map_or(by.clone(), |(_, n)| n.clone());
                this.child(div().mb_1p5().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(format!("Written by {name}")))
            })
            .child(self.render_properties(&page.properties, &team, rush, window, cx))
            .child(div().mt_1p5().mb(px(14.0)).h_px().bg(rush.hair))
            .child(self.render_blocks(&page, rush, window, cx));

        v_flex()
            .size_full()
            .child(header)
            .child(
                div().id("office-page-scroll").flex_1().min_h_0().overflow_y_scrollbar().child(
                    v_flex()
                        .w_full()
                        .child(div().h(px(76.0)).w_full().bg(rush.accent_surface))
                        .child(editor),
                ),
            )
            .into_any_element()
    }

    fn render_properties(&mut self, props: &PageProperties, team: &[(String, String)], rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let set = move |change: Box<dyn Fn(&mut PageProperties)>| {
            let view = view.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                let _ = view.update(cx, |v, cx| {
                    v.edit_if_changed(
                        |page| {
                            let mut next = page.properties.clone();
                            change(&mut next);
                            (next != page.properties).then(|| PagePatch { properties: Some(next), ..Default::default() })
                        },
                        cx,
                    )
                });
            }
        };

        // Status.
        let status = props.status.clone();
        let status_value = match status.as_deref() {
            Some(s) => chip(status_label(s), status_tone(s, rush), rush),
            None => muted_inline("Empty", rush),
        };
        let status_set = set.clone();
        let status_menu = picker("office-status", status_value, rush).dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = menu.min_w(px(180.0)).item(PopupMenuItem::new("Empty").checked(status.is_none()).on_click(status_set(Box::new(|p| p.status = None))));
            for (id, label) in STATUSES {
                menu = menu.item(PopupMenuItem::new(label).checked(status.as_deref() == Some(id)).on_click(status_set(Box::new(move |p| p.status = Some(id.to_owned())))));
            }
            menu
        });

        let bot_menu = |key: &'static str, value: Option<String>, apply: fn(&mut PageProperties, Option<String>)| {
            let label = value.as_ref().map(|v| team.iter().find(|(id, _)| id == v).map_or(v.clone(), |(_, n)| n.clone()));
            let shown = match &label {
                Some(name) => h_flex()
                    .gap_1p5()
                    .child(
                        div()
                            .size(px(18.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(10.0))
                            .text_color(rush.text_muted)
                            .child(name.chars().next().unwrap_or('?').to_uppercase().to_string()),
                    )
                    .child(div().text_color(rush.text).child(name.clone()))
                    .into_any_element(),
                None => muted_inline("Empty", rush),
            };
            let mut items: Vec<(Option<String>, String)> = vec![(None, "Empty".to_owned())];
            items.extend(team.iter().map(|(id, n)| (Some(id.clone()), n.clone())));
            if let Some(v) = &value
                && !team.iter().any(|(id, _)| id == v)
            {
                items.push((Some(v.clone()), v.clone()));
            }
            let set = set.clone();
            picker(key, shown, rush).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                menu = menu.min_w(px(200.0));
                for (id, name) in items.clone() {
                    let checked = id == value;
                    menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(set(Box::new(move |p| apply(p, id.clone())))));
                }
                menu
            })
        };
        let owner = bot_menu("office-owner", props.owner.clone(), |p, v| p.owner = v);
        let reviewer = bot_menu("office-reviewer", props.reviewer.clone(), |p, v| p.reviewer = v);

        // Tags.
        let tags = props.tags.clone().unwrap_or_default();
        let tags_value = match &self.tags_input {
            Some(input) => div()
                .w_full()
                .child(field_control(Input::new(input)))
                .into_any_element(),
            None => {
                let joined = tags.join(", ");
                h_flex()
                    .id("office-tags")
                    .min_h(px(28.0))
                    .px_1p5()
                    .gap_1()
                    .flex_wrap()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, window, cx| this.edit_tags(joined.clone(), window, cx)))
                    .when(tags.is_empty(), |this| this.child(muted_inline("Empty", rush)))
                    .children(tags.iter().enumerate().map(|(i, t)| chip(t, if i == 0 { (rush.accent_surface, rush.accent_text) } else { (rush.fill, rush.text_muted) }, rush)))
                    .into_any_element()
            }
        };

        let ship = v_flex()
            .child(div().w(px(160.0)).child(Input::new(&self.ship_input).small().appearance(false)))
            .when_some(self.ship_error, |this, e| this.child(div().text_size(TYPE_MICRO).text_color(rush.danger).child(e)));
        let _ = window;

        div()
            .grid()
            .grid_cols(1)
            .mb(px(14.0))
            .gap_0p5()
            .text_size(TYPE_SECONDARY)
            .child(property_row(KitIcon::CircleDot, "Status", status_menu.into_any_element(), rush))
            .child(property_row(KitIcon::UserRound, "Owner", owner.into_any_element(), rush))
            .child(property_row(KitIcon::UserRoundCheck, "Reviewer", reviewer.into_any_element(), rush))
            .child(property_row(KitIcon::Tag, "Tags", tags_value, rush))
            .child(property_row(KitIcon::CalendarDays, "Ship date", ship.into_any_element(), rush))
            .into_any_element()
    }

    fn edit_tags(&mut self, joined: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Release, Web app"));
        input.update(cx, |i, cx| {
            i.set_value(joined, window, cx);
            i.focus(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) && this.tags_input.is_some() {
                let tags = parse_tags(&input.read(cx).value());
                this.tags_input = None;
                this.edit_if_changed(
                    |page| {
                        let next = (!tags.is_empty()).then(|| tags.clone());
                        (page.properties.tags.clone().filter(|t| !t.is_empty()) != next).then(|| {
                            let mut properties = page.properties.clone();
                            properties.tags = next.clone();
                            PagePatch { properties: Some(properties), ..Default::default() }
                        })
                    },
                    cx,
                );
                cx.notify();
            }
        });
        self.input_subs.insert("tags".to_owned(), sub);
        self.tags_input = Some(input);
        cx.notify();
    }
}

fn status_tone(status: &str, rush: RushTheme) -> (gpui::Hsla, gpui::Hsla) {
    match status {
        "in_progress" => (rush.accent_surface, rush.accent_text),
        "in_review" => (rush.attention_surface, rush.attention),
        "done" => (rush.success_fill, rush.success),
        _ => (rush.fill, rush.text_muted),
    }
}

fn chip(text: &str, (bg, fg): (gpui::Hsla, gpui::Hsla), _rush: RushTheme) -> AnyElement {
    div().px_1p5().py_0p5().rounded(px(4.0)).bg(bg).text_size(TYPE_MICRO).text_color(fg).child(text.to_owned()).into_any_element()
}

fn muted_inline(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_color(rush.text_subtle).child(text).into_any_element()
}

fn picker(id: &'static str, value: AnyElement, _rush: RushTheme) -> gpui_component::button::Button {
    crate::theme::ghost_button(id).child(value)
}

fn property_row(icon: KitIcon, label: &'static str, value: AnyElement, rush: RushTheme) -> AnyElement {
    h_flex()
        .min_h(px(28.0))
        .child(
            h_flex()
                .w(px(140.0))
                .flex_shrink_0()
                .px_1p5()
                .gap_2()
                .text_color(rush.text_subtle)
                .child(Icon::new(icon).size(px(15.0)).text_color(rush.icon))
                .child(label),
        )
        .child(h_flex().flex_1().min_w_0().child(value))
        .into_any_element()
}

fn blank_header() -> AnyElement {
    window_drag(div().id("office-blank-header")).h(WINDOW_HEADER_HEIGHT).w_full().flex_shrink_0().into_any_element()
}

fn column(id: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scrollbar()
        .child(v_flex().w_full().max_w(px(PAGE_MAX_WIDTH)).mx_auto().px(px(56.0)).pb_10().gap_4().children(children))
        .into_any_element()
}

fn heading(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(px(30.0)).font_weight(FontWeight::BOLD).text_color(rush.text).child(text).into_any_element()
}

fn muted(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child(text).into_any_element()
}

fn error_note(text: String, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(text).into_any_element()
}
