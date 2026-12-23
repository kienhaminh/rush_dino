//! Where the parts of a face are.
use std::{f32::consts::PI, ops::Range};

/// A place in the picture, in shares of its width and height, from the top left.
pub type Point = [f32; 2];

const CONTOUR: Range<usize> = 0..17;
const LEFT_EYE: Range<usize> = 17..23;
const RIGHT_EYE: Range<usize> = 23..29;
const LEFT_BROW: Range<usize> = 29..35;
const RIGHT_BROW: Range<usize> = 35..41;
const NOSE: Range<usize> = 41..49;
const OUTER_LIPS: Range<usize> = 49..63;
const INNER_LIPS: Range<usize> = 63..69;
const COUNT: usize = 69;

/// How many points each part has, in the order they are kept.
#[cfg(target_os = "macos")]
pub(crate) const PARTS: [usize; 8] = [17, 6, 6, 6, 6, 8, 14, 6];

/// One face in one frame. Left and right are as seen in the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub(crate) points: [Point; COUNT],
    /// How much of the retouch it gets: less while the face comes into or leaves the picture.
    pub weight: f32,
}

impl Face {
    /// The points of the parts one after the other. `None` unless every point is there.
    pub fn new(points: &[Point]) -> Option<Self> {
        let points: [Point; COUNT] = points.try_into().ok()?;
        points
            .iter()
            .flatten()
            .all(|value| value.is_finite())
            .then_some(Self {
                points,
                weight: 1.0,
            })
    }

    /// Whether a point is on a part that moves by itself: the eyes and the lips.
    pub(crate) fn moves(point: usize) -> bool {
        [LEFT_EYE, RIGHT_EYE, OUTER_LIPS, INNER_LIPS]
            .iter()
            .any(|part| part.contains(&point))
    }
}

pub(crate) fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

pub(crate) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

pub(crate) fn times(a: Point, k: f32) -> Point {
    [a[0] * k, a[1] * k]
}

pub(crate) fn dot(a: Point, b: Point) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

pub(crate) fn length(a: Point) -> f32 {
    dot(a, a).sqrt()
}

pub(crate) fn center(points: &[Point]) -> Point {
    let sum = points.iter().fold([0.0; 2], |sum, point| add(sum, *point));
    times(sum, 1.0 / points.len().max(1) as f32)
}

/// 0 up to `from`, 1 past `to`, and a smooth step between.
pub(crate) fn step(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A face in pixels, with its own directions, so the tools work on a tilted head too.
pub(crate) struct Layout {
    points: [Point; COUNT],
    /// About the distance between the eyes. Every other size is a share of it.
    pub unit: f32,
    /// From the left eye to the right one.
    pub across: Point,
    /// From the forehead to the chin.
    pub down: Point,
}

impl Layout {
    pub fn new(face: &Face, width: usize, height: usize) -> Option<Self> {
        let points = face
            .points
            .map(|[x, y]| [x * width as f32, y * height as f32]);
        let left = center(&points[LEFT_EYE]);
        let right = center(&points[RIGHT_EYE]);
        let mouth = center(&points[OUTER_LIPS]);
        let between = sub(right, left);
        let apart = length(between);
        // A turned head brings the eyes together, but not the eyes and the mouth.
        let unit = apart.max(0.92 * length(sub(mouth, times(add(left, right), 0.5))));
        if apart < 1.0 || unit < 8.0 {
            return None;
        }
        let across = times(between, 1.0 / apart);
        Some(Self {
            points,
            unit,
            across,
            down: [-across[1], across[0]],
        })
    }

    pub fn contour(&self) -> &[Point] {
        &self.points[CONTOUR]
    }
    pub fn eyes(&self) -> [&[Point]; 2] {
        [&self.points[LEFT_EYE], &self.points[RIGHT_EYE]]
    }
    pub fn brows(&self) -> [&[Point]; 2] {
        [&self.points[LEFT_BROW], &self.points[RIGHT_BROW]]
    }
    /// The bridge, then around the tip from the left wing to the right one.
    pub fn nose(&self) -> &[Point] {
        &self.points[NOSE]
    }
    pub fn lips(&self) -> &[Point] {
        &self.points[OUTER_LIPS]
    }

    /// `from`, moved by shares of the unit across and down the face.
    pub fn place(&self, from: Point, across: f32, down: f32) -> Point {
        add(
            from,
            add(
                times(self.across, across * self.unit),
                times(self.down, down * self.unit),
            ),
        )
    }

    /// The left and right corner of the lips.
    pub fn corners(&self) -> [Point; 2] {
        let along = |point: &Point| dot(*point, self.across);
        let lips = self.lips();
        let pick = |right: bool| {
            lips.iter()
                .copied()
                .max_by(|a, b| {
                    let order = along(a).total_cmp(&along(b));
                    if right { order } else { order.reverse() }
                })
                .unwrap_or_default()
        };
        [pick(false), pick(true)]
    }

    /// What is between the lips, out to the corners. The detector stops short of them.
    pub fn opening(&self) -> Vec<Point> {
        let [left, right] = self.corners();
        let mut points = self.points[INNER_LIPS].to_vec();
        points.insert(3, right);
        points.insert(0, left);
        points
    }

    /// The outline with the forehead, which the detector leaves open at the temples.
    pub fn outline(&self) -> Vec<Point> {
        let mut outline = self.contour().to_vec();
        let (start, end) = (outline[0], outline[outline.len() - 1]);
        let middle = times(add(start, end), 0.5);
        let half = times(sub(end, start), 0.5);
        for step in 1..12 {
            let angle = PI * step as f32 / 12.0;
            let side = times(half, angle.cos());
            let up = times(self.down, -angle.sin() * self.unit);
            outline.push(add(middle, add(side, up)));
        }
        outline
    }
}
