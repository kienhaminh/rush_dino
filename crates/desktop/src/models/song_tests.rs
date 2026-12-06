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
    assert_eq!(song.section_at(6).map(|s| s.name.as_str()), Some("Chorus"));
    assert!(song.section_at(9).is_none());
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
