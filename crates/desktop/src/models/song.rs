//! A song file (`*.song`, format `rushdino.song` v1): sections, a melody of notes with sung
//! syllables, chords, and the tracks that play them. Keys the desktop does not know are kept
//! when it writes the file back.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SONG_FORMAT: &str = "rushdino.song";
/// Upper bound on dimensions exposed to the editor for untrusted song files.
pub const MAX_BARS: u32 = 4096;
pub mod audio;
pub mod changes;
pub mod rhythm;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Song {
    #[serde(default = "default_format")]
    pub format: String,
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub key: String,
    #[serde(default = "default_meter")]
    pub meter: String,
    #[serde(default = "default_tempo")]
    pub tempo: f64,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(default)]
    pub chords: Vec<Chord>,
    #[serde(default)]
    pub style: Option<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_format() -> String {
    SONG_FORMAT.to_owned()
}
fn default_version() -> u32 {
    1
}
fn default_meter() -> String {
    "4/4".to_owned()
}
fn default_tempo() -> f64 {
    90.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub name: String,
    /// 1-based.
    pub start_bar: u32,
    pub bars: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub bar: u32,
    pub beat: f64,
    /// `None` is a rest.
    #[serde(default)]
    pub pitch: Option<String>,
    /// In beats.
    pub duration: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub syllable: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chord {
    pub bar: u32,
    pub beat: f64,
    pub symbol: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub part: String,
    #[serde(default)]
    pub instrument: u8,
    #[serde(default = "default_volume")]
    pub volume: f64,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_volume() -> f64 {
    0.8
}

/// What a track is heard as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Melody,
    Chords,
    Bass,
    Drums,
    /// The player has no voice for it yet.
    Silent,
}

impl Track {
    pub fn heard_as(&self) -> Part {
        match self.part.to_ascii_lowercase().as_str() {
            "melody" | "voice" | "vocal" | "vocals" => Part::Melody,
            "chord" | "chords" | "accompaniment" => Part::Chords,
            "bass" => Part::Bass,
            "drum" | "drums" | "percussion" => Part::Drums,
            _ => Part::Silent,
        }
    }
}

impl Song {
    pub fn empty(title: impl Into<String>) -> Self {
        Self {
            format: default_format(),
            version: default_version(),
            title: title.into(),
            language: None,
            key: "C major".into(),
            meter: default_meter(),
            tempo: default_tempo(),
            sections: Vec::new(),
            notes: Vec::new(),
            chords: Vec::new(),
            style: None,
            tracks: vec![Track {
                part: "melody".into(),
                instrument: 0,
                volume: default_volume(),
                mute: false,
                solo: false,
                extra: Map::new(),
            }],
            extra: Map::new(),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let song: Self = serde_json::from_str(text)
            .map_err(|e| format!("This song file cannot be read: {e}"))?;
        if song.format != SONG_FORMAT {
            return Err(format!("Not a RushDino song (format \"{}\")", song.format));
        }
        if song.version != 1 {
            return Err(format!("Unsupported song version {}", song.version));
        }
        if song.sections.iter().any(|section| {
            section.start_bar == 0
                || section.bars == 0
                || section.start_bar.saturating_add(section.bars - 1) > MAX_BARS
        }) {
            return Err(format!(
                "Section positions must fit within bars 1–{MAX_BARS}."
            ));
        }
        Ok(song)
    }

    pub fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Beats in one bar, from the meter's top number.
    pub fn beats_per_bar(&self) -> f64 {
        self.meter
            .split('/')
            .next()
            .and_then(|n| n.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite() && (1.0..=32.0).contains(n))
            .unwrap_or(4.0)
    }

    /// Bars the song spans: the last section's end, or the last note or chord.
    pub fn total_bars(&self) -> u32 {
        let sections = self
            .sections
            .iter()
            .map(|s| s.start_bar.saturating_add(s.bars.saturating_sub(1)))
            .max()
            .unwrap_or(0);
        let notes = self.notes.iter().map(|n| n.bar).max().unwrap_or(0);
        let chords = self.chords.iter().map(|c| c.bar).max().unwrap_or(0);
        sections.max(notes).max(chords).min(MAX_BARS)
    }

    /// The song's length in seconds at its tempo.
    pub fn duration_secs(&self) -> f64 {
        if !self.tempo.is_finite() || self.tempo <= 0.0 {
            return 0.0;
        }
        let beats = self.beats_per_bar();
        let denominator = self
            .meter
            .split('/')
            .nth(1)
            .and_then(|n| n.trim().parse::<f64>().ok())
            .filter(|n| n.is_finite() && (1.0..=32.0).contains(n))
            .unwrap_or(4.0);
        let note_end = self
            .notes
            .iter()
            .filter(|n| {
                n.bar > 0
                    && n.bar <= MAX_BARS
                    && n.beat.is_finite()
                    && n.beat >= 1.0
                    && n.beat < beats + 1.0
                    && n.duration.is_finite()
                    && n.duration > 0.0
                    && n.duration <= beats * f64::from(MAX_BARS)
            })
            .map(|n| f64::from(n.bar - 1) * beats + n.beat - 1.0 + n.duration)
            .fold(0.0_f64, f64::max);
        let length = (f64::from(self.total_bars()) * beats).max(note_end);
        length * 4.0 / denominator * 60.0 / self.tempo
    }

    /// The lyrics of one section, line by line: syllables joined, a new line at each bar that
    /// starts after a rest or every two bars. Each line carries the chords that fall in it.
    pub fn lyric_lines(&self, section: &Section) -> Vec<LyricLine> {
        let end = u64::from(section.start_bar) + u64::from(section.bars);
        let mut notes: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| n.bar >= section.start_bar && u64::from(n.bar) < end)
            .collect();
        notes.sort_by(|a, b| {
            (a.bar, a.beat)
                .partial_cmp(&(b.bar, b.beat))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut lines: Vec<LyricLine> = Vec::new();
        let mut current: Option<LyricLine> = None;
        for note in notes {
            let starts_line = current
                .as_ref()
                .is_none_or(|l| note.bar.saturating_sub(l.start_bar) >= 2);
            if starts_line {
                if let Some(line) = current.take().filter(|l| !l.text.trim().is_empty()) {
                    lines.push(line);
                }
                current = Some(LyricLine {
                    start_bar: note.bar,
                    end_bar: note.bar,
                    text: String::new(),
                    chords: Vec::new(),
                });
            }
            let Some(line) = current.as_mut() else {
                continue;
            };
            line.end_bar = note.bar;
            if let Some(syllable) = note.syllable.as_deref().filter(|s| !s.is_empty()) {
                // A syllable ending in "-" joins the next one into one word.
                if !line.text.is_empty() && !line.text.ends_with('-') {
                    line.text.push(' ');
                }
                if line.text.ends_with('-') {
                    line.text.pop();
                }
                line.text.push_str(syllable);
            }
        }
        if let Some(line) = current.filter(|l| !l.text.trim().is_empty()) {
            lines.push(line);
        }
        for line in &mut lines {
            line.chords = self
                .chords
                .iter()
                .filter(|c| c.bar >= line.start_bar && c.bar <= line.end_bar)
                .map(|c| c.symbol.clone())
                .collect();
        }
        lines
    }

    /// Append a four-bar section after all existing material.
    pub fn add_section(&mut self) -> Result<(), String> {
        // Inspect the raw positions too: a clamped display length must not hide invalid data.
        let max_end = self
            .sections
            .iter()
            .map(|s| s.start_bar.saturating_add(s.bars.saturating_sub(1)))
            .chain(self.notes.iter().map(|n| n.bar))
            .chain(self.chords.iter().map(|c| c.bar))
            .max()
            .unwrap_or(0);
        if max_end > MAX_BARS - 4 {
            return Err("Song has reached the maximum length".into());
        }
        self.sections.push(Section {
            name: format!("Section {}", self.sections.len() + 1),
            start_bar: max_end + 1,
            bars: 4,
            extra: Map::new(),
        });
        Ok(())
    }

    /// Append a copy of a section and its notes and chords, preserving extension fields.
    pub fn duplicate_section(&mut self, index: usize) -> Result<(), String> {
        let section = self
            .sections
            .get(index)
            .ok_or("Section does not exist")?
            .clone();
        if section.start_bar == 0 || section.bars == 0 {
            return Err("Section has invalid dimensions".into());
        }
        let source_end = u64::from(section.start_bar) + u64::from(section.bars) - 1;
        if source_end > u64::from(MAX_BARS) {
            return Err("Section has invalid dimensions".into());
        }
        let max_end = self
            .sections
            .iter()
            .map(|s| s.start_bar.saturating_add(s.bars.saturating_sub(1)))
            .chain(self.notes.iter().map(|n| n.bar))
            .chain(self.chords.iter().map(|c| c.bar))
            .max()
            .unwrap_or(0);
        let end = max_end
            .checked_add(section.bars)
            .filter(|end| *end <= MAX_BARS)
            .ok_or("Song has reached the maximum length")?;
        let start = end - section.bars + 1;
        let notes: Vec<_> = self
            .notes
            .iter()
            .filter(|n| n.bar >= section.start_bar && u64::from(n.bar) <= source_end)
            .map(|n| {
                let mut copy = n.clone();
                copy.bar = start + (n.bar - section.start_bar);
                copy
            })
            .collect();
        let chords: Vec<_> = self
            .chords
            .iter()
            .filter(|c| c.bar >= section.start_bar && u64::from(c.bar) <= source_end)
            .map(|c| {
                let mut copy = c.clone();
                copy.bar = start + (c.bar - section.start_bar);
                copy
            })
            .collect();
        let mut copy = section;
        copy.name = format!("{} copy", copy.name);
        copy.start_bar = start;
        self.sections.push(copy);
        self.notes.extend(notes);
        self.chords.extend(chords);
        Ok(())
    }

    pub fn add_note(&mut self, bar: u32, beat: f64, midi: u8) -> Result<(), String> {
        let pitch = midi_to_pitch(midi).ok_or("Pitch is outside the MIDI range")?;
        if bar == 0
            || bar > MAX_BARS
            || !beat.is_finite()
            || beat < 1.0
            || beat >= self.beats_per_bar() + 1.0
        {
            return Err("Note position is outside the song grid".into());
        }
        self.notes.push(Note {
            bar,
            beat,
            pitch: Some(pitch),
            duration: 1.0,
            syllable: None,
            extra: Map::new(),
        });
        if !self
            .tracks
            .iter()
            .any(|t| t.part.eq_ignore_ascii_case("melody"))
        {
            self.tracks.push(Track {
                part: "melody".into(),
                instrument: 0,
                volume: default_volume(),
                mute: false,
                solo: false,
                extra: Map::new(),
            });
        }
        Ok(())
    }

    pub fn transpose_note(&mut self, index: usize, semitones: i16) -> Result<(), String> {
        let note = self.notes.get_mut(index).ok_or("Note does not exist")?;
        let pitch = note
            .pitch
            .as_deref()
            .and_then(pitch_to_midi)
            .ok_or("Note has no valid pitch")?;
        let transposed = i32::from(pitch) + i32::from(semitones);
        if !(0..=127).contains(&transposed) {
            return Err("Pitch is outside the MIDI range".into());
        }
        note.pitch = midi_to_pitch(transposed as u8);
        Ok(())
    }

    pub fn remove_note(&mut self, index: usize) -> bool {
        if index >= self.notes.len() {
            return false;
        }
        self.notes.remove(index);
        true
    }

    pub fn set_track_solo(&mut self, index: usize, solo: bool) {
        if let Some(track) = self.tracks.get_mut(index) {
            track.solo = solo;
        }
    }

    pub fn set_track_volume(&mut self, index: usize, volume: f64) -> bool {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return false;
        }
        if let Some(track) = self.tracks.get_mut(index) {
            track.volume = volume;
            true
        } else {
            false
        }
    }

    pub fn set_tempo(&mut self, tempo: f64) -> bool {
        if !tempo.is_finite() || !(20.0..=300.0).contains(&tempo) {
            return false;
        }
        self.tempo = tempo;
        true
    }

    pub fn set_track_mute(&mut self, index: usize, mute: bool) {
        if let Some(track) = self.tracks.get_mut(index) {
            track.mute = mute;
        }
    }
}

/// Convert a scientific pitch such as C#4 or Bb3 to a MIDI note.
pub fn pitch_to_midi(pitch: &str) -> Option<u8> {
    let mut chars = pitch.chars();
    let base: i16 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut rest = chars.as_str();
    let accidental = if let Some(tail) = rest.strip_prefix('#') {
        rest = tail;
        1
    } else if let Some(tail) = rest.strip_prefix('b') {
        rest = tail;
        -1
    } else {
        0
    };
    let octave: i16 = rest.parse().ok()?;
    let midi = (i32::from(octave) + 1) * 12 + i32::from(base + accidental);
    u8::try_from(midi).ok().filter(|n| *n <= 127)
}

/// Convert a MIDI note to a canonical sharp scientific pitch.
pub fn midi_to_pitch(midi: u8) -> Option<String> {
    if midi > 127 {
        return None;
    }
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    Some(format!(
        "{}{}",
        NAMES[usize::from(midi % 12)],
        i16::from(midi / 12) - 1
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct LyricLine {
    pub start_bar: u32,
    pub end_bar: u32,
    pub text: String,
    pub chords: Vec<String>,
}

/// "Melody", "Bass": a track part as the window names it.
pub fn part_label(part: &str) -> String {
    let mut chars = part.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Track".to_owned(),
    }
}

/// "1:48" for a number of seconds.
pub fn clock(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
#[path = "song_tests.rs"]
mod tests;
