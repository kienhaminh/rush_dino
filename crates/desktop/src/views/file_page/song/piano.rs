//! The melody of the selected section: a keyboard down the side, and its notes along the beats.
use super::*;
use crate::theme::{TypeScale as _, segmented};

const KEYS_WIDTH: f32 = 60.0;
const KEY_HEIGHT: f32 = 20.0;
/// The room left around the grid, so the last beat doesn't touch the page's edge.
const GRID_MARGIN: f32 = 24.0;

fn is_black(pitch: i32) -> bool {
    matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10)
}

fn octave(pitch: i32) -> i32 {
    pitch.div_euclid(12) - 1
}

/// The lowest and highest keys drawn: a few around the notes, then as many more on each side as
/// `room` holds, so the keyboard fills a tall page.
fn key_range(low: i32, high: i32, room: gpui::Pixels) -> (i32, i32) {
    let (low, high) = ((low - 6).max(0), (high + 6).min(127));
    let spare = ((f32::from(room) / KEY_HEIGHT) as i32 - (high - low + 1)).max(0);
    let top = (high + spare / 2).min(127);
    // What one end of the keyboard has no keys for goes to the other.
    let bottom = (low - (spare - (top - high))).max(0);
    let left = spare - (top - high) - (low - bottom);
    (bottom, (top + left).min(127))
}

impl FilePage {
    pub(super) fn render_piano(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(section) = self.song.section.and_then(|ix| song.sections.get(ix)) else {
            return div()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child("Add or select a section to compose.")
                .into_any_element();
        };
        let beats = (song.beats_per_bar().round() as u32).clamp(1, 32);
        let bars = section.bars;
        let count = bars.saturating_mul(beats);
        let relevant: Vec<_> = song
            .notes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                n.bar >= section.start_bar && n.bar < section.start_bar.saturating_add(bars)
            })
            .filter_map(|(ix, n)| Some((ix, n, midi(n.pitch.as_deref()?)?)))
            .collect();
        let pitches = relevant.iter().map(|(_, _, pitch)| *pitch);
        let low = pitches.clone().min().unwrap_or(60).clamp(0, 60);
        let high = pitches.max().unwrap_or(72).clamp(72, 127);
        let (low, high) = key_range(low, high, self.song.piano_room.get());
        let room = self.song.piano_room.clone();
        let measure = gpui::canvas(
            move |area, window, _| {
                if room.replace(area.size.height) != area.size.height {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        // Short phrases fill the editor. Longer sections keep a readable beat width and scroll.
        let beat_width =
            ((editor_width - GRID_MARGIN - KEYS_WIDTH) / count.max(1) as f32).max(32.0);
        let width = px(count as f32 * beat_width);
        let height = px((high - low + 1) as f32 * KEY_HEIGHT);
        let is_empty = relevant.is_empty();
        let selected = self
            .song
            .note
            .filter(|ix| relevant.iter().any(|(note, _, _)| note == ix));
        let sounding = selected.and_then(|ix| midi(song.notes[ix].pitch.as_deref()?));
        let keys = (low..=high)
            .rev()
            .map(|pitch| piano_key(pitch, sounding == Some(pitch), &rush));

        // One hit region keeps large sections inexpensive, including when scrolled.
        let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let probe_bounds = bounds.clone();
        let probe = gpui::canvas(move |rect, _, _| probe_bounds.set(rect), |_, _, _, _| {})
            .absolute()
            .size_full();
        let row_y = move |pitch: i32| px((high - pitch) as f32 * KEY_HEIGHT);
        // The black keys' rows are shaded across the grid, and each octave starts at a line.
        let rows = (low..=high).filter(|pitch| is_black(*pitch)).map(|pitch| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(row_y(pitch))
                .h(px(KEY_HEIGHT))
                .bg(rush.fill)
        });
        let octaves = (low..=high).filter(|pitch| pitch % 12 == 0).map(|pitch| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(row_y(pitch) + px(KEY_HEIGHT - 1.0))
                .h(px(1.0))
                .bg(rush.hair)
        });
        let subdivision = self.song.subdivision.max(1);
        let per_bar = beats * u32::from(subdivision);
        let ticks = count.saturating_mul(u32::from(subdivision));
        let lines = (0..=ticks.min(2048)).map(|step| {
            let color = if step % per_bar == 0 {
                rush.border_strong
            } else if step % u32::from(subdivision) == 0 {
                rush.hair
            } else {
                rush.hair.opacity(0.5)
            };
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(step as f32 * beat_width / f32::from(subdivision)))
                .w(px(1.0))
                .bg(color)
        });
        let start_bar = section.start_bar;
        let color = track_color("melody", &rush);
        let notes = relevant
            .into_iter()
            .filter(|(_, _, pitch)| *pitch >= low && *pitch <= high)
            .map(|(ix, note, pitch)| {
                let start = (note.bar - start_bar) as f32 * beats as f32
                    + (note.beat as f32 - 1.0).max(0.0);
                let is_selected = selected == Some(ix);
                let wide = (note.duration as f32 * beat_width - 1.0).max(6.0);
                div()
                    .id(piece_id("piano-note", ix))
                    .absolute()
                    .left(px(start * beat_width + 1.0))
                    .top(row_y(pitch) + px(1.0))
                    .w(px(wide))
                    .h(px(KEY_HEIGHT - 2.0))
                    .px(px(6.0))
                    .flex()
                    .items_center()
                    .rounded(RADIUS_SM)
                    .bg(if is_selected { rush.accent } else { color })
                    .when(is_selected, |d| d.shadow(rush.shadow_lift()))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .type_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.on_accent)
                    .when(wide >= 28.0, |d| {
                        // The word sung on it says more than the pitch its row already shows.
                        d.child(
                            note.syllable
                                .clone()
                                .or_else(|| note.pitch.clone())
                                .unwrap_or_default(),
                        )
                    })
                    .children(self.mark(place::note(ix), ""))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_note(ix, cx);
                        cx.stop_propagation();
                    }))
            });
        let playhead = self.song.playhead(song).and_then(|at| {
            let bar = at * song.total_bars().max(1) as f32 - (start_bar as f32 - 1.0);
            (0.0..=bars as f32).contains(&bar).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(bar * beats as f32 * beat_width))
                    .w(px(2.0))
                    .bg(rush.accent)
            })
        });
        v_flex()
            .size_full()
            .gap_2()
            .child(self.piano_tools(song, selected, &section.name, rush, cx))
            .child(
                div().relative().flex_1().min_h_0().child(measure).child(
                    div()
                        .id("piano-scroll")
                        .size_full()
                        .overflow_x_scroll()
                        .overflow_y_scroll()
                        .rounded(RADIUS_SM)
                        .child(
                            h_flex()
                                .w(px(KEYS_WIDTH + count as f32 * beat_width))
                                .child(v_flex().children(keys))
                                .child(
                                    div()
                                        .w(width)
                                        .h(height)
                                        .relative()
                                        .bg(rush.sunken)
                                        .id("piano-grid")
                                        .debug_selector(|| "song-piano-grid".into())
                                        .cursor_pointer()
                                        .on_click(cx.listener(
                                            move |this, event: &gpui::ClickEvent, _, cx| {
                                                let rect = bounds.get();
                                                let x: f32 =
                                                    (event.position().x - rect.origin.x).into();
                                                let y: f32 =
                                                    (event.position().y - rect.origin.y).into();
                                                if x < 0.0 || y < 0.0 {
                                                    return;
                                                }
                                                let snapped = (x / beat_width
                                                    * f32::from(subdivision))
                                                .floor()
                                                    / f32::from(subdivision);
                                                let step = snapped.floor() as u32;
                                                let pitch = high - (y / KEY_HEIGHT).floor() as i32;
                                                if step < count && pitch >= low && pitch <= high {
                                                    this.toggle_note(
                                                        start_bar.saturating_add(step / beats),
                                                        f64::from(
                                                            snapped - (step / beats * beats) as f32
                                                                + 1.0,
                                                        ),
                                                        pitch,
                                                        cx,
                                                    );
                                                }
                                            },
                                        ))
                                        .child(probe)
                                        .children(rows)
                                        .children(octaves)
                                        .children(lines)
                                        .children(notes)
                                        .children(playhead)
                                        .when(is_empty, |grid| {
                                            grid.child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .type_size(TYPE_SECONDARY)
                                                    .text_color(rush.text_muted)
                                                    .child("Click the grid to add a note."),
                                            )
                                        }),
                                ),
                        ),
                ),
            )
            .into_any_element()
    }

    /// The row above the grid: the selected note's tools, and what a click snaps to.
    fn piano_tools(
        &self,
        song: &Song,
        selected: Option<usize>,
        section: &str,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let subdivision = self.song.subdivision.max(1);
        let pitch = selected.and_then(|ix| song.notes[ix].pitch.clone());
        let page = cx.entity().downgrade();
        let snap = segmented(
            "note-grid",
            &[(1_u8, "1"), (2, "½"), (4, "¼")],
            subdivision,
            &rush,
            move |division, _, cx| {
                let _ = page.update(cx, |this, cx| {
                    this.song.subdivision = division;
                    cx.notify();
                });
            },
        )
        .toolbar();
        let by = 1.0 / f64::from(subdivision);
        let tool = |id: &'static str,
                    icon,
                    label: &'static str,
                    edit: fn(&mut Self, f64, &mut Context<Self>)| {
            action_icon(id, icon, label)
                .on_click(cx.listener(move |this, _, _, cx| edit(this, by, cx)))
        };
        h_flex()
            .h(crate::theme::TOOLBAR_HEIGHT)
            .gap_1()
            .items_center()
            .flex_shrink_0()
            .child(
                div()
                    .mr_2()
                    .min_w_0()
                    .truncate()
                    .type_size(TYPE_SECONDARY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child(pitch.unwrap_or_else(|| section.to_owned())),
            )
            .when(selected.is_some(), |row| {
                row.child(crate::theme::toolbar_group(
                    [
                        tool(
                            "note-down",
                            KitIcon::ArrowDown,
                            "Lower by a semitone",
                            |this, _, cx| this.transpose_note(-1, cx),
                        ),
                        tool(
                            "note-up",
                            KitIcon::ArrowUp,
                            "Raise by a semitone",
                            |this, _, cx| this.transpose_note(1, cx),
                        ),
                        tool(
                            "note-shorter",
                            KitIcon::ArrowLeft,
                            "Shorten",
                            |this, by, cx| this.resize_note(-by, cx),
                        ),
                        tool(
                            "note-longer",
                            KitIcon::ArrowRight,
                            "Lengthen",
                            |this, by, cx| this.resize_note(by, cx),
                        ),
                        tool(
                            "note-delete",
                            KitIcon::Trash,
                            "Delete note  ⌫",
                            |this, _, cx| this.delete_note(cx),
                        ),
                    ],
                    &rush,
                ))
            })
            .child(div().flex_1())
            .child(
                div()
                    .mr_1()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child("Snap to beat"),
            )
            .child(snap)
            .into_any_element()
    }
}

/// One key of the keyboard beside the grid. Only each octave's C carries its name; the note
/// being edited lights its key.
fn piano_key(pitch: i32, lit: bool, rush: &RushTheme) -> gpui::Div {
    // A keyboard keeps its own two colours in both appearances.
    let (white, black) = if rush.is_dark {
        (rush.text.opacity(0.86), rush.surface)
    } else {
        (rush.surface, rush.text)
    };
    let starts_octave = pitch.rem_euclid(12) == 0;
    div()
        .w(px(KEYS_WIDTH))
        .h(px(KEY_HEIGHT))
        .flex_shrink_0()
        .relative()
        .bg(if lit && !is_black(pitch) {
            rush.accent
        } else {
            white
        })
        .border_r_1()
        .border_color(rush.border_strong)
        // Two white keys meet only between B and C, and between E and F.
        .when(matches!(pitch.rem_euclid(12), 0 | 5), |key| {
            key.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.0))
                    .bg(black.opacity(0.22)),
            )
        })
        .when(is_black(pitch), |key| {
            key.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(KEY_HEIGHT / 2.0))
                    .h(px(1.0))
                    .bg(black.opacity(0.22)),
            )
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .w(px(KEYS_WIDTH * 0.6))
                    .rounded_r(px(3.0))
                    .bg(if lit { rush.accent } else { black }),
            )
        })
        .when(starts_octave, |key| {
            key.child(
                div()
                    .absolute()
                    .right(px(6.0))
                    .top_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .type_size(crate::theme::TYPE_EYEBROW)
                    .text_color(if lit {
                        rush.on_accent
                    } else {
                        black.opacity(0.7)
                    })
                    .child(format!("C{}", octave(pitch))),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a tall page leaves a strip without keys, a short one gets keys it can't
    // show, or the range runs off either end of the keyboard.
    #[test]
    fn the_keyboard_fills_the_room_it_has() {
        assert_eq!(
            key_range(60, 72, px(0.0)),
            (54, 78),
            "before it is measured"
        );
        assert_eq!(key_range(60, 72, px(300.0)), (54, 78), "short: it scrolls");
        let (low, high) = key_range(60, 72, px(815.0));
        assert_eq!(high - low + 1, 40, "whole keys only");
        assert!(low < 54 && high > 78, "on both sides of the notes");
        assert_eq!(
            key_range(2, 72, px(2000.0)),
            (0, 99),
            "the low end is reached"
        );
        assert_eq!(
            key_range(60, 126, px(2000.0)),
            (28, 127),
            "the high end is reached"
        );
        assert_eq!(key_range(0, 127, px(9000.0)), (0, 127));
    }
}
