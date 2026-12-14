//! Paint one vector portrait in a 100-unit square. All parts share the same
//! fractional transform, including the pupil and mouth clipping paths.
use tiny_skia_path::Transform;
use zeno::{Command, Mask, PathBuilder, Scratch};
type Path = Vec<Command>;

use crate::paint::Color;
use crate::{ExpressionMix, Pose, Species, model};

pub(crate) struct Curve(Path);

pub(crate) fn path(x: f32, y: f32) -> Curve {
    let mut p = Path::with_capacity(6);
    p.move_to((x, y));
    Curve(p)
}

impl Curve {
    pub fn line(mut self, x: f32, y: f32) -> Self {
        self.0.line_to((x, y));
        self
    }

    pub fn q(mut self, x: f32, y: f32, u: f32, v: f32) -> Self {
        self.0.quad_to((x, y), (u, v));
        self
    }

    pub fn c(mut self, x: f32, y: f32, u: f32, v: f32, a: f32, b: f32) -> Self {
        self.0.curve_to((x, y), (u, v), (a, b));
        self
    }

    pub fn close(mut self) -> Path {
        self.0.close();
        self.0
    }
}

pub(crate) fn oval(x: f32, y: f32, rx: f32, ry: f32) -> Path {
    let mut v = Path::with_capacity(6);
    v.add_ellipse((x, y), rx, ry);
    v
}

pub(crate) struct Canvas {
    pixels: Vec<[u8; 4]>,
    side: usize,
    mask: Vec<u8>,
    scratch: Scratch,
    clipped: bool,
    transform: Transform,
    pub small: bool,
    pub marking: crate::Marking,
}

impl Canvas {
    fn matrix(&self) -> zeno::Transform {
        let t = self.transform;
        zeno::Transform::new(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
    }

    pub fn group(&mut self, local: Transform, draw: impl FnOnce(&mut Self)) {
        let parent = self.transform;
        self.transform = parent.pre_concat(local);
        draw(self);
        self.transform = parent;
    }

    pub fn within(&mut self, shape: &Path, draw: impl FnOnce(&mut Self)) {
        debug_assert!(!self.clipped);
        self.mask.fill(0);
        let t = self.matrix();
        Mask::with_scratch(shape, &mut self.scratch)
            .transform(Some(t))
            .size(self.side as u32, self.side as u32)
            .render_into(&mut self.mask, None);
        self.clipped = true;
        draw(self);
        self.clipped = false;
    }

    // Rasterize only the bounding box of this patch of colour. A full-size
    // overlay for every freckle makes a busy high-DPI roster expensive.
    pub fn fill(&mut self, rgb: u32, shape: &Path) {
        self.shade(shape, |_, _| crate::paint::rgb(rgb));
    }

    pub fn shade(&mut self, shape: &Path, paint: impl Fn(f32, f32) -> Color) {
        let Some(inv) = self.transform.invert() else {
            return;
        };
        let t = self.matrix();
        let (coverage, area) = Mask::with_scratch(shape, &mut self.scratch)
            .transform(Some(t))
            .render();
        if area.width == 0 {
            return;
        }
        let x = area.left.max(0) as usize;
        let end = (area.left + area.width as i32).clamp(0, self.side as i32) as usize;
        if x >= end {
            return;
        }
        let start = (x as i32 - area.left) as usize;
        for (j, line) in coverage.chunks_exact(area.width as usize).enumerate() {
            let y = (area.top + j as i32) as usize;
            if y >= self.side {
                continue;
            }
            let base = y * self.side + x;
            let row = &mut self.pixels[base..base + end - x];
            for (i, (dst, &a)) in row.iter_mut().zip(&line[start..]).enumerate() {
                if a == 0 {
                    continue;
                }
                let a = if self.clipped {
                    (u32::from(a) * u32::from(self.mask[base + i]) + 127) / 255
                } else {
                    u32::from(a)
                };
                let u = (x + i) as f32 + 0.5;
                let v = y as f32 + 0.5;
                let [r, g, b] = paint(
                    inv.sx * u + inv.kx * v + inv.tx,
                    inv.ky * u + inv.sy * v + inv.ty,
                )
                .to_bytes();
                let color = [r, g, b, 255];
                if a == 255 {
                    *dst = color;
                } else if a != 0 {
                    for (d, v) in dst.iter_mut().zip(color) {
                        *d = ((u32::from(v) * a + u32::from(*d) * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    pub fn dot(&mut self, rgb: u32, x: f32, y: f32, rx: f32, ry: f32) {
        self.fill(rgb, &oval(x, y, rx, ry));
    }

    pub fn slanted(&mut self, rgb: u32, center: [f32; 2], radii: [f32; 2], angle: f32) {
        let [x, y] = center;
        self.group(Transform::from_rotate_at(angle, x, y), |g| {
            g.dot(rgb, x, y, radii[0], radii[1])
        });
    }
}

/// GPUI accepts straight-alpha BGRA. Resolve the coverage of narrow features
/// before converting from the rasterizer's premultiplied RGBA.
pub fn render(
    species: Species,
    expression: impl Into<ExpressionMix>,
    skin: u32,
    pose: Pose,
    pixels: u16,
    outline: Option<(u16, u32)>,
) -> Vec<u8> {
    let px = usize::from(pixels);
    if px == 0 {
        return Vec::new();
    }
    let gap = outline.map_or(0, |(w, _)| usize::from(w)).min(px / 2);
    let width = px.saturating_sub(2 * gap).max(1);
    let aa = match width {
        0..=32 => 3,
        _ => 1,
    };
    let side = width * aa;
    let scale = side as f32 / 100.;
    let [x, y] = pose.offset.map(|v| f32::from(v) * aa as f32 / 1024.);
    let mut g = Canvas {
        pixels: vec![[0; 4]; side * side],
        side,
        mask: vec![0; side * side],
        scratch: Scratch::new(),
        clipped: false,
        transform: Transform::from_row(scale, 0., 0., scale, x, y),
        small: width <= 32,
        marking: pose.marking,
    };
    model::draw(&mut g, species, expression.into(), skin, pose);
    let mut data = vec![0; px * px * 4];
    let src = g.pixels;
    let n = (aa * aa) as u32;
    for j in 0..width {
        for i in 0..width {
            let k = ((j + gap) * px + i + gap) * 4;
            // Normal roster sizes already have analytic edge coverage.
            if aa == 1 {
                let [r, g, b, a] = src[j * side + i];
                if a == 255 {
                    data[k..k + 4].copy_from_slice(&[b, g, r, 255]);
                    continue;
                }
                if a == 0 {
                    continue;
                }
            }
            let mut sum = [0u32; 4];
            for y in 0..aa {
                let k = (j * aa + y) * side + i * aa;
                for sample in &src[k..k + aa] {
                    for (s, p) in sum.iter_mut().zip(sample) {
                        *s += u32::from(*p);
                    }
                }
            }
            let [r, g, b, a] = sum;
            if a == 0 {
                continue;
            }
            let channel = |c: u32| ((255 * c + a / 2) / a).min(255) as u8;
            data[k..k + 4].copy_from_slice(&[
                channel(b),
                channel(g),
                channel(r),
                ((a + n / 2) / n) as u8,
            ]);
        }
    }
    if let Some((_, surface)) = outline.filter(|_| gap != 0) {
        add_band(&mut data, px, gap, surface);
    }
    data
}

// Dilate only the original silhouette, never the newly painted band.
fn add_band(data: &mut [u8], side: usize, gap: usize, surface: u32) {
    let [_, r, g, b] = surface.to_be_bytes();
    let alpha: Vec<_> = data.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
    for (k, p) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if p[3] != 0 {
            continue;
        }
        let (x, y) = (k % side, k / side);
        let mut coverage = 0;
        for j in y.saturating_sub(gap)..=(y + gap).min(side - 1) {
            let dy = y.abs_diff(j);
            let dx = ((gap * gap - dy * dy) as f32).sqrt() as usize;
            let row = &alpha[j * side..(j + 1) * side];
            coverage = coverage.max(
                *row[x.saturating_sub(dx)..=(x + dx).min(side - 1)]
                    .iter()
                    .max()
                    .unwrap(),
            );
        }
        if coverage > 0 {
            p.copy_from_slice(&[b, g, r, coverage]);
        }
    }
}
