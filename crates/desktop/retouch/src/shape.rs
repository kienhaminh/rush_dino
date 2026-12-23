//! What changes the shape of a face: nearby pixels are pulled towards new places, less the
//! farther they are, and the parts that should stay are held.
use rushdino_video::Retouch;

use crate::{
    Frame,
    face::{Layout, Point, add, center, dot, length, sub, times},
};

/// What is around `at` goes along by `by`.
struct Pull {
    at: Point,
    by: Point,
    reach: f32,
}

/// What is around `at` gets larger.
struct Grow {
    at: Point,
    by: f32,
    reach: f32,
}

/// 1 in the middle, 0 at `reach`.
fn falloff(far: f32, reach: f32) -> f32 {
    let t = far / reach;
    (1.0 - t * t).max(0.0).powi(2)
}

struct Moves {
    pulls: Vec<Pull>,
    grows: Vec<Grow>,
}

impl Moves {
    fn new(layout: &Layout, tools: &Retouch, weight: f32) -> Self {
        let share = |amount: f64, full: f64| (amount / full) as f32 * weight * layout.unit;
        let (slim, jaw, chin) = (
            share(tools.slim, 50.0),
            share(tools.jaw, 100.0),
            share(tools.chin, 50.0),
        );
        let unit = layout.unit;
        let contour = layout.contour();
        let nose = layout.nose();
        let tip = nose[4];
        let lips = center(layout.lips());
        let corners = layout.corners();
        let mut pulls = Vec::new();
        let mut pull = |at: Point, by: Point, reach: f32| {
            pulls.push(Pull {
                at,
                by,
                reach: reach * unit,
            });
        };
        let hold = [0.0; 2];

        if slim != 0.0 || jaw != 0.0 || chin != 0.0 {
            // Towards the line through the nose and the chin.
            let inward = |point: Point| {
                let side = dot(sub(point, tip), layout.across);
                times(layout.across, -(side / (0.5 * unit)).clamp(-1.0, 1.0))
            };
            for (i, point) in contour.iter().enumerate() {
                // 0 at the temples, 8 at the chin.
                let from_temple = i.min(16 - i);
                let cheek = [0.0, 0.35, 0.7, 1.0, 1.0, 0.85, 0.6, 0.3, 0.0][from_temple];
                let corner = [0.0, 0.0, 0.0, 0.25, 0.8, 1.0, 0.75, 0.3, 0.0][from_temple];
                let point_of_chin = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.35, 0.85, 1.0][from_temple];
                let sideways = 0.11 * slim * cheek + 0.1 * jaw * corner;
                let by = add(
                    times(inward(*point), sideways),
                    times(
                        layout.down,
                        0.13 * chin * point_of_chin - 0.03 * jaw * corner,
                    ),
                );
                pull(*point, by, 0.55);
            }
            for eye in layout.eyes() {
                pull(center(eye), hold, 0.5);
            }
            pull(tip, hold, 0.5);
            pull(lips, hold, 0.5);
            for corner in corners {
                pull(corner, hold, 0.35);
            }
        }
        let slim_nose = share(tools.slim_nose, 100.0);
        if slim_nose != 0.0 {
            for (wing, side) in [(1, 1.0), (2, 1.0), (6, -1.0), (7, -1.0)] {
                let by = times(layout.across, 0.055 * slim_nose * side);
                pull(nose[wing], by, 0.24);
            }
            pull(tip, hold, 0.12);
        }
        let smile = share(tools.smile, 50.0);
        if smile != 0.0 {
            for (corner, side) in corners.into_iter().zip([-1.0, 1.0]) {
                let up = times(layout.down, -0.09 * smile);
                pull(
                    corner,
                    add(up, times(layout.across, 0.03 * smile * side)),
                    0.34,
                );
            }
            pull(lips, hold, 0.3);
        }

        let mut grows = Vec::new();
        let mut grow = |at: Point, by: f32, reach: f32| {
            if by != 0.0 {
                grows.push(Grow { at, by, reach });
            }
        };
        for eye in layout.eyes() {
            let by = 0.24 * share(tools.eye_size, 100.0) / unit;
            grow(center(eye), by, 0.48 * unit);
        }
        let wide = length(sub(corners[1], corners[0]));
        let by = 0.22 * share(tools.mouth_size, 50.0) / unit;
        grow(lips, by, (0.95 * wide).max(0.6 * unit));
        Self { pulls, grows }
    }

    /// Where the pixel that ends up at `point` comes from, as a step from there.
    fn source(&self, point: Point) -> Point {
        let mut total = 0.0;
        let mut step = [0.0; 2];
        for pull in &self.pulls {
            let near = falloff(length(sub(point, pull.at)), pull.reach);
            total += near;
            step = sub(step, times(pull.by, near));
        }
        if total > 1.0 {
            step = times(step, 1.0 / total);
        }
        for grow in &self.grows {
            let away = sub(point, grow.at);
            let near = falloff(length(away), grow.reach);
            step = add(step, times(away, 1.0 / (1.0 + grow.by * near) - 1.0));
        }
        step
    }

    /// The rows and columns that can change.
    fn bounds(&self) -> Option<[Point; 2]> {
        self.pulls
            .iter()
            .map(|pull| (pull.at, pull.reach))
            .chain(self.grows.iter().map(|grow| (grow.at, grow.reach)))
            .map(|(at, reach)| [sub(at, [reach; 2]), add(at, [reach; 2])])
            .reduce(|[low, high], [from, to]| {
                [
                    [low[0].min(from[0]), low[1].min(from[1])],
                    [high[0].max(to[0]), high[1].max(to[1])],
                ]
            })
    }
}

pub(crate) fn apply(frame: &mut Frame, layout: &Layout, tools: &Retouch, weight: f32) {
    let moves = Moves::new(layout, tools, weight);
    let Some([low, high]) = moves.bounds() else {
        return;
    };
    let area = frame.area;
    // Even on every side, so the color planes cover the same place.
    let edge = |value: f32, from: usize, size: usize| {
        (value.clamp(from as f32, (from + size) as f32) as usize).next_multiple_of(2)
    };
    let (left, top) = (
        edge(low[0], area.x, area.width),
        edge(low[1], area.y, area.height),
    );
    let right = edge(high[0], area.x, area.width).min((area.x + area.width) / 2 * 2);
    let bottom = edge(high[1], area.y, area.height).min((area.y + area.height) / 2 * 2);
    if right < left + 8 || bottom < top + 8 {
        return;
    }
    // The steps are worked out on a coarse grid and blended between its points.
    let cell = (layout.unit / 20.0).max(2.0);
    let columns = ((right - left) as f32 / cell) as usize + 2;
    let rows = ((bottom - top) as f32 / cell) as usize + 2;
    let grid: Vec<Point> = (0..rows * columns)
        .map(|at| {
            let x = left as f32 + (at % columns) as f32 * cell;
            let y = top as f32 + (at / columns) as f32 * cell;
            moves.source([x, y])
        })
        .collect();
    let step = |x: f32, y: f32| {
        let (x, y) = ((x - left as f32) / cell, (y - top as f32) / cell);
        let (column, row) = (x as usize, y as usize);
        let (along, down) = (x - column as f32, y - row as f32);
        let at = |c: usize, r: usize| grid[(row + r) * columns + column + c];
        let upper = add(times(at(0, 0), 1.0 - along), times(at(1, 0), along));
        let lower = add(times(at(0, 1), 1.0 - along), times(at(1, 1), along));
        add(times(upper, 1.0 - down), times(lower, down))
    };
    for (plane, size) in [
        (&mut *frame.luma, 1),
        (&mut *frame.blue, 2),
        (&mut *frame.red, 2),
    ] {
        let width = frame.width / size;
        let source = Source {
            data: plane.to_vec(),
            width,
            left: area.x.div_ceil(size) as isize,
            top: area.y.div_ceil(size) as isize,
            right: ((area.x + area.width) / size) as isize - 1,
            bottom: ((area.y + area.height) / size) as isize - 1,
        };
        let half = size as f32 / 2.0;
        for y in top / size..bottom / size {
            for x in left / size..right / size {
                let [dx, dy] = step((x * size) as f32 + half, (y * size) as f32 + half);
                if dx.abs() + dy.abs() > 0.01 {
                    let size = size as f32;
                    plane[y * width + x] = source.at(x as f32 + dx / size, y as f32 + dy / size);
                }
            }
        }
    }
}

/// The picture before the move, without the bars around it.
struct Source {
    data: Vec<u8>,
    width: usize,
    left: isize,
    top: isize,
    right: isize,
    bottom: isize,
}

impl Source {
    /// The value between pixels, by Catmull-Rom, which stays sharp.
    fn at(&self, x: f32, y: f32) -> u8 {
        let (column, row) = (x.floor(), y.floor());
        let across = weights(x - column);
        let down = weights(y - row);
        let (column, row) = (column as isize - 1, row as isize - 1);
        let mut value = 0.0;
        if column >= self.left
            && column + 3 <= self.right
            && row >= self.top
            && row + 3 <= self.bottom
        {
            // Nearly every pixel: nothing to keep inside.
            let start = row as usize * self.width + column as usize;
            for (i, down) in down.iter().enumerate() {
                let line = &self.data[start + i * self.width..][..4];
                let line: [f32; 4] = std::array::from_fn(|i| f32::from(line[i]) * across[i]);
                value += down * (line[0] + line[1] + line[2] + line[3]);
            }
            return (value + 0.5).clamp(0.0, 255.0) as u8;
        }
        for (i, down) in down.iter().enumerate() {
            let y = (row + i as isize).clamp(self.top, self.bottom) as usize;
            let mut line = 0.0;
            for (i, across) in across.iter().enumerate() {
                let x = (column + i as isize).clamp(self.left, self.right) as usize;
                line += across * f32::from(self.data[y * self.width + x]);
            }
            value += down * line;
        }
        (value + 0.5).clamp(0.0, 255.0) as u8
    }
}

fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}
