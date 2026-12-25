//! The song studio and the selection shared with the file's team chat.

mod arrangement;
mod beats;
mod history;
mod mixer;
mod piano;
mod transport;
mod workbench;

use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{Disableable as _, Selectable as _, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::buffer::{FileBuffer, ReadOutcome, SaveOutcome};
use super::header::{KindActions, notice_line};
use super::{FilePage, piece_id, spawn_api};
use crate::models::song::changes::{changes, place};
use crate::models::song::{Song, Track, part_label, pitch_to_midi};
use crate::theme::{
    RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY, ThemeButton, action_icon, ghost_button,
    secondary_button, segmented_control, toolbar_button,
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
            Self::PianoRoll => "Piano Roll",
            Self::Mixer => "Mixer",
        }
    }
}

#[derive(Default)]
pub(super) struct SongState {
    song: Option<Song>,
    buffer: FileBuffer,
    tab: SongTab,
    subdivision: u8,
    /// The section the editor shows.
    section: Option<usize>,
    /// The user picked it, so it goes with a message to the team.
    picked: bool,
    line: Option<usize>,
    track: Option<usize>,
    note: Option<usize>,
    /// The track whose fader is held, and the level it is at.
    fader: Option<(usize, f64)>,
    /// The height the piano roll had in the last frame, for as many keys as it holds.
    piano_room: std::rc::Rc<std::cell::Cell<gpui::Pixels>>,
    transport: Transport,
    history: history::History,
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

    pub(super) fn has_song(&self) -> bool {
        self.song.is_some()
    }

    pub(super) fn has_conflict(&self) -> bool {
        self.buffer.has_conflict()
    }

    pub(super) fn is_saving(&self) -> bool {
        self.buffer.saving
    }

    pub(super) fn stop(&mut self) {
        self.transport.stop();
    }

    pub(super) fn dirty(&self) -> bool {
        self.buffer.has_unsaved_edits()
    }

    pub(super) fn reset_for_retarget(&mut self) {
        self.buffer.reset_for_retarget(false);
        self.transport.exporting = false;
    }

    fn display_error(&self) -> Option<&str> {
        self.buffer
            .save_error
            .as_deref()
            .or(self.buffer.error.as_deref())
    }

    pub(super) fn selection_label(&self) -> Option<String> {
        let song = self.song.as_ref()?;
        let mut context = Vec::new();
        if let Some(section) = self
            .section
            .filter(|_| self.picked)
            .and_then(|ix| song.sections.get(ix))
        {
            context.push(format!(
                "{}, bars {}–{}",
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
        (!context.is_empty()).then(|| context.join(", "))
    }

    /// Keeps the section on screen, but nothing goes with a message.
    pub(super) fn unpick(&mut self) {
        self.picked = false;
        self.note = None;
        self.track = None;
        self.line = None;
    }

    fn changed(&mut self) {
        self.buffer.mark_dirty();
        self.transport.stop();
    }

    fn accept_remote(&mut self, song: Song) {
        // Index-based selections could point to another note after the team rearranges a song.
        let section = self
            .song
            .as_ref()
            .and_then(|s| s.sections.get(self.section?));
        let kept = section.and_then(|old| {
            song.sections.iter().position(|new| {
                (new.name.as_str(), new.start_bar) == (old.name.as_str(), old.start_bar)
            })
        });
        let picked = self.picked && kept.is_some();
        self.section = kept.or_else(|| (!song.sections.is_empty()).then_some(0));
        self.unpick();
        self.picked = picked;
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

impl FilePage {
    pub(super) fn load_song(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            self.song.buffer.take_pending_reload();
            return;
        }
        let Some(api) = self.api(cx) else { return };
        let reload = self.song.buffer.reload_pending;
        let Some((read_seq, revision)) = self.song.buffer.begin_read(reload) else {
            return;
        };
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_read_file(&id, &path).await },
            move |this, result, cx| {
                if this.path_epoch != path_epoch || !this.song.buffer.is_current_read(read_seq) {
                    return;
                }
                let state = &mut this.song;
                if this.detached_reason.is_some() {
                    state.buffer.reading = false;
                    return;
                }
                let effective_reload = reload || state.buffer.reload_pending;
                if (!effective_reload && revision != state.buffer.generation)
                    || (state.buffer.dirty && !effective_reload)
                {
                    state.buffer.reading = false;
                    return;
                }
                let mut changed = Vec::new();
                match result {
                    Ok(content) => {
                        let file = content.file;
                        if !effective_reload
                            && file.modified_at.is_some()
                            && file.modified_at == state.buffer.modified_at
                        {
                            state.buffer.reading = false;
                            return;
                        }
                        let song = if file.truncated || file.binary || file.modified_at.is_none() {
                            Err("This file cannot be opened as an editable song.".into())
                        } else {
                            Song::parse(file.content.as_deref().unwrap_or(""))
                        };
                        match song {
                            Ok(song) => {
                                let edits = state
                                    .song
                                    .as_ref()
                                    .map(|old| changes(old, &song))
                                    .unwrap_or_default();
                                if state.buffer.finish_read_ok(
                                    revision,
                                    file.modified_at,
                                    effective_reload,
                                ) == ReadOutcome::Applied
                                {
                                    changed = edits;
                                    state.accept_remote(song);
                                }
                            }
                            Err(err) => {
                                if !effective_reload {
                                    state.transport.stop();
                                    state.song = None;
                                    state.buffer.modified_at = file.modified_at;
                                }
                                state.buffer.finish_read_err(err, false);
                            }
                        }
                    }
                    Err(err) => state.buffer.finish_read_err(err.message, false),
                }
                this.cursors
                    .note_changes(&this.path, changed, std::time::Instant::now());
                this.sync_selection(cx);
            },
        );
    }

    pub(super) fn save_song(&mut self, cx: &mut Context<Self>) {
        if self.detached_reason.is_some() {
            return;
        }
        let (Some(api), Some(song)) = (self.api(cx), self.song.song.as_ref()) else {
            return;
        };
        if self.song.buffer.modified_at.is_none() {
            return;
        }
        let content = song.to_text();
        let Some((revision, Some(expected))) = self.song.buffer.begin_save(false) else {
            return;
        };
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move {
                api.space_write_file(&id, &path, content, Some(expected))
                    .await
            },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                if this.detached_reason.is_some() {
                    this.song.buffer.saving = false;
                    this.stay();
                    return;
                }
                match result {
                    Ok(answer) => {
                        let next_modified_at = answer
                            .get("modifiedAt")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned);
                        match this
                            .song
                            .buffer
                            .finish_save_ok(revision, next_modified_at, false)
                        {
                            SaveOutcome::MissingRevision => {
                                this.song.buffer.save_error = Some(
                                    "Could not confirm the saved revision. Reload the shared song."
                                        .into(),
                                );
                                this.stay();
                            }
                            SaveOutcome::RetrySave => {
                                this.save_song(cx);
                            }
                            SaveOutcome::ReloadPending => {
                                this.stay();
                                this.load_song(cx);
                            }
                            SaveOutcome::Clean => {
                                this.leave_if_saved(cx);
                            }
                        }
                    }
                    Err(err) => {
                        this.stay();
                        if this.song.buffer.reload_pending {
                            this.song.buffer.saving = false;
                            this.load_song(cx);
                            return;
                        }
                        if err.status_code == Some(409) {
                            this.song.buffer.finish_save_conflict(
                                "The shared song changed. Save a draft copy before loading the latest version.".into(),
                            );
                        } else {
                            this.song.buffer.finish_save_err(err.message);
                        }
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
        self.sync_selection(cx);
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
        self.song.unpick();
        self.song.song = Some(song);
        self.persist_edit(cx);
    }

    pub(super) fn pick_line(
        &mut self,
        section: usize,
        line: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.song.section = Some(section);
        self.song.picked = true;
        self.song.line = line;
        self.song.note = None;
        if line.is_some() {
            self.song.track = None;
        }
        self.sync_selection(cx);
        cx.notify();
    }

    fn pick_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.song.track = Some(ix);
        self.song.note = None;
        self.song.line = None;
        self.sync_selection(cx);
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
        self.sync_selection(cx);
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
            self.song.buffer.error = Some(err);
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
            self.song.buffer.error = Some(err);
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
            self.song.buffer.error = Some(err);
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

    /// Undo, redo and Export, in the page's header.
    pub(super) fn song_actions(&self, rush: RushTheme, cx: &mut Context<Self>) -> KindActions {
        let Some(song) = self.song.song.as_ref() else {
            return KindActions::default();
        };
        let exporting = self.song.transport.is_exporting();
        let tools = vec![
            action_icon("song-undo", KitIcon::Undo2, "Undo  ⌘Z")
                .disabled(!self.song.history.can_step(false))
                .on_click(cx.listener(|this, _, _, cx| this.undo_song_edit(false, cx)))
                .into_any_element(),
            action_icon("song-redo", KitIcon::Redo2, "Redo  ⇧⌘Z")
                .disabled(!self.song.history.can_step(true))
                .on_click(cx.listener(|this, _, _, cx| this.undo_song_edit(true, cx)))
                .into_any_element(),
        ];
        let export = toolbar_button("song-export", &rush)
            .label("Export WAV")
            .loading(exporting)
            .disabled(exporting || song.total_bars() == 0)
            .on_click(cx.listener(|this, _, _, cx| this.export_song(false, cx)))
            .into_any_element();
        KindActions {
            tools,
            named: vec![export],
        }
    }

    /// Keys while no field has the focus.
    pub(super) fn song_key(&mut self, keys: &gpui::Keystroke, cx: &mut Context<Self>) {
        match (keys.modifiers.platform, keys.key.as_str()) {
            (true, "z") => self.undo_song_edit(keys.modifiers.shift, cx),
            (false, "space") => self.toggle_playback(cx),
            (false, "backspace" | "delete") if self.song.note.is_some() => self.delete_note(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn song_notice(
        &self,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Without a song the page itself says what went wrong.
        self.song.song.as_ref()?;
        let error = self.song.display_error().or(self.song.transport.error())?;
        let mut actions = Vec::new();
        if self.song.has_conflict() {
            actions.extend([
                ghost_button("studio-save-copy")
                    .label("Save Draft Copy")
                    .on_click(cx.listener(|this, _, _, cx| this.export_song(true, cx)))
                    .into_any_element(),
                ghost_button("studio-load-latest")
                    .label("Use Latest")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.song.buffer.request_reload() {
                            this.load_song(cx);
                        }
                    }))
                    .into_any_element(),
            ]);
        } else if self.song.dirty() && !self.song.buffer.saving {
            actions.push(
                ghost_button("studio-retry-save")
                    .label("Retry Save")
                    .on_click(cx.listener(|this, _, _, cx| this.save_song(cx)))
                    .into_any_element(),
            );
        }
        Some(notice_line(error.to_owned(), true, actions, &rush))
    }

    pub(super) fn render_song(
        &mut self,
        rush: RushTheme,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(song) = self.song.song.as_ref() else {
            let said = match self.song.display_error() {
                Some(error) => crate::theme::error_line(error, &rush),
                None => crate::theme::loading_line("Opening the song…", &rush),
            };
            return h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(said)
                .into_any_element();
        };
        v_flex()
            .size_full()
            .child(self.render_transport(song, rush, cx))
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
        assert_eq!(
            state.selection_label(),
            None,
            "nobody picked the first section"
        );
        state.picked = true;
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
            Some("Section 1, bars 1–4")
        );
        state.unpick();
        assert_eq!(state.selection_label(), None);
        assert_eq!(state.section, Some(0), "the editor still shows it");
    }
}
