//! Transport and file export for the current song revision.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::models::song::{
    audio::{Playback, render_wav},
    clock,
};
use crate::theme::{TYPE_TITLE, TypeScale as _};
use gpui_component::Disableable as _;

#[derive(Default)]
pub(super) struct Transport {
    playback: Option<Playback>,
    started: Option<Instant>,
    generation: u64,
    preparing: bool,
    pub(super) exporting: bool,
    error: Option<String>,
}

impl Transport {
    pub(super) fn is_exporting(&self) -> bool {
        self.exporting
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) fn stop(&mut self) {
        self.generation += 1;
        self.preparing = false;
        self.started = None;
        self.playback = None;
    }
}

impl SongState {
    /// Where the song plays now, as a share of its length.
    pub(super) fn playhead(&self, song: &Song) -> Option<f32> {
        let elapsed = self.transport.started?.elapsed().as_secs_f64();
        Some((elapsed / song.duration_secs().max(0.001)).clamp(0.0, 1.0) as f32)
    }
}

impl FilePage {
    pub(super) fn render_transport(
        &self,
        song: &Song,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &self.song.transport;
        let playing = state.started.is_some() || state.preparing;
        let elapsed = state.started.map_or(0.0, |at| at.elapsed().as_secs_f64());
        let (icon, label) = if playing {
            (KitIcon::Square, "Stop  Space")
        } else {
            (KitIcon::Play, "Play  Space")
        };
        let time = |text: String, size: gpui::Pixels, color: Hsla| {
            div()
                .font_family(crate::fonts::MONO_FONT_FAMILY)
                .type_size(size)
                .text_color(color)
                .child(text)
        };
        h_flex()
            .h(crate::shell::WINDOW_HEADER_HEIGHT)
            .px_3()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(crate::theme::toolbar_group(
                [crate::shell::header_icon_button("song-play", icon, label)
                    .loading(state.preparing)
                    .disabled(song.total_bars() == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))],
                &rush,
            ))
            .child(
                h_flex()
                    .gap_2()
                    .items_baseline()
                    .child(time(clock(elapsed), TYPE_TITLE, rush.text))
                    .child(time(
                        clock(song.duration_secs()),
                        TYPE_MICRO,
                        rush.text_muted,
                    )),
            )
            .child(crate::theme::toolbar_group(
                [
                    action_icon("song-tempo-down", KitIcon::Minus, "Decrease tempo")
                        .disabled(song.tempo <= 20.0)
                        .on_click(cx.listener(|this, _, _, cx| this.adjust_tempo(-1.0, cx)))
                        .into_any_element(),
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(format!("{} BPM", song.tempo.round()))
                        .into_any_element(),
                    action_icon("song-tempo-up", KitIcon::Plus, "Increase tempo")
                        .disabled(song.tempo >= 300.0)
                        .on_click(cx.listener(|this, _, _, cx| this.adjust_tempo(1.0, cx)))
                        .into_any_element(),
                ],
                &rush,
            ))
            .child(
                div()
                    .ml_2()
                    .relative()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(format!("{}   {}", song.meter, song.key))
                    .children(self.mark(place::TEMPO, "Tempo")),
            )
            .child(div().flex_1())
            .child(crate::theme::toolbar_group(
                [action_icon(
                    "song-duplicate-section",
                    KitIcon::Copy,
                    "Duplicate selected section",
                )
                .disabled(self.song.section.is_none())
                .on_click(cx.listener(|this, _, _, cx| this.duplicate_section(cx)))],
                &rush,
            ))
            .child(
                toolbar_button("song-add-section", &rush)
                    .icon(KitIcon::Plus)
                    .label("Section")
                    .tooltip("Add a section")
                    .on_click(cx.listener(|this, _, _, cx| this.add_section(cx))),
            )
            .into_any_element()
    }

    fn adjust_tempo(&mut self, delta: f64, cx: &mut Context<Self>) {
        let Some(song) = self.song.song.as_mut() else {
            return;
        };
        if song.set_tempo((song.tempo + delta).clamp(20.0, 300.0)) {
            self.did_edit_song(cx);
        }
    }

    pub(super) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let transport = &mut self.song.transport;
        if transport.preparing || transport.playback.is_some() {
            transport.stop();
            cx.notify();
            return;
        }
        let Some(song) = self.song.song.clone() else {
            return;
        };
        transport.preparing = true;
        transport.error = None;
        let generation = transport.generation;
        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move { render_wav(&song) })
                .await;
            if !this
                .read_with(cx, |view, _| view.song.transport.generation == generation)
                .unwrap_or(false)
            {
                return;
            }
            let result = match rendered {
                Ok(wav) => {
                    cx.background_executor()
                        .spawn(async move { Playback::start_wav(&wav) })
                        .await
                }
                Err(err) => Err(err),
            };
            let playing = this
                .update(cx, |view, cx| {
                    let state = &mut view.song.transport;
                    if state.generation != generation {
                        return false;
                    }
                    state.preparing = false;
                    match result {
                        Ok(playback) => {
                            state.playback = Some(playback);
                            state.started = Some(Instant::now());
                        }
                        Err(err) => state.error = Some(err),
                    }
                    cx.notify();
                    state.playback.is_some()
                })
                .unwrap_or(false);
            if !playing {
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let playing = this
                    .update(cx, |view, cx| {
                        let state = &mut view.song.transport;
                        if state.generation != generation {
                            return false;
                        }
                        let Some(player) = state.playback.as_mut() else {
                            return false;
                        };
                        let finished = match player.try_finished() {
                            Ok(finished) => finished,
                            Err(err) => {
                                state.error = Some(err);
                                true
                            }
                        };
                        if finished {
                            state.stop();
                        }
                        cx.notify();
                        !finished
                    })
                    .unwrap_or(false);
                if !playing {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(in super::super) fn export_song(&mut self, draft: bool, cx: &mut Context<Self>) {
        if self.song.transport.exporting {
            return;
        }
        let Some(song) = self.song.song.clone() else {
            return;
        };
        let stem = Path::new(&self.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Song");
        let name = if draft {
            format!("{stem} (draft).song")
        } else {
            format!("{stem}.wav")
        };
        let dir = dirs::audio_dir()
            .or_else(dirs::document_dir)
            .unwrap_or_else(std::env::temp_dir);
        let path_epoch = self.path_epoch;
        let prompt = cx.prompt_for_new_path(&dir, Some(&name));
        self.song.transport.exporting = true;
        self.song.transport.error = None;
        cx.spawn(async move |this, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move { export_to(path, &song, draft) })
                        .await
                }
                Ok(Ok(None)) | Err(_) => Ok(()),
                Ok(Err(err)) => Err(err.to_string()),
            };
            let _ = this.update(cx, |view, cx| {
                if view.path_epoch != path_epoch {
                    return;
                }
                view.song.transport.exporting = false;
                view.song.transport.error = result.err();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// Stage a completed export beside its destination so a render or disk failure preserves the old file.
fn export_to(mut path: PathBuf, song: &Song, draft: bool) -> Result<(), String> {
    let ext = if draft { "song" } else { "wav" };
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
    {
        return Err(format!("Choose a filename ending in .{ext}."));
    }
    let bytes = if draft {
        song.to_text().into_bytes()
    } else {
        render_wav(song)?
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staging = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Could not export {}: {e}", path.display()))?;
    use std::io::Write as _;
    staging
        .write_all(&bytes)
        .and_then(|()| staging.as_file().sync_all())
        .map_err(|e| format!("Could not export {}: {e}", path.display()))?;
    let persisted = if draft {
        staging.persist_noclobber(&path)
    } else {
        staging.persist(&path)
    };
    persisted
        .map(|_| ())
        .map_err(|e| format!("Could not export {}: {}", path.display(), e.error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_audio_export_and_draft_recovery_preserve_existing_files() {
        let dir =
            std::env::temp_dir().join(format!("rushdino-studio-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let wav = dir.join("draft.wav");
        let draft = dir.join("latest.song");
        std::fs::write(&wav, b"earlier export").unwrap();
        let mut song = Song::empty("Recovery");
        song.tempo = 0.0;
        assert!(export_to(wav.clone(), &song, false).is_err());
        assert_eq!(std::fs::read(&wav).unwrap(), b"earlier export");
        export_to(draft.clone(), &song, true).unwrap();
        let first = std::fs::read(&draft).unwrap();
        song.title = "Another version".into();
        assert!(export_to(draft.clone(), &song, true).is_err());
        assert_eq!(std::fs::read(draft).unwrap(), first);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
