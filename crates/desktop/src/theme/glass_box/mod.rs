//! A box that floats over a page it lets shine through: the chat box. Glass lies in front of all
//! that gpui draws in a window, so on a Mac with glass a sheet of the system's, cut to the shape of
//! the box, lies over the page, and the box is drawn once more on top of it, in a clear window of
//! its own. The box in the page stays where it is, unseen, and goes on taking the mouse, the keys
//! and the words, so nothing about writing depends on the glass. While something covers or moves
//! the box, and wherever there is no glass, the one in the page is seen, on its opaque face.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity,
    Focusable as _, Global, IntoElement, MouseMoveEvent, ParentElement as _, Pixels, PlatformInput,
    Point, Render, RenderOnce, SharedString, Size, Styled as _, Subscription, Task, WeakEntity,
    Window, WindowId, canvas, div, fill, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::WindowExt as _;
use gpui_component::{ActiveTheme as _, input::TextareaState};

use super::placed::placed;
use super::{ActiveRushTheme as _, CARET_BLINK, GLASS_BOX_REST, TYPE_BODY, TypeScale as _};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as system;

#[cfg(not(target_os = "macos"))]
mod elsewhere;
#[cfg(not(target_os = "macos"))]
use elsewhere as system;

#[cfg(test)]
mod tests;

/// The box in the page: `view`, with the field of it that is written in.
#[derive(IntoElement)]
pub struct GlassBox {
    id: SharedString,
    view: AnyView,
    field: Entity<TextareaState>,
    covered: bool,
}

impl GlassBox {
    pub fn new(
        id: impl Into<SharedString>,
        view: impl Into<AnyView>,
        field: &Entity<TextareaState>,
    ) -> Self {
        Self {
            id: id.into(),
            view: view.into(),
            field: field.clone(),
            covered: false,
        }
    }

    /// Whether something of the page's own lies over the box. Dialogs and sheets are seen to here.
    pub fn covered(mut self, covered: bool) -> Self {
        self.covered = covered;
        self
    }
}

impl RenderOnce for GlassBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            view,
            field,
            covered,
        } = self;
        let in_page = div().relative().w_full().child(view.clone());
        // Without the state that is kept for it, the clear window goes.
        if !system::has_glass(cx) {
            return in_page;
        }
        let covered = covered || window.has_active_dialog(cx) || window.has_active_sheet(cx);
        let stand = window.use_keyed_state(id, cx, |_, cx| {
            cx.on_release(Stand::leave).detach();
            Stand::default()
        });
        let up = stand.read(cx).up && !covered;
        let typing = field.focus_handle(cx).is_focused(window) && window.is_window_active();
        in_page.when(up, |seen| seen.opacity(0.0)).child(
            canvas(
                {
                    let stand = stand.clone();
                    move |place, window, cx| {
                        let now = Seen {
                            place,
                            room: window.viewport_size(),
                            covered,
                            typing,
                        };
                        stand.update(cx, |stand, cx| stand.follow(now, view, field, window, cx));
                    }
                },
                move |_, (), window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase.capture() {
                            tell(&stand, event, cx);
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }
}

/// What the page last showed of the box.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    place: Bounds<Pixels>,
    /// The page's own size.
    room: Size<Pixels>,
    covered: bool,
    /// The keys go to the box.
    typing: bool,
}

impl Seen {
    /// The page changed around the box. A box that only grows with its lines stays on the glass.
    fn stirred(&self, was: &Self) -> bool {
        let apart = |a: Pixels, b: Pixels| (a - b).abs() > px(0.5);
        self.covered != was.covered
            || self.room != was.room
            || apart(self.place.left(), was.place.left())
            || apart(self.place.right(), was.place.right())
            || apart(self.place.bottom(), was.place.bottom())
    }
}

/// What the page keeps of its box from one frame to the next.
#[derive(Default)]
struct Stand {
    pane: Option<(AnyWindowHandle, Entity<Pane>)>,
    seen: Option<Seen>,
    /// The box on the glass is the one that is seen.
    up: bool,
    /// Runs while the page comes to rest.
    rest: Option<Task<()>>,
}

impl Stand {
    /// Called as the page lays itself out, when nothing can be notified yet.
    fn follow(
        &mut self,
        now: Seen,
        view: AnyView,
        field: Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was = self.seen.replace(now);
        if was.is_none_or(|was| now.stirred(&was)) {
            return self.step_down(now, window, cx);
        }
        if now.covered || self.rest.is_some() {
            return;
        }
        let Some((handle, pane)) = &self.pane else {
            let stand = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                open(&stand, now, view, field, window, cx);
            });
            return;
        };
        let (handle, pane) = (*handle, pane.clone());
        // The field lays itself out by who has the keys, and must do so alike in both windows.
        let keys = field.focus_handle(cx);
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                match (now.typing, keys.is_focused(window)) {
                    (true, false) => keys.focus(window, cx),
                    (false, true) => window.blur(cx),
                    _ => {}
                }
            });
        });
        pane.update(cx, |pane, cx| pane.follow(now, view, field, cx));
        if !self.up {
            // The page's own box goes unseen once the other one is on the screen.
            let stand = cx.weak_entity();
            after_frames(window, 2, move |_, cx| {
                let _ = stand.update(cx, |stand, cx| {
                    let still = stand.rest.is_none() && stand.seen.is_some_and(|s| !s.covered);
                    if still && !stand.up {
                        stand.up = true;
                        cx.notify();
                    }
                });
            });
        }
    }

    /// Back to the box in the page, until the page has been at rest for a moment. That one is
    /// seen again before the other goes.
    fn step_down(&mut self, now: Seen, window: &Window, cx: &mut Context<Self>) {
        // While both are drawn they have to agree on where the box is, or each has the other drawn
        // again.
        if let Some((_, pane)) = &self.pane {
            pane.update(cx, |pane, cx| pane.go_along(now, cx));
        }
        if self.up {
            self.up = false;
            let stand = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                let _ = stand.update(cx, |_, cx| cx.notify());
            });
        }
        let stand = cx.weak_entity();
        after_frames(window, 2, move |_, cx| {
            let _ = stand.update(cx, |stand, cx| {
                let away = stand.rest.is_some() || stand.seen.is_some_and(|seen| seen.covered);
                if let Some((_, pane)) = stand.pane.as_ref().filter(|_| away) {
                    pane.update(cx, |pane, cx| pane.hide(cx));
                }
            });
        });
        self.rest = Some(cx.spawn(async move |stand, cx| {
            cx.background_executor().timer(GLASS_BOX_REST).await;
            let _ = stand.update(cx, |stand, cx| {
                stand.rest = None;
                cx.notify();
            });
        }));
    }

    /// The page went on without the box.
    fn leave(&mut self, cx: &mut App) {
        let Some((window, pane)) = self.pane.take() else {
            return;
        };
        cx.default_global::<Panes>().0.remove(&window.window_id());
        let native = pane.read(cx).native.clone();
        cx.spawn(async move |cx| {
            native.leave();
            let _ = cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()));
        })
        .detach();
    }
}

/// The pointer never reaches the clear window, so what it does over the box is told to it.
fn tell(stand: &Entity<Stand>, event: &MouseMoveEvent, cx: &mut App) {
    let stand = stand.read(cx);
    let (Some((window, _)), true, None) = (&stand.pane, stand.up, event.pressed_button) else {
        return;
    };
    let (window, event) = (*window, event.clone());
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            window.dispatch_event(PlatformInput::MouseMove(event), cx);
        });
    });
}

fn after_frames(window: &Window, frames: usize, act: impl FnOnce(&mut Window, &mut App) + 'static) {
    window.on_next_frame(move |window, cx| {
        if frames > 1 {
            after_frames(window, frames - 1, act);
        } else {
            act(window, cx);
        }
    });
}

fn open(
    stand: &WeakEntity<Stand>,
    now: Seen,
    view: AnyView,
    field: Entity<TextareaState>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(stand) = stand.upgrade() else {
        return;
    };
    if stand.read(cx).pane.is_some() {
        return;
    }
    let mut made = None;
    let opened = system::open(window, cx, |native, cx| {
        let pane = cx.new(|cx| Pane::new(native, now, view, field, cx));
        made = Some(pane.clone());
        pane.into()
    });
    let (Some(handle), Some(pane)) = (opened, made) else {
        return;
    };
    cx.default_global::<Panes>()
        .0
        .insert(handle.window_id(), pane.downgrade());
    stand.update(cx, |stand, cx| {
        stand.pane = Some((handle, pane));
        cx.notify();
    });
}

/// The boxes' clear windows.
#[derive(Default)]
struct Panes(HashMap<WindowId, WeakEntity<Pane>>);

impl Global for Panes {}

fn pane_of(window: &Window, cx: &App) -> Option<WeakEntity<Pane>> {
    cx.try_global::<Panes>()?
        .0
        .get(&window.window_handle().window_id())
        .cloned()
}

/// Whether what is being drawn is the box on its glass, not the one in the page.
pub fn on_glass_box(window: &Window, cx: &App) -> bool {
    pane_of(window, cx).is_some()
}

/// Cuts the glass to the shape of `frame`, which brings no face of its own.
pub(super) fn cut_glass(
    frame: impl IntoElement,
    corners: Pixels,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let place = Rc::new(Cell::new(Bounds::default()));
    let pane = pane_of(window, cx);
    div()
        .w_full()
        .child(placed(frame, place.clone()))
        .child(
            canvas(
                move |_, window, cx| {
                    let Some(pane) = pane.and_then(|pane| pane.upgrade()) else {
                        return;
                    };
                    pane.update(cx, |pane, cx| {
                        pane.cut(place.get(), corners, window, cx);
                    });
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_0(),
        )
        .into_any_element()
}

/// The shape of the glass, and whether it is a dark one.
type Cut = (Bounds<Pixels>, Pixels, bool);

/// What the clear window shows: the box, and what only a window with the keys draws of a field.
struct Pane {
    native: Rc<system::Native>,
    view: AnyView,
    field: Entity<TextareaState>,
    seen: Seen,
    /// The size its window has, or is taking.
    room: Size<Pixels>,
    shown: bool,
    cut: Option<Cut>,
    /// The caret shows.
    lit: bool,
    /// Where the caret was when it last began to blink.
    caret: (usize, Range<usize>),
    blink: Option<Task<()>>,
    _on_words: Subscription,
}

impl Pane {
    fn new(
        native: system::Native,
        seen: Seen,
        view: AnyView,
        field: Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _on_words = cx.observe(&field, |pane, _, cx| pane.relight(cx));
        Self {
            native: Rc::new(native),
            view,
            field,
            room: seen.room,
            seen,
            shown: false,
            cut: None,
            lit: true,
            caret: (0, 0..0),
            blink: None,
            _on_words,
        }
    }

    fn follow(
        &mut self,
        now: Seen,
        view: AnyView,
        field: Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) {
        let changed = !self.shown || self.seen != now;
        self.shown = true;
        self.view = view;
        self.field = field;
        self.seen = now;
        if self.room != now.room {
            self.room = now.room;
            self.native.cover(now.room, cx);
        }
        if changed {
            self.blink = None;
            self.relight(cx);
            cx.notify();
        }
    }

    fn go_along(&mut self, now: Seen, cx: &mut Context<Self>) {
        if self.shown && self.seen != now {
            self.seen = now;
            cx.notify();
        }
    }

    fn hide(&mut self, cx: &mut Context<Self>) {
        self.shown = false;
        self.cut = None;
        self.blink = None;
        self.native.lift(cx);
        cx.notify();
    }

    /// The glass takes the shape the box now has, with the frame that draws it.
    fn cut(
        &mut self,
        place: Bounds<Pixels>,
        corners: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let cut = (place, corners, cx.rush_theme().is_dark);
        if !self.shown || self.cut == Some(cut) {
            return;
        }
        let first = self.cut.replace(cut).is_none();
        let pane = cx.weak_entity();
        // The box may have left its glass by then.
        let lay = move |cx: &mut App| {
            let _ = pane.update(cx, |pane, cx| {
                if pane.cut.is_some() {
                    pane.native.cut(place, corners, pane.room, cut.2, cx);
                }
            });
        };
        if first {
            return cx.defer(lay);
        }
        // What is drawn reaches the screen two frames after AppKit moves a view.
        after_frames(window, 2, move |_, cx| lay(cx));
    }

    /// A caret that moved shows at once, and blinks from then on.
    fn relight(&mut self, cx: &mut Context<Self>) {
        let field = self.field.read(cx);
        let caret = (field.cursor(), field.selected_range());
        if self.blink.is_some() && caret == self.caret {
            return;
        }
        self.caret = caret;
        self.lit = true;
        self.blink = (self.shown && self.seen.typing).then(|| {
            cx.spawn(async move |pane, cx| {
                loop {
                    cx.background_executor().timer(CARET_BLINK).await;
                    let blinked = pane.update(cx, |pane, cx| {
                        pane.lit = !pane.lit;
                        cx.notify();
                    });
                    if blinked.is_err() {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = cx.rush_theme().on_glass();
        let (field, lit) = (self.field.clone(), self.lit);
        let place = self.seen.place;
        div()
            .size_full()
            .text_color(rush.text)
            .font_family(crate::fonts::UI_FONT_FAMILY)
            .type_size(TYPE_BODY)
            .when(self.shown, |pane| {
                pane.when(self.seen.typing, |pane| {
                    pane.child(
                        canvas(
                            |_, _, _| {},
                            move |_, (), window, cx| paint_keys(&field, lit, window, cx),
                        )
                        .absolute()
                        .size_full(),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .left(place.left())
                        .top(place.top())
                        .w(place.size.width)
                        .child(self.view.clone()),
                )
            })
    }
}

/// The selection, or the caret, under the words of the field.
fn paint_keys(field: &Entity<TextareaState>, lit: bool, window: &mut Window, cx: &mut App) {
    let state = field.read(cx);
    let (picked, room) = (state.selected_range(), state.input_bounds());
    let theme = cx.theme();
    let mut quads = Vec::new();
    if picked.is_empty() {
        let caret = state.prepaint_caret_geometry().map(|at| at.cursor_bounds());
        if let Some(caret) = caret.filter(|_| lit) {
            quads.push(fill(crisp(caret, window.scale_factor()), theme.caret));
        }
    } else if let (Some(words), Some(line)) = (
        state.text_bounds(),
        state.prepaint_caret_geometry().map(|at| at.line_height()),
    ) {
        let at = |offset: usize| state.range_to_bounds(&(offset..offset)).map(|b| b.origin);
        let ends = (at(picked.start), at(picked.end));
        for part in selected_lines(ends, line, words, room) {
            quads.push(fill(part, theme.selection));
        }
    }
    window.with_content_mask(Some(gpui::ContentMask { bounds: room }), |window| {
        for quad in quads {
            window.paint_quad(quad);
        }
    });
}

/// A caret between two pixels of the display would be drawn faint across both.
fn crisp(caret: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let round = |at: Pixels| px((f32::from(at) * scale).round() / scale);
    let width = round(caret.size.width).max(px(1.0 / scale));
    Bounds::new(
        point(round(caret.origin.x), caret.origin.y),
        size(width, caret.size.height),
    )
}

/// The lines between the two ends of a selection, whole but for the first and the last. An end
/// that has scrolled out of `room` is not known, and the selection then reaches its edge.
fn selected_lines(
    (start, end): (Option<Point<Pixels>>, Option<Point<Pixels>>),
    line: Pixels,
    words: Bounds<Pixels>,
    room: Bounds<Pixels>,
) -> Vec<Bounds<Pixels>> {
    let start = start.unwrap_or(point(words.left(), room.top()));
    let end = end.unwrap_or(point(words.right(), room.bottom() - line));
    let part = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels| {
        Bounds::from_corners(point(left, top), point(right.max(left), bottom.max(top)))
    };
    if end.y - start.y < line / 2.0 {
        return vec![part(start.x, start.y, end.x, start.y + line)];
    }
    let mut lines = vec![part(start.x, start.y, words.right(), start.y + line)];
    if end.y - start.y > line * 1.5 {
        lines.push(part(words.left(), start.y + line, words.right(), end.y));
    }
    lines.push(part(words.left(), end.y, end.x, end.y + line));
    lines
}
