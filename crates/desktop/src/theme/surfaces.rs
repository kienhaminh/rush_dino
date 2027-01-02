use gpui::{
    AnyElement, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, v_flex};

use super::palette::RushTheme;
use super::tokens::{
    CONTROL_HEIGHT, ICON_LG, ICON_MD, RADIUS_LG, RADIUS_MD, RADIUS_SHEET, RADIUS_SM, TYPE_BODY,
    TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, TypeScale as _,
};
use super::{SmoothDiv, SmoothHoverExt as _};

// ---------------------------------------------------------------------------
// Shared UI primitives. They live here because `theme` is the
// only crate-visible module shared by chat, settings and spaces; they belong in
// a `crate::render` module once one exists.
// ---------------------------------------------------------------------------

/// Outer content inset on each side of the work area, below any fixed toolbar.
pub fn page_content_padding(window: &Window) -> Pixels {
    if window.viewport_size().width < px(1100.0) {
        px(16.0)
    } else {
        px(24.0)
    }
}

/// The title of a page or a panel in its header row: text alone, never on a capsule.
pub fn toolbar_title<T: Styled>(element: T) -> T {
    element
        .type_size(TYPE_HEADLINE)
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Standalone page titles above a reading or settings column.
pub fn page_title<T: Styled>(element: T) -> T {
    element
        .font_family(crate::platform::fonts::DISPLAY_FONT_FAMILY)
        .type_size(TYPE_TITLE)
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Headings introducing a group of related items.
pub fn section_heading<T: Styled>(element: T) -> T {
    element
        .type_size(TYPE_SECONDARY)
        .font_weight(gpui::FontWeight::SEMIBOLD)
}

/// Height of list and palette rows.
pub const LIST_ROW_HEIGHT: Pixels = px(40.0);

/// Dialog surface: `surfaceRaised` (the crate paints `canvas`). Use with [`dialog_entrance`].
pub fn dialog_surface<T: Styled>(dialog: T, rush: &RushTheme) -> T {
    dialog
        .bg(rush.raised)
        .border_color(rush.float_ring())
        .rounded(RADIUS_SHEET)
}

/// Floating layer (menu, hover card, note): `lg` corners on `surfaceRaised` with `shadowFloat`.
pub fn floating_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    surface
        .rounded(RADIUS_LG)
        .bg(rush.raised)
        .shadow(rush.shadow_float())
}

/// [`floating_surface`] with the wider corner of a sheet that holds controls ([`RADIUS_SHEET`]).
pub fn sheet_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    floating_surface(surface, rush).rounded(RADIUS_SHEET)
}

/// [`floating_surface`] for one row of tools or words.
pub fn capsule_surface<T: Styled>(surface: T, rush: &RushTheme) -> T {
    floating_surface(surface, rush).rounded(RADIUS_LG)
}

/// Navigation uses a single selection fill. Keep inactive destinations quieter than the page.
pub fn sidebar_row(id: impl Into<ElementId>, selected: bool, rush: &RushTheme) -> SmoothDiv {
    let rush = *rush;
    h_flex()
        .id(id)
        .w_full()
        .h(px(32.0))
        .flex_shrink_0()
        .px_2()
        .gap_2()
        .items_center()
        .rounded(RADIUS_MD)
        .cursor_pointer()
        .type_size(TYPE_BODY)
        .text_color(rush.text_muted)
        .when(selected, |row| {
            row.bg(rush.selection)
                .text_color(rush.text)
                .font_weight(gpui::FontWeight::MEDIUM)
        })
        .smooth()
        .transition_bg()
        .transition_text()
        .when(!selected, |row| {
            row.hover_bg(rush.fill)
                .hover_text(rush.text)
                .active_bg(rush.selection)
        })
}

/// The icon that leads a [`sidebar_row`]. It stays neutral: the row's fill says which is open.
pub fn sidebar_icon(icon: impl Into<Icon>, rush: &RushTheme) -> Icon {
    icon.into()
        .size(ICON_LG)
        .flex_shrink_0()
        .text_color(rush.icon)
}

/// Section label above a list: Secondary 13/18, `textSubtle`.
pub fn section_label(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    section_heading(div())
        .text_color(rush.text_subtle)
        .child(text.into())
}

/// Separate substantial records only. A single property needs no rule.
pub fn detail_list(rows: impl IntoIterator<Item = AnyElement>, rush: &RushTheme) -> Div {
    v_flex()
        .w_full()
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(rush.hair))
                .child(row)
        }))
}

/// Space beside the rows of [`grouped_rows`].
pub const GROUP_INSET: Pixels = px(14.0);

/// Rows of settings that belong together, on one quiet sheet with a hairline between them, as
/// System Settings has them. The heading stands above it, a note below.
pub fn grouped_rows(rows: impl IntoIterator<Item = AnyElement>, rush: &RushTheme) -> Div {
    v_flex()
        .w_full()
        .px(GROUP_INSET)
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .children(rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .w_full()
                .when(index > 0, |row| row.border_t_1().border_color(rush.hair))
                .child(row)
        }))
}

pub fn detail_heading(label: impl Into<SharedString>, rush: &RushTheme) -> Div {
    section_heading(div())
        .text_color(rush.text)
        .child(label.into())
}

/// Where the part a [`disclosure_row`] opens starts: under the row's label, past its chevron.
pub const DISCLOSURE_INSET: Pixels = px(22.0);

/// The chevron of a [`disclosure_row`]: right while closed, down while open.
pub fn disclosure_icon(open: bool) -> gpui_kit_assets::IconName {
    if open {
        gpui_kit_assets::IconName::ChevronDown
    } else {
        gpui_kit_assets::IconName::ChevronRight
    }
}

/// A part shown on demand (a list, a long text, a form used now and then): a chevron, what the
/// part holds, and on the right its sum in a few words ("1 of 3 failing"). A click opens it
/// under the row at [`DISCLOSURE_INSET`]. The chevron and label line up with the text above;
/// the hover fill reaches 8px past both edges, so put rows in a column that stretches them.
pub fn disclosure_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    summary: impl IntoElement,
    open: bool,
    rush: &RushTheme,
) -> SmoothDiv {
    h_flex()
        .id(id)
        .h(CONTROL_HEIGHT)
        .ml(px(-8.0))
        .mr(px(-8.0))
        .px(px(8.0))
        .gap_2()
        .items_center()
        .rounded(RADIUS_SM)
        .cursor_pointer()
        .child(
            Icon::new(disclosure_icon(open))
                .size(ICON_MD)
                .flex_shrink_0()
                .text_color(rush.icon),
        )
        .child(
            // A label takes what it needs before the sum does, and ends in an ellipsis past that.
            div()
                .min_w_0()
                .truncate()
                .type_size(TYPE_SECONDARY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(label.into()),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .justify_end()
                .gap_1p5()
                .items_center()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(summary),
        )
        .smooth()
        .transition_bg()
        .hover_bg(rush.fill)
        .active_bg(rush.selection)
}

/// A flat row with space for a leading icon, text and trailing controls.
pub fn list_row() -> Div {
    h_flex()
        .w_full()
        .min_h(LIST_ROW_HEIGHT)
        .py_2p5()
        .gap_3()
        .items_center()
}

/// A list row that opens beside its list: `selection` behind the open one, `fill` under the
/// pointer. The fill alone says which one is open, so rows carry no marker of their own.
pub fn pick_row(row: gpui::Stateful<Div>, selected: bool, rush: &RushTheme) -> SmoothDiv {
    let hover = rush.fill;
    row.rounded(RADIUS_MD)
        .cursor_pointer()
        .bg(if selected {
            rush.selection
        } else {
            gpui::transparent_black()
        })
        .smooth()
        .transition_bg()
        .when(!selected, |row| row.hover_bg(hover))
        .active_bg(rush.selection)
}

/// Where a list row's name starts when a logo leads it: past the [`ICON_TILE`] logo and the
/// row's 12px gap.
pub const ROW_NAME_INSET: Pixels = px(32.0);

/// More of a list row under it, in the same item with no divider: an opened row's details, or
/// the one value the row takes in place (a code to paste back). It starts where the row's name
/// does. A field never goes in a row of its own: [`detail_list`] would rule it off like an item.
pub fn row_body() -> Div {
    v_flex().w_full().pl(ROW_NAME_INSET).pb_3()
}

/// Read-only property in a detail list.
pub fn kv_row(label: impl Into<SharedString>, value: impl IntoElement, rush: &RushTheme) -> Div {
    h_flex()
        .w_full()
        .min_h(LIST_ROW_HEIGHT)
        .items_center()
        .justify_between()
        .gap_2()
        .text_size(TYPE_SECONDARY)
        .child(div().flex_shrink_0().child(label.into()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rush.text_muted)
                .child(value),
        )
}

/// Independent secondary facts or metrics separated by horizontal spacing instead of inline
/// separator punctuation. Empty or whitespace-only entries are dropped so callers never show an
/// orphaned gap or placeholder.
pub fn meta_row(
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    rush: &RushTheme,
) -> Option<Div> {
    let entries: Vec<SharedString> = items
        .into_iter()
        .map(Into::into)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if entries.is_empty() {
        return None;
    }
    Some(
        h_flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .children(entries.into_iter().map(|item| div().child(item))),
    )
}
