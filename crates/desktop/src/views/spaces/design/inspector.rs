//! The inspector: who is in the file, the Design/Prototype tabs with the zoom, and the
//! selection's Position, Layout, Appearance, Fill and Stroke. It only reads.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Icon, Sizable as _, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{DesignSpaceView, Menu};
use crate::models::space_design::{LayerProps, ZOOM_LEVELS};
use crate::theme::{RADIUS_CONTROL_SM, RADIUS_MD, RADIUS_XS, RushTheme, TYPE_MICRO, ghost_button, icon_button, secondary_button};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::spaces::mission_feed::find_agent;

fn format_value(value: Option<f64>) -> String {
    value.map_or_else(|| "–".to_owned(), |v| ((v * 100.0).round() / 100.0).to_string())
}

/// A paint the swatch can show: `#rgb`, `#rrggbb` or `#rrggbbaa`.
#[allow(clippy::disallowed_methods)] // Arbitrary design-frame swatch hex preview.
fn swatch(paint: &str) -> Option<gpui::Hsla> {
    let hex = paint.trim().strip_prefix('#')?;
    let full = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect::<String>() + "ff",
        6 => format!("{hex}ff"),
        8 => hex.to_owned(),
        _ => return None,
    };
    u32::from_str_radix(&full, 16).ok().map(|v| gpui::rgba(v).into())
}

impl DesignSpaceView {
    pub(crate) fn render_inspector(&mut self, main: &str, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (zoom, target, agents) = {
            let state = self.app_state.read(cx);
            let page = &state.space_pages.design;
            (page.zoom(), page.target(), state.agents.clone())
        };
        let percent = |z: f64| format!("{}%", (z * 100.0).round());

        let menu = (self.menu == Some(Menu::Zoom)).then(|| {
            v_flex()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu_outside(cx)))
                .w(px(96.0))
                .p_1()
                .rounded(RADIUS_MD)
                .border_1()
                .border_color(rush.hair)
                .bg(rush.raised)
                .shadow(rush.shadow_float())
                .children(ZOOM_LEVELS.iter().map(|&level| {
                    div()
                        .id(SharedString::from(format!("design-zoom-{}", (level * 100.0).round())))
                        .h(px(28.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(RADIUS_CONTROL_SM)
                        .cursor_pointer()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text)
                        .when(level == zoom, |d| d.bg(rush.fill))
                        .hover(|d| d.bg(rush.fill))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.app_state.update(cx, |s, cx| {
                                s.space_pages.design.zoom = level;
                                cx.notify();
                            });
                        }))
                        .child(percent(level))
                }))
        });

        let people = crate::shell::window_drag(h_flex().id("design-people-row"))
            .h(px(52.0))
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .child(div().id("design-people").tooltip({
                let tip = SharedString::from(main.to_owned());
                move |window, cx| Tooltip::new(tip.clone()).build(window, cx)
            }).child(render_bot_avatar(find_agent(&agents, "main"), "main", 22.0, cx)))
            .child(div().ml_auto().child(icon_button("design-present").icon(Icon::new(KitIcon::Play)).xsmall().disabled(true).tooltip("Present")))
            .child(secondary_button("design-share").label("Share").small().disabled(true));

        let tabs = h_flex()
            .h(px(36.0))
            .flex_shrink_0()
            .px(px(10.0))
            .gap_0p5()
            .child(tab("Design", true, rush))
            .child(tab("Prototype", false, rush))
            .child(
                div()
                    .ml_auto()
                    .relative()
                    .child(
                        ghost_button("design-zoom")
                            .xsmall()
                            .child(h_flex().gap_1().child(percent(zoom)).child(Icon::new(KitIcon::ChevronDown).size(px(12.0))))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Zoom, cx))),
                    )
                    .children(menu.map(|m| div().absolute().top(px(28.0)).right_0().child(gpui::deferred(gpui::anchored().snap_to_window_with_margin(px(8.0)).child(m)).with_priority(1)))),
            );

        let body = match target {
            Some((_, props)) => sections(&props, rush),
            None => vec![
                div()
                    .border_t_1()
                    .border_color(rush.hair)
                    .p_3()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child("Select a frame or a layer to see its properties.")
                    .into_any_element(),
            ],
        };

        v_flex().flex_shrink_0().child(people).child(tabs).children(body).into_any_element()
    }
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

fn sections(props: &LayerProps, rush: RushTheme) -> Vec<AnyElement> {
    let opacity = props.opacity.map_or_else(|| "100%".to_owned(), |o| format!("{}%", (o * 100.0).round()));
    vec![
        section("Position", None, rush, vec![grid(vec![prop("X", format_value(props.x), rush), prop("Y", format_value(props.y), rush)], None)]),
        section(
            "Layout",
            None,
            rush,
            vec![grid(
                vec![prop("W", format_value(props.width), rush), prop("H", format_value(props.height), rush)],
                Some(Icon::new(KitIcon::Lock).size(px(13.0)).text_color(rush.text_subtle).into_any_element()),
            )],
        ),
        section(
            "Appearance",
            Some(KitIcon::Eye),
            rush,
            vec![grid(vec![prop_icon(KitIcon::Contrast, opacity, rush), prop_icon(KitIcon::SquareRoundCorner, format_value(Some(props.radius.unwrap_or(0.0))), rush)], None)],
        ),
        section("Fill", Some(KitIcon::Plus), rush, props.fill.iter().map(|p| paint_row(p, rush)).collect()),
        section("Stroke", Some(KitIcon::Plus), rush, props.stroke.iter().map(|p| paint_row(p, rush)).collect()),
    ]
}

fn section(title: &'static str, action: Option<KitIcon>, rush: RushTheme, rows: Vec<AnyElement>) -> AnyElement {
    v_flex()
        .border_t_1()
        .border_color(rush.hair)
        .px_3()
        .pt_0p5()
        .pb(px(if title == "Stroke" { 2.0 } else { 10.0 }))
        .gap_1p5()
        .child(
            h_flex()
                .h(px(32.0))
                .mb(px(-4.0))
                .text_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title)
                .children(action.map(|icon| div().ml_auto().size(px(22.0)).flex().items_center().justify_center().child(Icon::new(icon).size(px(13.0)).text_color(rush.icon)))),
        )
        .children(rows)
        .into_any_element()
}

fn grid(cells: Vec<AnyElement>, trailing: Option<AnyElement>) -> AnyElement {
    h_flex()
        .gap_1p5()
        .children(cells.into_iter().map(|c| div().flex_1().min_w_0().child(c)))
        .child(div().w(px(24.0)).flex_shrink_0().flex().justify_center().children(trailing))
        .into_any_element()
}

fn prop(glyph: &str, value: String, rush: RushTheme) -> AnyElement {
    prop_cell(div().w(px(11.0)).flex_shrink_0().text_center().text_color(rush.text_subtle).child(glyph.to_owned()).into_any_element(), value, rush)
}

fn prop_icon(icon: KitIcon, value: String, rush: RushTheme) -> AnyElement {
    prop_cell(
        div()
            .w(px(11.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(Icon::new(icon).size(px(11.0)).text_color(rush.text_subtle))
            .into_any_element(),
        value,
        rush,
    )
}

fn prop_cell(leading: AnyElement, value: String, rush: RushTheme) -> AnyElement {
    h_flex()
        .h(px(26.0))
        .px_2()
        .gap(px(7.0))
        .rounded(RADIUS_CONTROL_SM)
        .bg(rush.item)
        .text_size(TYPE_MICRO)
        .text_color(rush.text)
        .child(leading)
        .child(div().min_w_0().truncate().child(value))
        .into_any_element()
}

fn paint_row(paint: &str, rush: RushTheme) -> AnyElement {
    let color = (!paint.starts_with("url(") && paint != "none").then(|| swatch(paint)).flatten();
    h_flex()
        .gap_1p5()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .h(px(26.0))
                .px_2()
                .gap(px(7.0))
                .rounded(RADIUS_CONTROL_SM)
                .bg(rush.item)
                .text_size(TYPE_MICRO)
                .text_color(rush.text)
                .child(div().size(px(16.0)).ml(px(-3.0)).flex_shrink_0().rounded(RADIUS_XS).border_1().border_color(rush.hair).when_some(color, |d, c| d.bg(c)))
                .child(div().min_w_0().truncate().font(crate::fonts::mono_font(FontWeight::NORMAL)).child(paint.to_owned())),
        )
        .child(div().w(px(24.0)).flex_shrink_0())
        .into_any_element()
}
