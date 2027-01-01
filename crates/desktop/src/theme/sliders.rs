//! Sliders: an amount the person sets by eye, watching what it changes.

use gpui::{
    App, Bounds, Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, RenderOnce, SharedString, Styled as _, Window, div, fill, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use gpui_base::{Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_component::{ThemeStyled as _, h_flex, slider::SliderState, v_flex};

use super::{RADIUS_PILL, RushTheme, TYPE_MICRO, TypeScale as _};

/// The thumb is round.
const THUMB: Pixels = px(14.0);
const THUMB_HEIGHT: Pixels = px(14.0);
const TRACK: Pixels = px(4.0);
/// How tall the part that takes the pointer is.
const REACH: Pixels = px(20.0);

/// A whole amount as a slider shows it, with a real minus sign.
pub fn slider_amount(amount: f64) -> String {
    let amount = amount.round();
    if amount < 0.0 {
        format!("−{}", amount.abs())
    } else {
        format!("{}", amount.abs())
    }
}

/// What part of its track a slider fills, in shares from the left: from 0, wherever that is on
/// the track, to the value.
fn filled(min: f32, max: f32, value: f32) -> (f32, f32) {
    let place = |value: f32| ((value - min) / (max - min).max(f32::EPSILON)).clamp(0.0, 1.0);
    let (zero, value) = (place(0.0), place(value));
    (zero.min(value), zero.max(value))
}

/// A slider in a panel: its name on the left, the amount on the right and the track under them.
/// One that goes below 0 fills from its middle. The arrow keys, Page Up, Page Down, Home and End
/// move it; a press leaves the focus where it is.
pub fn slider_row(
    name: impl Into<SharedString>,
    state: &Entity<SliderState>,
    rush: &RushTheme,
) -> SliderRow {
    SliderRow {
        name: name.into(),
        state: state.clone(),
        rush: *rush,
    }
}

#[derive(IntoElement)]
pub struct SliderRow {
    name: SharedString,
    state: Entity<SliderState>,
    rush: RushTheme,
}

impl RenderOnce for SliderRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let value = self.state.read(cx).value().end();
        v_flex()
            .w_full()
            .type_size(TYPE_MICRO)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rush.text)
                            .child(self.name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rush.text_muted)
                            .child(slider_amount(f64::from(value))),
                    ),
            )
            .child(slider(self.name, &self.state, &rush))
    }
}

/// The track alone, for a slider whose name and amount are shown beside it some other way. `name`
/// is what assistive technology reads.
pub fn slider(
    name: impl Into<SharedString>,
    state: &Entity<SliderState>,
    rush: &RushTheme,
) -> SliderLine {
    SliderLine {
        name: name.into(),
        state: state.clone(),
        rush: *rush,
    }
}

#[derive(IntoElement)]
pub struct SliderLine {
    name: SharedString,
    state: Entity<SliderState>,
    rush: RushTheme,
}

impl RenderOnce for SliderLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let focus: FocusHandle = window
            .use_keyed_state(("slider-row", self.state.entity_id()), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let marked = window.last_input_was_keyboard() && focus.is_focused(window);
        let state = self.state.read(cx);
        let value = state.value().end();
        let (start, end) = filled(state.min_value(), state.max_value(), value);
        let at = state.percentage().end;
        let thumb = SliderThumb::new(&self.state)
            .absolute()
            .top((TRACK - THUMB_HEIGHT) / 2.0)
            .left(relative(at))
            .ml(-THUMB / 2.0)
            .w(THUMB)
            .h(THUMB_HEIGHT)
            .rounded(RADIUS_PILL)
            .border_1()
            .border_color(rush.hair2)
            .bg(gpui::white())
            .shadow(rush.shadow_control())
            .cursor_pointer()
            .when(marked, |thumb| thumb.focus_ring_style(window, cx));
        let line = || div().absolute().top_0().h_full().rounded(RADIUS_PILL);
        BaseSlider::new(&self.state)
            .accessibility_label(self.name)
            .track_focus(&focus.tab_index(0).tab_stop(true))
            .w_full()
            // The thumb stays inside the row at both ends.
            .px(THUMB / 2.0)
            .child(
                SliderTrack::new(&self.state)
                    .on_any_mouse_down(|_, window, _| window.prevent_default())
                    .relative()
                    .flex()
                    .items_center()
                    .h(REACH)
                    .w_full()
                    .cursor_pointer()
                    .child(
                        SliderIndicator::new(&self.state)
                            .relative()
                            .w_full()
                            .h(TRACK)
                            // The line runs on under the thumb at both ends, so it is
                            // as wide as the name and amount above it.
                            .child(
                                line()
                                    .left(-THUMB / 2.0)
                                    .right(-THUMB / 2.0)
                                    .bg(rush.border),
                            )
                            .child(
                                line()
                                    .left(relative(start))
                                    .right(relative(1.0 - end))
                                    .when(start == 0.0 && end > 0.0, |fill| fill.ml(-THUMB / 2.0))
                                    .bg(rush.accent),
                            )
                            .child(thumb),
                    ),
            )
    }
}

/// A playback scrubber. Pass decoded peaks for audio or an empty slice for video.
/// Retains the slider's keyboard controls and drag target even on the thin track.
pub fn playback_track(
    name: impl Into<SharedString>,
    state: &Entity<SliderState>,
    peaks: &[f32],
    rush: &RushTheme,
) -> PlaybackTrack {
    PlaybackTrack {
        name: name.into(),
        state: state.clone(),
        peaks: peaks.to_vec(),
        rush: *rush,
    }
}

#[derive(IntoElement)]
pub struct PlaybackTrack {
    name: SharedString,
    state: Entity<SliderState>,
    peaks: Vec<f32>,
    rush: RushTheme,
}

impl RenderOnce for PlaybackTrack {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window
            .use_keyed_state(("playback-focus", self.state.entity_id()), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let focused = window.last_input_was_keyboard() && focus.is_focused(window);
        let at = self.state.read(cx).percentage().end.clamp(0., 1.);
        let rush = self.rush;
        let audio = !self.peaks.is_empty();
        let height = if audio { REACH } else { TRACK };
        let mut track = SliderIndicator::new(&self.state)
            .relative()
            .w_full()
            .h(height);
        if audio {
            let peaks = self.peaks;
            track = track.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        paint_waveform(bounds, &peaks, at, None, &rush, window)
                    },
                )
                .size_full(),
            );
        } else {
            track = track.rounded(RADIUS_PILL).bg(rush.border).child(
                div()
                    .h_full()
                    .rounded(RADIUS_PILL)
                    .w(relative(at))
                    .bg(rush.accent),
            );
        }
        let width = if audio { px(3.) } else { px(10.) };
        let tall = if audio { REACH } else { width };
        let thumb = div()
            .absolute()
            .left(relative(at))
            .ml(-width / 2.)
            .top((height - tall) / 2.)
            .w(width)
            .h(tall)
            .rounded(RADIUS_PILL)
            .bg(rush.accent)
            .when(focused, |el| el.focus_ring_style(window, cx));
        // Native drags can coalesce all intermediate moves. Sample the release
        // before BaseSlider commits the seek, including releases beyond the track.
        let held = window
            .use_keyed_state(("seek-held", self.state.entity_id()), cx, |_, _| {
                std::rc::Rc::new(std::cell::Cell::new(false))
            })
            .read(cx)
            .clone();
        let down = held.clone();
        let moving = held.clone();
        let release = || {
            let held = held.clone();
            let state = self.state.clone();
            move |event: &gpui::MouseUpEvent, window: &mut Window, cx: &mut App| {
                if held.replace(false) {
                    state.update(cx, |state, cx| {
                        state.update_value_by_position(
                            gpui::Axis::Horizontal,
                            event.position,
                            false,
                            window,
                            cx,
                        );
                        state.handle_release(cx);
                    });
                }
            }
        };
        let bar = div()
            .on_mouse_down(
                gpui::MouseButton::Left,
                window.listener_for(
                    &self.state,
                    move |state, event: &gpui::MouseDownEvent, window, cx| {
                        window.prevent_default();
                        down.set(true);
                        state.update_value_by_position(
                            gpui::Axis::Horizontal,
                            event.position,
                            false,
                            window,
                            cx,
                        );
                    },
                ),
            )
            .on_mouse_move(window.listener_for(
                &self.state,
                move |state, event: &gpui::MouseMoveEvent, window, cx| {
                    if moving.get() && event.dragging() {
                        state.update_value_by_position(
                            gpui::Axis::Horizontal,
                            event.position,
                            false,
                            window,
                            cx,
                        );
                    }
                },
            ))
            .on_mouse_up(gpui::MouseButton::Left, release())
            .on_mouse_up_out(gpui::MouseButton::Left, release())
            .relative()
            .flex()
            .items_center()
            .w_full()
            .h(REACH)
            .cursor_pointer()
            .child(track.child(thumb));
        BaseSlider::new(&self.state)
            .accessibility_label(self.name)
            .track_focus(&focus.tab_index(0).tab_stop(true))
            .w_full()
            .px(width / 2.)
            .child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_filled_tracks_fill_span_from_zero() {
        assert_eq!(filled(0.0, 100.0, 25.0), (0.0, 0.25));
        assert_eq!(filled(-50.0, 50.0, 0.0), (0.5, 0.5));
        assert_eq!(filled(-50.0, 50.0, 25.0), (0.5, 0.75));
        assert_eq!(filled(-50.0, 50.0, -50.0), (0.0, 0.5));
        assert_eq!(filled(10.0, 20.0, 15.0), (0.0, 0.5));
    }

    #[test]
    fn slider_amount_rounds_and_normalizes_negative_zero() {
        assert_eq!(slider_amount(40.0), "40");
        assert_eq!(slider_amount(-12.0), "−12");
        assert_eq!(slider_amount(-0.2), "0");
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod interaction_tests {
    use gpui::{
        AppContext as _, Context, Modifiers, Render, TestAppContext, VisualTestContext, point,
    };
    use gpui_component::slider::{SliderEvent, SliderValue};

    use super::*;

    struct Panel(Entity<SliderState>);

    impl Render for Panel {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(100.0) + THUMB)
                .child(slider_row("Smooth", &self.0, &RushTheme::light()))
        }
    }

    fn panel(cx: &mut TestAppContext) -> (&mut VisualTestContext, Entity<SliderState>) {
        cx.update(gpui_component::init);
        let state = cx.new(|_| SliderState::new().min(-50.0).max(50.0).step(1.0));
        let shown = state.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Panel(shown));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        (cx, state)
    }

    #[gpui::test]
    fn slider_click_updates_value_without_stealing_focus(cx: &mut TestAppContext) {
        let (cx, state) = panel(cx);
        let y = cx.update(|_, cx| state.read(cx).bounds().center().y);
        cx.simulate_click(point(px(75.0) + THUMB / 2.0, y), Modifiers::default());
        cx.update(|window, cx| {
            assert_eq!(state.read(cx).value(), SliderValue::Single(25.0));
            assert!(window.focused(cx).is_none());
        });
    }

    #[gpui::test]
    fn slider_keyboard_focus_steps_value_and_emits_release(cx: &mut TestAppContext) {
        let (cx, state) = panel(cx);
        let released = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = released.clone();
        let _watch = cx.update(|_, cx| {
            cx.subscribe(&state, move |_, event: &SliderEvent, _| {
                if matches!(event, SliderEvent::Release(_)) {
                    count.set(count.get() + 1);
                }
            })
        });
        cx.update(|window, cx| {
            window.focus_next(cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("right right left");
        cx.update(|_, cx| assert_eq!(state.read(cx).value(), SliderValue::Single(1.0)));
        assert_eq!(released.get(), 3);
    }
}

/// Draw the decoded audio envelope in a file viewer or a compact playback track.
pub(crate) fn paint_waveform(
    area: Bounds<Pixels>,
    shape: &[f32],
    played: f32,
    hover: Option<f32>,
    rush: &RushTheme,
    window: &mut Window,
) {
    const BAR: (f32, f32) = (3.0, 2.0);
    let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
    if width < BAR.0 {
        return;
    }
    let count = ((width + BAR.1) / (BAR.0 + BAR.1)).floor().max(1.0) as usize;
    let rest = rush.text.opacity(0.22);
    for (ix, loud) in resample(shape, count).into_iter().enumerate() {
        let x = ix as f32 * (BAR.0 + BAR.1);
        // Silence still shows as a dot, so the line reads as one length.
        let tall = (loud * height).max(BAR.0);
        let middle = (x + BAR.0 / 2.0) / width;
        let color = if middle <= played {
            rush.accent
        } else if hover.is_some_and(|to| middle <= to) {
            rush.accent.opacity(0.45)
        } else {
            rest
        };
        window.paint_quad(
            fill(
                Bounds::new(
                    point(area.left() + px(x), area.top() + px((height - tall) / 2.0)),
                    size(px(BAR.0), px(tall)),
                ),
                color,
            )
            .corner_radii(px(BAR.0 / 2.0)),
        );
    }
}

/// The shape in `count` bars, each the loudest of the ones it stands for.
fn resample(shape: &[f32], count: usize) -> Vec<f32> {
    (0..count)
        .map(|ix| {
            let from = ix * shape.len() / count;
            let to = ((ix + 1) * shape.len() / count).max(from + 1);
            shape
                .get(from..to.min(shape.len()))
                .into_iter()
                .flatten()
                .copied()
                .fold(0.0, f32::max)
        })
        .collect()
}

#[cfg(test)]
mod waveform_tests {
    use super::*;

    // Failure cases: a short peak disappears between bars, or a wide page asks for more bars
    // than were measured and runs past the end.
    #[test]
    fn waveform_resample_preserves_peaks_across_widths_and_empty_input() {
        let mut shape = vec![0.1; 100];
        shape[57] = 1.0;
        let few = resample(&shape, 10);
        assert_eq!(few.len(), 10);
        assert_eq!(few[5], 1.0);
        assert_eq!(resample(&shape, 400).len(), 400);
        assert_eq!(resample(&[], 4), [0.0; 4]);
    }
}
