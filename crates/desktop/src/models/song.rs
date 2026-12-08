//! A song file (`*.song`, format `rushdino.song` v1): sections, a melody of notes with sung
//! syllables, chords, and the tracks that play them. Keys the desktop does not know are kept
//! when it writes the file back.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SONG_FORMAT: &str = "rushdino.song";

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

impl Song {
    pub fn parse(text: &str) -> Result<Self, String> {
        let song: Self = serde_json::from_str(text)
            .map_err(|e| format!("This song file cannot be read: {e}"))?;
        if song.format != SONG_FORMAT {
            return Err(format!("Not a RushDino song (format \"{}\")", song.format));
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
            .filter(|n| *n > 0.0)
            .unwrap_or(4.0)
    }

    /// Bars the song spans: the last section's end, or the last note or chord.
    pub fn total_bars(&self) -> u32 {
        let sections = self
            .sections
            .iter()
            .map(|s| s.start_bar + s.bars.saturating_sub(1))
            .max()
            .unwrap_or(0);
        let notes = self.notes.iter().map(|n| n.bar).max().unwrap_or(0);
        let chords = self.chords.iter().map(|c| c.bar).max().unwrap_or(0);
        sections.max(notes).max(chords)
    }

    /// The song's length in seconds at its tempo.
    pub fn duration_secs(&self) -> f64 {
        if self.tempo <= 0.0 {
            return 0.0;
        }
        f64::from(self.total_bars()) * self.beats_per_bar() * 60.0 / self.tempo
    }

    /// The lyrics of one section, line by line: syllables joined, a new line at each bar that
    /// starts after a rest or every two bars. Each line carries the chords that fall in it.
    pub fn lyric_lines(&self, section: &Section) -> Vec<LyricLine> {
        let end = section.start_bar + section.bars;
        let mut notes: Vec<&Note> = self
            .notes
            .iter()
            .filter(|n| n.bar >= section.start_bar && n.bar < end)
            .collect();
        notes.sort_by(|a, b| {
            (a.bar, a.beat)
                .partial_cmp(&(b.bar, b.beat))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut lines: Vec<LyricLine> = Vec::new();
        let mut current: Option<LyricLine> = None;
        for note in notes {
            let starts_line = current.as_ref().is_none_or(|l| note.bar >= l.start_bar + 2);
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

    pub fn set_track_mute(&mut self, index: usize, mute: bool) {
        if let Some(track) = self.tracks.get_mut(index) {
            track.mute = mute;
        }
    }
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
