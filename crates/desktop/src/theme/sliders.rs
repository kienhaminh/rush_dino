//! Sliders: an amount the person sets by eye, watching what it changes.

use gpui::{
    App, Entity, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_base::{Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_component::{ThemeStyled as _, h_flex, slider::SliderState, v_flex};

use super::{RADIUS_PILL, RushTheme, TYPE_MICRO, TypeScale as _};

/// The thumb is a capsule lying along its track, as macOS draws it.
const THUMB: Pixels = px(22.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slider_fills_from_zero() {
        assert_eq!(filled(0.0, 100.0, 25.0), (0.0, 0.25));
        assert_eq!(filled(-50.0, 50.0, 0.0), (0.5, 0.5));
        assert_eq!(filled(-50.0, 50.0, 25.0), (0.5, 0.75));
        assert_eq!(filled(-50.0, 50.0, -50.0), (0.0, 0.5));
        assert_eq!(filled(10.0, 20.0, 15.0), (0.0, 0.5));
    }

    #[test]
    fn amounts_are_whole_and_zero_has_no_sign() {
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
    fn a_press_sets_the_amount_and_leaves_the_focus(cx: &mut TestAppContext) {
        let (cx, state) = panel(cx);
        let y = cx.update(|_, cx| state.read(cx).bounds().center().y);
        cx.simulate_click(point(px(75.0) + THUMB / 2.0, y), Modifiers::default());
        cx.update(|window, cx| {
            assert_eq!(state.read(cx).value(), SliderValue::Single(25.0));
            assert!(window.focused(cx).is_none());
        });
    }

    #[gpui::test]
    fn the_keyboard_reaches_and_steps_it(cx: &mut TestAppContext) {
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
