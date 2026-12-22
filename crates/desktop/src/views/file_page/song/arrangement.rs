//! The whole song at a glance: its sections across, its tracks down, and what each track plays.
use super::*;
use crate::models::song::audio::chord_pitches;
use crate::theme::TypeScale as _;
use gpui::{Bounds, fill, point, size};

/// The narrowest a bar is drawn: a longer song scrolls.
const BAR_MIN_WIDTH: f32 = 96.0;
/// The column that names the tracks.
const NAMES_WIDTH: f32 = 132.0;
const LANE_HEIGHT: f32 = 36.0;
/// The ruler and the sections above the lanes.
const HEAD_HEIGHT: f32 = 46.0;
/// A clip draws at most this many marks; a section longer than that shows its start.
const MARKS_MAX: usize = 2048;

/// What a track is heard as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Melody,
    Chords,
    Bass,
    Drums,
    /// The player has no voice for it yet, so its lane stays empty.
    Silent,
}

impl Part {
    fn of(track: &Track) -> Self {
        match track.part.to_ascii_lowercase().as_str() {
            "melody" | "voice" | "vocal" | "vocals" => Self::Melody,
            "chord" | "chords" | "accompaniment" => Self::Chords,
            "bass" => Self::Bass,
            "drum" | "drums" | "percussion" => Self::Drums,
            _ => Self::Silent,
        }
    }

    fn editor(self) -> SongTab {
        match self {
            Self::Drums => SongTab::Beats,
            Self::Melody => SongTab::PianoRoll,
            _ => SongTab::Lyrics,
        }
    }
}

/// One thing a clip plays: where it starts and how long it lasts in bars from the clip's start,
/// and where it sits from the clip's top, as a share.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    at: f32,
    bars: f32,
    top: f32,
}

/// The chords heard in a section with where each starts and ends, in bars from its start. A chord
/// sustains until the next, across section boundaries too.
fn chords_in(song: &Song, start_bar: u32, bars: u32) -> Vec<(f32, f32, String)> {
    let beats = song.beats_per_bar().max(1.0);
    let end = bars as f32;
    let mut chords: Vec<(f32, &str)> = song
        .chords
        .iter()
        .filter(|chord| chord_pitches(&chord.symbol).is_some())
        .map(|chord| {
            let at = f64::from(chord.bar) - f64::from(start_bar) + (chord.beat - 1.0) / beats;
            (at as f32, chord.symbol.as_str())
        })
        .collect();
    chords.sort_by(|a, b| a.0.total_cmp(&b.0));
    chords
        .iter()
        .enumerate()
        .filter_map(|(ix, (at, symbol))| {
            let until = chords.get(ix + 1).map_or(end, |next| next.0).min(end);
            let at = at.max(0.0);
            (until > at).then(|| (at, until, (*symbol).to_owned()))
        })
        .collect()
}

/// What `part` plays in a section, or nothing when it rests there.
fn marks_in(song: &Song, track: &Track, part: Part, start_bar: u32, bars: u32) -> Vec<Mark> {
    let beats = song.beats_per_bar().max(1.0) as f32;
    // Heights follow the song's own range, so a small tune still has a shape.
    let spread = |pitch: i32, low: i32, high: i32| {
        0.12 + 0.76 * (high - pitch) as f32 / (high - low).max(1) as f32
    };
    match part {
        Part::Melody => {
            let pitched = |note: &crate::models::song::Note| midi(note.pitch.as_deref()?);
            let heard: Vec<i32> = song.notes.iter().filter_map(pitched).collect();
            let low = heard.iter().copied().min().unwrap_or(60);
            let high = heard.iter().copied().max().unwrap_or(72);
            song.notes
                .iter()
                .filter(|n| n.bar >= start_bar && n.bar < start_bar.saturating_add(bars))
                .filter_map(|n| {
                    Some(Mark {
                        at: (n.bar - start_bar) as f32 + (n.beat as f32 - 1.0).max(0.0) / beats,
                        bars: n.duration as f32 / beats,
                        top: spread(pitched(n)?, low, high),
                    })
                })
                .take(MARKS_MAX)
                .collect()
        }
        Part::Bass => chords_in(song, start_bar, bars)
            .into_iter()
            .filter_map(|(at, until, symbol)| {
                let root = i32::from(*chord_pitches(&symbol)?.first()?).rem_euclid(12);
                Some(Mark {
                    at,
                    bars: until - at,
                    top: spread(root, 0, 11),
                })
            })
            .collect(),
        Part::Drums => {
            let steps = track.drum_steps();
            (0..bars)
                .flat_map(|bar| {
                    steps.iter().enumerate().flat_map(move |(row, steps)| {
                        steps
                            .iter()
                            .enumerate()
                            .filter(|(_, on)| **on)
                            .map(move |(step, _)| Mark {
                                at: bar as f32 + step as f32 / 16.0,
                                bars: 0.04,
                                top: 0.82 - row as f32 * 0.32,
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .take(MARKS_MAX)
                .collect()
        }
        Part::Chords | Part::Silent => Vec::new(),
    }
}

/// How wide one bar is drawn: a short song spreads over the whole page.
fn bar_width(total: u32, page: f32) -> f32 {
    ((page - NAMES_WIDTH) / total.max(1) as f32).max(BAR_MIN_WIDTH)
}

/// The bars that carry a number, so a very long song still draws a readable ruler.
fn numbered(total: u32) -> impl Iterator<Item = u32> {
    (0..=total).step_by((total as usize / 256).max(1))
}

impl FilePage {
    pub(super) fn render_arrangement(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let total = song.total_bars().max(1);
        let bar_width = bar_width(total, editor_width);
        let width = px(total as f32 * bar_width);
        let bar_x = |bar: u32| px(bar as f32 * bar_width);
        let ruler = numbered(total).filter(|bar| *bar < total).map(|bar| {
            div()
                .absolute()
                .top(px(3.0))
                .left(bar_x(bar) + px(6.0))
                .type_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child((bar + 1).to_string())
        });
        let sections = song.sections.iter().enumerate().map(|(ix, section)| {
            let selected = self.song.section == Some(ix);
            div()
                .id(piece_id("arrangement-section", ix))
                .absolute()
                .top_0()
                .bottom(px(2.0))
                .left(bar_x(section.start_bar.saturating_sub(1)) + px(1.0))
                .w(px(section.bars as f32 * bar_width - 2.0))
                .px(px(6.0))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .rounded(RADIUS_SM)
                .bg(if selected {
                    rush.accent_surface
                } else {
                    rush.fill
                })
                .type_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if selected {
                    rush.accent_text
                } else {
                    rush.text_muted
                })
                .cursor_pointer()
                .child(section.name.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.pick_line(ix, None, cx)))
        });
        let names = song.tracks.iter().enumerate().map(|(ix, track)| {
            h_flex()
                .id(piece_id("arrangement-track", ix))
                .h(px(LANE_HEIGHT))
                .flex_shrink_0()
                .pl_3()
                .pr_2()
                .gap_2()
                .items_center()
                .cursor_pointer()
                .when(self.song.track == Some(ix), |d| d.bg(rush.selection))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_track(ix, cx)))
                .child(
                    div()
                        .size(px(8.0))
                        .flex_shrink_0()
                        .rounded(crate::theme::RADIUS_PILL)
                        .bg(track_color(&track.part, &rush)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_size(TYPE_SECONDARY)
                        .text_color(if track.mute {
                            rush.text_subtle
                        } else {
                            rush.text
                        })
                        .child(part_label(&track.part)),
                )
                .when(track.mute, |d| {
                    d.child(
                        gpui_component::Icon::new(KitIcon::VolumeX)
                            .size(crate::theme::ICON_SM)
                            .text_color(rush.text_subtle),
                    )
                })
        });
        let lanes = song.tracks.iter().enumerate().map(|(ix, track)| {
            let part = Part::of(track);
            let clips = song
                .sections
                .iter()
                .enumerate()
                .filter_map(|(sx, section)| {
                    self.render_clip(song, (ix, track, part), (sx, section), bar_width, rush, cx)
                });
            div()
                .w(width)
                .h(px(LANE_HEIGHT))
                .flex_shrink_0()
                .relative()
                .border_b_1()
                .border_color(rush.hair)
                .when(self.song.track == Some(ix), |d| d.bg(rush.fill))
                .children(clips)
        });
        let bars = numbered(total).map(|bar| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(bar_x(bar))
                .w(px(1.0))
                .bg(rush.hair)
        });
        h_flex()
            .items_start()
            // As tall as its tracks, until the editor under it would lose its room.
            .h(px(
                HEAD_HEIGHT + song.tracks.len().max(1) as f32 * LANE_HEIGHT
            ))
            .max_h(relative(0.42))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                div()
                    .id("song-arrangement-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .items_start()
                            .child(
                                v_flex()
                                    .w(px(NAMES_WIDTH))
                                    .flex_shrink_0()
                                    .border_r_1()
                                    .border_color(rush.hair)
                                    .child(div().h(px(HEAD_HEIGHT)).flex_shrink_0())
                                    .children(names),
                            )
                            // The names stay while the song moves along beside them.
                            .child(
                                div()
                                    .id("song-lanes-scroll")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_x_scroll()
                                    .child(
                                        v_flex()
                                            .relative()
                                            .w(width)
                                            .children(bars)
                                            .child(
                                                div()
                                                    .h(px(HEAD_HEIGHT - 24.0))
                                                    .relative()
                                                    .children(ruler),
                                            )
                                            .child(div().h(px(24.0)).relative().children(sections))
                                            .children(lanes)
                                            .children(self.song.playhead(song).map(|at| {
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .bottom_0()
                                                    .left(width * at.clamp(0.0, 1.0))
                                                    .w(px(2.0))
                                                    .bg(rush.accent)
                                            })),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// What one track plays in one section; `None` where it rests.
    fn render_clip(
        &self,
        song: &Song,
        (ix, track, part): (usize, &Track, Part),
        (sx, section): (usize, &crate::models::song::Section),
        bar_width: f32,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let marks = marks_in(song, track, part, section.start_bar, section.bars);
        let chords = if part == Part::Chords {
            chords_in(song, section.start_bar, section.bars)
        } else {
            Vec::new()
        };
        if marks.is_empty() && chords.is_empty() {
            return None;
        }
        let color = track_color(&track.part, &rush);
        let strength = if track.mute { 0.35 } else { 1.0 };
        let selected = self.song.track == Some(ix) && self.song.section == Some(sx);
        let paint = gpui::canvas(
            |_, _, _| (),
            move |area, (), window, _| {
                for mark in &marks {
                    let thick = px(3.0);
                    let at = point(
                        area.left() + px(mark.at * bar_width),
                        area.top() + (area.size.height - thick) * mark.top,
                    );
                    let wide = px((mark.bars * bar_width - 1.0).max(3.0));
                    window.paint_quad(
                        fill(Bounds::new(at, size(wide, thick)), color.opacity(strength))
                            .corner_radii(px(1.5)),
                    );
                }
            },
        )
        .absolute()
        .top(px(3.0))
        .bottom(px(3.0))
        .left_0()
        .right_0();
        let chords = chords.into_iter().map(|(at, until, symbol)| {
            div()
                .absolute()
                .top(px(4.0))
                .bottom(px(4.0))
                .left(px(at * bar_width + 3.0))
                .w(px(((until - at) * bar_width - 6.0).max(2.0)))
                .px_1()
                .rounded(RADIUS_SM)
                .overflow_hidden()
                .whitespace_nowrap()
                .bg(color.opacity(0.22 * strength))
                .type_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(if track.mute {
                    rush.text_subtle
                } else {
                    rush.text
                })
                .child(symbol)
        });
        Some(
            div()
                .id(piece_id(&format!("arrangement-clip-{ix}"), sx))
                .absolute()
                .top(px(3.0))
                .bottom(px(3.0))
                .left(px(
                    section.start_bar.saturating_sub(1) as f32 * bar_width + 1.0
                ))
                .w(px(section.bars as f32 * bar_width - 2.0))
                .rounded(RADIUS_SM)
                .overflow_hidden()
                .bg(color.opacity(0.14 * strength))
                .border_1()
                .border_color(if selected { color } else { color.opacity(0.0) })
                .child(paint)
                .children(chords)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pick_track(ix, cx);
                    this.song.section = Some(sx);
                    this.song.tab = part.editor();
                    this.sync_selection(cx);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: a short song leaves the end of a wide page empty, or a long one is
    // squeezed until its bars can't be read.
    #[test]
    fn a_short_song_fills_the_page_and_a_long_one_scrolls() {
        assert_eq!(NAMES_WIDTH + 12.0 * bar_width(12, 1728.0), 1728.0);
        assert_eq!(bar_width(200, 1728.0), BAR_MIN_WIDTH);
        assert_eq!(
            bar_width(12, 0.0),
            BAR_MIN_WIDTH,
            "before the page is measured"
        );
    }

    fn song() -> Song {
        serde_json::from_value(serde_json::json!({
            "format": "rushdino.song", "version": 1, "title": "T", "key": "Am", "meter": "4/4",
            "tempo": 100,
            "sections": [{"name": "Verse", "startBar": 1, "bars": 2}, {"name": "Hook", "startBar": 3, "bars": 2}],
            "notes": [
                {"bar": 1, "beat": 3, "pitch": "A4", "duration": 2},
                {"bar": 3, "beat": 1, "pitch": "E5", "duration": 1}
            ],
            "chords": [{"bar": 2, "beat": 1, "symbol": "F"}, {"bar": 4, "beat": 3, "symbol": "G"}],
            "tracks": [{"part": "melody"}, {"part": "drums"}, {"part": "strings"}]
        }))
        .unwrap()
    }

    #[test]
    fn a_chord_sounds_until_the_next_one_across_sections() {
        let song = song();
        assert_eq!(chords_in(&song, 1, 2), [(1.0, 2.0, "F".into())]);
        assert_eq!(
            chords_in(&song, 3, 2),
            [(0.0, 1.5, "F".into()), (1.5, 2.0, "G".into())]
        );
    }

    #[test]
    fn clips_draw_only_what_their_section_plays() {
        let song = song();
        let melody = marks_in(&song, &song.tracks[0], Part::Melody, 1, 2);
        assert_eq!(melody.len(), 1);
        assert_eq!((melody[0].at, melody[0].bars), (0.5, 0.5));
        let hook = marks_in(&song, &song.tracks[0], Part::Melody, 3, 2);
        assert!(hook[0].top < melody[0].top, "a higher note sits higher");
        // The one-bar pattern repeats in every bar.
        assert_eq!(marks_in(&song, &song.tracks[1], Part::Drums, 1, 2).len(), 8);
        assert!(marks_in(&song, &song.tracks[2], Part::of(&song.tracks[2]), 1, 2).is_empty());
    }
}
