//! A one-bar, sixteen-step pattern for drum tracks.
use super::Track;
use serde_json::Value;

pub const DRUM_ROWS: [&str; 3] = ["kick", "snare", "hat"];

impl Track {
    /// Legacy 4/4 rhythm, used when a row is missing or malformed. Reading a
    /// legacy track does not add a `steps` field to the song.
    pub fn drum_steps(&self) -> [[bool; 16]; 3] {
        let mut rows = [[false; 16]; 3];
        rows[0][0] = true;
        rows[1][8] = true;
        rows[2][4] = true;
        rows[2][12] = true;
        if let Some(steps) = self.extra.get("steps").and_then(Value::as_object) {
            for (row, name) in DRUM_ROWS.iter().enumerate() {
                if let Some(values) = steps.get(*name).and_then(Value::as_array)
                    && values.len() == 16
                    && values.iter().all(Value::is_boolean)
                {
                    for (step, value) in values.iter().enumerate() {
                        rows[row][step] = value.as_bool().unwrap_or(false);
                    }
                }
            }
        }
        rows
    }

    /// Toggle one cell and materialize known rows while preserving extension keys.
    pub fn toggle_drum_step(&mut self, row: usize, step: usize) -> bool {
        if row >= DRUM_ROWS.len() || step >= 16 {
            return false;
        }
        let mut rows = self.drum_steps();
        rows[row][step] = !rows[row][step];
        let mut object = self
            .extra
            .remove("steps")
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        for (name, values) in DRUM_ROWS.iter().zip(rows) {
            object.insert(
                (*name).to_owned(),
                Value::Array(values.into_iter().map(Value::Bool).collect()),
            );
        }
        self.extra.insert("steps".to_owned(), Value::Object(object));
        true
    }

    pub fn is_drums(&self) -> bool {
        ["drums", "drum", "percussion"]
            .iter()
            .any(|part| self.part.eq_ignore_ascii_case(part))
    }
}
