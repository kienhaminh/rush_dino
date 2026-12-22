//! What changed between two reads of a song, for the cursor of the bot that changed it.

use super::{Part, Song, Track, part_label};
use crate::models::cursors::{Change, ChangeVerb};

/// The places of a song on its page, as the page marks them.
pub mod place {
    pub const TEMPO: &str = "tempo";
    pub fn section(ix: usize) -> String {
        format!("section-{ix}")
    }
    pub fn track(ix: usize) -> String {
        format!("track-{ix}")
    }
    pub fn clip(track: usize, section: usize) -> String {
        format!("clip-{track}-{section}")
    }
    pub fn note(ix: usize) -> String {
        format!("note-{ix}")
    }
    pub fn line(section: usize, line: usize) -> String {
        format!("line-{section}-{line}")
    }
    pub fn beats(track: usize) -> String {
        format!("beats-{track}")
    }
    pub fn strip(track: usize) -> String {
        format!("strip-{track}")
    }
}

/// Every part of the song that `new` changed, largest first.
pub fn changes(old: &Song, new: &Song) -> Vec<Change> {
    let mut out = Vec::new();
    out.extend(sections(old, new));
    for (ix, track) in new.tracks.iter().enumerate() {
        out.extend(tracks(old, new, ix, track));
    }
    out.extend(melody(old, new));
    out.extend(lyrics(old, new));
    out.extend(chords(old, new));
    let head = |song: &Song| {
        (
            song.key.clone(),
            song.meter.clone(),
            song.tempo.to_bits(),
            song.style.clone(),
        )
    };
    if head(old) != head(new) {
        out.push(change(
            ChangeVerb::Editing,
            "the tempo and key",
            "tempo key meter style",
            vec![place::TEMPO.into()],
        ));
    }
    out
}

fn change(
    verb: ChangeVerb,
    what: impl Into<String>,
    about: impl Into<String>,
    spots: Vec<String>,
) -> Change {
    Change {
        verb,
        what: Some(what.into()),
        about: about.into(),
        spots,
    }
}

fn sections(old: &Song, new: &Song) -> Option<Change> {
    let place = |song: &Song, ix: usize| {
        let section = song.sections.get(ix)?;
        Some((section.name.clone(), section.start_bar, section.bars))
    };
    let known: Vec<_> = (0..old.sections.len()).map(|ix| place(old, ix)).collect();
    let ix = (0..new.sections.len()).find(|ix| !known.contains(&place(new, *ix)))?;
    let verb = if new.sections.len() > old.sections.len() {
        ChangeVerb::Adding
    } else {
        ChangeVerb::Editing
    };
    let name = &new.sections[ix].name;
    Some(change(verb, name, name, vec![place::section(ix)]))
}

fn tracks(old: &Song, new: &Song, ix: usize, track: &Track) -> Vec<Change> {
    let name = part_label(&track.part);
    let row = |first: Vec<String>| {
        let clips = (0..new.sections.len()).map(|section| place::clip(ix, section));
        first
            .into_iter()
            .chain(clips.take(1))
            .chain([place::track(ix)])
            .collect()
    };
    let before = old
        .tracks
        .get(ix)
        .filter(|before| before.part == track.part)
        .or_else(|| old.tracks.iter().find(|before| before.part == track.part));
    let Some(before) = before else {
        return vec![change(
            ChangeVerb::Adding,
            &name,
            &name,
            row(vec![place::beats(ix)]),
        )];
    };
    let mut out = Vec::new();
    if track.is_drums() && before.drum_steps() != track.drum_steps() {
        out.push(change(
            ChangeVerb::Editing,
            format!("the {name} beat"),
            format!("{name} beat"),
            row(vec![place::beats(ix)]),
        ));
    }
    let level = |track: &Track| {
        (
            track.volume.to_bits(),
            track.mute,
            track.solo,
            track.instrument,
        )
    };
    if level(before) != level(track) {
        out.push(change(
            ChangeVerb::Editing,
            format!("the {name} level"),
            format!("{name} mix level"),
            vec![place::strip(ix), place::track(ix)],
        ));
    }
    out
}

/// The sections `at` falls in, by bar.
fn section_of(song: &Song, bar: u32) -> Option<usize> {
    song.sections
        .iter()
        .position(|s| bar >= s.start_bar && bar < s.start_bar.saturating_add(s.bars))
}

/// "Melody in Chorus" for one section, "Melody" for more; and the words that name them.
fn named(song: &Song, part: &str, sections: &[usize]) -> (String, String) {
    match sections {
        [only] => {
            let section = &song.sections[*only].name;
            (format!("{part} in {section}"), format!("{part} {section}"))
        }
        _ => (part.to_owned(), part.to_owned()),
    }
}

fn track_of(song: &Song, part: Part) -> Option<usize> {
    song.tracks
        .iter()
        .position(|track| track.heard_as() == part)
}

/// Where a part changed in `sections`: its clips there, its row, then the first section.
fn row_of(song: &Song, part: Part, sections: &[usize]) -> Vec<String> {
    let mut spots = Vec::new();
    if let Some(track) = track_of(song, part) {
        spots.extend(sections.iter().map(|section| place::clip(track, *section)));
        spots.push(place::track(track));
    }
    spots.extend(sections.first().map(|section| place::section(*section)));
    spots
}

fn melody(old: &Song, new: &Song) -> Option<Change> {
    let sound = |song: &Song, ix: usize| {
        let note = &song.notes[ix];
        (
            note.bar,
            note.beat.to_bits(),
            note.pitch.clone(),
            note.duration.to_bits(),
        )
    };
    let all = |song: &Song| {
        (0..song.notes.len())
            .map(|ix| sound(song, ix))
            .collect::<std::collections::HashSet<_>>()
    };
    let (before, after) = (all(old), all(new));
    let added: Vec<usize> = (0..new.notes.len())
        .filter(|ix| !before.contains(&sound(new, *ix)))
        .collect();
    let removed: Vec<u32> = before.difference(&after).map(|note| note.0).collect();
    if added.is_empty() && removed.is_empty() {
        return None;
    }
    let mut sections: Vec<usize> = added
        .iter()
        .map(|ix| new.notes[*ix].bar)
        .chain(removed.iter().copied())
        .filter_map(|bar| section_of(new, bar))
        .collect();
    sections.sort_unstable();
    sections.dedup();
    let verb = if removed.is_empty() {
        ChangeVerb::Adding
    } else {
        ChangeVerb::Editing
    };
    let (what, about) = named(new, "Melody", &sections);
    let first = added.first().map(|ix| place::note(*ix));
    let spots = first
        .into_iter()
        .chain(row_of(new, Part::Melody, &sections))
        .collect();
    Some(change(verb, what, about, spots))
}

fn lyrics(old: &Song, new: &Song) -> Option<Change> {
    let lines = |song: &Song, ix: usize| -> Vec<String> {
        song.sections
            .get(ix)
            .map(|section| {
                song.lyric_lines(section)
                    .into_iter()
                    .map(|line| line.text)
                    .collect()
            })
            .unwrap_or_default()
    };
    (0..new.sections.len()).find_map(|section| {
        let (before, after) = (lines(old, section), lines(new, section));
        if before == after {
            return None;
        }
        let line = (0..after.len()).find(|line| before.get(*line) != after.get(*line));
        let name = &new.sections[section].name;
        let what = match line {
            Some(line) => format!("“{}”", after[line]),
            None => format!("the lyrics of {name}"),
        };
        // The note that carries the new word, where the line itself is not on screen.
        let sung = (0..new.notes.len()).find(|ix| {
            let word = |song: &Song| song.notes.get(*ix).map(|note| note.syllable.clone());
            section_of(new, new.notes[*ix].bar) == Some(section) && word(old) != word(new)
        });
        let spots = line
            .map(|line| place::line(section, line))
            .into_iter()
            .chain(sung.map(place::note))
            .chain(row_of(new, Part::Melody, &[section]))
            .collect();
        let about = format!("lyrics words {name}");
        Some(change(ChangeVerb::Typing, what, about, spots))
    })
}

fn chords(old: &Song, new: &Song) -> Option<Change> {
    let all = |song: &Song| {
        song.chords
            .iter()
            .map(|chord| (chord.bar, chord.beat.to_bits(), chord.symbol.clone()))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let (before, after) = (all(old), all(new));
    let mut sections: Vec<usize> = before
        .symmetric_difference(&after)
        .filter_map(|(bar, _, _)| section_of(new, *bar))
        .collect();
    if before == after {
        return None;
    }
    sections.sort_unstable();
    sections.dedup();
    let verb = if before.is_subset(&after) {
        ChangeVerb::Adding
    } else {
        ChangeVerb::Editing
    };
    let (what, about) = named(new, "Chords", &sections);
    let mut spots = row_of(new, Part::Chords, &sections);
    spots.extend(row_of(new, Part::Bass, &sections));
    Some(change(verb, what, about, spots))
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
