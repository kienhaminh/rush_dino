//! The song studio and the selection shared with the file's team chat.

mod beats;
mod history;
mod transport;
mod workbench;

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{Disableable as _, Selectable as _, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{FileWindow, piece_id, spawn_api};
use crate::models::song::{Song, Track, part_label, pitch_to_midi};
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY, ThemeButton, action_icon, ghost_button,
};
use transport::Transport;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SongTab {
    #[default]
    PianoRoll,
    Beats,
    Lyrics,
    Mixer,
}

impl SongTab {
    const ALL: [Self; 4] = [Self::PianoRoll, Self::Beats, Self::Lyrics, Self::Mixer];

    fn label(self) -> &'static str {
        match self {
            Self::Lyrics => "Lyrics",
            Self::Beats => "Beats",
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
    revision: u64,
    reading: bool,
    saving: bool,
    dirty: bool,
    conflict: bool,
    reload_requested: bool,
    tab: SongTab,
    subdivision: u8,
    section: Option<usize>,
    line: Option<usize>,
    track: Option<usize>,
    note: Option<usize>,
    transport: Transport,
    history: history::History,
    // None uses the responsive default until the user chooses.
    pub(super) team_open: Option<bool>,
}

impl SongState {
    #[cfg(feature = "visual-snapshot")]
    pub(super) fn load_fixture(&mut self, song: Song) {
        self.accept_remote(song);
    }

    #[cfg(feature = "visual-snapshot")]
    pub(super) fn fixture_state(&self) -> (String, Option<Song>) {
        (self.tab.label().into(), self.song.clone())
    }

    pub(super) fn has_conflict(&self) -> bool {
        self.conflict
    }

    pub(super) fn dirty(&self) -> bool {
        self.dirty
    }

    pub(super) fn selection_label(&self) -> Option<String> {
        let song = self.song.as_ref()?;
        let mut context = Vec::new();
        if let Some(section) = self.section.and_then(|ix| song.sections.get(ix)) {
            context.push(format!(
                "{} · bars {}–{}",
                section.name,
                section.start_bar,
                section
                    .start_bar
                    .saturating_add(section.bars.saturating_sub(1))
            ));
            if let Some(line) = self.line {
                context.push(format!("lyric line {}", line + 1));
            }
        }
        if let Some(track) = self.track.and_then(|ix| song.tracks.get(ix)) {
            context.push(format!("{} track", part_label(&track.part)));
        }
        if let Some(note) = self.note.and_then(|ix| song.notes.get(ix)) {
            context.push(format!(
                "{} at bar {}, beat {}",
                note.pitch.as_deref().unwrap_or("Rest"),
                note.bar,
                note.beat
            ));
        }
        (!context.is_empty()).then(|| context.join(" · "))
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.revision += 1;
        self.transport.stop();
    }

    fn accept_remote(&mut self, song: Song) {
        // Index-based selections could point to another note after the team rearranges a song.
        let section = self
            .song
            .as_ref()
            .and_then(|s| s.sections.get(self.section?));
        self.section = section
            .and_then(|old| {
                song.sections.iter().position(|new| {
                    (new.name.as_str(), new.start_bar) == (old.name.as_str(), old.start_bar)
                })
            })
            .or_else(|| (!song.sections.is_empty()).then_some(0));
        self.note = None;
        self.track = None;
        self.line = None;
        self.transport.stop();
        self.history.reset(&song);
        self.song = Some(song);
    }
}

fn midi(pitch: &str) -> Option<i32> {
    pitch_to_midi(pitch).map(i32::from)
}

fn track_color(part: &str, rush: &RushTheme) -> Hsla {
    let s = &rush.series;
    match part {
        "melody" => s.slate,
        "chords" => s.magenta,
        "bass" => s.indigo,
        "drums" => s.amber,
        "vocal" | "vocals" => s.green,
        _ => s.grey,
    }
}

impl FileWindow {
    pub(super) fn load_song(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api(cx) else { return };
        let reload = self.song.reload_requested;
        if self.song.reading || (self.song.dirty && !reload) || self.song.saving {
            return;
        }
        self.song.reload_requested = false;
        self.song.reading = true;
        let revision = self.song.revision;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&id, &path).await },
            move |this, result, cx| {
                let state = &mut this.song;
                state.reading = false;
                if revision != state.revision || (state.dirty && !reload) {
                    return;
                }
                match result {
                    Ok(content) => {
                        let file = content.file;
                        if !reload
                            && file.modified_at.is_some()
                            && file.modified_at == state.modified_at
                        {
                            return;
                        }
                        let song = if file.truncated || file.binary || file.modified_at.is_none() {
                            Err("This file cannot be opened as an editable song.".into())
                        } else {
                            Song::parse(file.content.as_deref().unwrap_or(""))
                        };
                        match song {
                            Ok(song) => {
                                state.modified_at = file.modified_at;
                                state.accept_remote(song);
                                state.dirty = false;
                                state.conflict = false;
                                state.error = None;
                            }
                            Err(err) => {
                                if !reload {
                                    state.transport.stop();
                                    state.song = None;
                                    state.modified_at = file.modified_at;
                                }
                                state.error = Some(err);
                            }
                        }
                    }
                    Err(err) => state.error = Some(err.message),
                }
                this.sync_composer(cx);
            },
        );
    }

    pub(super) fn save_song(&mut self, cx: &mut Context<Self>) {
        if !self.song.dirty || self.song.saving || self.song.conflict {
            return;
        }
        let (Some(api), Some(song), Some(expected)) = (
            self.api(cx),
            self.song.song.as_ref(),
            self.song.modified_at.clone(),
        ) else {
            return;
        };
        let content = song.to_text();
        let revision = self.song.revision;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        self.song.saving = true;
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&id, &path, content, Some(expected))
                    .await
            },
            move |this, result, cx| {
                this.song.saving = false;
                match result {
                    Ok(answer) => {
                        this.song.modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        if this.song.modified_at.is_none() {
                            this.song.conflict = true;
                            this.song.error = Some(
                                "Could not confirm the saved revision. Reload the shared song."
                                    .into(),
                            );
                            this.close_after_save = false;
                        } else if revision != this.song.revision {
                            this.save_song(cx);
                        } else {
                            this.song.dirty = false;
                            this.song.error = None;
                            if this.close_after_save {
                                this.close_confirmed = true;
                                let _ = this
                                    .window_handle
                                    .update(cx, |_, window, _| window.remove_window());
                            }
                        }
                    }
                    Err(err) => {
                        this.close_after_save = false;
                        this.song.conflict = err.status_code == Some(409);
                        this.song.error = Some(if this.song.conflict {
                            "The shared song changed. Save a draft copy before loading the latest version.".into()
                        } else {
                            err.message
                        });
                    }
                }
            },
        );
    }

    fn did_edit_song(&mut self, cx: &mut Context<Self>) {
        if let Some(song) = self.song.song.as_ref() {
            self.song.history.record(song);
        }
        self.persist_edit(cx);
    }

    fn persist_edit(&mut self, cx: &mut Context<Self>) {
        self.song.changed();
        self.save_song(cx);
        self.sync_composer(cx);
        cx.notify();
    }

    fn undo_song_edit(&mut self, redo: bool, cx: &mut Context<Self>) {
        let Some(song) = self.song.history.step(redo) else {
            return;
        };
        self.song.section = self
            .song
            .section
            .filter(|ix| *ix < song.sections.len())
            .or_else(|| (!song.sections.is_empty()).then_some(0));
        self.song.note = None;
        self.song.track = None;
        self.song.line = None;
        self.song.song = Some(song);
        self.persist_edit(cx);
    }

    fn pick_line(&mut self, section: usize, line: Option<usize>, cx: &mut Context<Self>) {
        self.song.section = Some(section);
        self.song.line = line;
        self.song.note = None;
        if line.is_some() {
            self.song.track = None;
        }
        self.sync_composer(cx);
        cx.notify();
    }

    fn pick_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.song.track = Some(ix);
        self.song.note = None;
        self.song.line = None;
        self.sync_composer(cx);
        cx.notify();
    }

    fn pick_note(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.song.note = Some(ix);
        self.song.line = None;
        self.song.track = self
            .song
            .song
            .as_ref()
            .and_then(|song| song.tracks.iter().position(|t| t.part == "melody"));
        self.sync_composer(cx);
        cx.notify();
    }

    fn add_section(&mut self, cx: &mut Context<Self>) {
        self.append_section(None, cx);
    }

    fn duplicate_section(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.song.section {
            self.append_section(Some(ix), cx);
        }
    }

    fn append_section(&mut self, source: Option<usize>, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        let result = match source {
            Some(ix) => song.duplicate_section(ix),
            None => song.add_section(),
        };
        if let Err(err) = result {
            self.song.error = Some(err);
            cx.notify();
            return;
        }
        self.song.section = song.sections.len().checked_sub(1);
        self.song.note = None;
        self.song.line = None;
        self.song.tab = SongTab::PianoRoll;
        self.did_edit_song(cx);
    }

    fn toggle_note(&mut self, bar: u32, beat: f64, pitch: i32, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        let Some(pitch) = u8::try_from(pitch).ok().filter(|p| *p <= 127) else {
            return;
        };
        if let Some(ix) = song.notes.iter().position(|n| {
            n.bar == bar
                && n.beat == beat
                && n.pitch.as_deref().and_then(pitch_to_midi) == Some(pitch)
        }) {
            self.pick_note(ix, cx);
            return;
        }
        if let Err(err) = song.add_note(bar, beat, pitch) {
            self.song.error = Some(err);
            cx.notify();
            return;
        }
        if let Some(note) = song.notes.last_mut() {
            note.duration = 1.0 / f64::from(self.song.subdivision.max(1));
        }
        self.song.note = song.notes.len().checked_sub(1);
        self.song.line = None;
        self.song.track = song.tracks.iter().position(|t| t.part == "melody");
        self.did_edit_song(cx);
    }

    fn transpose_note(&mut self, delta: i16, cx: &mut Context<Self>) {
        let (Some(song), Some(ix)) = (self.song.song.as_mut(), self.song.note) else {
            return;
        };
        if let Err(err) = song.transpose_note(ix, delta) {
            self.song.error = Some(err);
            cx.notify();
            return;
        }
        self.did_edit_song(cx);
    }

    fn resize_note(&mut self, delta: f64, cx: &mut Context<Self>) {
        let (Some(song), Some(ix)) = (self.song.song.as_mut(), self.song.note) else {
            return;
        };
        let Some(note) = song.notes.get_mut(ix) else {
            return;
        };
        let duration = (note.duration + delta).clamp(0.0625, 256.0);
        if (duration - note.duration).abs() < f64::EPSILON {
            return;
        }
        note.duration = duration;
        self.did_edit_song(cx);
    }

    fn delete_note(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.song.note.take() else {
            return;
        };
        if self.song.song.as_mut().is_some_and(|s| s.remove_note(ix)) {
            self.did_edit_song(cx);
        }
    }

    fn mute_button(
        &self,
        prefix: &'static str,
        ix: usize,
        track: &Track,
        cx: &Context<Self>,
    ) -> ThemeButton {
        let (icon, verb) = if track.mute {
            (KitIcon::VolumeX, "Unmute")
        } else {
            (KitIcon::Volume2, "Mute")
        };
        action_icon(
            piece_id(prefix, ix),
            icon,
            format!("{verb} {} track", part_label(&track.part)),
        )
        .selected(track.mute)
        .toggled(track.mute)
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(track) = this.song.song.as_mut().and_then(|s| s.tracks.get_mut(ix)) {
                track.mute = !track.mute;
                this.did_edit_song(cx);
            }
        }))
    }

    fn toggle_solo(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        let Some(track) = song.tracks.get(ix) else {
            return;
        };
        song.set_track_solo(ix, !track.solo);
        self.did_edit_song(cx);
    }

    fn set_track_volume(&mut self, ix: usize, delta: f64, cx: &mut Context<Self>) {
        let Some(track) = self.song.song.as_ref().and_then(|s| s.tracks.get(ix)) else {
            return;
        };
        self.set_track_gain(ix, track.volume + delta, cx);
    }

    fn set_track_gain(&mut self, ix: usize, level: f64, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        let gain = level.clamp(0.0, 1.0);
        if song
            .tracks
            .get(ix)
            .is_some_and(|t| (t.volume - gain).abs() > 0.0001)
            && song.set_track_volume(ix, gain)
        {
            self.did_edit_song(cx);
        }
    }

    pub(super) fn render_song(
        &mut self,
        rush: RushTheme,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(song) = self.song.song.as_ref() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(
                    self.song
                        .error
                        .clone()
                        .unwrap_or_else(|| "Opening the song…".into()),
                )
                .into_any_element();
        };
        v_flex()
            .size_full()
            .child(self.render_transport(song, rush, cx))
            .when_some(self.song.error.as_ref(), |view, err| {
                view.child(
                    h_flex()
                        .px_3()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.danger)
                                .child(err.clone()),
                        )
                        .when(self.song.conflict, |row| {
                            row.child(
                                ghost_button("studio-save-copy")
                                    .label("Save draft copy")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.export_song(true, cx)),
                                    ),
                            )
                            .child(
                                ghost_button("studio-load-latest")
                                    .label("Use latest")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.song.reload_requested = true;
                                        this.load_song(cx);
                                    })),
                            )
                        })
                        .when(
                            self.song.dirty && !self.song.conflict && !self.song.saving,
                            |row| {
                                row.child(
                                    ghost_button("studio-retry-save")
                                        .label("Retry save")
                                        .on_click(cx.listener(|this, _, _, cx| this.save_song(cx))),
                                )
                            },
                        ),
                )
            })
            .child(self.render_workbench(song, rush, width, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_targets_the_selected_note_and_drops_stale_indices_after_a_team_edit() {
        let mut score = Song::empty("Theme");
        score.add_section().unwrap();
        score.add_note(2, 3.5, 69).unwrap();
        let mut state = SongState::default();
        state.accept_remote(score.clone());
        state.track = Some(0);
        state.note = Some(0);
        let label = state.selection_label().unwrap();
        assert!(
            label.contains("bars 1–4")
                && label.contains("Melody track")
                && label.contains("A4 at bar 2, beat 3.5")
        );
        score.remove_note(0);
        state.accept_remote(score);
        assert_eq!(
            state.selection_label().as_deref(),
            Some("Section 1 · bars 1–4")
        );
    }
}
