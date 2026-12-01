//! The Office page tree: Search, Home, the Team and Private sections with their pages, and Trash.

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Icon, IconName, Sizable as _, h_flex, input::Input, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{OfficeSpaceView, TREE_WIDTH};
use crate::models::space_office::{OfficeView, PageNode, page_title, search_pages, section_label, section_tree};
use crate::shell::{PAGE_HEADER_HEIGHT, clear_lights, window_drag};
use crate::theme::{RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY, icon_button};

impl OfficeSpaceView {
    pub(crate) fn render_tree(&mut self, rush: RushTheme, window: &gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.office;
        let pages = page.pages.clone();
        let view = page.view;
        let open_id = page.open_id.clone();
        let busy = page.busy;
        // With nothing read yet, a failed read shows in the centre; here it would read as "no pages".
        let failed = page.error.is_some() && page.pages.is_empty();
        let loaded = page.loaded;
        let query = self.search.read(cx).value().to_string();
        let trash_count = pages.iter().filter(|p| p.trashed).count();

        let mut list: Vec<AnyElement> = Vec::new();
        list.push(
            h_flex()
                .h(px(30.0))
                .px_2()
                .gap_2()
                .rounded(RADIUS_MD)
                .child(Icon::new(IconName::Search).size(px(15.0)).text_color(rush.icon))
                .child(div().flex_1().min_w_0().child(Input::new(&self.search).small().appearance(false)))
                .into_any_element(),
        );
        list.push(
            row("office-home", view == OfficeView::Home, rush)
                .on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.office_show(OfficeView::Home, cx))))
                .child(Icon::new(KitIcon::House).size(px(15.0)).text_color(rush.icon))
                .child("Home")
                .into_any_element(),
        );

        if !query.trim().is_empty() {
            list.push(group("Results", None, rush));
            let matches = search_pages(&pages, &query);
            if matches.is_empty() {
                list.push(note("No pages match.", rush));
            }
            for p in matches {
                let id = p.id.clone();
                list.push(
                    row(SharedString::from(format!("office-result-{}", p.id)), view == OfficeView::Page && open_id.as_deref() == Some(p.id.as_str()), rush)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_page(&id, cx)))
                        .child(Icon::new(KitIcon::FileText).size(px(14.0)).text_color(rush.icon))
                        .child(div().flex_1().min_w_0().truncate().child(page_title(&p.title)))
                        .into_any_element(),
                );
            }
        } else {
            for section in ["team", "private"] {
                let tree = section_tree(&pages, section);
                let add = icon_button(SharedString::from(format!("office-new-{section}")))
                    .xsmall()
                    .tooltip("New page")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state.update(cx, |s, cx| s.office_create(section.to_owned(), None, cx));
                    }))
                    .child(Icon::new(IconName::Plus).size(px(14.0)));
                list.push(group(section_label(section), Some(add.into_any_element()), rush));
                if loaded && !failed && tree.is_empty() {
                    list.push(note("No pages yet.", rush));
                }
                for node in &tree {
                    self.node_rows(node, 0, view, open_id.as_deref(), busy, rush, cx, &mut list);
                }
            }
        }
        if !loaded && !failed {
            list.push(note("Loading pages…", rush));
        }

        let header = window_drag(div().id("office-tree-header"))
            .h(PAGE_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(clear_lights(px(14.0), crate::shell::rail::RAIL_WIDTH, window))
            .pr(px(8.0))
            .flex()
            .items_center()
            .text_size(TYPE_SECONDARY)
            .font_weight(FontWeight::MEDIUM)
            .text_color(rush.text)
            .child("Office");

        v_flex()
            .id("office-tree")
            .w(px(TREE_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(header)
            .child(v_flex().id("office-tree-list").flex_1().min_h_0().overflow_y_scrollbar().px(px(6.0)).gap_px().children(list))
            .child(
                div().px(px(6.0)).pb_2().child(
                    row("office-trash", view == OfficeView::Trash, rush)
                        .on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.office_show(OfficeView::Trash, cx))))
                        .child(Icon::new(IconName::Delete).size(px(15.0)).text_color(rush.icon))
                        .child(div().flex_1().child("Trash"))
                        .when(trash_count > 0, |this| this.child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(trash_count.to_string()))),
                ),
            )
            .into_any_element()
    }

    pub(crate) fn open_page(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_slash(None, cx);
        self.confirm_delete = None;
        self.app_state.update(cx, |s, cx| s.office_open(id, cx));
    }

    #[allow(clippy::too_many_arguments)]
    fn node_rows(
        &self,
        node: &PageNode,
        depth: usize,
        view: OfficeView,
        open_id: Option<&str>,
        busy: bool,
        rush: RushTheme,
        cx: &mut Context<Self>,
        out: &mut Vec<AnyElement>,
    ) {
        let id = node.page.id.clone();
        let has_children = !node.children.is_empty();
        let open = !self.folded.contains(&id);
        let current = view == OfficeView::Page && open_id == Some(id.as_str());
        let (fold, pick, child) = (id.clone(), id.clone(), id.clone());
        let section = node.page.section.clone();
        out.push(
            row(SharedString::from(format!("office-page-{id}")), current, rush)
                .pl(px(8.0 + 16.0 * depth.min(3) as f32))
                .on_click(cx.listener(move |this, _, _, cx| this.open_page(&pick, cx)))
                .child(
                    div()
                        .id(ElementId::Name(format!("office-fold-{id}").into()))
                        .size(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .when(has_children, |this| {
                            this.on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.folded.remove(&fold) {
                                    this.folded.insert(fold.clone());
                                }
                                cx.notify();
                            }))
                        })
                        .child(if has_children {
                            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(11.0)).text_color(rush.icon)
                        } else {
                            Icon::new(KitIcon::FileText).size(px(14.0)).text_color(rush.icon)
                        }),
                )
                .child(div().flex_1().min_w_0().truncate().when(current, |d| d.font_weight(FontWeight::MEDIUM)).child(page_title(&node.page.title)))
                .child(
                    div().invisible().group_hover("office-row", |s| s.visible()).child(
                    icon_button(SharedString::from(format!("office-add-{id}")))
                        .xsmall()
                        .tooltip("New page inside")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.folded.remove(&child);
                            let (section, parent) = (section.clone(), child.clone());
                            this.app_state.update(cx, |s, cx| s.office_create(section, Some(parent), cx));
                        }))
                        .child(Icon::new(IconName::Plus).size(px(13.0))),
                    ),
                )
                .into_any_element(),
        );
        if open {
            for child in &node.children {
                self.node_rows(child, depth + 1, view, open_id, busy, rush, cx, out);
            }
        }
    }
}

fn row(id: impl Into<SharedString>, selected: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(ElementId::Name(id.into()))
        .group("office-row")
        .h(px(28.0))
        .px_2()
        .gap_2()
        .rounded(RADIUS_MD)
        .text_size(TYPE_SECONDARY)
        .text_color(if selected { rush.text } else { rush.text_muted })
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill).text_color(rush.text)))
}

fn group(text: &'static str, action: Option<AnyElement>, rush: RushTheme) -> AnyElement {
    h_flex()
        .h(px(28.0))
        .mt_3()
        .px_2()
        .text_size(TYPE_MICRO)
        .font_weight(FontWeight::MEDIUM)
        .text_color(rush.text_subtle)
        .child(div().flex_1().child(text))
        .children(action)
        .into_any_element()
}

fn note(text: &'static str, rush: RushTheme) -> AnyElement {
    div().px_2().py_1().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(text).into_any_element()
}
