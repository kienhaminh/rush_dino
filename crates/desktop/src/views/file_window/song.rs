//! A song (`*.song`): the song's tempo, key and meter, its sections laid out over the tracks,
//! and below them the lyrics with their chords, the melody as a piano roll, and the mixer.
//! Picking a lyric line tells the team which line the user means; muting a track writes the
//! file back.

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{h_flex, v_flex};

use super::{FileWindow, piece_id, spawn_api};
use crate::models::song::{Song, clock, part_label};
use crate::theme::{
    RADIUS_MD, RADIUS_PILL, RADIUS_SM, RADIUS_TRACK, RADIUS_XS, RushTheme, TYPE_BODY, TYPE_MICRO,
    TYPE_SECONDARY,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SongTab {
    #[default]
    Lyrics,
    PianoRoll,
    Mixer,
}

impl SongTab {
    const ALL: [Self; 3] = [Self::Lyrics, Self::PianoRoll, Self::Mixer];

    fn label(self) -> &'static str {
        match self {
            Self::Lyrics => "Lyrics",
            Self::PianoRoll => "Piano roll",
            Self::Mixer => "Mixer",
        }
    }
}

#[derive(Default)]
pub(super) struct SongState {
    song: Option<Song>,
    error: Option<String>,
    modified_at: Option<String>,
    saving: bool,
    /// A change made while a save was in flight; it saves once that one lands.
    unsaved: bool,
    tab: SongTab,
    /// The picked section, and the picked lyric line in it.
    section: Option<usize>,
    line: Option<usize>,
}

impl SongState {
    pub fn selection_label(&self) -> Option<String> {
        let song = self.song.as_ref()?;
        let section = song.sections.get(self.section?)?;
        Some(match self.line {
            Some(line) => format!("{}, line {}", section.name, line + 1),
            None => section.name.clone(),
        })
    }
}

/// A pitch name ("E5", "C#4", "Bb3") as a MIDI note number.
pub(super) fn midi(pitch: &str) -> Option<i32> {
    let mut chars = pitch.chars();
    let base = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (shift, octave) = if let Some(o) = rest.strip_prefix('#') {
        (1, o)
    } else if let Some(o) = rest.strip_prefix('b') {
        (-1, o)
    } else {
        (0, rest.as_str())
    };
    let octave: i32 = octave.parse().ok()?;
    Some((octave + 1) * 12 + base + shift)
}

fn track_color(part: &str, rush: &RushTheme) -> Hsla {
    let s = &rush.series;
    match part {
        "melody" => s.indigo,
        "chords" => s.purple,
        "bass" => s.sky,
        "drums" => s.amber,
        "vocal" | "vocals" => s.green,
        _ => s.grey,
    }
}

impl FileWindow {
    pub(super) fn load_song(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        if self.song.saving {
            return;
        }
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&id, &path).await },
            |this, result, cx| {
                let state = &mut this.song;
                match result {
                    Ok(content) => {
                        if content.file.modified_at.is_some()
                            && content.file.modified_at == state.modified_at
                        {
                            return;
                        }
                        state.modified_at = content.file.modified_at;
                        match Song::parse(content.file.content.as_deref().unwrap_or("")) {
                            Ok(song) => {
                                if state.section.is_none_or(|ix| ix >= song.sections.len()) {
                                    state.section = (!song.sections.is_empty()).then_some(0);
                                    state.line = None;
                                }
                                state.song = Some(song);
                                state.error = None;
                            }
                            Err(err) => state.error = Some(err),
                        }
                    }
                    Err(err) => state.error = Some(err.message),
                }
                this.sync_composer(cx);
            },
        );
    }

    fn save_song(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(song)) = (self.api(cx), self.song.song.as_ref()) else {
            return;
        };
        // One save at a time, each naming the version the last one wrote.
        if self.song.saving {
            self.song.unsaved = true;
            return;
        }
        self.song.unsaved = false;
        let content = song.to_text();
        let expected = self.song.modified_at.clone();
        let (id, path) = (self.space_id.clone(), self.path.clone());
        self.song.saving = true;
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_write_file(&id, &path, content, expected).await },
            |this, result, cx| {
                this.song.saving = false;
                match result {
                    Ok(answer) => {
                        this.song.modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        if this.song.unsaved {
                            this.save_song(cx);
                        }
                    }
                    Err(err) => {
                        // Someone else wrote it first: show theirs, and say the change was not kept.
                        this.song.unsaved = false;
                        this.song.error = Some(if err.status_code == Some(409) {
                            "The song changed while you edited it. Your last change was not saved."
                                .to_owned()
                        } else {
                            err.message
                        });
                        this.song.modified_at = None;
                        this.load_song(cx);
                    }
                }
            },
        );
    }

    fn pick_line(&mut self, section: usize, line: Option<usize>, cx: &mut Context<Self>) {
        let same = self.song.section == Some(section) && self.song.line == line;
        self.song.section = Some(section);
        self.song.line = if same { None } else { line };
        self.sync_composer(cx);
        cx.notify();
    }

    fn toggle_mute(&mut self, track: usize, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        let mute = !song.tracks.get(track).is_some_and(|t| t.mute);
        song.set_track_mute(track, mute);
        self.save_song(cx);
        cx.notify();
    }

    pub(super) fn render_song(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(song) = self.song.song.clone() else {
            let text = self
                .song
                .error
                .clone()
                .unwrap_or_else(|| "Opening the song…".to_owned());
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(text)
                .into_any_element();
        };
        v_flex()
            .size_full()
            .child(self.render_transport(&song, rush))
            .child(self.render_arrangement(&song, rush, cx))
            .child(self.render_song_tabs(&song, rush, cx))
            .into_any_element()
    }

    fn render_transport(&self, song: &Song, rush: RushTheme) -> AnyElement {
        let chip = |text: String| {
            div()
                .h(px(22.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(RADIUS_PILL)
                .bg(rush.fill)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(text)
        };
        h_flex()
            .h(px(52.0))
            .flex_shrink_0()
            .px_4()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                div()
                    .mr_1()
                    .font_family(crate::fonts::MONO_FONT_FAMILY)
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(clock(song.duration_secs())),
            )
            .child(chip(format!("{} BPM", song.tempo.round())))
            .when(!song.key.is_empty(), |this| {
                this.child(chip(song.key.clone()))
            })
            .when(!song.meter.is_empty(), |this| {
                this.child(chip(song.meter.clone()))
            })
            .child(div().flex_1())
            .when_some(self.song.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(error),
                )
            })
            .into_any_element()
    }

    fn render_arrangement(
        &self,
        song: &Song,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = song.total_bars().max(1) as f32;
        let picked = self.song.section;
        let label_w = px(92.0);
        let lane_cell =
            |ix: usize, start: u32, bars: u32, text: String, color: Hsla, lane: &str, on: bool| {
                let left = (start.saturating_sub(1)) as f32 / total;
                let width = bars as f32 / total;
                div()
                    .id(piece_id(lane, ix))
                    .absolute()
                    .top(px(2.0))
                    .bottom(px(2.0))
                    .left(relative(left))
                    .w(relative(width))
                    .px_1()
                    .map(|this| {
                        if on {
                            this.border_1().border_color(rush.accent)
                        } else {
                            this.border_l_2().border_color(color)
                        }
                    })
                    .rounded(RADIUS_XS)
                    .bg(color.opacity(0.18))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text)
                    .child(text)
            };
        let header = h_flex()
            .h(px(22.0))
            .child(div().w(label_w).flex_shrink_0())
            .child(div().flex_1().relative().h_full().children(
                song.sections.iter().enumerate().map(|(ix, section)| {
                    let left = section.start_bar.saturating_sub(1) as f32 / total;
                    div()
                        .id(piece_id("song-section", ix))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(left))
                        .w(relative(section.bars as f32 / total))
                        .px_1()
                        .pr(px(2.0))
                        .child(
                            div()
                                .size_full()
                                .px_1p5()
                                .rounded(RADIUS_SM)
                                .bg(if picked == Some(ix) {
                                    rush.selection
                                } else {
                                    rush.item
                                })
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(section.name.clone()),
                        )
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_line(ix, None, cx)))
                }),
            ));
        let lanes = song.tracks.iter().enumerate().map(|(ix, track)| {
            let color = track_color(&track.part, &rush);
            let cells: Vec<AnyElement> = match track.part.as_str() {
                "chords" => song
                    .sections
                    .iter()
                    .enumerate()
                    .filter_map(|(sx, s)| {
                        let symbols: Vec<String> = song
                            .chords
                            .iter()
                            .filter(|c| c.bar >= s.start_bar && c.bar < s.start_bar + s.bars)
                            .map(|c| c.symbol.clone())
                            .collect();
                        (!symbols.is_empty()).then(|| {
                            let mut unique = symbols.clone();
                            unique.dedup();
                            lane_cell(
                                sx,
                                s.start_bar,
                                s.bars,
                                unique.join(" · "),
                                color,
                                "song-chords",
                                false,
                            )
                            .into_any_element()
                        })
                    })
                    .collect(),
                "melody" | "vocal" | "vocals" => song
                    .sections
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| {
                        song.notes.iter().any(|n| {
                            n.pitch.is_some()
                                && n.bar >= s.start_bar
                                && n.bar < s.start_bar + s.bars
                        })
                    })
                    .map(|(sx, s)| {
                        // The picked section's melody clip wears the selection ring.
                        let on = track.part == "melody" && picked == Some(sx);
                        lane_cell(
                            sx,
                            s.start_bar,
                            s.bars,
                            s.name.clone(),
                            color,
                            &format!("song-lane-{ix}"),
                            on,
                        )
                        .into_any_element()
                    })
                    .collect(),
                _ => vec![
                    lane_cell(
                        0,
                        1,
                        total as u32,
                        song.style
                            .clone()
                            .unwrap_or_else(|| part_label(&track.part)),
                        color,
                        &format!("song-lane-{ix}"),
                        false,
                    )
                    .into_any_element(),
                ],
            };
            h_flex()
                .h(px(26.0))
                .when(track.mute, |this| this.opacity(0.45))
                .child(
                    h_flex()
                        .w(label_w)
                        .flex_shrink_0()
                        .gap_1p5()
                        .items_center()
                        .child(div().w(px(3.0)).h(px(14.0)).rounded(px(2.0)).bg(color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(TYPE_MICRO)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(part_label(&track.part)),
                        )
                        .child(
                            div()
                                .id(piece_id("song-mute", ix))
                                .size(px(18.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .cursor_pointer()
                                .bg(if track.mute {
                                    rush.attention_fill
                                } else {
                                    rush.fill
                                })
                                .text_size(px(10.0))
                                .text_color(if track.mute {
                                    rush.on_attention
                                } else {
                                    rush.text_muted
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.toggle_mute(ix, cx)),
                                )
                                .child("M"),
                        )
                        .child(div().w(px(6.0))),
                )
                .child(
                    div()
                        .flex_1()
                        .relative()
                        .h(px(22.0))
                        .rounded(RADIUS_XS)
                        .bg(rush.item)
                        .children(cells),
                )
                .into_any_element()
        });
        v_flex()
            .flex_shrink_0()
            .px_4()
            .py_3()
            .gap_1()
            .border_b_1()
            .border_color(rush.hair)
            .child(header)
            .children(lanes)
            .into_any_element()
    }

    fn render_song_tabs(&self, song: &Song, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.song.tab;
        let tabs = h_flex()
            .p_0p5()
            .gap_0p5()
            .rounded(RADIUS_TRACK)
            .bg(rush.fill)
            .children(SongTab::ALL.into_iter().map(|t| {
                div()
                    .id(piece_id("song-tab", t.label()))
                    .h(px(24.0))
                    .px_2p5()
                    .flex()
                    .items_center()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .text_size(TYPE_SECONDARY)
                    .when(t == tab, |this| {
                        this.bg(rush.raised)
                            .text_color(rush.text)
                            .shadow(rush.shadow_control())
                    })
                    .when(t != tab, |this| this.text_color(rush.text_muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.song.tab = t;
                        cx.notify();
                    }))
                    .child(t.label())
            }));
        let where_label = self
            .song
            .section
            .and_then(|ix| song.sections.get(ix))
            .map(|s| {
                format!(
                    "{} · bars {} to {}",
                    s.name,
                    s.start_bar,
                    s.start_bar + s.bars.saturating_sub(1)
                )
            });
        let body = match tab {
            SongTab::Lyrics => self.render_lyrics(song, rush, cx),
            SongTab::PianoRoll => self.render_piano_roll(song, rush),
            SongTab::Mixer => self.render_mixer(song, rush, cx),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .px_4()
            .py_3()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .child(tabs)
                    .child(div().flex_1())
                    .children(where_label.map(|l| {
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(l)
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .rounded(RADIUS_MD)
                    .bg(rush.item)
                    .p_3()
                    .child(body),
            )
            .into_any_element()
    }

    fn render_lyrics(&self, song: &Song, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let mut blocks: Vec<AnyElement> = Vec::new();
        for (sx, section) in song.sections.iter().enumerate() {
            let lines = song.lyric_lines(section);
            if lines.is_empty() {
                continue;
            }
            let rows = lines.into_iter().enumerate().map(|(lx, line)| {
                let picked = self.song.section == Some(sx) && self.song.line == Some(lx);
                v_flex()
                    .id(piece_id(&format!("song-line-{sx}"), lx))
                    .px_1p5()
                    .py_0p5()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .when(picked, |this| this.bg(rush.accent_surface))
                    .hover(|this| this.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_line(sx, Some(lx), cx)))
                    .when(!line.chords.is_empty(), |this| {
                        this.child(
                            div()
                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                .text_size(TYPE_MICRO)
                                .text_color(rush.accent_text)
                                .child(line.chords.join("   ")),
                        )
                    })
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(line.text),
                    )
            });
            blocks.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_subtle)
                            .child(section.name.clone()),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }
        if blocks.is_empty() {
            blocks.push(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child("No lyrics yet. Ask the team to write them.")
                    .into_any_element(),
            );
        }
        div()
            .id("song-lyrics")
            .size_full()
            .overflow_y_scroll()
            .child(v_flex().gap_4().children(blocks))
            .into_any_element()
    }

    /// The picked section's melody: one row per pitch from the lowest to the highest note.
    fn render_piano_roll(&self, song: &Song, rush: RushTheme) -> AnyElement {
        let Some(section) = self.song.section.and_then(|ix| song.sections.get(ix)) else {
            return div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child("Pick a section above.")
                .into_any_element();
        };
        let beats = song.beats_per_bar() as f32;
        let span = section.bars as f32 * beats;
        let notes: Vec<(i32, f32, f32, String)> = song
            .notes
            .iter()
            .filter(|n| n.bar >= section.start_bar && n.bar < section.start_bar + section.bars)
            .filter_map(|n| {
                let pitch = n.pitch.as_deref()?;
                let start =
                    (n.bar - section.start_bar) as f32 * beats + (n.beat as f32 - 1.0).max(0.0);
                Some((midi(pitch)?, start, n.duration as f32, pitch.to_owned()))
            })
            .collect();
        if notes.is_empty() || span <= 0.0 {
            return div()
                .text_size(TYPE_SECONDARY)
                .text_color(rush.text_subtle)
                .child("This section has no melody yet.")
                .into_any_element();
        }
        let low = notes.iter().map(|n| n.0).min().unwrap_or(60);
        let high = notes.iter().map(|n| n.0).max().unwrap_or(72);
        let rows = (high - low + 1) as f32;
        let color = rush.series.indigo;
        let cells = notes.into_iter().map(|(pitch, start, duration, name)| {
            div()
                .absolute()
                .left(relative(start / span))
                .w(relative((duration / span).max(0.005)))
                .top(relative((high - pitch) as f32 / rows))
                .h(relative(1.0 / rows))
                .p(px(1.0))
                .child(
                    div()
                        .size_full()
                        .rounded(px(3.0))
                        .bg(color)
                        .text_size(px(9.0))
                        .text_color(rush.on_accent)
                        .px_0p5()
                        .overflow_hidden()
                        .child(name),
                )
        });
        let bar_lines = (1..section.bars).map(|b| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(b as f32 / section.bars as f32))
                .w(px(1.0))
                .bg(rush.hair)
        });
        div()
            .size_full()
            .relative()
            .children(bar_lines)
            .children(cells)
            .into_any_element()
    }

    fn render_mixer(&self, song: &Song, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let rows = song.tracks.iter().enumerate().map(|(ix, track)| {
            let color = track_color(&track.part, &rush);
            h_flex()
                .h(px(36.0))
                .gap_3()
                .items_center()
                .child(div().w(px(3.0)).h(px(16.0)).rounded(px(2.0)).bg(color))
                .child(
                    div()
                        .w(px(110.0))
                        .text_size(TYPE_BODY)
                        .text_color(rush.text)
                        .child(part_label(&track.part)),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(6.0))
                        .rounded(px(3.0))
                        .bg(rush.fill)
                        .child(
                            div()
                                .h_full()
                                .w(relative(track.volume.clamp(0.0, 1.0) as f32))
                                .rounded(px(3.0))
                                .bg(color),
                        ),
                )
                .child(
                    div()
                        .w(px(40.0))
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(format!("{}%", (track.volume * 100.0).round())),
                )
                .when(track.solo, |this| {
                    this.child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.accent_text)
                            .child("Solo"),
                    )
                })
                .child(
                    div()
                        .id(piece_id("song-mixer-mute", ix))
                        .h(px(24.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .text_size(TYPE_MICRO)
                        .bg(if track.mute {
                            rush.attention_fill
                        } else {
                            rush.fill
                        })
                        .text_color(if track.mute {
                            rush.on_attention
                        } else {
                            rush.text_muted
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_mute(ix, cx)))
                        .child(if track.mute { "Muted" } else { "Mute" }),
                )
        });
        v_flex().gap_1().children(rows).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::midi;

    #[test]
    fn reads_pitch_names() {
        assert_eq!(midi("C4"), Some(60));
        assert_eq!(midi("A4"), Some(69));
        assert_eq!(midi("C#4"), Some(61));
        assert_eq!(midi("Bb3"), Some(58));
        assert_eq!(midi("E5"), Some(76));
        assert_eq!(midi("H2"), None);
    }
}
