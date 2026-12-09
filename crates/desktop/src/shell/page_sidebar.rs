//! Collapsible page sidebars (DESIGN.md › Shell): ⌘\ or the sidebar button hides and shows a
//! page's sidebar. While it is hidden the `canvas` work area runs to the rail and leaves a
//! small `chrome` notch at its top left, under the traffic lights' centre line, holding the
//! sidebar button and the page's search. The notch is a hole in the work area, never `chrome`
//! painted over it, so the window's vibrancy shows through it as it does through the rail.

use gpui::{
    AnyElement, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, SharedString, Styled as _, Window, canvas, div, point, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::app_menu::ToggleSidebar;
use crate::shell::{
    WINDOW_HEADER_HEIGHT, clear_lights_beside_rail, lights_padding, rail, window_drag,
};
use crate::state::NavSection;
use crate::theme::{RADIUS_SM, RADIUS_WORK, RushTheme, icon_button};

/// A notch button: the 28px square icon button of the page header rows.
const NOTCH_BUTTON: Pixels = px(28.0);
const NOTCH_GAP: Pixels = px(4.0);
/// Room after the last notch button before the notch's rounded corner.
const NOTCH_TRAIL: Pixels = px(12.0);

/// Which pages have their sidebar hidden. Kept for the session only, like other panel state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSidebars {
    collapsed: Vec<NavSection>,
}

impl Default for PageSidebars {
    fn default() -> Self {
        Self {
            collapsed: vec![NavSection::Spaces],
        }
    }
}

impl PageSidebars {
    /// Pages whose sidebar collapses.
    pub fn collapsible(section: NavSection) -> bool {
        matches!(
            section,
            NavSection::Board | NavSection::Brain | NavSection::Spaces
        )
    }

    pub fn is_collapsed(&self, section: NavSection) -> bool {
        self.collapsed.contains(&section)
    }

    /// Hides or shows `section`'s sidebar; a page without a collapsible one is left alone.
    /// Returns whether anything changed.
    pub fn toggle(&mut self, section: NavSection) -> bool {
        if !Self::collapsible(section) {
            return false;
        }
        match self.collapsed.iter().position(|s| *s == section) {
            Some(index) => {
                self.collapsed.remove(index);
            }
            None => self.collapsed.push(section),
        }
        true
    }
}

/// Width of the collapsed notch holding `buttons` notch buttons after the traffic lights.
pub fn notch_width(buttons: usize) -> Pixels {
    notch_width_for(buttons, false)
}

/// [`notch_width`] for the current window mode (no traffic-light clearance in full screen).
pub fn notch_width_for(buttons: usize, fullscreen: bool) -> Pixels {
    let count = buttons.max(1) as f32;
    lights_padding(px(12.0), rail::RAIL_WIDTH, fullscreen)
        + NOTCH_BUTTON * count
        + NOTCH_GAP * (count - 1.0)
        + NOTCH_TRAIL
}

/// A 28px header icon button (sidebar header band and notch), like Home's sidebar actions.
pub fn header_icon_button(
    id: impl Into<gpui::ElementId>,
    icon: KitIcon,
    tooltip: impl Into<SharedString>,
) -> gpui_component::button::Button {
    icon_button(id)
        .w(NOTCH_BUTTON)
        .h(NOTCH_BUTTON)
        .p_0()
        .rounded(RADIUS_SM)
        .tooltip(tooltip)
        .child(Icon::new(icon).size(px(16.0)))
}

/// The sidebar button: hides the sidebar from its header band, shows it from the notch. It
/// sends the same action as ⌘\, so the shell decides which page it applies to.
pub fn sidebar_toggle(id: &'static str, collapsed: bool) -> gpui_component::button::Button {
    let tooltip = if collapsed {
        "Show sidebar"
    } else {
        "Hide sidebar"
    };
    header_icon_button(id, KitIcon::PanelLeft, tooltip).on_click(|_, window, cx| {
        window.dispatch_action(Box::new(ToggleSidebar), cx);
    })
}

/// The top band of a page sidebar: drags the window and holds the sidebar button just past the
/// traffic lights, where the notch keeps it when the sidebar is hidden.
pub fn sidebar_header(id: &'static str, window: &Window) -> AnyElement {
    sidebar_header_with(id, Vec::new(), window)
}

/// [`sidebar_header`] with header buttons (such as the page's search) at its right end.
pub fn sidebar_header_with(
    id: &'static str,
    trailing: Vec<AnyElement>,
    window: &Window,
) -> AnyElement {
    window_drag(h_flex().id(id))
        .w_full()
        .h(WINDOW_HEADER_HEIGHT)
        .flex_shrink_0()
        .pl(clear_lights_beside_rail(px(12.0), window))
        .pr_2()
        .gap(NOTCH_GAP)
        .items_center()
        .child(sidebar_toggle("page-sidebar-hide", false))
        .child(div().flex_1())
        .children(trailing)
        .into_any_element()
}

/// A page with a collapsible sidebar. Shown, the sidebar sits on the `chrome` frame beside a
/// `canvas` work area with rounded left corners. Hidden, the work area takes the width and
/// keeps the notch at its top left with `notch_buttons` (the sidebar button first); the page's
/// header row should then start after [`notch_width_for`].
pub fn collapsible_page(
    id: &'static str,
    collapsed: bool,
    sidebar: impl FnOnce() -> AnyElement,
    notch_buttons: Vec<AnyElement>,
    content: AnyElement,
    rush: RushTheme,
    window: &Window,
) -> AnyElement {
    if !collapsed {
        return h_flex()
            .size_full()
            .child(sidebar())
            .child(
                rush.work_panel(div())
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(content),
            )
            .into_any_element();
    }

    let fullscreen = window.is_fullscreen();
    let width = notch_width_for(notch_buttons.len(), fullscreen);
    let shadow = || {
        div()
            .absolute()
            .inset_0()
            .rounded_tl(RADIUS_WORK)
            .rounded_bl(RADIUS_WORK)
            .shadow(rush.shadow_panel())
    };
    div()
        .relative()
        .size_full()
        .child(shadow().top(WINDOW_HEADER_HEIGHT))
        .child(shadow().left(width))
        .child(notched_canvas(width, WINDOW_HEADER_HEIGHT, rush.canvas))
        .child(
            v_flex()
                .relative()
                .size_full()
                .overflow_hidden()
                .child(content),
        )
        .child(
            window_drag(h_flex().id(id))
                .absolute()
                .top_0()
                .left_0()
                .w(width)
                .h(WINDOW_HEADER_HEIGHT)
                .pl(clear_lights_beside_rail(px(12.0), window))
                .gap(NOTCH_GAP)
                .items_center()
                .children(notch_buttons),
        )
        .into_any_element()
}

/// The work area's `canvas` with the notch cut out of its top left: rounded where the work
/// area meets `chrome` (the left corners, the corner under the notch and the one beside it)
/// and where the notch meets the work area.
fn notched_canvas(notch_w: Pixels, notch_h: Pixels, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window: &mut Window, _| {
            let r = RADIUS_WORK;
            let radii = point(r, r);
            let o = bounds.origin;
            let (w, h) = (bounds.size.width, bounds.size.height);
            if w < notch_w + r * 2.0 || h < notch_h + r * 2.0 {
                window.paint_quad(gpui::fill(bounds, color));
                return;
            }
            let at = |x: Pixels, y: Pixels| point(o.x + x, o.y + y);
            let zero = px(0.0);
            let mut path = PathBuilder::fill();
            // Clockwise from the top edge beside the notch.
            path.move_to(at(notch_w + r, zero));
            path.line_to(at(w, zero));
            path.line_to(at(w, h));
            path.line_to(at(r, h));
            path.arc_to(radii, zero, false, true, at(zero, h - r));
            path.line_to(at(zero, notch_h + r));
            path.arc_to(radii, zero, false, true, at(r, notch_h));
            path.line_to(at(notch_w - r, notch_h));
            // The notch's own rounded corner turns the other way.
            path.arc_to(radii, zero, false, false, at(notch_w, notch_h - r));
            path.line_to(at(notch_w, r));
            path.arc_to(radii, zero, false, true, at(notch_w + r, zero));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: ⌘\ on one page hides another page's sidebar, a second press does not
    // bring it back, or a page without a collapsible sidebar records a hidden one.
    #[test]
    fn each_page_keeps_its_own_collapsed_sidebar() {
        let mut sidebars = PageSidebars::default();
        assert!(sidebars.is_collapsed(NavSection::Spaces));
        assert!(sidebars.toggle(NavSection::Spaces));
        assert!(!sidebars.is_collapsed(NavSection::Spaces));
        assert!(sidebars.toggle(NavSection::Board));
        assert!(sidebars.is_collapsed(NavSection::Board));
        assert!(!sidebars.is_collapsed(NavSection::Brain));
        assert!(sidebars.toggle(NavSection::Brain));
        assert!(sidebars.is_collapsed(NavSection::Brain));
        assert!(sidebars.toggle(NavSection::Brain));

        assert!(!sidebars.toggle(NavSection::Channels));
        assert!(!sidebars.is_collapsed(NavSection::Channels));

        assert!(sidebars.toggle(NavSection::Board));
        assert!(!sidebars.is_collapsed(NavSection::Board));
    }

    // Failure case: the notch's first button runs under the traffic lights or the notch is
    // too narrow for its buttons.
    #[test]
    fn the_notch_fits_its_buttons_past_the_lights() {
        assert_eq!(notch_width(2), px(44.0 + 28.0 + 4.0 + 28.0 + 12.0));
        assert_eq!(
            notch_width_for(2, true),
            px(12.0 + 28.0 + 4.0 + 28.0 + 12.0)
        );
        assert!(notch_width(1) >= crate::shell::LIGHTS_INSET + NOTCH_BUTTON);
    }
}
