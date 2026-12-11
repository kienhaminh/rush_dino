use serde_json::json;

use super::*;

fn sample() -> Song {
    Song::parse(
        &json!({
            "format": "rushdino.song", "version": 1, "title": "Launch theme", "key": "A minor",
            "meter": "4/4", "tempo": 92,
            "sections": [ { "name": "Verse 1", "startBar": 1, "bars": 4 }, { "name": "Chorus", "startBar": 5, "bars": 4 } ],
            "notes": [
                { "bar": 5, "beat": 1, "pitch": "A4", "duration": 1, "syllable": "We" },
                { "bar": 5, "beat": 2, "pitch": "C5", "duration": 1, "syllable": "light" },
                { "bar": 6, "beat": 1, "pitch": null, "duration": 1 },
                { "bar": 7, "beat": 1, "pitch": "E5", "duration": 1, "syllable": "Ev-" },
                { "bar": 7, "beat": 2, "pitch": "E5", "duration": 1, "syllable": "ery" }
            ],
            "chords": [ { "bar": 5, "beat": 1, "symbol": "Am" }, { "bar": 7, "beat": 1, "symbol": "C" } ],
            "style": null,
            "tracks": [ { "part": "melody", "instrument": 0, "volume": 0.8, "mute": false, "solo": false, "pan": -0.2 } ],
            "comments": ["keep me"]
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn reads_the_song_and_its_length() {
    let song = sample();
    assert_eq!(song.total_bars(), 8);
    assert_eq!(song.beats_per_bar(), 4.0);
    assert_eq!(clock(song.duration_secs()), "0:21");
}

#[test]
fn groups_syllables_into_lines_with_their_chords() {
    let song = sample();
    let chorus = song.sections[1].clone();
    let lines = song.lyric_lines(&chorus);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, "We light");
    assert_eq!(lines[0].chords, ["Am"]);
    assert_eq!(lines[1].text, "Every");
    assert_eq!(lines[1].chords, ["C"]);
}

#[test]
fn keeps_unknown_keys_when_written_back() {
    let mut song = sample();
    song.set_track_mute(0, true);
    let written: serde_json::Value = serde_json::from_str(&song.to_text()).unwrap();
    assert_eq!(written["comments"], json!(["keep me"]));
    assert_eq!(written["tracks"][0]["pan"], json!(-0.2));
    assert_eq!(written["tracks"][0]["mute"], json!(true));
}

#[test]
fn refuses_other_formats() {
    assert!(Song::parse("{\"format\":\"other\"}").is_err());
    assert!(Song::parse("not json").is_err());
    assert_eq!(part_label("bass"), "Bass");
}

#[test]
fn editing_old_song_preserves_existing_content_and_extensions() {
    let mut song = sample();
    song.notes[0]
        .extra
        .insert("expression".into(), json!("soft"));
    song.add_section().unwrap();
    song.add_note(9, 1.0, 60).unwrap();
    song.transpose_note(0, 1).unwrap();
    assert!(song.set_track_volume(0, 0.3));
    song.set_track_solo(0, true);
    assert!(song.set_tempo(120.0));
    let written: Value = serde_json::from_str(&song.to_text()).unwrap();
    assert_eq!(written["sections"][2]["startBar"], 9);
    assert_eq!(written["notes"][0]["pitch"], "A#4");
    assert_eq!(written["notes"][0]["syllable"], "We");
    assert_eq!(written["notes"][0]["expression"], "soft");
    assert_eq!(written["chords"][0]["symbol"], "Am");
    assert_eq!(written["comments"], json!(["keep me"]));
    assert_eq!(written["tracks"][0]["pan"], -0.2);
    assert!(song.remove_note(5));
    assert!(!song.remove_note(99));
}

#[test]
fn empty_song_can_become_an_audible_draft() {
    let mut song = Song::empty("Draft");
    song.add_section().unwrap();
    song.add_note(1, 1.0, 60).unwrap();
    assert_eq!(song.sections[0].start_bar, 1);
    assert_eq!(song.sections[0].bars, 4);
    assert_eq!(song.notes[0].pitch.as_deref(), Some("C4"));
    assert!(
        song.tracks
            .iter()
            .any(|track| track.part == "melody" && !track.mute)
    );
    let mut old = Song::parse("{}").unwrap();
    old.add_section().unwrap();
    old.add_note(1, 1.0, 69).unwrap();
    assert_eq!(old.tracks[0].part, "melody");
}

#[test]
fn rejects_invalid_edits_and_handles_extreme_remote_dimensions() {
    let mut song: Song = serde_json::from_value(json!({"meter":"999999999/4", "sections":[{"name":"bad", "startBar":4294967295u32, "bars":4294967295u32}], "notes":[{"bar":4294967295u32,"beat":1,"pitch":"C4","duration":1,"syllable":"word"}]})).unwrap();
    assert_eq!(song.total_bars(), MAX_BARS);
    assert_eq!(song.beats_per_bar(), 4.0);
    assert_eq!(song.lyric_lines(&song.sections[0])[0].text, "word");
    assert!(song.add_section().is_err());
    assert!(song.add_note(0, 1.0, 60).is_err());
    assert!(song.add_note(1, f64::NAN, 60).is_err());
    assert!(song.transpose_note(0, i16::MAX).is_err());
    assert!(!song.set_tempo(f64::NAN));
    assert!(!song.set_track_volume(0, 2.0));
}

#[test]
fn pitch_conversion_validates_boundaries_and_accidentals() {
    assert_eq!(pitch_to_midi("C-1"), Some(0));
    assert_eq!(pitch_to_midi("Bb3"), Some(58));
    assert_eq!(pitch_to_midi("G9"), Some(127));
    assert_eq!(pitch_to_midi("C10"), None);
    assert_eq!(pitch_to_midi("H4"), None);
    assert_eq!(midi_to_pitch(0).as_deref(), Some("C-1"));
    assert_eq!(midi_to_pitch(127).as_deref(), Some("G9"));
    assert_eq!(midi_to_pitch(128), None);
}

#[test]
fn duplicate_section_copies_material_and_extensions_to_the_end() {
    let mut song = sample();
    song.sections[1].extra.insert("color".into(), json!("blue"));
    song.notes[0]
        .extra
        .insert("expression".into(), json!("soft"));
    song.chords[0].extra.insert("voicing".into(), json!(2));
    song.duplicate_section(1).unwrap();
    assert_eq!(song.sections[2].start_bar, 9);
    assert_eq!(song.sections[2].extra["color"], "blue");
    assert_eq!(song.notes[5].bar, 9);
    assert_eq!(song.notes[5].syllable.as_deref(), Some("We"));
    assert_eq!(song.notes[5].extra["expression"], "soft");
    assert_eq!(song.chords[2].bar, 9);
    assert_eq!(song.chords[2].extra["voicing"], 2);
    assert!(song.duplicate_section(99).is_err());
}

#[test]
fn duration_uses_meter_and_includes_note_tail() {
    let mut song = Song::empty("Waltz");
    song.meter = "6/8".into();
    song.tempo = 120.0;
    song.notes.push(Note {
        bar: 1,
        beat: 6.0,
        pitch: Some("C4".into()),
        duration: 3.0,
        syllable: None,
        extra: Map::new(),
    });
    assert_eq!(song.duration_secs(), 2.0);
}

#[test]
fn drum_patterns_are_lazy_bounded_and_preserve_extension_data() {
    let mut song =
        Song::parse(&json!({"tracks": [{"part":"drums", "pan":0.2}]}).to_string()).unwrap();
    let track = &mut song.tracks[0];
    let original = track.drum_steps();
    assert!(original[0][0] && original[1][8] && original[2][4] && original[2][12]);
    assert!(!track.extra.contains_key("steps"));
    track.extra.insert(
        "steps".into(),
        json!({"custom": {"swing": 0.1}, "kick": [true]}),
    );
    assert_eq!(track.drum_steps(), original);
    assert!(!track.toggle_drum_step(3, 0));
    assert!(!track.toggle_drum_step(0, 16));
    assert!(track.toggle_drum_step(0, 4));
    let saved = song.to_text();
    let loaded = Song::parse(&saved).unwrap();
    assert!(loaded.tracks[0].drum_steps()[0][4]);
    assert_eq!(loaded.tracks[0].extra["steps"]["custom"]["swing"], 0.1);
    assert_eq!(loaded.tracks[0].extra["pan"], 0.2);
    assert_eq!(
        loaded.tracks[0].extra["steps"]["kick"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
}

#[test]
fn rejects_future_versions_and_includes_fractional_last_beat() {
    assert!(Song::parse(r#"{"format":"rushdino.song","version":2}"#).is_err());
    assert!(Song::parse(r#"{"format":"rushdino.song"}"#).is_ok());
    let mut song = Song::empty("Fractional");
    song.tempo = 120.0;
    song.notes.push(Note {
        bar: 1,
        beat: 4.5,
        pitch: Some("C4".into()),
        duration: 2.0,
        syllable: None,
        extra: Map::new(),
    });
    assert_eq!(song.duration_secs(), 2.75);
}

#[test]
fn an_outsize_remote_section_never_reaches_the_grid() {
    assert!(
        Song::parse(r#"{"sections":[{"name":"Verse","startBar":1,"bars":4294967295}]}"#).is_err()
    );
}
