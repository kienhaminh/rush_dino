//! Arrangement and editors for a song file.
use super::*;
use crate::theme::{SmoothHoverExt as _, TypeScale as _};
use gpui_component::tab::{Tab, TabBar};

const BAR_WIDTH: f32 = 100.0;

impl FileWindow {
    pub(super) fn render_workbench(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = self.song.tab;
        let tabs = TabBar::new("song-tabs")
            .underline()
            .children(SongTab::ALL.map(|item| {
                Tab::new()
                    .label(item.label())
                    .debug_selector(move || format!("song-tab-{}", item.label()))
            }))
            .selected_index(
                SongTab::ALL
                    .iter()
                    .position(|item| *item == tab)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, &index, _, cx| {
                if let Some(tab) = SongTab::ALL.get(index) {
                    this.song.tab = *tab;
                    cx.notify();
                }
            }));
        let body = match tab {
            SongTab::Beats => self.render_beats(song, rush, cx),
            SongTab::Lyrics => self.workbench_lyrics(song, rush, cx),
            SongTab::PianoRoll => self.workbench_piano(song, rush, editor_width, cx),
            SongTab::Mixer => self.workbench_mixer(song, rush, cx),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.workbench_arrangement(song, rush, cx))
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(tabs),
            )
            .child(div().flex_1().min_h_0().p_3().child(body))
            .into_any_element()
    }

    fn workbench_arrangement(
        &self,
        song: &Song,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let total = song.total_bars().max(1);
        let width = px(total as f32 * BAR_WIDTH);
        let sections = song.sections.iter().enumerate().map(|(ix, section)| {
            div()
                .id(piece_id("arrangement-section", ix))
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(section.start_bar.saturating_sub(1) as f32 * BAR_WIDTH))
                .w(px(section.bars as f32 * BAR_WIDTH))
                .px_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .rounded(RADIUS_SM)
                .bg(if self.song.section == Some(ix) {
                    rush.selection
                } else {
                    rush.fill
                })
                .type_size(TYPE_MICRO)
                .text_color(rush.text)
                .cursor_pointer()
                .child(section.name.clone())
                .on_click(cx.listener(move |this, _, _, cx| this.pick_line(ix, None, cx)))
        });
        let lanes = song.tracks.iter().enumerate().map(|(ix, track)| {
            let color = track_color(&track.part, &rush);
            let clips = song
                .sections
                .iter()
                .enumerate()
                .filter_map(|(sx, section)| {
                    let end = section.start_bar.saturating_add(section.bars);
                    let part = track.part.to_ascii_lowercase();
                    let is_melody =
                        matches!(part.as_str(), "melody" | "voice" | "vocal" | "vocals");
                    let is_drums = matches!(part.as_str(), "drum" | "drums" | "percussion");
                    let is_harmony =
                        matches!(part.as_str(), "chord" | "chords" | "bass" | "accompaniment");
                    let content = if is_melody {
                        if song.notes.iter().any(|n| {
                            n.bar >= section.start_bar
                                && n.bar < end
                                && n.pitch
                                    .as_deref()
                                    .and_then(crate::models::song::pitch_to_midi)
                                    .is_some()
                        }) {
                            section.name.clone()
                        } else {
                            String::new()
                        }
                    } else if is_harmony {
                        // Chords sustain until the next chord, including across section boundaries.
                        song.chords
                            .iter()
                            .filter(|c| {
                                c.bar < section.start_bar
                                    && crate::models::song::audio::chord_pitches(&c.symbol)
                                        .is_some()
                                    && !song.chords.iter().any(|first| {
                                        first.bar == section.start_bar
                                            && first.beat <= 1.0
                                            && crate::models::song::audio::chord_pitches(
                                                &first.symbol,
                                            )
                                            .is_some()
                                    })
                            })
                            .max_by(|a, b| {
                                (a.bar, a.beat)
                                    .partial_cmp(&(b.bar, b.beat))
                                    .unwrap_or(std::cmp::Ordering::Equal)
                            })
                            .into_iter()
                            .chain(song.chords.iter().filter(|c| {
                                c.bar >= section.start_bar
                                    && c.bar < end
                                    && crate::models::song::audio::chord_pitches(&c.symbol)
                                        .is_some()
                            }))
                            .map(|c| c.symbol.clone())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else if is_drums
                        && (!track.extra.contains_key("steps")
                            || track.drum_steps().iter().flatten().any(|on| *on))
                    {
                        "Beat".to_owned()
                    } else {
                        String::new()
                    };
                    if content.is_empty() {
                        return None;
                    }
                    let preview = song.notes.iter().filter_map(|note| {
                        if !is_melody || note.bar < section.start_bar || note.bar >= end {
                            return None;
                        }
                        let pitch = midi(note.pitch.as_deref()?)?;
                        let beats = song.beats_per_bar().max(1.0) as f32;
                        let x = (note.bar - section.start_bar) as f32 * BAR_WIDTH
                            + (note.beat as f32 - 1.0).max(0.0) * BAR_WIDTH / beats;
                        Some(
                            div()
                                .absolute()
                                .left(px(x))
                                .top(px(2.0 + (127 - pitch.clamp(0, 127)) as f32 / 127.0 * 15.0))
                                .w(px((note.duration as f32 * BAR_WIDTH / beats).max(3.0)))
                                .h(px(3.0))
                                .rounded(crate::theme::RADIUS_MARK)
                                .bg(color),
                        )
                    });
                    Some(
                        div()
                            .id(piece_id(&format!("arrangement-clip-{ix}"), sx))
                            .absolute()
                            .top(px(2.0))
                            .bottom(px(2.0))
                            .left(px(section.start_bar.saturating_sub(1) as f32 * BAR_WIDTH))
                            .w(px(section.bars as f32 * BAR_WIDTH))
                            .px_1()
                            .rounded(RADIUS_SM)
                            .bg(color.opacity(0.2))
                            .border_l_2()
                            .border_color(color)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text)
                            .when(!is_melody, |d| d.child(content))
                            .children(preview)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_track(ix, cx);
                                this.pick_line(sx, None, cx);
                                this.song.tab = if is_drums {
                                    SongTab::Beats
                                } else if is_melody {
                                    SongTab::PianoRoll
                                } else {
                                    SongTab::Lyrics
                                };
                                cx.notify();
                            })),
                    )
                });
            h_flex()
                .h(px(28.0))
                .flex_shrink_0()
                .border_b_1()
                .border_color(rush.hair)
                .child(
                    div()
                        .id(piece_id("arrangement-track", ix))
                        .w(px(125.0))
                        .h_full()
                        .flex_shrink_0()
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .when(self.song.track == Some(ix), |d| d.bg(rush.selection))
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_track(ix, cx)))
                        .child(
                            div()
                                .w(px(3.0))
                                .h(px(14.0))
                                .bg(color)
                                .rounded(crate::theme::RADIUS_MARK),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(part_label(&track.part)),
                        ),
                )
                .child(
                    div()
                        .w(width)
                        .h_full()
                        .relative()
                        .bg(rush.item)
                        .children(
                            (0..=total)
                                .step_by((total as usize / 256).max(1))
                                .map(|bar| {
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(px(bar as f32 * BAR_WIDTH))
                                        .w(px(1.0))
                                        .bg(rush.hair)
                                }),
                        )
                        .children(clips),
                )
        });
        v_flex()
            .h(relative(0.35))
            .min_h(px(150.0))
            .max_h(px(250.0))
            .flex_shrink_0()
            .min_h_0()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .h(px(30.0))
                    .flex_shrink_0()
                    .px_3()
                    .items_center()
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_muted)
                            .child("Arrangement"),
                    )
                    .child(div().flex_1())
                    .child(
                        action_icon(
                            "song-duplicate-section",
                            KitIcon::Copy,
                            "Duplicate selected section",
                        )
                        .disabled(self.song.section.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.duplicate_section(cx))),
                    )
                    .child(
                        action_icon("song-add-section", KitIcon::Plus, "Add section")
                            .on_click(cx.listener(|this, _, _, cx| this.add_section(cx))),
                    ),
            )
            .child(
                div()
                    .id("song-arrangement-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .relative()
                            .w(px(125.0 + total as f32 * BAR_WIDTH))
                            .child(
                                h_flex()
                                    .h(px(20.0))
                                    .flex_shrink_0()
                                    .child(div().w(px(125.0)).flex_shrink_0())
                                    .child(div().w(width).h_full().relative().children(
                                        (1..=total).step_by((total as usize / 256).max(1)).map(
                                            |bar| {
                                                div()
                                                    .absolute()
                                                    .top_0()
                                                    .left(px((bar - 1) as f32 * BAR_WIDTH))
                                                    .type_size(TYPE_MICRO)
                                                    .text_color(rush.text_subtle)
                                                    .child(bar.to_string())
                                            },
                                        ),
                                    )),
                            )
                            .child(
                                h_flex()
                                    .h(px(22.0))
                                    .child(div().w(px(125.0)).flex_shrink_0())
                                    .child(div().w(width).h_full().relative().children(sections)),
                            )
                            .children(lanes)
                            .when_some(self.song.playhead(song), |d, position| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left(px(125.0
                                            + position.clamp(0.0, 1.0) * total as f32 * BAR_WIDTH))
                                        .w(px(2.0))
                                        .bg(rush.accent),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

    fn workbench_lyrics(&self, song: &Song, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let mut blocks = Vec::new();
        for (sx, section) in song.sections.iter().enumerate() {
            let lines = song.lyric_lines(section);
            if lines.is_empty() {
                continue;
            }
            let rows = lines.into_iter().enumerate().map(|(lx, line)| {
                let selected = self.song.section == Some(sx) && self.song.line == Some(lx);
                v_flex()
                    .id(piece_id(&format!("workbench-line-{sx}"), lx))
                    .px_2()
                    .py_1()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .bg(if selected {
                        rush.accent_surface
                    } else {
                        gpui::transparent_black()
                    })
                    .smooth()
                    .transition_bg()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_line(sx, Some(lx), cx)))
                    .when(!line.chords.is_empty(), |d| {
                        d.child(
                            div()
                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.accent_text)
                                .child(line.chords.join("   ")),
                        )
                    })
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(line.text),
                    )
            });
            blocks.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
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
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child("No lyrics yet. Ask the team to write them.")
                    .into_any_element(),
            );
        }
        div()
            .id("workbench-lyrics")
            .size_full()
            .overflow_y_scroll()
            .child(v_flex().gap_3().children(blocks))
            .into_any_element()
    }

    fn workbench_piano(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &mut Context<Self>,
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
        let low = relevant
            .iter()
            .map(|(_, _, pitch)| *pitch)
            .min()
            .unwrap_or(60)
            .clamp(0, 60);
        let high = relevant
            .iter()
            .map(|(_, _, pitch)| *pitch)
            .max()
            .unwrap_or(72)
            .clamp(72, 127);
        let low = (low - 6).max(0);
        let high = (high + 6).min(127);
        // Short phrases fill the editor. Longer sections retain a readable beat width and scroll.
        let beat_width = ((editor_width - 24.0 - 52.0) / count.max(1) as f32).max(32.0);
        let width = px(count as f32 * beat_width);
        let height = px((high - low + 1) as f32 * 22.0);
        let keys = (low..=high).rev().map(|pitch| {
            let name = pitch_name(pitch);
            div()
                .h(px(22.0))
                .w(px(52.0))
                .flex_shrink_0()
                .px_2()
                .border_b_1()
                .border_color(rush.hair)
                .bg(if matches!(pitch.rem_euclid(12), 1 | 3 | 6 | 8 | 10) {
                    rush.fill
                } else {
                    rush.item
                })
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(name)
        });
        // One hit region keeps large sections inexpensive, including when scrolled.
        let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let probe_bounds = bounds.clone();
        let probe = gpui::canvas(move |rect, _, _| probe_bounds.set(rect), |_, _, _, _| {})
            .absolute()
            .size_full();
        let lines = (0..=bars).map(|bar| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(bar as f32 * beats as f32 * beat_width))
                .w(px(1.0))
                .bg(rush.hair)
        });
        let pitch_lines = (0..=(high - low + 1)).map(|row| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(row as f32 * 22.0))
                .h(px(1.0))
                .bg(rush.hair)
        });
        let start_bar = section.start_bar;
        let subdivision = self.song.subdivision.max(1);
        let ticks = count.saturating_mul(u32::from(subdivision));
        let beat_lines = (1..ticks.min(2048))
            .filter(move |step| step % (beats * u32::from(subdivision)) != 0)
            .map(move |step| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(step as f32 * beat_width / f32::from(subdivision)))
                    .w(px(1.0))
                    .bg(rush.hair.opacity(0.48))
            });
        let notes = relevant
            .into_iter()
            .filter(|(_, _, pitch)| *pitch >= low && *pitch <= high)
            .map(|(ix, note, pitch)| {
                let start = (note.bar - section.start_bar) as f32 * beats as f32
                    + (note.beat as f32 - 1.0).max(0.0);
                div()
                    .id(piece_id("piano-note", ix))
                    .absolute()
                    .left(px(start * beat_width))
                    .top(px((high - pitch) as f32 * 22.0 + 2.0))
                    .w(px((note.duration as f32 * beat_width).max(6.0)))
                    .h(px(18.0))
                    .px_1()
                    .rounded(RADIUS_SM)
                    .bg(rush.series.slate)
                    .when(self.song.note == Some(ix), |d| {
                        d.border_1().border_color(rush.text)
                    })
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.on_accent)
                    .when(note.duration as f32 * beat_width >= 24.0, |d| {
                        d.child(note.pitch.clone().unwrap_or_default())
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_note(ix, cx);
                        cx.stop_propagation();
                    }))
            });
        let selected = self
            .song
            .note
            .and_then(|ix| song.notes.get(ix))
            .filter(|n| {
                n.bar >= section.start_bar && n.bar < section.start_bar.saturating_add(section.bars)
            })
            .and_then(|n| n.pitch.clone());
        v_flex()
            .size_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(format!("{} · click a beat to add a note", section.name)),
                    )
                    .child(div().flex_1())
                    .children([(1, "1"), (2, "½"), (4, "¼")].map(|(division, label)| {
                        crate::theme::ThemeButton::default_smooth(piece_id("note-grid", division))
                            .label(label)
                            .selected(subdivision == division)
                            .accessibility_label(format!(
                                "Snap to {} beat",
                                match division {
                                    1 => "one",
                                    2 => "half",
                                    _ => "quarter",
                                }
                            ))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.song.subdivision = division;
                                cx.notify();
                            }))
                    }))
                    .when_some(selected, |d, pitch| {
                        d.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(pitch),
                        )
                        .child(
                            action_icon(
                                "note-down",
                                KitIcon::ArrowDown,
                                "Lower selected note one semitone",
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.transpose_note(-1, cx))),
                        )
                        .child(
                            action_icon(
                                "note-up",
                                KitIcon::ArrowUp,
                                "Raise selected note one semitone",
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.transpose_note(1, cx))),
                        )
                        .child(
                            action_icon(
                                "note-shorter",
                                KitIcon::ArrowLeft,
                                "Shorten selected note",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.resize_note(-1.0 / f64::from(subdivision), cx)
                                },
                            )),
                        )
                        .child(
                            action_icon(
                                "note-longer",
                                KitIcon::ArrowRight,
                                "Lengthen selected note",
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.resize_note(1.0 / f64::from(subdivision), cx)
                                },
                            )),
                        )
                        .child(
                            action_icon("note-delete", KitIcon::Trash, "Delete selected note")
                                .on_click(cx.listener(|this, _, _, cx| this.delete_note(cx))),
                        )
                    }),
            )
            .child(
                div()
                    .id("piano-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_x_scroll()
                    .overflow_y_scroll()
                    .child(
                        h_flex()
                            .w(px(52.0 + count as f32 * beat_width))
                            .child(v_flex().children(keys))
                            .child(
                                div()
                                    .w(width)
                                    .h(height)
                                    .relative()
                                    .bg(rush.item)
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
                                            if x >= 0.0 && y >= 0.0 {
                                                let snapped = (x / beat_width
                                                    * f32::from(subdivision))
                                                .floor()
                                                    / f32::from(subdivision);
                                                let step = snapped.floor() as u32;
                                                let pitch = high - (y / 22.0).floor() as i32;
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
                                            }
                                        },
                                    ))
                                    .child(probe)
                                    .children(beat_lines)
                                    .children(lines)
                                    .children(pitch_lines)
                                    .children(notes),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn workbench_mixer(&self, song: &Song, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let rows = song.tracks.iter().enumerate().map(|(ix, track)| {
            let color = track_color(&track.part, &rush);
            let bounds = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
            let probe_bounds = bounds.clone();
            let probe = gpui::canvas(move |rect, _, _| probe_bounds.set(rect), |_, _, _, _| {})
                .absolute()
                .size_full();
            h_flex()
                .h(px(42.0))
                .items_center()
                .gap_2()
                .child(
                    div()
                        .id(piece_id("mixer-track", ix))
                        .w(px(110.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_track(ix, cx)))
                        .child(
                            div()
                                .w(px(3.0))
                                .h(px(16.0))
                                .rounded(crate::theme::RADIUS_MARK)
                                .bg(color),
                        )
                        .child(
                            div()
                                .truncate()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(part_label(&track.part)),
                        ),
                )
                .child(
                    action_icon(
                        piece_id("volume-down", ix),
                        KitIcon::Minus,
                        format!("Decrease {} volume", part_label(&track.part)),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_track_volume(ix, -0.05, cx)),
                    ),
                )
                .child(
                    div()
                        .id(piece_id("volume-fader", ix))
                        .debug_selector(move || format!("song-volume-{ix}"))
                        .flex_1()
                        .h(px(24.0))
                        .relative()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                            let rect = bounds.get();
                            let width: f32 = rect.size.width.into();
                            let x: f32 = (event.position().x - rect.origin.x).into();
                            if width > 0.0 {
                                this.set_track_gain(ix, f64::from((x / width).clamp(0.0, 1.0)), cx);
                            }
                        }))
                        .child(probe)
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .top(px(9.0))
                                .h(px(6.0))
                                .rounded(crate::theme::RADIUS_PILL)
                                .bg(rush.fill)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(track.volume.clamp(0.0, 1.0) as f32))
                                        .rounded(crate::theme::RADIUS_PILL)
                                        .bg(color),
                                ),
                        ),
                )
                .child(
                    div()
                        .w(px(38.0))
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(format!("{}%", (track.volume * 100.0).round())),
                )
                .child(
                    action_icon(
                        piece_id("volume-up", ix),
                        KitIcon::Plus,
                        format!("Increase {} volume", part_label(&track.part)),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_track_volume(ix, 0.05, cx)),
                    ),
                )
                .child(
                    crate::theme::ThemeButton::default_smooth(piece_id("solo", ix))
                        .label("Solo")
                        .selected(track.solo)
                        .toggled(track.solo)
                        .accessibility_label(format!("Solo {} track", part_label(&track.part)))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_solo(ix, cx))),
                )
                .child(self.mute_button("workbench-mute", ix, track, cx))
        });
        div()
            .id("mixer-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(v_flex().children(rows))
            .into_any_element()
    }
}

fn pitch_name(pitch: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!(
        "{}{}",
        NAMES[pitch.rem_euclid(12) as usize],
        pitch.div_euclid(12) - 1
    )
}
