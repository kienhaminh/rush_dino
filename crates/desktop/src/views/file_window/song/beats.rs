//! Repeating one-bar drum sequencer.
use super::*;
use crate::theme::TypeScale as _;

impl FileWindow {
    pub(super) fn render_beats(
        &self,
        song: &Song,
        rush: RushTheme,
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
        let rows = ["Kick", "Snare", "Hat"]
            .into_iter()
            .enumerate()
            .map(|(row, label)| {
                let cells = (0..16).map(|step| {
                    let active = steps[row][step];
                    crate::theme::ThemeButton::ghost_raw(piece_id(&format!("beat-{row}"), step))
                        .w(px(30.0))
                        .h(px(30.0))
                        .p_0()
                        .child(
                            div()
                                .w(px(25.0))
                                .h(px(19.0))
                                .rounded(RADIUS_SM)
                                .bg(if active {
                                    rush.series.amber
                                } else if step / 4 % 2 == 0 {
                                    rush.fill
                                } else {
                                    rush.item
                                })
                                .border_1()
                                .border_color(if active { rush.series.amber } else { rush.hair }),
                        )
                        .when(row == 0 && step == 0, |cell| {
                            cell.debug_selector(|| "song-beat-cell".into())
                        })
                        .selected(active)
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
                    .gap_1()
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_shrink_0()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(label),
                    )
                    .children(cells)
            });
        v_flex()
            .size_full()
            .gap_3()
            .child(div().id("beats-tracks-scroll").overflow_x_scroll().child(
                if drum_tracks.len() > 1 {
                    h_flex().gap_2().children(selectors)
                } else {
                    h_flex().h(px(32.0)).items_center().child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Drum pattern"),
                    )
                },
            ))
            .child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child("Repeats each bar"),
            )
            .child(
                div()
                    .id("beats-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(div().w(px(64.0)).flex_shrink_0())
                                    .children((0..16).map(|step| {
                                        div()
                                            .w(px(30.0))
                                            .flex_shrink_0()
                                            .text_center()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .when(step % 4 == 0, |d| {
                                                d.child((step + 1).to_string())
                                            })
                                    })),
                            )
                            .children(rows),
                    ),
            )
            .into_any_element()
    }
}
