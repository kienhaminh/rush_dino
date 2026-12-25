//! What changes the color of a face: the skin, the eyes and the teeth.
use rushdino_video::Retouch;

use crate::{
    Frame,
    face::{Layout, Point, add, center, dot, length, step, sub, times},
    plane::Plane,
};

/// Large faces are worked on at this many pixels per unit or a little more, so a preview and an
/// export look the same. Only the fine texture is read from the full frame.
const UNIT: f32 = 64.0;
/// How much of the fine texture smoothing takes away at most.
const PORES: f32 = 0.55;

/// The working copy of the part of the frame around a face, and what to add to it.
struct Work {
    /// The brightness as filmed. What the frame has on top of it is the finest texture.
    base: Plane,
    luma: Plane,
    blue: Plane,
    red: Plane,
    add_luma: Plane,
    add_blue: Plane,
    add_red: Plane,
    /// How much of the fine texture to take away. Below 0 it gets crisper.
    texture: Plane,
    unit: f32,
}

/// What the skin of this face looks like.
struct Tone {
    luma: f32,
    blue: f32,
    red: f32,
}

pub(crate) fn apply(frame: &mut Frame, layout: &Layout, tools: &Retouch, weight: f32) {
    let share = |amount: f64| amount as f32 / 100.0 * weight;
    let skin = [
        tools.smooth,
        tools.even,
        tools.blemishes,
        tools.brighten,
        tools.dark_circles,
        tools.smile_lines,
    ]
    .map(share);
    let (eyes, teeth) = (share(tools.bright_eyes), share(tools.white_teeth));
    if skin
        .iter()
        .chain([&eyes, &teeth])
        .all(|amount| *amount <= 0.0)
    {
        return;
    }
    let outline = layout.outline();
    let Some(region) = Region::around(frame, &outline, layout.unit) else {
        return;
    };
    let mut work = region.copy(frame, layout.unit);
    let local = |point: Point| region.local(point);
    let all = |points: &[Point]| points.iter().map(|p| local(*p)).collect::<Vec<_>>();

    let face = work.face(&all(&outline));
    let holes = work.features(layout, &all);
    let Some(tone) = work.tone(&face, &holes, layout, &local) else {
        return;
    };
    let mask = work.skin(&face, &holes, &tone);
    let [smooth, even, blemishes, brighten, circles, lines] = skin;
    let lit = work.without_nostrils(&mask, local(center(&layout.nose()[3..6])), layout);
    if blemishes > 0.0 {
        work.heal(&lit, blemishes);
    }
    if smooth > 0.0 {
        // The same marks stand out less on dark skin, and so do the folds that should stay.
        let contrast = (8.0 + 8.0 * smooth) * (tone.luma / 130.0).clamp(0.45, 1.1);
        work.smooth(&mask, smooth, contrast);
    }
    if even > 0.0 {
        work.even(&mask, even);
    }
    if circles > 0.0 {
        for eye in layout.eyes() {
            work.lift_under(&mask, circles, &all(eye), layout);
        }
    }
    if lines > 0.0 {
        let [left, right] = layout.corners();
        for (wing, corner, side) in [(2, left, -1.0), (6, right, 1.0)] {
            let from = local(layout.place(layout.nose()[wing], 0.06 * side, 0.0));
            let to = local(layout.place(corner, 0.14 * side, 0.12));
            work.lift_line(&lit, lines, from, to);
        }
    }
    if brighten > 0.0 {
        work.brighten(&mask, brighten);
    }
    if eyes > 0.0 {
        for eye in layout.eyes() {
            work.clear_eye(eyes, &all(eye));
        }
    }
    if teeth > 0.0 {
        work.whiten(teeth, &all(&layout.opening()), &tone);
    }
    region.write(frame, &work);
}

/// Where the working copy is in the frame. Its corner is even, so it lines up with the color.
struct Region {
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    /// Pixels of the frame for one of the copy, on each side.
    scale: usize,
}

impl Region {
    fn around(frame: &Frame, outline: &[Point], unit: f32) -> Option<Self> {
        let area = frame.area;
        let edge = |axis: usize, from: usize, size: usize| {
            let values = outline.iter().map(|point| point[axis]);
            let low = values.clone().fold(f32::MAX, f32::min) - 0.3 * unit;
            let high = values.fold(f32::MIN, f32::max) + 0.3 * unit;
            let low = (low.max(from as f32) as usize).next_multiple_of(2);
            let high = high.clamp(0.0, (from + size) as f32) as usize / 2 * 2;
            (low, high.saturating_sub(low))
        };
        let (x, width) = edge(0, area.x, area.width);
        let (y, height) = edge(1, area.y, area.height);
        (width >= 16 && height >= 16).then_some(Self {
            x,
            y,
            width,
            height,
            scale: ((unit / UNIT) as usize).max(1),
        })
    }

    fn local(&self, point: Point) -> Point {
        let corner = [self.x as f32, self.y as f32];
        times(sub(point, corner), 1.0 / self.scale as f32)
    }

    fn copy(&self, frame: &Frame, unit: f32) -> Work {
        let scale = self.scale;
        let (width, height) = (self.width.div_ceil(scale), self.height.div_ceil(scale));
        let mut luma = Plane::new(width, height);
        for (y, row) in luma.data.chunks_exact_mut(width).enumerate() {
            let lines = (y * scale..((y + 1) * scale).min(self.height))
                .map(|line| &frame.luma[(self.y + line) * frame.width + self.x..][..self.width]);
            let count = lines.len();
            for line in lines {
                for (value, cells) in row.iter_mut().zip(line.chunks(scale)) {
                    let sum: u32 = cells.iter().map(|cell| u32::from(*cell)).sum();
                    *value += sum as f32 / (cells.len() * count) as f32;
                }
            }
        }
        let color = |from: &[u8]| {
            let half = Plane {
                width: self.width / 2,
                height: self.height / 2,
                data: (0..self.height / 2)
                    .flat_map(|y| {
                        &from[(self.y / 2 + y) * (frame.width / 2) + self.x / 2..][..self.width / 2]
                    })
                    .map(|value| f32::from(*value))
                    .collect(),
            };
            let half = half.blur(scale as f32 / 4.0);
            let mut plane = Plane::new(width, height);
            for (y, row) in plane.data.chunks_exact_mut(width).enumerate() {
                half.row(y, scale as f32 / 2.0, row);
            }
            plane
        };
        let empty = Plane::new(width, height);
        let unit = unit / scale as f32;
        Work {
            base: luma.clone(),
            blue: color(frame.blue),
            red: color(frame.red),
            add_luma: empty.clone(),
            add_blue: empty.clone(),
            add_red: empty.clone(),
            texture: empty,
            luma,
            unit,
        }
    }

    fn write(&self, frame: &mut Frame, work: &Work) {
        let step = 1.0 / self.scale as f32;
        let mut change = vec![0.0; self.width];
        let mut texture = vec![0.0; self.width];
        let mut low = vec![0.0; self.width];
        for y in 0..self.height {
            work.add_luma.row(y, step, &mut change);
            work.texture.row(y, step, &mut texture);
            work.base.row(y, step, &mut low);
            let line = &mut frame.luma[(self.y + y) * frame.width + self.x..][..self.width];
            for (x, value) in line.iter_mut().enumerate() {
                if change[x] != 0.0 || texture[x] != 0.0 {
                    let now = f32::from(*value);
                    let next = now + change[x] - texture[x] * (now - low[x]);
                    *value = (next + 0.5).clamp(16.0, 235.0) as u8;
                }
            }
        }
        let half = self.width / 2;
        for (plane, change_in) in [
            (&mut *frame.blue, &work.add_blue),
            (&mut *frame.red, &work.add_red),
        ] {
            for y in 0..self.height / 2 {
                change_in.row(y, 2.0 * step, &mut change[..half]);
                let start = (self.y / 2 + y) * (frame.width / 2) + self.x / 2;
                for (value, change) in plane[start..][..half].iter_mut().zip(&change) {
                    if *change != 0.0 {
                        *value = (f32::from(*value) + change + 0.5).clamp(16.0, 240.0) as u8;
                    }
                }
            }
        }
    }
}

/// The middle of the pixel at `at` in a plane `width` wide.
fn middle_of(at: usize, width: usize) -> Point {
    [(at % width) as f32 + 0.5, (at / width) as f32 + 0.5]
}

/// `points` moved away from their center.
fn grow(points: &[Point], by: f32) -> Vec<Point> {
    let middle = center(points);
    points
        .iter()
        .map(|point| {
            let out = sub(*point, middle);
            let far = length(out).max(0.001);
            add(middle, times(out, (far + by) / far))
        })
        .collect()
}

impl Work {
    fn empty(&self) -> Plane {
        Plane::new(self.luma.width, self.luma.height)
    }

    /// A mask of `points` with a soft edge.
    fn shape(&self, points: &[Point], edge: f32) -> Plane {
        let mut mask = self.empty();
        mask.fill(points, 1.0);
        mask.soften(edge * self.unit)
    }

    /// The whole face, fading out before its outline so no edge shows.
    fn face(&self, outline: &[Point]) -> Plane {
        self.shape(&grow(outline, -0.08 * self.unit), 0.05)
    }

    /// 1 on the skin and 0 on the eyes, brows and lips.
    fn features(&self, layout: &Layout, all: &impl Fn(&[Point]) -> Vec<Point>) -> Plane {
        let mut mask = self.empty();
        for (part, room) in layout
            .eyes()
            .map(|eye| (eye, 0.05))
            .into_iter()
            .chain(layout.brows().map(|brow| (brow, 0.05)))
            .chain([(layout.lips(), 0.03)])
        {
            mask.fill(&grow(&all(part), room * self.unit), 1.0);
        }
        mask.soften(0.02 * self.unit).map(|value| 1.0 - value)
    }

    /// The middle color of the cheeks and nose, which are skin on every face.
    fn tone(
        &self,
        face: &Plane,
        holes: &Plane,
        layout: &Layout,
        local: &impl Fn(Point) -> Point,
    ) -> Option<Tone> {
        let [left, right] = layout.eyes().map(|eye| local(center(eye)));
        let mouth = local(center(layout.lips()));
        let along = |point: Point| dot(point, layout.down);
        let top = along(times(add(left, right), 0.5)) + 0.2 * self.unit;
        let bottom = along(mouth);
        let mut places = Vec::new();
        for y in 0..face.height {
            for x in 0..face.width {
                let at = y * face.width + x;
                if face.data[at] * holes.data[at] > 0.9
                    && (top..bottom).contains(&along([x as f32 + 0.5, y as f32 + 0.5]))
                {
                    places.push(at);
                }
            }
        }
        if places.len() < 32 {
            return None;
        }
        let middle = |plane: &Plane| {
            let mut values: Vec<f32> = places.iter().map(|at| plane.data[*at]).collect();
            let half = values.len() / 2;
            *values.select_nth_unstable_by(half, f32::total_cmp).1
        };
        Some(Tone {
            luma: middle(&self.luma),
            blue: middle(&self.blue),
            red: middle(&self.red),
        })
    }

    /// Where the skin is: inside the face, not on its features, and about the color of the
    /// cheeks, which leaves out hair, glasses and beards. Redder still counts, so spots do too.
    fn skin(&self, face: &Plane, holes: &Plane, tone: &Tone) -> Plane {
        let mut mask = face.with(holes, |face, hole| face * hole);
        for (at, value) in mask.data.iter_mut().enumerate() {
            if *value > 0.0 {
                let luma = self.luma.data[at] - tone.luma;
                let red = self.red.data[at] - tone.red;
                let blue = self.blue.data[at] - tone.blue;
                let far = (luma / if luma < 0.0 { 0.42 * tone.luma } else { 70.0 }).powi(2)
                    + (red / if red < 0.0 { 9.0 } else { 26.0 }).powi(2)
                    + (blue / 12.0).powi(2);
                *value *= (-0.5 * (far - 1.0).max(0.0)).exp();
            }
        }
        mask.blur(0.02 * self.unit)
    }

    /// `mask` without the nostrils, which are as dark as a spot and should stay.
    fn without_nostrils(&self, mask: &Plane, nostrils: Point, layout: &Layout) -> Plane {
        let mut mask = mask.clone();
        for (at, value) in mask.data.iter_mut().enumerate() {
            if *value > 0.0 {
                let away = times(sub(middle_of(at, mask.width), nostrils), 1.0 / self.unit);
                let far = (dot(away, layout.across) / 0.32).powi(2)
                    + (dot(away, layout.down) / 0.17).powi(2);
                *value *= step(0.8, 1.2, far.sqrt());
            }
        }
        mask
    }

    /// Paints over small spots that are darker or redder than the skin on every side. A line,
    /// such as a fold, goes on in one direction, so it is not taken for a spot.
    fn heal(&mut self, mask: &Plane, amount: f32) {
        let reach = 0.085 * self.unit;
        let luma = self.luma.blur(0.012 * self.unit);
        let red = self.red.blur(0.012 * self.unit);
        let slant = reach * std::f32::consts::FRAC_1_SQRT_2;
        let sides = [(reach, 0.0), (0.0, reach), (slant, slant), (slant, -slant)]
            .map(|(x, y)| (x.round() as isize, y.round() as isize));
        let mut spots = self.empty();
        for y in 0..spots.height {
            for x in 0..spots.width {
                let at = y * spots.width + x;
                if mask.data[at] < 0.2 {
                    continue;
                }
                let (x, y) = (x as isize, y as isize);
                let (mut darker, mut redder) = (f32::MAX, f32::MAX);
                for (dx, dy) in sides {
                    let ends = [(x + dx, y + dy), (x - dx, y - dy)];
                    let [a, b] = ends.map(|(x, y)| luma.at(x, y));
                    darker = darker.min(a.min(b) - luma.data[at]);
                    let [a, b] = ends.map(|(x, y)| red.at(x, y));
                    redder = redder.min(red.data[at] - a.max(b));
                }
                let score = darker.max(0.0) + 1.5 * redder.max(0.0);
                spots.data[at] = step(2.0, 6.0, score);
            }
        }
        // Cover the soft rim of each spot as well.
        let spots = spots
            .soften(0.35 * reach)
            .map(|value| (value * 3.5).min(1.0));
        let around = mask.with(&spots, |mask, spot| mask * (1.0 - spot).powi(2));
        let cover = mask.with(&spots, |mask, spot| amount * mask.sqrt() * spot);
        for (plane, change) in [
            (&mut self.luma, &mut self.add_luma),
            (&mut self.blue, &mut self.add_blue),
            (&mut self.red, &mut self.add_red),
        ] {
            let filled = plane.blur_in(&around, 0.9 * reach);
            for (at, cover) in cover.data.iter().enumerate() {
                let delta = cover * (filled.data[at] - plane.data[at]);
                change.data[at] += delta;
                // The tools after this one work on the healed skin.
                plane.data[at] += delta;
            }
        }
        for (texture, cover) in self.texture.data.iter_mut().zip(&cover.data) {
            *texture += 0.6 * cover;
        }
    }

    /// Takes out blotches and softens pores, and keeps every edge.
    fn smooth(&mut self, mask: &Plane, amount: f32, contrast: f32) {
        let soft = self.luma.blur(0.01 * self.unit);
        let flat = soft.flatten(0.07 * self.unit, contrast);
        for (at, mask) in mask.data.iter().enumerate() {
            let cover = mask * amount;
            // Without some of its texture, skin looks like plastic.
            self.add_luma.data[at] += 0.9 * cover * (flat.data[at] - soft.data[at])
                + PORES * cover * (soft.data[at] - self.luma.data[at]);
            self.texture.data[at] += PORES * cover * (1.0 - self.texture.data[at]);
        }
    }

    /// Brings patches of another color or shade closer to the skin around them.
    fn even(&mut self, mask: &Plane, amount: f32) {
        for (plane, change) in [
            (&self.blue, &mut self.add_blue),
            (&self.red, &mut self.add_red),
        ] {
            let wide = plane.blur_in(mask, 0.3 * self.unit);
            for (at, mask) in mask.data.iter().enumerate() {
                change.data[at] += 0.8 * amount * mask * (wide.data[at] - plane.data[at]);
            }
        }
        let near = self.luma.blur_in(mask, 0.05 * self.unit);
        let wide = self.luma.blur_in(mask, 0.14 * self.unit);
        for (at, mask) in mask.data.iter().enumerate() {
            let change = (wide.data[at] - near.data[at]).clamp(-10.0, 10.0);
            self.add_luma.data[at] += 0.5 * amount * mask * change;
        }
    }

    /// Lifts the shadow under an eye to the shade of the cheek below it.
    fn lift_under(&mut self, mask: &Plane, amount: f32, eye: &[Point], layout: &Layout) {
        let below = center(&eye[4..6]);
        let place = |down: f32| add(below, times(layout.down, down * self.unit));
        let patch = |middle: Point, wide: f32, tall: f32| {
            let mut patch = self.empty();
            for (at, value) in patch.data.iter_mut().enumerate() {
                let away = times(sub(middle_of(at, mask.width), middle), 1.0 / self.unit);
                let far = (dot(away, layout.across) / wide).powi(2)
                    + (dot(away, layout.down) / tall).powi(2);
                *value = (1.0 - far).max(0.0).powi(2) * mask.data[at];
            }
            patch
        };
        let under = patch(place(0.17), 0.42, 0.27);
        let cheek = patch(place(0.52), 0.4, 0.2);
        let covered: f32 = cheek.data.iter().sum();
        if covered < 4.0 {
            return;
        }
        let mean = |plane: &Plane| {
            let sum: f32 = plane.data.iter().zip(&cheek.data).map(|(v, c)| v * c).sum();
            sum / covered
        };
        let shade = self.luma.blur_in(mask, 0.05 * self.unit);
        let (blue, red) = (mean(&self.blue), mean(&self.red));
        // The lit half of the cheek. The other half can be as dark as the shadow.
        let middle = mean(&self.luma);
        let lit = shade.data.iter().zip(&cheek.data);
        let (sum, share) = lit
            .filter(|(shade, _)| **shade >= middle)
            .fold((0.0, 0.0), |(sum, share), (shade, cheek)| {
                (sum + shade * cheek, share + cheek)
            });
        let luma = if share > 0.0 { sum / share } else { middle };
        for (at, under) in under.data.iter().enumerate() {
            let cover = amount * (2.0 * under).min(1.0);
            if cover > 0.0 {
                let dark = (luma - shade.data[at]).clamp(0.0, 45.0);
                self.add_luma.data[at] += 0.85 * cover * dark;
                self.add_blue.data[at] += 0.6 * cover * (blue - self.blue.data[at]);
                self.add_red.data[at] += 0.6 * cover * (red - self.red.data[at]);
            }
        }
    }

    /// Lifts a dark line that runs about from `from` to `to`.
    fn lift_line(&mut self, mask: &Plane, amount: f32, from: Point, to: Point) {
        let line = sub(to, from);
        let long = dot(line, line).max(1.0);
        let reach = 0.2 * self.unit;
        let near = self.luma.blur_in(mask, 0.02 * self.unit);
        let wide = self.luma.blur_in(mask, 0.13 * self.unit);
        for (at, mask) in mask.data.iter().enumerate() {
            if *mask <= 0.0 {
                continue;
            }
            let away = sub(middle_of(at, near.width), from);
            let along = (dot(away, line) / long).clamp(0.0, 1.0);
            let far = length(sub(away, times(line, along))) / reach;
            let cover = amount * mask * (1.0 - far * far).max(0.0);
            let dark = (wide.data[at] - near.data[at]).clamp(0.0, 30.0);
            self.add_luma.data[at] += 0.95 * cover * dark;
        }
    }

    fn brighten(&mut self, mask: &Plane, amount: f32) {
        for (at, mask) in mask.data.iter().enumerate() {
            let cover = amount * mask;
            let light = ((self.luma.data[at] - 16.0) / 219.0).clamp(0.0, 1.0);
            // Shadows and highlights move less than the middle, so the face keeps its shape.
            let more = cover * 30.0 * (4.0 * light * (1.0 - light)).max(0.0).powf(0.7);
            // More light alone would turn skin grey, most of all dark skin.
            let color = 0.5 * more / self.luma.data[at].max(32.0) - 0.05 * cover;
            self.add_luma.data[at] += more;
            self.add_blue.data[at] += color * (self.blue.data[at] - 128.0);
            self.add_red.data[at] += color * (self.red.data[at] - 128.0);
        }
    }

    /// Clears the white of an eye and gives the iris more contrast. A closed eye stays as it is.
    fn clear_eye(&mut self, amount: f32, eye: &[Point]) {
        let wide = length(sub(eye[3], eye[0])).max(1.0);
        let open = length(sub(center(&eye[1..3]), center(&eye[4..6]))) / wide;
        let cover = self.shape(eye, 0.012);
        let amount = amount * step(0.12, 0.22, open);
        let covered: f32 = cover.data.iter().sum();
        if amount <= 0.0 || covered < 4.0 {
            return;
        }
        let sum: f32 = self
            .luma
            .data
            .iter()
            .zip(&cover.data)
            .map(|(v, c)| v * c)
            .sum();
        let mean = sum / covered;
        for (at, cover) in cover.data.iter().enumerate() {
            if *cover > 0.01 {
                let (blue, red) = (self.blue.data[at] - 128.0, self.red.data[at] - 128.0);
                let luma = self.luma.data[at];
                let strong = (blue * blue + red * red).sqrt();
                let white = step(mean - 10.0, mean + 30.0, luma) * (1.0 - step(16.0, 34.0, strong));
                let cover = amount * cover;
                self.add_luma.data[at] += cover * (18.0 * white + 0.22 * (luma - mean));
                self.add_blue.data[at] -= 0.6 * cover * white * blue;
                self.add_red.data[at] -= 0.6 * cover * white * red;
                self.texture.data[at] -= 0.5 * cover;
            }
        }
    }

    /// Takes the yellow out of the teeth between the lips. Gums and tongue are redder.
    fn whiten(&mut self, amount: f32, mouth: &[Point], tone: &Tone) {
        let cover = self.shape(mouth, 0.012);
        let (low, high) = mouth
            .iter()
            .fold((f32::MAX, f32::MIN), |(low, high), point| {
                (low.min(point[1]), high.max(point[1]))
            });
        let amount = amount * step(0.04, 0.1, (high - low) / self.unit);
        if amount <= 0.0 {
            return;
        }
        let redness = (tone.red - 128.0).max(6.0);
        for (at, cover) in cover.data.iter().enumerate() {
            if *cover > 0.01 {
                let (blue, red) = (self.blue.data[at] - 128.0, self.red.data[at] - 128.0);
                let bright = step(0.5 * tone.luma, 0.8 * tone.luma, self.luma.data[at]);
                let cover = amount * cover * bright * (1.0 - step(0.8, 1.5, red / redness));
                self.add_luma.data[at] += 20.0 * cover;
                self.add_blue.data[at] -= 0.75 * cover * blue;
                self.add_red.data[at] -= 0.6 * cover * red;
            }
        }
    }
}
