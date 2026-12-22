//! One channel strip per track: its level on a fader, Solo and Mute under it.
use super::*;
use crate::theme::TypeScale as _;
use gpui::{Bounds, Pixels};

const STRIP_WIDTH: f32 = 112.0;
/// The fader's handle, whose middle marks the level.
const HANDLE: (f32, f32) = (32.0, 14.0);
/// The least room a fader is useful in; a lower page scrolls.
const FADER_MIN: f32 = 96.0;

/// The level a pointer at `y` asks for: the top of the fader is full, the bottom silent.
fn level_at(y: Pixels, fader: Bounds<Pixels>) -> f64 {
    let travel = (f32::from(fader.size.height) - HANDLE.1).max(1.0);
    let from_top = f32::from(y - fader.top()) - HANDLE.1 / 2.0;
    f64::from((1.0 - from_top / travel).clamp(0.0, 1.0))
}

impl FilePage {
    pub(super) fn render_mixer(
        &self,
        song: &Song,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let any_solo = song.tracks.iter().any(|track| track.solo);
        let strips = song
            .tracks
            .iter()
            .enumerate()
            .map(|(ix, track)| self.render_strip(ix, track, any_solo, rush, cx));
        div()
            .id("mixer-scroll")
            .size_full()
            .overflow_x_scroll()
            .overflow_y_scroll()
            .child(
                h_flex()
                    .h_full()
                    .min_h(px(FADER_MIN + 116.0))
                    .items_stretch()
                    .gap_2()
                    .children(strips),
            )
            .into_any_element()
    }

    fn render_strip(
        &self,
        ix: usize,
        track: &Track,
        any_solo: bool,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let name = part_label(&track.part);
        let color = track_color(&track.part, &rush);
        let level = match self.song.fader {
            Some((dragged, level)) if dragged == ix => level,
            _ => track.volume.clamp(0.0, 1.0),
        };
        // A track another one's Solo silences reads as quiet, like a muted one.
        let is_heard = !track.mute && (track.solo || !any_solo);
        let fill = if is_heard { color } else { rush.text_subtle };
        let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
        let probe = gpui::canvas(
            {
                let bounds = bounds.clone();
                move |rect, _, _| bounds.set(rect)
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let at = bounds.clone();
        let fader = div()
            .id(piece_id("volume-fader", ix))
            .debug_selector(move || format!("song-volume-{ix}"))
            .flex_1()
            .min_h(px(FADER_MIN))
            .w_full()
            .relative()
            .cursor_pointer()
            .child(probe)
            .child(fader_marks(level as f32, fill, &rush))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.song.fader = Some((ix, level_at(event.position.y, at.get())));
                    cx.notify();
                }),
            )
            // The level is kept once the handle is let go, so one drag is one step to undo.
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_fader(cx)),
            )
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| this.drop_fader(cx)),
            );
        let step = |id, icon, verb, by| {
            action_icon(piece_id(id, ix), icon, format!("{verb} {name} volume"))
                .on_click(cx.listener(move |this, _, _, cx| this.set_track_volume(ix, by, cx)))
        };
        v_flex()
            .id(piece_id("mixer-track", ix))
            .relative()
            .children(self.mark(place::strip(ix), format!("{name} mix")))
            .w(px(STRIP_WIDTH))
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .p_2()
            .rounded(crate::theme::RADIUS_MD)
            .bg(if self.song.track == Some(ix) {
                rush.selection
            } else {
                rush.item
            })
            .on_click(cx.listener(move |this, _, _, cx| this.pick_track(ix, cx)))
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    if event.pressed_button == Some(gpui::MouseButton::Left)
                        && this.song.fader.is_some_and(|(dragged, _)| dragged == ix)
                    {
                        this.song.fader = Some((ix, level_at(event.position.y, bounds.get())));
                        cx.notify();
                    }
                }),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .px_1()
                    .items_center()
                    .child(
                        div()
                            .size(px(8.0))
                            .flex_shrink_0()
                            .rounded(crate::theme::RADIUS_PILL)
                            .bg(color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(if is_heard {
                                rush.text
                            } else {
                                rush.text_subtle
                            })
                            .child(name.clone()),
                    ),
            )
            .child(fader)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(step("volume-down", KitIcon::Minus, "Decrease", -0.05))
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(format!("{}%", (level * 100.0).round())),
                    )
                    .child(step("volume-up", KitIcon::Plus, "Increase", 0.05)),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        ghost_button(piece_id("solo", ix))
                            .label("Solo")
                            .selected(track.solo)
                            .toggled(track.solo)
                            .accessibility_label(format!("Solo {name} track"))
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_solo(ix, cx))),
                    )
                    .child(self.mute_button("workbench-mute", ix, track, cx)),
            )
            .into_any_element()
    }

    fn drop_fader(&mut self, cx: &mut Context<Self>) {
        if let Some((ix, level)) = self.song.fader.take() {
            self.set_track_gain(ix, level, cx);
            cx.notify();
        }
    }
}

/// The fader itself: a scale, the groove filled up to the level, and the handle.
fn fader_marks(level: f32, fill: Hsla, rush: &RushTheme) -> gpui::Div {
    let groove = |from: gpui::Div| {
        from.absolute()
            .left_0()
            .right_0()
            .mx_auto()
            .w(px(4.0))
            .rounded(crate::theme::RADIUS_PILL)
    };
    let ticks = (0..=10).map(|step| {
        let is_major = step % 5 == 0;
        div()
            .absolute()
            .left(px(if is_major { 14.0 } else { 20.0 }))
            .right(px(if is_major { 14.0 } else { 20.0 }))
            .top(relative(step as f32 / 10.0))
            .h(px(1.0))
            .bg(if is_major {
                rush.border_strong
            } else {
                rush.hair
            })
    });
    // The travel leaves half a handle at each end, so the handle never leaves the fader.
    div()
        .absolute()
        .left_0()
        .right_0()
        .top(px(HANDLE.1 / 2.0))
        .bottom(px(HANDLE.1 / 2.0))
        .children(ticks)
        .child(groove(div()).top_0().bottom_0().bg(rush.border))
        .child(groove(div()).bottom_0().h(relative(level)).bg(fill))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .mx_auto()
                .bottom(relative(level))
                .mb(px(-HANDLE.1 / 2.0))
                .w(px(HANDLE.0))
                .h(px(HANDLE.1))
                .rounded(RADIUS_SM)
                .bg(rush.raised)
                .border_1()
                .border_color(rush.border_strong)
                .shadow(rush.shadow_lift())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(16.0))
                        .h(px(2.0))
                        .rounded(crate::theme::RADIUS_MARK)
                        .bg(fill),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_fader_reads_full_at_its_top_and_silent_at_its_bottom() {
        let fader = Bounds::new(point(px(0.0), px(100.0)), size(px(90.0), px(214.0)));
        assert_eq!(level_at(px(100.0), fader), 1.0);
        assert_eq!(level_at(px(207.0), fader), 0.5);
        assert_eq!(level_at(px(400.0), fader), 0.0);
    }
}
