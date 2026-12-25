//! A part of a chat that can be wider than the chat: a table, a diagram. It scrolls sideways in
//! place, fades out on the side that holds more, and shows a scrollbar under it all the time, so
//! it says that it goes on before anyone tries.

use gpui::{
    App, Bounds, Div, ElementId, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};

use super::{MESSAGE_GROUP, RushTheme};

/// How far the fade at a cut-off side reaches in.
const EDGE_FADE: Pixels = px(28.0);
/// Room a scrollbar takes beside what it scrolls.
pub(super) const SCROLLBAR_ROOM: Pixels = px(14.0);

/// What such a part keeps between frames: how far it is scrolled, how wide a part of it shows,
/// and how much more there is.
#[derive(Default)]
pub(super) struct SideScroll {
    pub(super) handle: ScrollHandle,
    shown: Pixels,
    pub(super) room: Point<Pixels>,
}

/// Whether a part scrolled sideways by `offset` (0 at rest, negative once scrolled) out of
/// `room` holds more on its left and on its right.
pub(super) fn more_beside(offset: Pixels, room: Pixels) -> (bool, bool) {
    let scrolled = -offset;
    (scrolled >= px(1.0), room - scrolled >= px(1.0))
}

/// How much a part of the page that scrolls down in its place still holds below, up to what
/// [`fade_below`] reaches.
pub fn left_below(handle: &ScrollHandle) -> Pixels {
    let left = handle.max_offset().y + handle.offset().y;
    left.clamp(px(0.0), EDGE_FADE).round()
}

/// Keeps `state` up to date once its scrolling part has been laid out, and draws again when the
/// room to scroll or the part that shows has changed.
pub(super) fn measure(
    state: Entity<SideScroll>,
) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        let changed = state.update(cx, |scroll, _| {
            let shown = bounds.first().map_or(px(0.0), |b| b.size.width);
            let room = scroll.handle.max_offset();
            let moved = |a: Pixels, b: Pixels| (a - b).abs() >= px(1.0);
            let changed = moved(scroll.shown, shown)
                || moved(scroll.room.x, room.x)
                || moved(scroll.room.y, room.y);
            scroll.shown = shown;
            scroll.room = room;
            changed
        });
        if changed {
            let state = state.clone();
            window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
        }
    }
}

/// Paints `d` with what the part sits on, through `paint`: `surface`, or the page and the tint
/// it takes under the pointer.
pub(super) fn on_surface(
    d: Div,
    surface: Option<Hsla>,
    rush: &RushTheme,
    paint: impl Fn(Hsla) -> gpui::Background,
) -> Div {
    let hovered = paint(rush.canvas.blend(rush.message_hover()));
    d.bg(paint(surface.unwrap_or(rush.canvas)))
        .when(surface.is_none(), |d| {
            d.group_hover(MESSAGE_GROUP, move |s| s.bg(hovered))
        })
}

/// From `surface` to clear, `angle` degrees round from upwards.
#[allow(clippy::disallowed_methods)] // The one fade at a cut-off side; pages take it from here.
fn clearing(angle: f32, surface: Hsla) -> gpui::Background {
    gpui::linear_gradient(
        angle,
        gpui::linear_color_stop(surface, 0.0),
        gpui::linear_color_stop(surface.opacity(0.0), 1.0),
    )
}

/// A fade towards the side that holds more.
pub(super) fn fade(left: bool, surface: Option<Hsla>, rush: &RushTheme) -> Div {
    let angle = if left { 90.0 } else { 270.0 };
    on_surface(div().w(EDGE_FADE), surface, rush, |surface| {
        clearing(angle, surface)
    })
}

/// A fade over the bottom edge of a part of the page that scrolls down in its place and goes on
/// below ([`left_below`]). It is no taller than what is left, so the last line reads clear, or
/// than the room that is kept free there for a box that floats over the page.
pub fn fade_below(left: Pixels, rush: &RushTheme) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(left)
        .bg(clearing(0.0, rush.canvas))
}

/// [`fade`], laid over a part's side above its scrollbar.
pub(super) fn side_fade(left: bool, surface: Option<Hsla>, rush: &RushTheme) -> Div {
    fade(left, surface, rush)
        .absolute()
        .top_0()
        .bottom(SCROLLBAR_ROOM)
        .map(|d| if left { d.left_0() } else { d.right_0() })
        .debug_selector(move || format!("more-{}", if left { "left" } else { "right" }))
}

/// A part that scrolls sideways once it is wider than its place. Made before its content, which
/// may depend on how much of it shows.
pub struct Sideways {
    id: ElementId,
    state: Entity<SideScroll>,
    handle: ScrollHandle,
    shown: Pixels,
    room: Pixels,
}

impl Sideways {
    pub fn new(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        let id = id.into();
        let state =
            window.use_keyed_state((id.clone(), "sideways"), cx, |_, _| SideScroll::default());
        let scroll = state.read(cx);
        let (handle, shown, room) = (scroll.handle.clone(), scroll.shown, scroll.room.x);
        Self {
            id,
            state,
            handle,
            shown,
            room,
        }
    }

    /// How wide a part of it shows, once it has been laid out.
    pub fn shown(&self) -> Option<Pixels> {
        (self.shown > px(0.0)).then_some(self.shown)
    }

    /// Whether it holds more on its right.
    pub fn more_right(&self) -> bool {
        more_beside(self.handle.offset().x, self.room).1
    }

    /// Draws `content`, with the scrollbar under it when it is `wide`. `surface` is what it sits
    /// on, `None` on the page, whose message row tints under the pointer.
    pub fn show(
        self,
        content: impl IntoElement,
        wide: bool,
        surface: Option<Hsla>,
        rush: &RushTheme,
    ) -> Div {
        let (more_left, more_right) = more_beside(self.handle.offset().x, self.room);
        div()
            .relative()
            .max_w_full()
            .min_w_0()
            .on_children_prepainted(measure(self.state))
            .child(
                div()
                    .id(self.id.clone())
                    .w_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.handle)
                    .when(wide, |d| d.pb(SCROLLBAR_ROOM))
                    .child(content),
            )
            .when(more_left, |d| d.child(side_fade(true, surface, rush)))
            .when(more_right, |d| d.child(side_fade(false, surface, rush)))
            .when(wide, |d| {
                d.child(
                    div().absolute().inset_0().child(
                        Scrollbar::horizontal(&self.handle)
                            .id((self.id, "scrollbar"))
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                )
            })
    }
}
