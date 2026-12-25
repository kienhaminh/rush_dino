use super::*;

fn song() -> Song {
    serde_json::from_value(serde_json::json!({
        "format": "rushdino.song", "version": 1, "title": "T", "key": "Am", "meter": "4/4",
        "tempo": 100,
        "sections": [{"name": "Verse", "startBar": 1, "bars": 4}, {"name": "Chorus", "startBar": 5, "bars": 4}],
        "notes": [
            {"bar": 1, "beat": 1, "pitch": "A4", "duration": 2, "syllable": "Rain"},
            {"bar": 5, "beat": 1, "pitch": "E5", "duration": 1, "syllable": "falls"}
        ],
        "chords": [{"bar": 1, "beat": 1, "symbol": "Am"}],
        "tracks": [{"part": "melody"}, {"part": "drums"}, {"part": "chords"}]
    }))
    .unwrap()
}

fn after(edit: impl FnOnce(&mut Song)) -> Vec<Change> {
    let mut new = song();
    edit(&mut new);
    changes(&song(), &new)
}

fn only(found: Vec<Change>) -> (ChangeVerb, String, Vec<String>) {
    assert_eq!(found.len(), 1, "{found:?}");
    let change = found.into_iter().next().unwrap();
    (change.verb, change.what.unwrap(), change.spots)
}

// Failure cases: a song saved again moves a cursor; a change is pointed at where nothing
// changed; or a place that is not on screen leaves the cursor with nowhere to rest.
#[test]
fn a_song_saved_again_changes_nothing() {
    assert!(after(|_| {}).is_empty());
}

#[test]
fn a_new_note_is_pointed_at_then_its_clip_then_its_section() {
    let (verb, what, spots) = only(after(|song| song.add_note(6, 2.0, 72).unwrap()));
    assert_eq!(
        (verb, what.as_str()),
        (ChangeVerb::Adding, "Melody in Chorus")
    );
    assert_eq!(spots, ["note-2", "clip-0-1", "track-0", "section-1"]);
}

#[test]
fn words_drums_levels_chords_and_tempo_each_have_their_own_place() {
    let (verb, what, spots) = only(after(|song| song.notes[1].syllable = Some("pours".into())));
    assert_eq!((verb, what.as_str()), (ChangeVerb::Typing, "“pours”"));
    assert_eq!(spots[..3], ["line-1-0", "note-1", "clip-0-1"]);
    let (_, what, spots) = only(after(|song| {
        song.tracks[1].toggle_drum_step(0, 3);
    }));
    assert_eq!(what, "the Drums beat");
    assert_eq!(spots, ["beats-1", "clip-1-0", "track-1"]);
    let (_, what, spots) = only(after(|song| song.tracks[1].volume = 0.3));
    assert_eq!(what, "the Drums level");
    assert_eq!(spots, ["strip-1", "track-1"]);
    let (verb, what, spots) = only(after(|song| {
        let mut chord = song.chords[0].clone();
        chord.bar = 6;
        song.chords.push(chord);
    }));
    assert_eq!(
        (verb, what.as_str()),
        (ChangeVerb::Adding, "Chords in Chorus")
    );
    assert_eq!(spots[0], "clip-2-1");
    assert_eq!(only(after(|song| song.tempo = 84.0)).2, [place::TEMPO]);
}

#[test]
fn a_new_section_and_a_new_track_are_named() {
    let found = after(|song| song.add_section().unwrap());
    assert_eq!(only(found).2, ["section-2"]);
    let found = after(|song| {
        let mut bass = song.tracks[0].clone();
        bass.part = "bass".into();
        song.tracks.push(bass);
    });
    assert_eq!(only(found).1, "Bass");
}
