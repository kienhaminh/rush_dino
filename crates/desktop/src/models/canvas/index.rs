//! `canvas.json` inside a canvas: where each frame lies on the board, and how large a screen an
//! HTML frame has. People and bots both write it, so a frame it leaves out still gets a place.
use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value};

use super::{CanvasFrame, DEFAULT_FRAME_SIZE, FRAME_GAP, FrameKind, FrameSize, PlacedFrame};

pub const FILE: &str = "canvas.json";
/// Frames without a place fill rows of this many.
const ROW: usize = 4;
const FARTHEST: f64 = 1_000_000.0;
pub const SMALLEST_SIDE: f64 = 16.0;
pub const LARGEST_SIDE: f64 = 20_000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    /// The screen an HTML frame runs in, when it is not the size its markup asks for.
    pub size: Option<FrameSize>,
}

/// The places a canvas keeps, by the frame's path inside it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CanvasIndex {
    pub places: HashMap<String, Place>,
    /// Why the file could not be read. It is left as it is until someone mends it.
    pub problem: Option<String>,
}

/// The name a frame has in the index of the canvas at `canvas`.
pub fn key<'a>(canvas: &str, path: &'a str) -> &'a str {
    path.strip_prefix(canvas)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

fn number(entry: &Map<String, Value>, name: &str, low: f64, high: f64) -> Option<f64> {
    let value = entry.get(name)?.as_f64()?;
    (low..=high).contains(&value).then_some(value)
}

fn place(entry: &Value) -> Option<Place> {
    let entry = entry.as_object()?;
    let side = |name| number(entry, name, SMALLEST_SIDE, LARGEST_SIDE);
    Some(Place {
        x: number(entry, "x", -FARTHEST, FARTHEST)?,
        y: number(entry, "y", -FARTHEST, FARTHEST)?,
        size: side("w")
            .zip(side("h"))
            .map(|(width, height)| FrameSize { width, height }),
    })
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

impl CanvasIndex {
    /// Reads the file. An entry that makes no sense leaves only its own frame without a place.
    pub fn read(source: &str) -> Self {
        let root = match object(source) {
            Ok(root) => root,
            Err(problem) => {
                return Self {
                    places: HashMap::new(),
                    problem: Some(problem),
                };
            }
        };
        let places = root
            .get("frames")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, entry)| Some((name.clone(), place(entry)?)))
            .collect();
        Self {
            places,
            problem: None,
        }
    }
}

/// A tenth of a unit is as fine as a place gets.
fn rounded(value: f64) -> Value {
    let tenths = (value * 10.0).round();
    if tenths % 10.0 == 0.0 {
        Value::from((tenths / 10.0) as i64)
    } else {
        Value::from(tenths / 10.0)
    }
}

/// `source` with the changed frames' places, and everything else as it was. `None` drops one.
pub fn write(source: &str, changes: &BTreeMap<String, Option<Place>>) -> Result<String, String> {
    let mut root = object(source)?;
    let frames = root
        .entry("frames")
        .or_insert_with(|| Value::Object(Map::new()));
    let Some(frames) = frames.as_object_mut() else {
        return Err(format!("\"frames\" in {FILE} must be a JSON object."));
    };
    for (name, change) in changes {
        let Some(place) = change else {
            frames.remove(name);
            continue;
        };
        let entry = frames
            .entry(name.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        let Some(entry) = entry.as_object_mut() else {
            continue;
        };
        entry.insert("x".into(), rounded(place.x.clamp(-FARTHEST, FARTHEST)));
        entry.insert("y".into(), rounded(place.y.clamp(-FARTHEST, FARTHEST)));
        for (side, value) in [
            ("w", place.size.map(|size| size.width)),
            ("h", place.size.map(|size| size.height)),
        ] {
            match value {
                Some(value) => {
                    let value = value.clamp(SMALLEST_SIDE, LARGEST_SIDE);
                    entry.insert(side.into(), rounded(value));
                }
                None => {
                    entry.remove(side);
                }
            }
        }
    }
    serde_json::to_string_pretty(&root)
        .map(|text| text + "\n")
        .map_err(|error| error.to_string())
}

/// The page's frames on the board, in canvas units: each where the index puts it, the rest in
/// rows below those.
pub fn layout_frames(
    canvas: &str,
    frames: &[CanvasFrame],
    sizes: &HashMap<String, FrameSize>,
    index: &CanvasIndex,
) -> Vec<PlacedFrame> {
    let own_size = |frame: &CanvasFrame| {
        sizes
            .get(&frame.path)
            .copied()
            .unwrap_or(DEFAULT_FRAME_SIZE)
    };
    let mut placed: Vec<Option<PlacedFrame>> = frames
        .iter()
        .map(|frame| {
            let place = index.places.get(key(canvas, &frame.path))?;
            let asked = place.size.filter(|_| frame.kind == FrameKind::Html);
            Some(PlacedFrame {
                frame: frame.clone(),
                x: place.x,
                y: place.y,
                size: asked.unwrap_or_else(|| own_size(frame)),
            })
        })
        .collect();
    let left = placed
        .iter()
        .flatten()
        .map(|placed| placed.x)
        .reduce(f64::min)
        .unwrap_or(0.0);
    let mut top = placed
        .iter()
        .flatten()
        .map(|placed| placed.y + placed.size.height + FRAME_GAP)
        .reduce(f64::max)
        .unwrap_or(0.0);
    let loose: Vec<usize> = (0..frames.len()).filter(|&i| placed[i].is_none()).collect();
    for row in loose.chunks(ROW) {
        let mut x = left;
        let mut tallest = 0.0_f64;
        for &i in row {
            let size = own_size(&frames[i]);
            placed[i] = Some(PlacedFrame {
                frame: frames[i].clone(),
                x,
                y: top,
                size,
            });
            x += size.width + FRAME_GAP;
            tallest = tallest.max(size.height);
        }
        top += tallest + FRAME_GAP;
    }
    placed.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str, kind: FrameKind) -> CanvasFrame {
        CanvasFrame {
            path: format!("App.canvas/{name}"),
            kind,
            ..CanvasFrame::default()
        }
    }

    fn at(x: f64, y: f64) -> Place {
        Place { x, y, size: None }
    }

    #[test]
    fn frames_lie_where_the_index_puts_them_and_the_rest_in_rows_below() {
        let index = CanvasIndex::read(
            r#"{"frames": {
                "Home.html": {"x": -40, "y": 10, "w": 390, "h": 844},
                "Flow/Icon.svg": {"x": 500, "y": 0, "w": 99, "h": 99},
                "bad.svg": {"x": "left", "y": 0},
                "far.svg": {"x": 1e12, "y": 0}
            }}"#,
        );
        assert_eq!(index.problem, None);
        assert_eq!(index.places.len(), 2);
        let mut frames = vec![
            frame("new.html", FrameKind::Html),
            frame("Home.html", FrameKind::Html),
            frame("Flow/Icon.svg", FrameKind::Svg),
        ];
        frames.extend((0..4).map(|n| frame(&format!("{n}.svg"), FrameKind::Svg)));
        let small = FrameSize {
            width: 100.0,
            height: 50.0,
        };
        let sizes = frames
            .iter()
            .filter(|frame| frame.kind == FrameKind::Svg)
            .map(|frame| (frame.path.clone(), small))
            .collect();
        let placed = layout_frames("App.canvas", &frames, &sizes, &index);
        let spots: Vec<_> = placed.iter().map(|p| (p.x, p.y, p.size.width)).collect();
        let row = 854.0 + FRAME_GAP;
        let next = -40.0 + 1440.0 + FRAME_GAP;
        let step = 100.0 + FRAME_GAP;
        assert_eq!(
            spots,
            [
                (-40.0, row, 1440.0),
                (-40.0, 10.0, 390.0),
                // A drawing keeps its own size.
                (500.0, 0.0, 100.0),
                (next, row, 100.0),
                (next + step, row, 100.0),
                (next + 2.0 * step, row, 100.0),
                (-40.0, row + 900.0 + FRAME_GAP, 100.0),
            ]
        );
    }

    // Failure case: moving one frame drops the other frames or a note someone else keeps in
    // the same file.
    #[test]
    fn writing_a_place_keeps_everything_else_in_the_file() {
        let before = r#"{"note": "keep", "frames": {"a.html": {"x": 1, "y": 2, "w": 300, "h": 200, "note": "hero"}, "b.svg": {"x": 5, "y": 6}}}"#;
        let changes = BTreeMap::from([
            ("a.html".to_owned(), Some(at(10.04, -3.5))),
            ("b.svg".to_owned(), None),
            ("c.svg".to_owned(), Some(at(7.0, 8.0))),
        ]);
        let after: Value = serde_json::from_str(&write(before, &changes).unwrap()).unwrap();
        assert_eq!(
            after,
            serde_json::json!({"note": "keep", "frames": {
                "a.html": {"x": 10, "y": -3.5, "note": "hero"},
                "c.svg": {"x": 7, "y": 8},
            }})
        );
        let first = write("", &changes).unwrap();
        assert_eq!(CanvasIndex::read(&first).places.len(), 2);
    }

    #[test]
    fn a_broken_index_is_told_and_never_overwritten() {
        let index = CanvasIndex::read("{\"frames\": ");
        assert!(index.places.is_empty());
        assert!(
            index
                .problem
                .unwrap()
                .starts_with("canvas.json is not valid")
        );
        assert!(write("{\"frames\": ", &BTreeMap::new()).is_err());
        assert!(write("{\"frames\": []}", &BTreeMap::new()).is_err());
        assert!(write("[]", &BTreeMap::new()).is_err());
    }
}
