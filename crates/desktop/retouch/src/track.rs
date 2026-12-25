//! Follows each face through a clip, so the retouch does not shake, flicker or pop.
use crate::face::{Face, Point, add, center, length, sub, times};

/// A face that is missed for this many frames is taken to be where it was on its way.
const GAP: usize = 8;
/// What shows up for fewer frames is not a face.
const SHORTEST: usize = 5;
/// How many frames the retouch takes to come in and go out.
const FADE: usize = 5;

struct Track {
    start: usize,
    faces: Vec<Face>,
}

impl Track {
    fn end(&self) -> usize {
        self.start + self.faces.len()
    }
}

fn size(face: &Face) -> f32 {
    let (low, high) =
        face.points
            .iter()
            .fold(([f32::MAX; 2], [f32::MIN; 2]), |(low, high), [x, y]| {
                (
                    [low[0].min(*x), low[1].min(*y)],
                    [high[0].max(*x), high[1].max(*y)],
                )
            });
    length(sub(high, low)).max(0.001)
}

/// How far apart two faces are, in shares of their size. `None` when it can't be one person.
fn apart(a: &Face, b: &Face) -> Option<f32> {
    let (small, large) = (size(a).min(size(b)), size(a).max(size(b)));
    let far = length(sub(center(&a.points), center(&b.points))) / small;
    (far < 0.5 && large < 1.6 * small).then_some(far)
}

fn between(a: &Face, b: &Face, t: f32) -> Face {
    Face {
        points: std::array::from_fn(|i| add(times(a.points[i], 1.0 - t), times(b.points[i], t))),
        weight: 1.0,
    }
}

/// The faces of each frame of a clip, held steady. Give it the frames in order.
pub fn follow(frames: &[Vec<Face>]) -> Vec<Vec<Face>> {
    let mut tracks: Vec<Track> = Vec::new();
    for (now, faces) in frames.iter().enumerate() {
        let mut pairs: Vec<(f32, usize, usize)> = tracks
            .iter()
            .enumerate()
            .filter(|(_, track)| now - track.end() <= GAP)
            .flat_map(|(id, track)| {
                let last = track.faces[track.faces.len() - 1];
                faces
                    .iter()
                    .enumerate()
                    .filter_map(move |(at, face)| Some((apart(&last, face)?, id, at)))
            })
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut taken = vec![false; faces.len()];
        for (_, id, at) in pairs {
            let track = &mut tracks[id];
            if taken[at] || track.end() > now {
                continue;
            }
            taken[at] = true;
            let last = track.faces[track.faces.len() - 1];
            let steps = now - track.end() + 1;
            for step in 1..steps {
                let t = step as f32 / steps as f32;
                track.faces.push(between(&last, &faces[at], t));
            }
            track.faces.push(faces[at]);
        }
        for (face, _) in faces.iter().zip(&taken).filter(|(_, taken)| !**taken) {
            tracks.push(Track {
                start: now,
                faces: vec![*face],
            });
        }
    }

    let mut result = vec![Vec::new(); frames.len()];
    for track in tracks {
        if track.faces.len() < SHORTEST.min(frames.len()) {
            continue;
        }
        for (i, mut face) in steady(&track.faces).into_iter().enumerate() {
            let now = track.start + i;
            // A face that is there when the clip starts or ends does not fade.
            let mut room = usize::MAX;
            if track.start > 0 {
                room = i + 1;
            }
            if track.end() < frames.len() {
                room = room.min(track.faces.len() - i);
            }
            face.weight = (room as f32 / (FADE + 1) as f32).min(1.0);
            result[now].push(face);
        }
    }
    result
}

/// Smooths the place and size a little, and the shape, which a face keeps, more. The eyes and
/// lips move by themselves, so they are smoothed as little as the place.
fn steady(faces: &[Face]) -> Vec<Face> {
    let middles: Vec<Point> = faces.iter().map(|face| center(&face.points)).collect();
    let sizes: Vec<Point> = faces.iter().map(|face| [size(face), 0.0]).collect();
    let shapes: Vec<Vec<Point>> = (0..faces[0].points.len())
        .map(|i| {
            faces
                .iter()
                .zip(middles.iter().zip(&sizes))
                .map(|(face, (middle, size))| times(sub(face.points[i], *middle), 1.0 / size[0]))
                .collect()
        })
        .collect();
    let smooth_shapes: Vec<Vec<Point>> = shapes
        .iter()
        .enumerate()
        .map(|(i, places)| smooth(places, if Face::moves(i) { 0.8 } else { 2.0 }))
        .collect();
    let middles = smooth(&middles, 0.8);
    let sizes = smooth(&sizes, 2.0);
    (0..faces.len())
        .map(|now| Face {
            points: std::array::from_fn(|i| {
                add(middles[now], times(smooth_shapes[i][now], sizes[now][0]))
            }),
            weight: 1.0,
        })
        .collect()
}

/// A Gaussian over the frames before and after, so nothing lags.
fn smooth(values: &[Point], spread: f32) -> Vec<Point> {
    let reach = (3.0 * spread).ceil() as usize;
    let share: Vec<f32> = (0..=reach)
        .map(|far| (-0.5 * (far as f32 / spread).powi(2)).exp())
        .collect();
    (0..values.len())
        .map(|now| {
            // As far on one side as on the other, or a moving face would be pulled back at the
            // ends of the clip.
            let reach = reach.min(now).min(values.len() - 1 - now);
            let mut sum = values[now];
            let mut total = 1.0;
            for far in 1..=reach {
                let both = add(values[now - far], values[now + far]);
                sum = add(sum, times(both, share[far]));
                total += 2.0 * share[far];
            }
            times(sum, 1.0 / total)
        })
        .collect()
}
