//! `slides.json` inside a deck (`*.slides`): the order of its slides, what the speaker says to
//! each, and which are left out of the show. Every page and drawing in the folder is a slide, so
//! one the file leaves out is shown after the others.
use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use super::{CanvasFrame, FrameSize};
use crate::models::spaces::file_name;

pub const FILE: &str = "slides.json";
/// The screen a slide is made for, unless the file says another.
pub const SIZE: FrameSize = FrameSize {
    width: 1920.0,
    height: 1080.0,
};
const SMALLEST_SIDE: f64 = 100.0;
const LARGEST_SIDE: f64 = 8000.0;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slide {
    /// Its file in the deck.
    pub file: String,
    pub notes: String,
    /// The show goes past it.
    pub skip: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Deck {
    pub size: FrameSize,
    pub slides: Vec<Slide>,
    /// Why the file could not be read. It is left as it is until someone mends it.
    pub problem: Option<String>,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            size: SIZE,
            slides: Vec::new(),
            problem: None,
        }
    }
}

fn object(source: &str) -> Result<Map<String, Value>, String> {
    if source.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(source) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(_) => Err(format!("{FILE} must hold a JSON object.")),
        Err(error) => Err(format!("{FILE} is not valid JSON: {error}")),
    }
}

/// An entry is an object, or only the name of a file.
fn slide(entry: &Value) -> Option<Slide> {
    let file = entry.as_str().or_else(|| entry.get("file")?.as_str())?;
    let notes = entry.get("notes").and_then(Value::as_str);
    Some(Slide {
        file: file.to_owned(),
        notes: notes.unwrap_or_default().to_owned(),
        skip: entry.get("skip").and_then(Value::as_bool) == Some(true),
    })
}

/// The slides the file names, each with its entry. Of two for one file the first counts.
fn entries(root: &Map<String, Value>) -> Result<Vec<(Slide, Value)>, String> {
    let list = match root.get("slides") {
        None => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err(format!("\"slides\" in {FILE} must be a list.")),
    };
    let mut found: Vec<(Slide, Value)> = Vec::new();
    for entry in list {
        if let Some(slide) = slide(entry)
            && !found.iter().any(|(one, _)| one.file == slide.file)
        {
            found.push((slide, entry.clone()));
        }
    }
    Ok(found)
}

fn size(root: &Map<String, Value>) -> Option<FrameSize> {
    let size = root.get("size")?;
    let side = |name: &str| {
        let side = size.get(name)?.as_f64()?;
        (SMALLEST_SIDE..=LARGEST_SIDE)
            .contains(&side)
            .then_some(side)
    };
    Some(FrameSize {
        width: side("w")?,
        height: side("h")?,
    })
}

impl Deck {
    pub fn read(source: &str) -> Self {
        let read = object(source).and_then(|root| Ok((entries(&root)?, size(&root))));
        match read {
            Ok((entries, size)) => Self {
                size: size.unwrap_or(SIZE),
                slides: entries.into_iter().map(|(slide, _)| slide).collect(),
                problem: None,
            },
            Err(problem) => Self {
                problem: Some(problem),
                ..Self::default()
            },
        }
    }

    /// The deck with a slide for each of these files and no other.
    pub fn of(mut self, frames: &[CanvasFrame]) -> Self {
        let files: Vec<_> = frames.iter().map(|frame| file_name(&frame.path)).collect();
        self.slides
            .retain(|slide| files.contains(&slide.file.as_str()));
        let mut left: Vec<_> = files
            .into_iter()
            .filter(|file| !self.slides.iter().any(|slide| slide.file == *file))
            .collect();
        left.sort_by(|a, b| by_number(a, b));
        self.slides.extend(left.into_iter().map(|file| Slide {
            file: file.to_owned(),
            ..Slide::default()
        }));
        self
    }

    pub fn place(&self, file: &str) -> Option<usize> {
        self.slides.iter().position(|slide| slide.file == file)
    }

    pub fn slide(&self, file: &str) -> Option<&Slide> {
        self.slides.iter().find(|slide| slide.file == file)
    }
}

/// "Slide 2" comes before "Slide 10".
fn by_number(a: &str, b: &str) -> Ordering {
    fn parts(name: &str) -> Vec<(String, u64)> {
        let mut parts = Vec::new();
        let mut rest = name;
        while !rest.is_empty() {
            let digits = rest.find(|c: char| c.is_ascii_digit());
            let (words, after) = rest.split_at(digits.unwrap_or(rest.len()));
            let end = after.find(|c: char| !c.is_ascii_digit());
            let (number, after) = after.split_at(end.unwrap_or(after.len()));
            parts.push((words.to_lowercase(), number.parse().unwrap_or(0)));
            rest = after;
        }
        parts
    }
    parts(a).cmp(&parts(b)).then_with(|| a.cmp(b))
}

fn order(slides: &[Slide], among: &[Slide]) -> Vec<String> {
    let files = slides.iter().map(|slide| &slide.file);
    files
        .filter(|file| among.iter().any(|slide| slide.file == **file))
        .cloned()
        .collect()
}

/// `now` with what changed between `from` and `to`. What others changed in it meanwhile stays,
/// unless it is the same thing.
pub fn changed(now: &[Slide], from: &[Slide], to: &[Slide]) -> Vec<Slide> {
    let find = |list: &[Slide], file: &str| list.iter().find(|slide| slide.file == file).cloned();
    let mut slides: Vec<Slide> = Vec::new();
    for slide in now {
        let (was, is) = (find(from, &slide.file), find(to, &slide.file));
        let mut slide = slide.clone();
        match (was, is) {
            (Some(_), None) => continue,
            (Some(was), Some(is)) => {
                if was.notes != is.notes {
                    slide.notes = is.notes;
                }
                if was.skip != is.skip {
                    slide.skip = is.skip;
                }
            }
            _ => {}
        }
        slides.push(slide);
    }
    // Each comes after the one it follows in `list`.
    let insert = |slides: &mut Vec<Slide>, slide: Slide, list: &[Slide]| {
        let place = list.iter().position(|one| one.file == slide.file);
        let before = list[..place.unwrap_or(0)].iter().rev();
        let after = before
            .filter_map(|one| slides.iter().position(|slide| slide.file == one.file))
            .next();
        slides.insert(after.map_or(0, |at| at + 1), slide);
    };
    if order(from, to) != order(to, from) {
        let mut sorted: Vec<_> = to
            .iter()
            .filter_map(|slide| find(&slides, &slide.file))
            .collect();
        let others = std::mem::take(&mut slides);
        for slide in &others {
            if !sorted.iter().any(|one| one.file == slide.file) {
                insert(&mut sorted, slide.clone(), &others);
            }
        }
        slides = sorted;
    }
    for slide in to {
        let is_new = !from.iter().any(|one| one.file == slide.file);
        if is_new && !slides.iter().any(|one| one.file == slide.file) {
            insert(&mut slides, slide.clone(), to);
        }
    }
    slides
}

/// `source` with what changed between `from` and `to`, and everything else as it was.
pub fn write(source: &str, from: &[Slide], to: &[Slide]) -> Result<String, String> {
    let mut root = object(source)?;
    let entries = entries(&root)?;
    let mut now: Vec<_> = entries.iter().map(|(slide, _)| slide.clone()).collect();
    // Slides the file does not name yet stand where the app shows them, after the others.
    for slide in from {
        if !now.iter().any(|one| one.file == slide.file) {
            now.push(Slide {
                file: slide.file.clone(),
                ..Slide::default()
            });
        }
    }
    let list = changed(&now, from, to)
        .into_iter()
        .map(|slide| {
            let entry = entries.iter().find(|(one, _)| one.file == slide.file);
            let entry = entry.and_then(|(_, entry)| entry.as_object());
            let mut entry = entry.cloned().unwrap_or_default();
            entry.insert("file".into(), json!(slide.file));
            if slide.notes.is_empty() {
                entry.remove("notes");
            } else {
                entry.insert("notes".into(), json!(slide.notes));
            }
            if slide.skip {
                entry.insert("skip".into(), json!(true));
            } else {
                entry.remove("skip");
            }
            Value::Object(entry)
        })
        .collect();
    root.insert("slides".into(), Value::Array(list));
    serde_json::to_string_pretty(&root)
        .map(|text| text + "\n")
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slides(files: &str) -> Vec<Slide> {
        files
            .split_whitespace()
            .map(|file| Slide {
                file: file.to_owned(),
                ..Slide::default()
            })
            .collect()
    }

    fn files(slides: &[Slide]) -> String {
        let files: Vec<_> = slides.iter().map(|slide| slide.file.as_str()).collect();
        files.join(" ")
    }

    fn frames(files: &str) -> Vec<CanvasFrame> {
        files
            .split_whitespace()
            .map(|file| CanvasFrame {
                path: format!("Talk.slides/{file}"),
                ..CanvasFrame::default()
            })
            .collect()
    }

    // Failure cases: a slide a bot just wrote is missing until the list names it; slide 10 comes
    // before slide 2; an entry without its file shows an empty slide.
    #[test]
    fn every_file_is_a_slide_in_the_order_of_the_list() {
        let deck = Deck::read(
            r#"{"size": {"w": 1080, "h": 1350}, "slides": [
                {"file": "end.html", "notes": "Thanks", "skip": true}, "start.html",
                {"file": "gone.html"}, {"file": "end.html"}, {"notes": "no file"}, 7
            ]}"#,
        )
        .of(&frames("10.html 2.html end.html start.html"));
        assert_eq!(files(&deck.slides), "end.html start.html 2.html 10.html");
        assert_eq!(deck.slides[0].notes, "Thanks");
        assert!(deck.slides[0].skip && !deck.slides[1].skip);
        assert_eq!(deck.size.height, 1350.0);
        assert_eq!(Deck::read("{\"size\": {\"w\": 5}}").size, SIZE);
        assert_eq!(Deck::read(""), Deck::default());
    }

    #[test]
    fn a_broken_list_is_told_and_never_overwritten() {
        for broken in ["{\"slides\": ", "{\"slides\": {}}", "[]"] {
            let deck = Deck::read(broken).of(&frames("a.html"));
            assert!(deck.problem.unwrap().contains(FILE));
            assert_eq!(files(&deck.slides), "a.html", "its slides still show");
            assert!(write(broken, &slides("a"), &slides("a b")).is_err());
        }
    }

    // Failure cases: moving one slide takes away the notes a bot wrote to another meanwhile, or
    // the slide it added; undo does the same.
    #[test]
    fn a_change_leaves_what_others_changed_meanwhile() {
        let from = slides("a b c d");
        let mut now = slides("a b new c d");
        now[1].notes = "from the bot".into();
        let moved = changed(&now, &from, &slides("d a b c"));
        assert_eq!(files(&moved), "d a b new c");
        assert_eq!(moved[2].notes, "from the bot");
        // And back.
        let back = changed(&moved, &slides("d a b c"), &from);
        assert_eq!(back, now);

        assert_eq!(files(&changed(&now, &from, &slides("a c d"))), "a new c d");
        assert_eq!(
            files(&changed(&now, &from, &slides("a b c e d"))),
            "a b new c e d"
        );
        assert_eq!(
            files(&changed(&now, &from, &slides("e a b c d")[..])),
            "e a b new c d"
        );
        let mut to = from.clone();
        to[2].skip = true;
        let skipped = changed(&now, &from, &to);
        assert!(skipped[3].skip);
        assert_eq!(skipped[1].notes, "from the bot");
    }

    #[test]
    fn writing_keeps_everything_else_in_the_file() {
        let before = r#"{"title": "Talk", "slides": [
            {"file": "a", "notes": "Hi", "by": "Dino"}, "b", {"file": "gone", "notes": "later"}
        ]}"#;
        let from = Deck::read(before).of(&frames("a b c")).slides;
        assert_eq!(files(&from), "a b c");
        let mut to = from.clone();
        to.swap(0, 1);
        to[1].notes = String::new();
        to[2].skip = true;
        let after: Value = serde_json::from_str(&write(before, &from, &to).unwrap()).unwrap();
        assert_eq!(
            after,
            json!({"title": "Talk", "slides": [
                {"file": "b"}, {"file": "gone", "notes": "later"}, {"file": "a", "by": "Dino"},
                {"file": "c", "skip": true},
            ]})
        );
        let first = write("", &[], &from).unwrap();
        assert_eq!(Deck::read(&first).slides, from);
    }
}
