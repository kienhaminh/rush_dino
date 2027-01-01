//! What the running board (`web_page/board.js`) tells the app, and what the app makes of it.
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::markup::{self, ClassEdit, TextEdit};
use super::{FrameKind, FrameSize, PlacedFrame, index::Place};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "said", rename_all = "kebab-case")]
pub enum Said {
    /// The board can take frames.
    Ready,
    /// Every frame in view runs.
    Shown,
    /// It answers, so no frame holds it up.
    Alive,
    /// A frame starts to run, and has.
    Loading {
        path: String,
    },
    Loaded {
        path: String,
    },
    View(View),
    Select {
        frames: Vec<String>,
        /// The frame the picked element is in.
        path: Option<String>,
        info: Option<Info>,
    },
    /// The user put frames somewhere, or copies of them.
    Place {
        places: Vec<Put>,
    },
    Copy {
        places: Vec<Put>,
    },
    Edit(Edit),
    Command {
        name: Command,
    },
    /// Where elements lie in their frame, by their place in its file.
    Boxes {
        path: String,
        boxes: Vec<(usize, Option<[f64; 4]>)>,
    },
    /// Fields whose value makes no sense to the frame.
    Refused {
        fields: Vec<String>,
    },
    /// Frames the board wants pictures of.
    Pictures {
        paths: Vec<String>,
    },
    /// A link out of the canvas, and one to a file beside its frame.
    Link {
        url: String,
    },
    Open {
        path: String,
    },
}

/// Where the board's units lie on screen: `x` and `y` are where its origin is.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct View {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Put {
    pub path: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// The frame's screen changed too, not only where it is.
    #[serde(default)]
    pub sized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Command {
    Undo,
    Redo,
    Delete,
    Duplicate,
    StopUsing,
    /// Turn to another slide of the deck.
    Next,
    Previous,
    First,
    Last,
    /// End the show.
    End,
}

impl Command {
    /// The slide a turn from `now` leads to among so many, when that is another.
    pub fn turn(self, now: usize, count: usize) -> Option<usize> {
        let to = match self {
            Self::Next => now + 1,
            Self::Previous => now.checked_sub(1)?,
            Self::First => 0,
            Self::Last => count.checked_sub(1)?,
            _ => return None,
        };
        (to != now && to < count).then_some(to)
    }
}

/// Changes to one frame's elements, already made in the running frame.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Edit {
    pub path: String,
    /// The text of the frame the elements were counted in.
    pub rev: u64,
    #[serde(default)]
    pub changes: Vec<Change>,
    #[serde(default)]
    pub order: Option<Order>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Change {
    pub node: usize,
    #[serde(default)]
    pub style: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub attrs: BTreeMap<String, Option<String>>,
    #[serde(default)]
    pub text: Option<TextEdit>,
    /// Another text style, in the place of the one it has.
    #[serde(default)]
    pub classes: Option<ClassEdit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Order {
    pub node: usize,
    pub beside: usize,
    pub after: bool,
}

impl Edit {
    /// The elements it is about.
    pub fn nodes(&self) -> impl Iterator<Item = usize> {
        let changed = self.changes.iter().map(|change| change.node);
        let order = self.order.iter();
        changed.chain(order.flat_map(|order| [order.node, order.beside]))
    }

    /// The same edit to elements of other names.
    pub fn renamed(&self, name: impl Fn(usize) -> usize) -> Self {
        let mut edit = self.clone();
        for change in &mut edit.changes {
            change.node = name(change.node);
        }
        if let Some(order) = &mut edit.order {
            order.node = name(order.node);
            order.beside = name(order.beside);
        }
        edit
    }

    /// Whether it writes only text, which is compared with what was there.
    pub fn is_only_words(&self) -> bool {
        self.order.is_none()
            && self.changes.iter().all(|change| {
                let compared = change.text.as_ref().is_some_and(|text| text.was.is_some());
                compared
                    && change.style.is_empty()
                    && change.attrs.is_empty()
                    && change.classes.is_none()
            })
    }

    /// The frame's text with these changes in it, and the new name of an element that changed
    /// its place.
    pub fn apply(&self, source: &str, kind: FrameKind) -> Result<(String, Option<usize>), String> {
        let mut text = source.to_owned();
        for change in &self.changes {
            if !change.style.is_empty() {
                let style: Vec<_> = change.style.clone().into_iter().collect();
                text = markup::set_style(&text, kind, change.node, &style)?;
            }
            for (name, value) in &change.attrs {
                text = markup::set_attribute(&text, kind, change.node, name, value.as_deref())?;
            }
            if let Some(classes) = &change.classes {
                text = markup::set_classes(&text, kind, change.node, classes)?;
            }
        }
        // New lines in a text rename the elements after it, so texts go last, the last one first.
        let mut texts: Vec<_> = self
            .changes
            .iter()
            .filter_map(|change| Some((change.node, change.text.as_ref()?)))
            .collect();
        texts.sort_by_key(|(node, _)| std::cmp::Reverse(*node));
        for (node, edit) in texts {
            text = markup::set_text(&text, kind, node, edit)?;
        }
        if let Some(Order {
            node,
            beside,
            after,
        }) = self.order
        {
            let (text, node) = markup::reorder(&text, kind, node, beside, after)?;
            return Ok((text, Some(node)));
        }
        Ok((text, None))
    }
}

/// How the picked element can be dragged: anywhere, or to another place among its neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Free,
    Flow,
}

/// The picked element as its frame shows it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Info {
    pub node: usize,
    /// The element and what it is in, from the inside out.
    #[serde(default)]
    pub chain: Vec<usize>,
    pub tag: String,
    #[serde(rename = "box")]
    pub bounds: [f64; 4],
    /// Its text, when it holds nothing else.
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub svg: bool,
    #[serde(default)]
    pub way: Option<Way>,
    #[serde(default)]
    pub sizable: bool,
    #[serde(default)]
    pub style: BTreeMap<String, String>,
    /// The shared values its colors are, by property.
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    #[serde(default)]
    pub classes: Vec<String>,
    /// The component it was drawn in, by its tag.
    #[serde(default)]
    pub part: Option<String>,
}

// ---- Fields ----------------------------------------------------------------------------------

/// What the user can set on a picked element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    X,
    Y,
    Width,
    Height,
    Direction,
    Align,
    Gap,
    Padding,
    Fill,
    Stroke,
    Radius,
    Opacity,
    Color,
    FontSize,
    Weight,
    Text,
}

impl Field {
    pub const ALL: [Self; 16] = [
        Self::X,
        Self::Y,
        Self::Width,
        Self::Height,
        Self::Direction,
        Self::Align,
        Self::Gap,
        Self::Padding,
        Self::Fill,
        Self::Stroke,
        Self::Radius,
        Self::Opacity,
        Self::Color,
        Self::FontSize,
        Self::Weight,
        Self::Text,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Direction => "Direction",
            Self::Align => "Align",
            Self::Gap => "Gap",
            Self::Padding => "Padding",
            Self::Fill => "Fill",
            Self::Stroke => "Stroke",
            Self::Radius => "Radius",
            Self::Opacity => "Opacity",
            Self::Color => "Color",
            Self::FontSize => "Size",
            Self::Weight => "Weight",
            Self::Text => "Text",
        }
    }

    pub fn is_color(self) -> bool {
        matches!(self, Self::Fill | Self::Stroke | Self::Color)
    }

    /// Whether the field is of this one element, never of all that share its class.
    pub fn is_own(self) -> bool {
        matches!(
            self,
            Self::X | Self::Y | Self::Width | Self::Height | Self::Text
        )
    }

    /// The shared value the field's color is.
    pub fn name(self, info: &Info) -> Option<&str> {
        let property = match self {
            Self::Fill if info.svg => "fill",
            Self::Fill => "background-color",
            Self::Stroke => "stroke",
            Self::Color => "color",
            _ => return None,
        };
        info.names.get(property).map(String::as_str)
    }

    /// The values the field is chosen from, with their names, when it is not written.
    pub fn choices(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Direction => &[("row", "Row"), ("column", "Column")],
            Self::Align => &[
                ("flex-start", "Start"),
                ("center", "Center"),
                ("flex-end", "End"),
                ("stretch", "Fill"),
            ],
            _ => &[],
        }
    }

    /// The field's value on this element; `None` when it means nothing there.
    pub fn value(self, info: &Info) -> Option<String> {
        let css = |name: &str| info.style.get(name).map_or("", String::as_str);
        let display = css("display");
        let lines = display.contains("flex");
        let boxed = !info.svg && !display.starts_with("inline") || display == "inline-flex";
        let pixels = |name: &str| number(css(name).strip_suffix("px")?);
        let written = info.text.as_ref().is_some_and(|text| !text.is_empty());
        let [x, y, w, h] = info.bounds;
        match self {
            Self::X => (info.way == Some(Way::Free)).then(|| short(x)),
            Self::Y => (info.way == Some(Way::Free)).then(|| short(y)),
            Self::Width => info.sizable.then(|| short(w)),
            Self::Height => info.sizable.then(|| short(h)),
            Self::Direction => lines.then(|| {
                css("flex-direction")
                    .trim_end_matches("-reverse")
                    .to_owned()
            }),
            Self::Align => lines.then(|| match css("align-items") {
                "normal" => "stretch".to_owned(),
                "start" => "flex-start".to_owned(),
                "end" => "flex-end".to_owned(),
                other => other.to_owned(),
            }),
            Self::Gap => (lines || display.contains("grid")).then(|| {
                let side = |name| pixels(name).unwrap_or(0.0);
                let (row, column) = (side("row-gap"), side("column-gap"));
                sides(&[row, column])
            }),
            Self::Padding => boxed.then(|| {
                let side = |name| pixels(name).unwrap_or(0.0);
                sides(&[
                    side("padding-top"),
                    side("padding-right"),
                    side("padding-bottom"),
                    side("padding-left"),
                ])
            }),
            Self::Fill if info.svg => (info.tag != "g").then(|| hex(css("fill"))),
            Self::Fill => Some(hex(css("background-color"))),
            Self::Stroke => {
                let shape = info.svg && !matches!(info.tag.as_str(), "g" | "text" | "image");
                shape.then(|| hex(css("stroke")))
            }
            Self::Radius => boxed.then(|| match pixels("border-top-left-radius") {
                Some(radius) => short(radius),
                None => css("border-top-left-radius").to_owned(),
            }),
            Self::Opacity => {
                number(css("opacity")).map(|opacity| format!("{}%", short(opacity * 100.0)))
            }
            Self::Color => (written && !info.svg).then(|| hex(css("color"))),
            Self::FontSize => pixels("font-size").filter(|_| written).map(short),
            Self::Weight => written.then(|| css("font-weight").to_owned()),
            Self::Text => info.text.clone().filter(|_| {
                written || matches!(info.tag.as_str(), "p" | "span" | "text" | "a" | "button")
            }),
        }
    }

    /// What to ask the frame for, from what the user wrote.
    pub fn read(self, written: &str, info: &Info) -> Result<Value, String> {
        let written = written.trim();
        let wrong = |what: &str| format!("{} takes {what}.", self.label());
        let pixels = |text: &str| number(text.trim().strip_suffix("px").unwrap_or(text.trim()));
        let empty = written.is_empty();
        let fields = match self {
            Self::X | Self::Y => {
                let name = if self == Self::X { "x" } else { "y" };
                json!({ name: pixels(written).ok_or_else(|| wrong("a number"))? })
            }
            Self::Width | Self::Height => {
                let name = if self == Self::Width {
                    "width"
                } else {
                    "height"
                };
                let side = pixels(written).filter(|side| *side >= 1.0);
                json!({ name: side.ok_or_else(|| wrong("a number from 1"))? })
            }
            Self::Direction => json!({ "flex-direction": written }),
            Self::Align => json!({ "align-items": written }),
            Self::Gap => {
                json!({ "gap": lengths(written, 2).ok_or_else(|| wrong("1 or 2 sizes"))? })
            }
            Self::Padding => {
                json!({ "padding": lengths(written, 4).ok_or_else(|| wrong("1 to 4 sizes"))? })
            }
            Self::Fill if info.svg => json!({ "fill": if empty { "none" } else { written } }),
            Self::Fill => {
                json!({ "background-color": if empty { "transparent" } else { written } })
            }
            Self::Stroke => json!({ "stroke": if empty { "none" } else { written } }),
            Self::Radius => {
                json!({ "border-radius": lengths(written, 4).ok_or_else(|| wrong("a size"))? })
            }
            Self::Opacity => {
                let share = match written.strip_suffix('%') {
                    Some(percent) => number(percent.trim()).map(|n| n / 100.0),
                    None => number(written).map(|n| if n > 1.0 { n / 100.0 } else { n }),
                }
                .filter(|share| (0.0..=1.0).contains(share))
                .ok_or_else(|| wrong("a share from 0 to 100%"))?;
                json!({ "opacity": share.to_string() })
            }
            Self::Color if empty => return Err(wrong("a color")),
            Self::Color => json!({ "color": written }),
            Self::FontSize => {
                let size = lengths(written, 1).ok_or_else(|| wrong("a size"))?;
                json!({ "font-size": size })
            }
            Self::Weight => {
                let known = matches!(written, "normal" | "bold" | "bolder" | "lighter");
                let named = number(written).is_some_and(|n| (1.0..=1000.0).contains(&n));
                if !known && !named {
                    return Err(wrong("a number from 1 to 1000"));
                }
                json!({ "font-weight": written })
            }
            Self::Text => json!({ "text": written }),
        };
        Ok(fields)
    }

    /// The field a refused CSS property belongs to.
    pub fn of_property(property: &str) -> Option<Self> {
        Some(match property {
            "gap" => Self::Gap,
            "padding" => Self::Padding,
            "fill" | "background-color" => Self::Fill,
            "stroke" => Self::Stroke,
            "border-radius" => Self::Radius,
            "color" => Self::Color,
            "font-size" => Self::FontSize,
            "font-weight" => Self::Weight,
            _ => return None,
        })
    }
}

fn number(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn short(value: f64) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    // Never "-0".
    (tenths + 0.0).to_string()
}

/// Sides as CSS shortens them: `8`, `8 12` or `8 12 4 0`.
fn sides(values: &[f64]) -> String {
    let shown: Vec<_> = values.iter().map(|value| short(*value)).collect();
    let kept = match shown.as_slice() {
        [a, b, c, d] if a == c && b == d => {
            if a == b {
                1
            } else {
                2
            }
        }
        [a, b] if a == b => 1,
        all => all.len(),
    };
    shown[..kept].join(" ")
}

/// Up to `most` lengths, where a bare number is in pixels.
fn lengths(written: &str, most: usize) -> Option<String> {
    let parts: Vec<_> = written.split_whitespace().collect();
    if parts.is_empty() || parts.len() > most {
        return None;
    }
    let parts: Vec<_> = parts
        .into_iter()
        .map(|part| match number(part) {
            Some(0.0) => "0".to_owned(),
            Some(n) => format!("{n}px"),
            None => part.to_owned(),
        })
        .collect();
    Some(parts.join(" "))
}

/// A computed color as people write it. No color is empty.
fn hex(color: &str) -> String {
    let inside = color
        .strip_prefix("rgba(")
        .or_else(|| color.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'));
    let Some(inside) = inside else {
        return if color == "none" {
            String::new()
        } else {
            color.to_owned()
        };
    };
    let parts: Vec<f64> = inside
        .split([',', '/', ' '])
        .filter(|part| !part.is_empty())
        .filter_map(number)
        .collect();
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    match parts.as_slice() {
        [_, _, _, 0.0] => String::new(),
        [r, g, b, a] if *a < 1.0 => format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            byte(*r),
            byte(*g),
            byte(*b),
            byte(a * 255.0)
        ),
        [r, g, b, ..] => format!("#{:02x}{:02x}{:02x}", byte(*r), byte(*g), byte(*b)),
        _ => color.to_owned(),
    }
}

// ---- Arranging frames ------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrange {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    /// Even gaps from left to right, and from top to bottom.
    Across,
    Down,
}

/// Where the frames go when they are lined up or spread out; only those that move.
pub fn arrange(frames: &[&PlacedFrame], how: Arrange) -> Vec<(String, f64, f64)> {
    let left = |f: &PlacedFrame| f.x;
    let right = |f: &PlacedFrame| f.x + f.size.width;
    let top = |f: &PlacedFrame| f.y;
    let bottom = |f: &PlacedFrame| f.y + f.size.height;
    let least = |of: fn(&PlacedFrame) -> f64| frames.iter().map(|f| of(f)).reduce(f64::min);
    let most = |of: fn(&PlacedFrame) -> f64| frames.iter().map(|f| of(f)).reduce(f64::max);
    let (Some(x1), Some(x2), Some(y1), Some(y2)) =
        (least(left), most(right), least(top), most(bottom))
    else {
        return Vec::new();
    };
    let mut placed: Vec<_> = frames
        .iter()
        .map(|f| {
            let FrameSize { width, height } = f.size;
            let (x, y) = match how {
                Arrange::Left => (x1, f.y),
                Arrange::Center => (f64::midpoint(x1, x2) - width / 2.0, f.y),
                Arrange::Right => (x2 - width, f.y),
                Arrange::Top => (f.x, y1),
                Arrange::Middle => (f.x, f64::midpoint(y1, y2) - height / 2.0),
                Arrange::Bottom => (f.x, y2 - height),
                Arrange::Across | Arrange::Down => (f.x, f.y),
            };
            (f.frame.path.clone(), x, y)
        })
        .collect();
    if matches!(how, Arrange::Across | Arrange::Down) && frames.len() > 2 {
        let across = how == Arrange::Across;
        let side = |f: &PlacedFrame| if across { f.size.width } else { f.size.height };
        let at = |f: &PlacedFrame| if across { f.x } else { f.y };
        let (from, to) = if across { (x1, x2) } else { (y1, y2) };
        let taken: f64 = frames.iter().map(|f| side(f)).sum();
        let gap = (to - from - taken) / (frames.len() - 1) as f64;
        let mut order: Vec<usize> = (0..frames.len()).collect();
        order.sort_by(|&a, &b| at(frames[a]).total_cmp(&at(frames[b])));
        let mut next = from;
        for i in order {
            if across {
                placed[i].1 = next;
            } else {
                placed[i].2 = next;
            }
            next += side(frames[i]) + gap;
        }
    }
    placed
        .into_iter()
        .zip(frames)
        .filter(|((_, x, y), f)| (x - f.x).abs() > 0.05 || (y - f.y).abs() > 0.05)
        .map(|(moved, _)| moved)
        .collect()
}

/// The index changes that put `put` in place. Frames that only had an automatic place keep
/// where they are now, so moving one never moves the others.
pub fn places(
    shown: &[PlacedFrame],
    kept: impl Fn(&str) -> Option<Place>,
    put: &[Put],
) -> BTreeMap<String, Place> {
    let mut changes = BTreeMap::new();
    for placed in shown {
        let path = &placed.frame.path;
        let before = kept(path);
        let now = put.iter().find(|put| &put.path == path);
        let size = before.and_then(|place| place.size);
        let next = match now {
            Some(put) => Place {
                x: put.x,
                y: put.y,
                size: if put.sized {
                    Some(FrameSize {
                        width: put.w,
                        height: put.h,
                    })
                } else {
                    size
                },
            },
            None => before.unwrap_or(Place {
                x: placed.x,
                y: placed.y,
                size,
            }),
        };
        if before != Some(next) {
            changes.insert(path.clone(), next);
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::canvas::CanvasFrame;

    fn said(text: &str) -> Said {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn said_messages_deserialize_from_board_json() {
        assert_eq!(said(r#"{"said":"ready"}"#), Said::Ready);
        assert_eq!(
            said(r#"{"said":"command","name":"stop-using"}"#),
            Said::Command {
                name: Command::StopUsing
            }
        );
        assert_eq!(
            said(r#"{"said":"boxes","path":"a","boxes":[[3,[1,2,3,4]],[9,null]]}"#),
            Said::Boxes {
                path: "a".into(),
                boxes: vec![(3, Some([1.0, 2.0, 3.0, 4.0])), (9, None)]
            }
        );
        let Said::Select { info, .. } = said(
            r#"{"said":"select","frames":["a"],"path":"a","info":{"node":4,"chain":[4,1],
                "tag":"p","box":[0,1,2,3],"text":"Hi","svg":false,"way":"flow","sizable":true,
                "style":{"color":"rgb(1, 2, 3)"}}}"#,
        ) else {
            panic!("a selection")
        };
        let info = info.unwrap();
        assert_eq!((info.node, info.way), (4, Some(Way::Flow)));
    }

    // Failure case: an edit of a text with new lines renames the elements after it, and the next
    // change in the same edit lands on another element.
    #[test]
    fn an_edit_changes_every_element_it_names() {
        let Said::Edit(edit) = said(
            r##"{"said":"edit","path":"a","rev":2,"order":null,"changes":[
                {"node":0,"style":{},"attrs":{},"text":{"run":null,"was":"A","now":"A\nB","pre":false}},
                {"node":1,"style":{"color":"red","top":null},"attrs":{},"text":{"was":"C","now":"D"}}]}"##,
        ) else {
            panic!("an edit")
        };
        let source = "<p>A</p><p style=\"top: 1px\">C</p>";
        assert_eq!(
            edit.apply(source, FrameKind::Html).unwrap(),
            ("<p>A<br>B</p><p style=\"color: red\">D</p>".into(), None)
        );
        let moved = Edit {
            changes: Vec::new(),
            order: Some(Order {
                node: 0,
                beside: 1,
                after: true,
            }),
            ..edit
        };
        assert_eq!(
            moved.apply(source, FrameKind::Html).unwrap(),
            ("<p style=\"top: 1px\">C</p><p>A</p>".into(), Some(1))
        );
    }

    fn element(display: &str, text: Option<&str>) -> Info {
        let style = [
            ("display", display),
            ("flex-direction", "row"),
            ("align-items", "normal"),
            ("row-gap", "normal"),
            ("column-gap", "8px"),
            ("padding-top", "4px"),
            ("padding-right", "12.04px"),
            ("padding-bottom", "4px"),
            ("padding-left", "12px"),
            ("background-color", "rgba(0, 0, 0, 0)"),
            ("color", "rgba(255, 0, 16, 0.5)"),
            ("border-top-left-radius", "6px"),
            ("opacity", "0.5"),
            ("font-size", "14px"),
            ("font-weight", "600"),
            ("fill", "rgb(0, 128, 255)"),
        ];
        Info {
            node: 1,
            chain: vec![1],
            tag: "div".into(),
            bounds: [1.0, 2.04, 30.0, 40.0],
            text: text.map(str::to_owned),
            svg: false,
            way: Some(Way::Free),
            sizable: true,
            style: style
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
            names: BTreeMap::new(),
            classes: Vec::new(),
            part: None,
        }
    }

    #[test]
    fn field_value_formats_applicable_css_and_omits_inapplicable_fields() {
        let row = element("flex", None);
        let value = |field: Field| field.value(&row);
        assert_eq!(value(Field::Y).as_deref(), Some("2"));
        assert_eq!(value(Field::Gap).as_deref(), Some("0 8"));
        assert_eq!(value(Field::Padding).as_deref(), Some("4 12"));
        assert_eq!(value(Field::Align).as_deref(), Some("stretch"));
        assert_eq!(value(Field::Fill).as_deref(), Some(""));
        assert_eq!(value(Field::Opacity).as_deref(), Some("50%"));
        for field in [Field::Color, Field::FontSize, Field::Text, Field::Stroke] {
            assert_eq!(value(field), None, "{field:?}");
        }
        let text = element("inline", Some("Hi"));
        assert_eq!(Field::Color.value(&text).as_deref(), Some("#ff001080"));
        assert_eq!(Field::FontSize.value(&text).as_deref(), Some("14"));
        assert_eq!(Field::Direction.value(&text), None);
        assert_eq!(Field::Padding.value(&text), None);
        let shape = Info {
            svg: true,
            ..element("inline", None)
        };
        assert_eq!(Field::Fill.value(&shape).as_deref(), Some("#0080ff"));
    }

    #[test]
    fn field_read_parses_css_inputs_and_rejects_invalid_values() {
        let info = element("flex", None);
        let read = |field: Field, text: &str| field.read(text, &info);
        assert_eq!(
            read(Field::Padding, "8 1em").unwrap(),
            json!({"padding": "8px 1em"})
        );
        assert_eq!(read(Field::X, " 12px ").unwrap(), json!({"x": 12.0}));
        assert_eq!(
            read(Field::Opacity, "40").unwrap(),
            json!({"opacity": "0.4"})
        );
        assert_eq!(
            read(Field::Opacity, "40%").unwrap(),
            json!({"opacity": "0.4"})
        );
        assert_eq!(
            read(Field::Fill, "").unwrap(),
            json!({"background-color": "transparent"})
        );
        for (field, text) in [
            (Field::X, "left"),
            (Field::Width, "0"),
            (Field::Padding, "1 2 3 4 5"),
            (Field::Opacity, "140%"),
            (Field::Color, ""),
        ] {
            assert!(read(field, text).is_err(), "{field:?} {text}");
        }
    }

    fn placed(path: &str, x: f64, y: f64, width: f64, height: f64) -> PlacedFrame {
        PlacedFrame {
            frame: CanvasFrame {
                path: path.into(),
                ..CanvasFrame::default()
            },
            x,
            y,
            size: FrameSize { width, height },
        }
    }

    #[test]
    fn frames_line_up_and_spread_evenly() {
        let frames = [
            placed("a", 0.0, 0.0, 100.0, 50.0),
            placed("b", 500.0, 10.0, 100.0, 80.0),
            placed("c", 150.0, 40.0, 200.0, 20.0),
        ];
        let all: Vec<_> = frames.iter().collect();
        let go = |how| arrange(&all, how);
        assert_eq!(
            go(Arrange::Top),
            [("b".into(), 500.0, 0.0), ("c".into(), 150.0, 0.0)]
        );
        assert_eq!(
            go(Arrange::Right),
            [("a".into(), 500.0, 0.0), ("c".into(), 400.0, 40.0)]
        );
        assert_eq!(go(Arrange::Across), [("c".into(), 200.0, 40.0)]);
        assert!(arrange(&[], Arrange::Left).is_empty());
    }

    #[test]
    fn moving_one_frame_keeps_the_others_where_they_are() {
        let shown = [
            placed("a", 0.0, 0.0, 100.0, 50.0),
            placed("b", 220.0, 0.0, 100.0, 50.0),
            placed("c", 440.0, 0.0, 390.0, 844.0),
        ];
        let screen = Some(FrameSize {
            width: 390.0,
            height: 844.0,
        });
        let place = |x, y, size| Place { x, y, size };
        let kept = |path: &str| (path == "c").then(|| place(440.0, 0.0, screen));
        let put = |path: &str, sized| Put {
            path: path.into(),
            x: 5.0,
            y: 6.0,
            w: 7.0,
            h: 80.0,
            sized,
        };
        let changes = places(&shown, kept, &[put("a", false)]);
        assert_eq!(
            changes,
            BTreeMap::from([
                ("a".to_owned(), place(5.0, 6.0, None)),
                ("b".to_owned(), place(220.0, 0.0, None)),
            ])
        );
        assert_eq!(places(&shown, kept, &[put("c", false)])["c"].size, screen);
        let sized = places(&shown, kept, &[put("c", true)])["c"].size.unwrap();
        assert_eq!((sized.width, sized.height), (7.0, 80.0));
    }
}
