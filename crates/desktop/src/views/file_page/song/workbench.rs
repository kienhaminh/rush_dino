//! The arrangement of a song, and the editor of the part picked in it.
use super::*;
use crate::theme::{SmoothHoverExt as _, TYPE_HEADLINE, TypeScale as _};

/// A line of verse stays readable however wide the page is.
const LYRICS_WIDTH: f32 = 640.0;

impl FilePage {
    pub(super) fn render_workbench(
        &self,
        song: &Song,
        rush: RushTheme,
        editor_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = self.song.tab;
        let page = cx.entity();
        let tabs = crate::theme::segmented(
            "song-tab",
            &SongTab::ALL.map(|item| (item, item.label())),
            tab,
            &rush,
            move |tab, _, cx| {
                page.update(cx, |this, cx| {
                    this.song.tab = tab;
                    cx.notify();
                });
            },
        )
        .toolbar();
        let body = match tab {
            SongTab::Beats => self.render_beats(song, rush, editor_width, cx),
            SongTab::Lyrics => self.workbench_lyrics(song, rush, cx),
            SongTab::PianoRoll => self.render_piano(song, rush, editor_width, cx),
            SongTab::Mixer => self.render_mixer(song, rush, cx),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.render_arrangement(song, rush, editor_width, cx))
            .child(div().flex().flex_shrink_0().px_3().pt_3().child(tabs))
            .child(div().flex_1().min_h_0().p_3().child(body))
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
                    .relative()
                    .children(self.mark(place::line(sx, lx), format!("Lyrics, {}", section.name)))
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
                                .font_family(crate::platform::fonts::MONO_FONT_FAMILY)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.accent_text)
                                .child(line.chords.join("   ")),
                        )
                    })
                    .child(
                        div()
                            .type_size(TYPE_HEADLINE)
                            .text_color(rush.text)
                            .child(line.text),
                    )
            });
            blocks.push(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .px_2()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_muted)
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
            .child(
                v_flex()
                    .mx_auto()
                    .max_w(px(LYRICS_WIDTH))
                    .gap_4()
                    .children(blocks),
            )
            .into_any_element()
    }
}
