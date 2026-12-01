//! The file panel: the design file (switch or register one), the File/Assets tabs, the Pages list
//! and the Layers tree of the shown page.

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, h_flex, input::Input, scroll::ScrollableElement as _, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::{DesignSpaceView, Menu};
use crate::models::space_design::{Layer, LayerKind};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_CONTROL_SM, RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY, field_control,
    ghost_button, icon_button, secondary_button,
};

fn layer_icon(kind: LayerKind) -> KitIcon {
    match kind {
        LayerKind::Frame => KitIcon::Frame,
        LayerKind::Group => KitIcon::Component,
        LayerKind::Text => KitIcon::Type,
        LayerKind::Image => KitIcon::Image,
        LayerKind::Shape => KitIcon::Shapes,
    }
}

/// One row of the layer tree, flattened so the tree draws without recursion.
struct Row {
    key: String,
    frame: String,
    layer: Option<String>,
    depth: usize,
    kind: Option<LayerKind>,
    label: String,
    open: Option<bool>,
    selected: bool,
}

impl DesignSpaceView {
    fn is_open(&self, key: &str, default: bool) -> bool {
        default != self.toggled.contains(key)
    }

    fn layer_rows(&self, rows: &mut Vec<Row>, frame: &str, layers: &[Layer], depth: usize, selected: Option<&str>) {
        for layer in layers {
            let key = format!("{frame}#{}", layer.id);
            let in_selected = selected.is_some_and(|s| s.starts_with(&format!("{}.", layer.id)));
            let open = !layer.children.is_empty() && (self.is_open(&key, depth < 2) || in_selected);
            rows.push(Row {
                key,
                frame: frame.to_owned(),
                layer: Some(layer.id.clone()),
                depth,
                kind: Some(layer.kind),
                label: layer.name.clone(),
                open: (!layer.children.is_empty()).then_some(open),
                selected: selected == Some(layer.id.as_str()),
            });
            if open {
                // Bounded: layers are at most MAX_DEPTH deep.
                self.layer_rows(rows, frame, &layer.children, depth + 1, selected);
            }
        }
    }

    pub(crate) fn render_panel(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (file, files, pages, shown_folder, frames, sel_frame, sel_layer, registering, register_error) = {
            let page = &self.app_state.read(cx).space_pages.design;
            let detail = page.detail.ready().cloned().unwrap_or_default();
            let shown = page.page().map(|p| p.folder.clone());
            let frames: Vec<_> = page
                .page()
                .map(|p| p.frames.iter().map(|f| (f.path.clone(), f.name.clone(), page.parsed(f).map(|x| x.layers.clone()).unwrap_or_default())).collect())
                .unwrap_or_default();
            (
                detail.file,
                page.files.clone(),
                detail.pages,
                shown,
                frames,
                page.selected_frame.clone(),
                page.selected_layer.clone(),
                page.registering,
                page.register_error.clone(),
            )
        };

        let menu = (self.menu == Some(Menu::Files)).then(|| {
            let items = files.iter().map(|f| {
                let id = f.id.clone();
                menu_row(SharedString::from(format!("design-file-{}", f.id)), rush)
                    .when(f.id == file.id, |d| d.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.app_state.update(cx, |s, cx| s.design_open_file(&id, cx));
                    }))
                    .child(div().truncate().child(f.name.clone()))
            });
            v_flex()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu_outside(cx)))
                .w(px(224.0))
                .p_1()
                .rounded(RADIUS_MD)
                .border_1()
                .border_color(rush.hair)
                .bg(rush.raised)
                .shadow(rush.shadow_float())
                .children(items)
                .child(div().my_1().h(px(1.0)).bg(rush.hair))
                .child(
                    menu_row("design-file-new", rush)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.menu = None;
                            this.adding = true;
                            cx.notify();
                        }))
                        .child(Icon::new(KitIcon::Plus).size(px(14.0)).text_color(rush.icon))
                        .child("New design file…"),
                )
        });

        let header = window_drag(div().id("design-file-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(px(14.0))
            .pr(px(10.0))
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .child(
                        v_flex()
                            .id("design-file-menu")
                            .cursor_pointer()
                            .min_w_0()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Files, cx)))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .min_w_0()
                                    .child(div().truncate().text_size(TYPE_SECONDARY).font_weight(FontWeight::SEMIBOLD).text_color(rush.text).child(file.name.clone()))
                                    .child(Icon::new(KitIcon::ChevronDown).size(px(11.0)).flex_shrink_0().text_color(rush.text_subtle)),
                            )
                            .child(div().max_w(px(170.0)).truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(file.path.clone())),
                    )
                    .children(menu.map(|m| div().absolute().top(px(36.0)).left_0().child(gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(m)).with_priority(1)))),
            )
            .child(
                icon_button("design-collapse")
                    .icon(Icon::new(KitIcon::PanelLeft))
                    .disabled(true)
                    .tooltip("Collapse panel"),
            );

        let form = self.adding.then(|| div().border_t_1().border_color(rush.hair).px_3().py_2().child(self.render_register_form(true, registering, cx)));

        let tabs = h_flex()
            .h(px(36.0))
            .flex_shrink_0()
            .px_2()
            .gap_0p5()
            .child(tab("File", true, rush))
            .child(tab("Assets", false, rush))
            .child(
                div().ml_auto().child(
                    icon_button("design-search-layers")
                        .icon(Icon::new(KitIcon::Search))
                        .disabled(true)
                        .tooltip("Search layers"),
                ),
            );

        let mut page_rows: Vec<AnyElement> = Vec::new();
        if pages.is_empty() {
            page_rows.push(div().px_1p5().py_1().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("No frames yet. Ask Main to draw one.").into_any_element());
        }
        for p in &pages {
            let folder = p.folder.clone();
            let selected = shown_folder.as_deref() == Some(p.folder.as_str());
            page_rows.push(
                h_flex()
                    .id(ElementId::Name(format!("design-page-{}", p.folder).into()))
                    .h(px(28.0))
                    .px_2()
                    .gap_2()
                    .rounded(RADIUS_CONTROL_SM)
                    .cursor_pointer()
                    .text_size(TYPE_MICRO)
                    .when(selected, |d| d.bg(rush.item).font_weight(FontWeight::MEDIUM).text_color(rush.text))
                    .when(!selected, |d| d.text_color(rush.text_muted).hover(|d| d.bg(rush.fill)))
                    .on_click(cx.listener(move |this, _, _, cx| this.app_state.update(cx, |s, cx| s.design_select_page(folder.clone(), cx))))
                    .child(div().flex_1().min_w_0().truncate().child(p.name.clone()))
                    .child(div().text_color(rush.text_subtle).child(p.frames.len().to_string()))
                    .into_any_element(),
            );
        }

        let mut rows = Vec::new();
        for (path, name, layers) in &frames {
            let key = path.clone();
            let open = self.is_open(&key, true);
            rows.push(Row {
                key: key.clone(),
                frame: path.clone(),
                layer: None,
                depth: 0,
                kind: None,
                label: name.clone(),
                open: (!layers.is_empty()).then_some(open),
                selected: sel_frame.as_deref() == Some(path.as_str()) && sel_layer.is_none(),
            });
            if open {
                let selected = sel_layer.as_deref().filter(|_| sel_frame.as_deref() == Some(path.as_str()));
                self.layer_rows(&mut rows, path, layers, 1, selected);
            }
        }
        let tree = rows.into_iter().enumerate().map(|(ix, row)| tree_row(ix, row, rush, cx));

        v_flex()
            .size_full()
            .border_r_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(header)
            .children(form)
            .children(register_error.filter(|_| !files.is_empty()).map(|e| div().px_3().pb_2().text_size(TYPE_MICRO).text_color(rush.danger).child(e)))
            .child(tabs)
            .child(v_flex().flex_shrink_0().border_t_1().border_color(rush.hair).px_2().pt_1().pb_2().child(section_title("Pages", rush)).children(page_rows))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(rush.hair)
                    .child(div().px_2().pt_1().child(section_title("Layers", rush)))
                    .child(div().flex_1().min_h_0().child(v_flex().px_2().pb_2().children(tree).overflow_y_scrollbar())),
            )
            .into_any_element()
    }

    /// The register form: a folder and an optional name (operator only).
    pub(crate) fn render_register_form(&mut self, cancel: bool, registering: bool, cx: &mut Context<Self>) -> AnyElement {
        let has_path = !self.register_path.read(cx).value().trim().is_empty();
        v_flex()
            .w_full()
            .gap_2()
            .child(field_control(Input::new(&self.register_path)))
            .child(field_control(Input::new(&self.register_name)))
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .when(cancel, |d| {
                        d.child(
                            ghost_button("design-register-cancel")
                                .label("Cancel")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.adding = false;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        secondary_button("design-register")
                            .label("Add design file")
                            .disabled(registering || !has_path)
                            .on_click(cx.listener(|this, _, window, cx| this.register(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

fn menu_row(id: impl Into<ElementId>, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h(px(30.0))
        .px_2()
        .gap_2()
        .rounded(RADIUS_CONTROL_SM)
        .cursor_pointer()
        .text_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .hover(|d| d.bg(rush.fill))
}

fn tab(label: &'static str, selected: bool, rush: RushTheme) -> AnyElement {
    div()
        .h(px(24.0))
        .px_2()
        .flex()
        .items_center()
        .rounded(RADIUS_CONTROL_SM)
        .text_size(TYPE_MICRO)
        .font_weight(FontWeight::MEDIUM)
        .when(selected, |d| d.bg(rush.item).text_color(rush.text))
        .when(!selected, |d| d.text_color(rush.text_subtle).opacity(0.6))
        .child(label)
        .into_any_element()
}

fn section_title(title: &'static str, rush: RushTheme) -> AnyElement {
    div().h(px(32.0)).pl_1p5().flex().items_center().text_size(TYPE_MICRO).font_weight(FontWeight::SEMIBOLD).text_color(rush.text).child(title).into_any_element()
}

fn tree_row(ix: usize, row: Row, rush: RushTheme, cx: &mut Context<DesignSpaceView>) -> AnyElement {
    let caret = row.open.map(|open| {
        let key = row.key.clone();
        div()
            .id(ElementId::Name(format!("design-caret-{ix}").into()))
            .w(px(10.0))
            .flex_shrink_0()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.toggled.remove(&key) {
                    this.toggled.insert(key.clone());
                }
                cx.notify();
            }))
            .child(Icon::new(if open { KitIcon::ChevronDown } else { KitIcon::ChevronRight }).size(px(10.0)).text_color(rush.text_subtle))
    });
    let (frame, layer) = (row.frame.clone(), row.layer.clone());
    h_flex()
        .id(ElementId::Name(format!("design-layer-{ix}").into()))
        .h(px(28.0))
        .pl(px(6.0 + row.depth as f32 * 14.0))
        .pr_2()
        .gap(px(7.0))
        .rounded(RADIUS_CONTROL_SM)
        .cursor_pointer()
        .text_size(TYPE_MICRO)
        .text_color(rush.text)
        .when(row.selected, |d| d.bg(rush.accent_surface))
        .when(!row.selected, |d| d.hover(|d| d.bg(rush.fill)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.app_state.update(cx, |s, cx| {
                match &layer {
                    Some(id) => s.space_pages.design.select_layer(&frame, id),
                    None => s.space_pages.design.select_frame(Some(frame.clone())),
                }
                cx.notify();
            });
        }))
        .child(caret.map(|c| c.into_any_element()).unwrap_or_else(|| div().w(px(10.0)).flex_shrink_0().into_any_element()))
        .child(
            Icon::new(row.kind.map_or(KitIcon::Frame, layer_icon))
                .size(px(13.0))
                .flex_shrink_0()
                .text_color(if row.selected { rush.text } else { rush.text_subtle }),
        )
        .child(div().flex_1().min_w_0().truncate().when(row.kind.is_none(), |d| d.font_weight(FontWeight::SEMIBOLD)).child(row.label))
        .into_any_element()
}
