//! Repeating one-bar drum sequencer.
use super::*;
use crate::theme::TypeScale as _;

const ROW_NAME_WIDTH: f32 = 60.0;
const PAD_HEIGHT: f32 = 44.0;
const PAD_GAP: f32 = 4.0;

impl FilePage {
    pub(super) fn render_beats(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let drum_tracks: Vec<_> = song
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is_drums())
            .take(64)
            .collect();
        let selected = self
            .song
            .track
            .filter(|ix| drum_tracks.iter().any(|(i, _)| i == ix))
            .or_else(|| drum_tracks.first().map(|(ix, _)| *ix));
        let Some(ix) = selected else {
            return v_flex()
                .gap_3()
                .p_3()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child("Add drums to start a beat"),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("A one-bar pattern repeats throughout the song."),
                )
                .child(
                    crate::theme::ThemeButton::default_smooth("add-drum-track")
                        .label("Add drum track")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let Some(song) = this.song.song.as_mut() else {
                                return;
                            };
                            if song.total_bars() == 0 && song.add_section().is_err() {
                                return;
                            }
                            // A second click after a state update must not add duplicates.
                            let ix = if let Some(ix) = song.tracks.iter().position(Track::is_drums)
                            {
                                ix
                            } else {
                                song.tracks.push(Track {
                                    part: "drums".into(),
                                    instrument: 0,
                                    volume: 0.8,
                                    mute: false,
                                    solo: false,
                                    extra: Default::default(),
                                });
                                song.tracks.len() - 1
                            };
                            this.song.track = Some(ix);
                            this.song.note = None;
                            this.song.line = None;
                            this.did_edit_song(cx);
                        })),
                )
                .into_any_element();
        };
        let track = &song.tracks[ix];
        let steps = track.drum_steps();
        let selectors = drum_tracks.iter().map(|(track_ix, track)| {
            let track_ix = *track_ix;
            crate::theme::ThemeButton::default_smooth(piece_id("beats-track", track_ix))
                .label(format!("{} {}", part_label(&track.part), track_ix + 1))
                .selected(track_ix == ix)
                .toggled(track_ix == ix)
                .on_click(cx.listener(move |this, _, _, cx| this.pick_track(track_ix, cx)))
        });
        let pad = pad_width(editor_width);
        let color = track_color(&track.part, &rush);
        // The step heard now, while the song plays.
        let sounding = self
            .song
            .playhead(song)
            .map(|at| (at * song.total_bars().max(1) as f32 * 16.0) as usize % 16);
        // Every fourth pad starts a beat, set apart by a wider gap.
        let gap = |step: usize| {
            px(if step > 0 && step.is_multiple_of(4) {
                PAD_GAP + 8.0
            } else {
                PAD_GAP
            })
        };
        let rows = ["Kick", "Snare", "Hat"]
            .into_iter()
            .enumerate()
            .map(|(row, label)| {
                let cells = (0..16).map(|step| {
                    let active = steps[row][step];
                    let resting = if sounding == Some(step) {
                        rush.border
                    } else {
                        rush.fill
                    };
                    crate::theme::ThemeButton::ghost_raw(piece_id(&format!("beat-{row}"), step))
                        .ml(gap(step))
                        .w(px(pad))
                        .h(px(PAD_HEIGHT))
                        .p_0()
                        .child(
                            div()
                                .w(px(pad))
                                .h(px(PAD_HEIGHT))
                                .rounded(RADIUS_SM)
                                .bg(if active { color } else { resting })
                                .when(active && sounding == Some(step), |pad| {
                                    pad.shadow(rush.shadow_lift())
                                }),
                        )
                        .when(row == 0 && step == 0, |cell| {
                            cell.debug_selector(|| "song-beat-cell".into())
                        })
                        .toggled(active)
                        .accessibility_label(format!(
                            "{label}, step {}, {}",
                            step + 1,
                            if active { "on" } else { "off" }
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let Some(track) = this
                                .song
                                .song
                                .as_mut()
                                .and_then(|song| song.tracks.get_mut(ix))
                                .filter(|track| track.is_drums())
                            else {
                                return;
                            };
                            if track.toggle_drum_step(row, step) {
                                this.song.track = Some(ix);
                                this.song.note = None;
                                this.song.line = None;
                                this.did_edit_song(cx);
                            }
                        }))
                });
                h_flex()
                    .items_center()
                    .child(
                        div()
                            .w(px(ROW_NAME_WIDTH))
                            .flex_shrink_0()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(label),
                    )
                    .children(cells)
            });
        let count = (0..16).map(|step| {
            div()
                .ml(gap(step))
                .w(px(pad))
                .flex_shrink_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .when(step.is_multiple_of(4), |d| {
                    d.child((step / 4 + 1).to_string())
                })
        });
        v_flex()
            .size_full()
            .gap_3()
            .when(drum_tracks.len() > 1, |page| {
                page.child(
                    div()
                        .id("beats-tracks-scroll")
                        .overflow_x_scroll()
                        .child(h_flex().gap_2().children(selectors)),
                )
            })
            .child(
                div()
                    .id("beats-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .relative()
                            .children(self.mark(place::beats(ix), ""))
                            .gap_2()
                            .child(
                                h_flex()
                                    .child(div().w(px(ROW_NAME_WIDTH)).flex_shrink_0())
                                    .children(count),
                            )
                            .children(rows)
                            .child(
                                div()
                                    .mt_1()
                                    .ml(px(ROW_NAME_WIDTH + PAD_GAP))
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child("This bar repeats through the song."),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// Pads share the page's width, between a size a finger could hit and one that still reads as
/// a grid.
fn pad_width(editor_width: f32) -> f32 {
    let gaps = 16.0 * PAD_GAP + 3.0 * 8.0;
    ((editor_width - 24.0 - ROW_NAME_WIDTH - gaps) / 16.0).clamp(28.0, 64.0)
}
