//! A real file-window fixture for reviewing and exercising the song studio.
use std::{cell::RefCell, path::Path, rc::Rc};

use gpui::{
    AnyWindowHandle, AppContext as _, Entity, Modifiers, VisualTestAppContext, point, px, size,
};
use gpui_component::Root;
use rushdino_desktop::{
    models::{
        song::Song,
        spaces::{FileDetail, FolderSpace},
    },
    state::AppState,
    theme::AppearancePreference,
    views::file_window::{FileWindow, snapshot as file_window_snapshot},
};
use serde_json::json;

use super::{apply_base_fixture, settle};

pub const SCENE: &str = "file_song_studio";
const SPACE: &str = "space-song";
const PATH: &str = "Midnight Drive.song";

pub fn capture(
    cx: &mut VisualTestAppContext,
    app_state: &Entity<AppState>,
    pref: AppearancePreference,
    mode: &str,
    dir: &Path,
) -> Vec<String> {
    let mut files = Vec::new();
    for (width, height, suffix) in [(1240.0, 820.0, ""), (860.0, 520.0, "_small")] {
        let tracks = [
            "melody",
            "chords",
            "bass",
            "drums",
            "vocal",
            "piano",
            "guitar",
            "strings",
            "pad",
            "organ",
            "lead",
            "percussion",
            "synth",
            "brass",
            "texture",
            "fx",
        ];
        let fixture = json!({
            "format": "rushdino.song", "version": 1, "title": "Midnight Drive", "key": "Am", "meter": "4/4", "tempo": 108,
            "sections": [{"name":"Verse", "startBar":1, "bars":4}, {"name":"Chorus", "startBar":5, "bars":4}, {"name":"Bridge", "startBar":9, "bars":4}],
            "notes": [
                {"bar":1,"beat":1,"pitch":"A4","duration":1,"syllable":"Mid"},
                {"bar":1,"beat":2,"pitch":"C5","duration":0.5,"syllable":"night"},
                {"bar":1,"beat":2.5,"pitch":"E5","duration":1.5,"syllable":"drive"},
                {"bar":2,"beat":1,"pitch":"D5","duration":2,"syllable":"home"},
                {"bar":5,"beat":1,"pitch":"E5","duration":1,"syllable":"Stay"},
                {"bar":5,"beat":3,"pitch":"C5","duration":2,"syllable":"close"}
            ],
            "chords": [{"bar":1,"beat":1,"symbol":"Am"},{"bar":2,"beat":1,"symbol":"F"},{"bar":3,"beat":1,"symbol":"C"},{"bar":4,"beat":1,"symbol":"G"},{"bar":5,"beat":1,"symbol":"F"}],
            "tracks": tracks.iter().take(if suffix.is_empty() { 4 } else { 16 }).enumerate().map(|(i, part)| json!({"part": part, "instrument": i, "volume": 0.8, "mute": false, "solo": false})).collect::<Vec<_>>()
        });
        let song: Song = serde_json::from_value(fixture).expect("song fixture");
        let detail: FileDetail = serde_json::from_value(json!({"file": {"id":"song-1", "spaceId":SPACE, "path":PATH, "kind":"song", "conversationId":"song-chat"}, "teamMessages": [
            {"id":"t1", "from_agent":"main", "to_agent":"builder", "kind":"request", "state":"done", "content":"Sample: build a restrained rhythm under the verse.", "created_at":"2026-12-07T09:00:00Z"},
            {"id":"t2", "from_agent":"builder", "to_agent":"main", "kind":"reply", "state":"done", "content":"Sample: the bass follows the chord progression.", "created_at":"2026-12-07T09:01:00Z"}
        ]})).expect("file fixture");
        cx.update(|app| {
            app.set_reduce_motion(true);
            app_state.update(app, |state, cx| {
                apply_base_fixture(state);
                state.spaces.list = vec![FolderSpace {
                    id: SPACE.into(),
                    name: "Studio".into(),
                    path: "/tmp/studio".into(),
                    managed: false,
                    created_at: String::new(),
                    updated_at: String::new(),
                }];
                state.set_appearance(pref, None, cx);
                cx.notify();
            });
        });
        let saved_view: Rc<RefCell<Option<Entity<FileWindow>>>> = Rc::new(RefCell::new(None));
        let handle = saved_view.clone();
        let window: AnyWindowHandle = cx
            .open_offscreen_window(size(px(width), px(height)), |window, app| {
                let view = file_window_snapshot::song_window(
                    app_state.clone(),
                    (SPACE, PATH),
                    detail,
                    song,
                    window,
                    app,
                );
                *handle.borrow_mut() = Some(view.clone());
                app.new(|cx| Root::new(view, window, cx))
            })
            .expect("open song window")
            .into();
        cx.update_window(window, |_, window, app| window.simulate_next_frame(app))
            .expect("initial song frame");
        settle(cx);
        let view = saved_view.borrow().as_ref().expect("song view").clone();
        let state = |cx: &mut VisualTestAppContext| {
            cx.update(|app| file_window_snapshot::song_state(&view, app))
        };
        let file = format!("{SCENE}_{mode}{suffix}.png");
        cx.capture_screenshot(window)
            .expect("capture song")
            .save(dir.join(&file))
            .expect("save song");
        println!("captured {}", dir.join(&file).display());
        files.push(file);
        assert_eq!(state(cx).0, "Piano roll", "song opens in the piano roll");

        // Fixed window coordinates deliberately exercise the same visible controls as a user.
        // If the layout changes, the state assertions identify stale hit targets.
        let before_notes = state(cx).1.expect("song before composing").notes.len();
        click(
            cx,
            window,
            80.0,
            if suffix.is_empty() { 440.0 } else { 340.0 },
        );
        assert_eq!(
            state(cx).1.expect("song after composing").notes.len(),
            before_notes + 1,
            "piano click inserts a note"
        );
        click(
            cx,
            window,
            111.0,
            if suffix.is_empty() { 357.0 } else { 257.0 },
        );
        assert_eq!(state(cx).0, "Beats", "beats tab is reachable");
        let beats = format!("{SCENE}_beats_{mode}{suffix}.png");
        cx.capture_screenshot(window)
            .expect("capture beats")
            .save(dir.join(&beats))
            .expect("save beats");
        files.push(beats);
        let before_beat = state(cx)
            .1
            .expect("song before beat edit")
            .tracks
            .get(3)
            .expect("drum track")
            .drum_steps()[0][0];
        click(
            cx,
            window,
            91.0,
            if suffix.is_empty() { 495.0 } else { 395.0 },
        );
        let after_beat = state(cx)
            .1
            .expect("song after beat edit")
            .tracks
            .get(3)
            .expect("drum track")
            .drum_steps()[0][0];
        assert_ne!(
            before_beat, after_beat,
            "beat cell toggles the drum pattern"
        );
        click(
            cx,
            window,
            224.0,
            if suffix.is_empty() { 357.0 } else { 257.0 },
        );
        assert_eq!(
            state(cx).0,
            "Mixer",
            "mixer tab must be reachable even with 16 tracks"
        );
        let mixer = format!("{SCENE}_mixer_{mode}{suffix}.png");
        cx.capture_screenshot(window)
            .expect("capture mixer")
            .save(dir.join(&mixer))
            .expect("save mixer");
        files.push(mixer);
        let before = state(cx)
            .1
            .expect("song before volume change")
            .tracks
            .first()
            .expect("melody track")
            .volume;
        click(
            cx,
            window,
            300.0,
            if suffix.is_empty() { 409.0 } else { 309.0 },
        );
        let after = state(cx)
            .1
            .expect("song after volume change")
            .tracks
            .first()
            .expect("melody track")
            .volume;
        assert!(
            after < before,
            "clicking the fader must change the first track ({before} -> {after})"
        );
        cx.update_window(window, |_, window, _| window.remove_window())
            .expect("close song window");
        cx.run_until_parked();
    }
    files
}

fn click(cx: &mut VisualTestAppContext, window: AnyWindowHandle, x: f32, y: f32) {
    let at = point(px(x), px(y));
    cx.simulate_mouse_move(window, at, None, Modifiers::default());
    cx.simulate_click(window, at, Modifiers::default());
    settle(cx);
}
