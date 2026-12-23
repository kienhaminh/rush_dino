//! The board index inside a canvas folder, read and written like any other local file.
use std::collections::BTreeMap;
use std::path::Path;

use super::{create_bytes, is_not_found_error, read, write};
use crate::models::canvas::index::{self, CanvasIndex, Place};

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
}
