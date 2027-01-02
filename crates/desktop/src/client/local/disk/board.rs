//! The board index inside a canvas folder, or the list of a deck's slides, read and written like
//! any other local file.
use std::collections::BTreeMap;
use std::path::Path;

use super::{canvas, create_bytes, is_not_found_error, read, write};
use crate::models::canvas::CanvasDetail;
use crate::models::canvas::deck::{self, Deck, Slide};
use crate::models::canvas::index::{self, CanvasIndex, Place};
use crate::models::spaces::{FileKind, board_root, file_name};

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
        _ => Err(format!("{} cannot be read.", file_name(path))),
    }
}

/// The frames of a canvas or a deck, with where they lie or how they follow each other.
pub(in crate::client) fn open(root: &Path, path: &str) -> Result<CanvasDetail, String> {
    let mut detail = canvas(root, path)?;
    if FileKind::from_name(path) == FileKind::Slides {
        // What lies deeper belongs to the slides.
        detail.pages.retain(|page| page.folder.is_empty());
        let frames = detail.pages.first().map(|page| page.frames.as_slice());
        detail.deck = Some(slides(root, path).of(frames.unwrap_or_default()));
        detail.sort_slides();
    } else {
        detail.index = canvas_index(root, path);
    }
    Ok(detail)
}

fn slides(root: &Path, path: &str) -> Deck {
    match load(root, &format!("{path}/{}", deck::FILE)) {
        Ok(Some((content, _))) => Deck::read(&content),
        Ok(None) => Deck::default(),
        Err(problem) => Deck {
            problem: Some(problem),
            ..Deck::default()
        },
    }
}

fn canvas_index(root: &Path, canvas: &str) -> CanvasIndex {
    match load(root, &format!("{canvas}/{}", index::FILE)) {
        Ok(Some((content, _))) => CanvasIndex::read(&content),
        Ok(None) => CanvasIndex::default(),
        Err(problem) => CanvasIndex {
            problem: Some(problem),
            ..CanvasIndex::default()
        },
    }
}

/// Changes the file at `path`, over again when someone else wrote it meanwhile.
fn change(
    root: &Path,
    path: &str,
    change: impl Fn(&str) -> Result<String, String>,
) -> Result<(), String> {
    let mut result = Ok(());
    for _ in 0..TRIES {
        let saved = match load(root, path)? {
            Some((content, revision)) => {
                let next = change(&content)?;
                if next == content {
                    return Ok(());
                }
                write(root, path, &next, Some(&revision))
            }
            None => create_bytes(root, path, &change("")?),
        };
        match saved {
            Ok(_) => return Ok(()),
            Err(error) => result = Err(error),
        }
    }
    result
}

pub(in crate::client) fn place_frames(
    root: &Path,
    canvas: &str,
    changes: &BTreeMap<String, Option<Place>>,
) -> Result<(), String> {
    let path = format!("{canvas}/{}", index::FILE);
    change(root, &path, |source| index::write(source, changes))
}

/// Writes into the list of a deck's slides what changed in it from `from` to `to`.
pub(in crate::client) fn change_slides(
    root: &Path,
    deck: &str,
    from: &[Slide],
    to: &[Slide],
) -> Result<(), String> {
    let path = format!("{deck}/{}", deck::FILE);
    change(root, &path, |source| deck::write(source, from, to))
}

/// A frame that gets another name in its canvas keeps its place, and a slide its turn.
pub(in crate::client) fn renamed(root: &Path, from: &str, to: &str) {
    let board = board_root(from).filter(|board| *board != from && board_root(to) == Some(board));
    let Some(board) = board else { return };
    let (old, new) = (index::key(board, from), index::key(board, to));
    let saved = if FileKind::from_name(board) == FileKind::Slides {
        let known = slides(root, board).slides;
        let mut after = known.clone();
        let Some(slide) = after.iter_mut().find(|slide| slide.file == old) else {
            return;
        };
        slide.file = new.to_owned();
        change_slides(root, board, &known, &after)
    } else {
        let mut changes = BTreeMap::new();
        for (key, place) in canvas_index(root, board).places {
            let rest = key.strip_prefix(old);
            if let Some(rest) = rest.filter(|rest| rest.is_empty() || rest.starts_with('/')) {
                changes.insert(format!("{new}{rest}"), Some(place));
                changes.insert(key, None);
            }
        }
        if changes.is_empty() {
            return;
        }
        place_frames(root, board, &changes)
    };
    if let Err(error) = saved {
        log::warn!("a frame loses its place under its new name: {error}");
    }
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

    #[test]
    fn slides_deck_orders_top_level_slides_and_preserves_corrupt_index() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("Talk.slides/parts")).unwrap();
        for file in [
            "Slide 2.html",
            "Slide 10.html",
            "Intro.html",
            "parts/card.html",
        ] {
            std::fs::write(root.join("Talk.slides").join(file), "<p>a").unwrap();
        }
        let list = root.join("Talk.slides/slides.json");
        std::fs::write(
            &list,
            r#"{"slides": [{"file": "Intro.html", "notes": "Hi"}]}"#,
        )
        .unwrap();
        let detail = open(&root, "Talk.slides").unwrap();
        let shown: Vec<_> = detail.pages[0].frames.iter().map(|f| &f.name).collect();
        assert_eq!(shown, ["Intro", "Slide 2", "Slide 10"]);
        assert_eq!(detail.pages.len(), 1);

        let deck = detail.deck.unwrap();
        let mut moved = deck.slides.clone();
        moved.rotate_left(1);
        change_slides(&root, "Talk.slides", &deck.slides, &moved).unwrap();
        assert_eq!(slides(&root, "Talk.slides").slides, moved);
        assert_eq!(moved[2].notes, "Hi");

        std::fs::write(&list, "{oops").unwrap();
        assert!(
            open(&root, "Talk.slides")
                .unwrap()
                .deck
                .unwrap()
                .problem
                .is_some()
        );
        assert!(change_slides(&root, "Talk.slides", &moved, &deck.slides).is_err());
        assert_eq!(std::fs::read(&list).unwrap(), b"{oops");
    }
}
