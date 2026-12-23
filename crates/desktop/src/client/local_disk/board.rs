//! The board index inside a canvas folder, read and written like any other local file.
use std::collections::BTreeMap;
use std::path::Path;

use super::{canvas, create_bytes, is_not_found_error, read, write};
use crate::models::canvas::index::{self, CanvasIndex, Place};
use crate::models::canvas::{FrameSize, MAX_FRAME_BYTES, parse_frame};

/// How often a save starts over when someone else wrote the file meanwhile.
const TRIES: usize = 4;

/// The file's text and revision; `None` when the canvas has no index yet.
fn load(root: &Path, path: &str) -> Result<Option<(String, String)>, String> {
    let file = match read(root, path) {
        Ok(read) => read.file,
        Err(error) if is_not_found_error(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    match (file.content, file.modified_at) {
        (Some(content), Some(revision)) if !file.truncated => Ok(Some((content, revision))),
        _ => Err(format!("{} cannot be read.", index::FILE)),
    }
}

pub(in crate::client) fn canvas_index(root: &Path, canvas: &str) -> CanvasIndex {
    match load(root, &format!("{canvas}/{}", index::FILE)) {
        Ok(Some((content, _))) => CanvasIndex::read(&content),
        Ok(None) => CanvasIndex::default(),
        Err(problem) => CanvasIndex {
            problem: Some(problem),
            ..CanvasIndex::default()
        },
    }
}

pub(in crate::client) fn place_frames(
    root: &Path,
    canvas: &str,
    changes: &BTreeMap<String, Option<Place>>,
) -> Result<(), String> {
    let path = format!("{canvas}/{}", index::FILE);
    let mut result = Ok(());
    for _ in 0..TRIES {
        let saved = match load(root, &path)? {
            Some((content, revision)) => {
                let next = index::write(&content, changes)?;
                if next == content {
                    return Ok(());
                }
                write(root, &path, &next, Some(&revision))
            }
            None => create_bytes(root, &path, &index::write("", changes)?),
        };
        match saved {
            Ok(_) => return Ok(()),
            Err(error) => result = Err(error),
        }
    }
    result
}

/// Writes into the index of the canvas `path` is the index of, if it is one, where the frames it
/// leaves out are shown. A bot that reads it then knows every frame, and can move any.
pub(in crate::client) fn complete_index(root: &Path, path: &str) -> Result<(), String> {
    let Some(name) = path
        .strip_suffix(index::FILE)
        .and_then(|path| path.strip_suffix('/'))
        .filter(|name| name.to_ascii_lowercase().ends_with(".canvas"))
    else {
        return Ok(());
    };
    let detail = canvas(root, name)?;
    let known = canvas_index(root, name);
    if known.problem.is_some() {
        // Whoever reads it sees what is wrong with it.
        return Ok(());
    }
    let mut changes = BTreeMap::new();
    for page in &detail.pages {
        let sizes = page
            .frames
            .iter()
            .filter(|frame| frame.bytes <= MAX_FRAME_BYTES)
            .filter_map(|frame| Some((frame, read(root, &frame.path).ok()?.file.content?)))
            .map(|(frame, text)| (frame.path.clone(), parse_frame(&text, frame.kind).size))
            .collect::<std::collections::HashMap<String, FrameSize>>();
        for placed in index::layout_frames(name, &page.frames, &sizes, &known) {
            let key = index::key(name, &placed.frame.path);
            if !known.places.contains_key(key) {
                let place = Place {
                    x: placed.x,
                    y: placed.y,
                    size: None,
                };
                changes.insert(key.to_owned(), Some(place));
            }
        }
    }
    if changes.is_empty() {
        return Ok(());
    }
    place_frames(root, name, &changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_kept_in_the_canvas_and_a_broken_index_is_left_alone() {
        let dir = tempfile::Builder::new().prefix("board").tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("App.canvas")).unwrap();
        assert_eq!(canvas_index(&root, "App.canvas"), CanvasIndex::default());
        let place = |x| {
            Some(Place {
                x,
                y: 1.0,
                size: None,
            })
        };
        let changes = |name: &str, x| BTreeMap::from([(name.to_owned(), place(x))]);
        place_frames(&root, "App.canvas", &changes("a.html", 5.0)).unwrap();
        place_frames(&root, "App.canvas", &changes("b.html", 6.0)).unwrap();
        let places = canvas_index(&root, "App.canvas").places;
        assert_eq!(places.get("a.html").copied(), place(5.0));
        assert_eq!(places.get("b.html").copied(), place(6.0));

        let file = root.join("App.canvas/canvas.json");
        std::fs::write(&file, "{oops").unwrap();
        assert!(canvas_index(&root, "App.canvas").problem.is_some());
        assert!(place_frames(&root, "App.canvas", &changes("a.html", 9.0)).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{oops");
    }

    // Failure cases: a bot reads which frames there are and finds an empty file, or none; reading
    // moves what the user put somewhere.
    #[test]
    fn an_index_read_by_a_bot_names_every_frame() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("App.canvas/Home")).unwrap();
        std::fs::write(root.join("App.canvas/Home/a.html"), "<p>a").unwrap();
        std::fs::write(root.join("App.canvas/Home/b.html"), "<p>b").unwrap();
        let moved = BTreeMap::from([(
            "Home/b.html".to_owned(),
            Some(Place {
                x: 7.0,
                y: 8.0,
                size: None,
            }),
        )]);
        place_frames(&root, "App.canvas", &moved).unwrap();
        complete_index(&root, "App.canvas/canvas.json").unwrap();
        let places = canvas_index(&root, "App.canvas").places;
        assert_eq!(places.len(), 2);
        assert_eq!(
            (places["Home/b.html"].x, places["Home/b.html"].y),
            (7.0, 8.0)
        );
        assert!(
            places["Home/a.html"].y > 900.0,
            "below the one that was put"
        );

        let before = std::fs::read(root.join("App.canvas/canvas.json")).unwrap();
        complete_index(&root, "App.canvas/canvas.json").unwrap();
        assert_eq!(
            std::fs::read(root.join("App.canvas/canvas.json")).unwrap(),
            before
        );
        std::fs::write(root.join("canvas.json"), "{}").unwrap();
        complete_index(&root, "canvas.json").unwrap();
        assert_eq!(std::fs::read(root.join("canvas.json")).unwrap(), b"{}");
    }
}
