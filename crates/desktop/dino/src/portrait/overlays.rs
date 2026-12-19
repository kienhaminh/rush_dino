//! Scripted strokes and activity cues from assets/mascot/motion/expressions.luau.
use std::f32::consts::{PI, TAU};

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, Transform};

use super::acting::{
    anchors, beak_tip, beat, bubble_side, dialogue, ease, lens_eye, period, thought_smile,
};
use super::{Frame, State, Transforms, writing::Pencil};
use crate::{Expression, Species};

const LIP_RISE: [f32; Species::ALL.len()] = [
    9., 17., 9., 15., 14., 2., 16., 7., 13., 13., 12., 14., 12., 16., 18., 6.,
];
const WORRY_DEPTH: [f32; Species::ALL.len()] = [
    23., 20., 18., 21., 16., 26., 20., 20., 24., 20., 19., 17., 21., 0., 19., 20.,
];

type Rgb = [u8; 3];
const INK: Rgb = [43, 32, 73];
const WARM: Rgb = [255, 184, 54];
const PAPER: Rgb = [255, 250, 228];
const BLUE: Rgb = [61, 91, 185];
const WHITE: Rgb = [255; 3];

pub(super) fn draw(
    canvas: &mut PixmapMut<'_>,
    base: Transform,
    species: Species,
    frame: &Frame,
    pose: &Transforms,
) {
    let mut brush = Brush {
        canvas,
        path: PathBuilder::new(),
    };
    let head = base.pre_concat(pose.head);
    brush.details(head, species, frame, pose);
    // The magnifier travels with the eye. Other props stay on the artboard.
    let search = frame.weight(State::Searching);
    if search > 0.02 {
        let [xl, xr, _, pivot, ..] = anchors(species);
        let lens = lens_eye(species);
        let side = if lens == 1 { 1. } else { -1. };
        let sweep = pose.gaze[lens].tx;
        let glass = head
            .pre_translate([xl, xr][lens] + sweep * 0.52, pivot + 66. * (1. - search))
            .pre_rotate(sweep * 0.76)
            .pre_scale(side * search, search);
        brush.magnifier(glass);
    }
    brush.cues(base, species, frame, pose.pencil.as_ref());
}

enum Layer {
    Fill(Rgb),
    Line(Rgb, f32),
}
use Layer::{Fill, Line};

struct Brush<'a, 'p> {
    canvas: &'a mut PixmapMut<'p>,
    path: PathBuilder,
}

impl Brush<'_, '_> {
    fn begin(&mut self, x: f32, y: f32) -> &mut PathBuilder {
        self.path.move_to(x, y);
        &mut self.path
    }

    fn paint(&mut self, transform: Transform, layers: &[Layer]) {
        self.paint_alpha(transform, layers, 255);
    }

    fn paint_alpha(&mut self, transform: Transform, layers: &[Layer], alpha: u8) {
        let Some(path) = std::mem::take(&mut self.path).finish() else {
            return;
        };
        let mut paint = Paint::default();
        for layer in layers {
            let (Fill([r, g, b]) | Line([r, g, b], _)) = *layer;
            paint.set_color_rgba8(r, g, b, alpha);
            match *layer {
                Fill(_) => self
                    .canvas
                    .fill_path(&path, &paint, FillRule::Winding, transform, None),
                Line(_, width) => {
                    let stroke = Stroke {
                        width,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    self.canvas
                        .stroke_path(&path, &paint, &stroke, transform, None);
                }
            }
        }
        self.path = path.clear();
    }

    fn disk(&mut self, transform: Transform, x: f32, y: f32, r: f32, color: Rgb) {
        let v = r * 0.5523;
        let p = self.begin(x + r, y);
        p.cubic_to(x + r, y + v, x + v, y + r, x, y + r);
        p.cubic_to(x - v, y + r, x - r, y + v, x - r, y);
        p.cubic_to(x - r, y - v, x - v, y - r, x, y - r);
        p.cubic_to(x + v, y - r, x + r, y - v, x + r, y);
        p.close();
        self.paint(transform, &[Fill(color)]);
    }

    fn details(&mut self, head: Transform, species: Species, frame: &Frame, pose: &Transforms) {
        let [left, right, radius, eye_y, lip_x, lip_y, width] = anchors(species);
        for (x, closed) in [left, right].into_iter().zip(pose.lids) {
            if closed > 0.015 {
                let w = radius * 0.87;
                let bend = pose.arch * ease((closed - 0.56) / 0.44);
                let top = eye_y + 5. - 18. * bend;
                self.begin(x - w, eye_y + 4.).cubic_to(
                    x - 0.38 * w,
                    top,
                    x + 0.36 * w,
                    top,
                    x + w,
                    eye_y + 4.,
                );
                self.paint(head, &[Line(INK, closed * 7.6)]);
            }
        }
        if pose.seal <= 0.01 {
            return;
        }
        let express = ease((pose.seal - 0.15) / 0.85);
        let mut worry = frame.weights[State::Blocked as usize] * express;
        let mut wonder = if thought_smile(species) == 0. {
            frame.weights[State::Thinking as usize] * express
        } else {
            0.
        };
        // Draw saved expressions with the rig's own closed lip, open mouth
        // and beak contours. Keep their contribution separate from activity cues.
        let rest = frame.weights[State::Rest as usize] * express;
        let mut frown = 0.;
        let mut flat = 0.;
        let mut round = 0.;
        if let Some(expression) = pose.rest_expression {
            match expression {
                Expression::Angry | Expression::Sad => frown = rest,
                Expression::Confused => frown = 0.64 * rest,
                Expression::Unimpressed => flat = rest,
                Expression::Suspicious => flat = 0.85 * rest,
                Expression::Neutral | Expression::Sleepy => flat = 0.42 * rest,
                Expression::Surprised => round = rest,
                Expression::Scared => {
                    round = 0.67 * rest;
                    worry += 0.33 * rest;
                }
                _ => {}
            }
        }
        if species == Species::Amargasaurus {
            round += frame.weight(State::Collaborating) * dialogue(species, frame)[1] * express;
        }
        wonder += round;
        let x = lip_x + pose.jaw.tx;
        let tip = beak_tip(species);
        let mut w = width * (0.89 - 0.23 * worry) * (1. - wonder) + 10.2 * wonder;
        let (y, mut corners) = if tip > 0. {
            let y = tip + pose.jaw.ty;
            if worry < 0.02 && round < 0.02 && frown < 0.02 {
                // Short corner strokes leave the point of the beak uncovered.
                let (span, rise) = match species {
                    Species::Stegosaurus => (38., 21.),
                    Species::Therizinosaurus => (29., 20.),
                    Species::Triceratops => (26., 17.),
                    _ => (26., 20.),
                };
                for dx in [-span, span] {
                    self.begin(x + dx, y - rise).cubic_to(
                        x + 0.74 * dx,
                        y - rise + 1.,
                        x + 0.46 * dx,
                        y - 0.57 * rise,
                        x + 0.3 * dx,
                        y - 0.42 * rise,
                    );
                    self.paint(head, &[Line([119, 60, 44], pose.seal * 3.2)]);
                }
                return;
            }
            w *= 0.88;
            (y, 6. * worry + 7. * round)
        } else {
            let corners = -LIP_RISE[species as usize] * (1. - worry - wonder)
                + (10. + 0.17 * w) * worry
                + 9. * wonder;
            (lip_y + pose.jaw.ty + 2. * worry, corners)
        };
        corners = corners * (1. - frown - flat) + 11. * frown;
        w = w * (1. - 0.26 * frown - 0.18 * flat) + 3.5 * round;
        let wonder_depth = if species == Species::Amargasaurus {
            13.
        } else {
            18.
        };
        let h = WORRY_DEPTH[species as usize] * worry + wonder_depth * wonder + 4.5 * round;
        let p = self.begin(x - w, y + corners);
        p.cubic_to(x - 0.72 * w, y + 0.32 * corners, x - 0.43 * w, y, x, y);
        p.cubic_to(
            x + 0.43 * w,
            y,
            x + 0.72 * w,
            y + 0.32 * corners,
            x + w,
            y + corners,
        );
        if h <= 0.05 {
            self.paint(head, &[Line([70, 28, 55], pose.seal * 4.3)]);
            return;
        }
        let bottom = y + h;
        let outer = y + corners + (0.97 - 0.58 * wonder) * h;
        let lower = bottom + 0.16 * h * worry;
        p.cubic_to(x + w, outer, x + w * 0.79, lower, x, bottom);
        p.cubic_to(x - w * 0.79, lower, x - w, outer, x - w, y + corners);
        p.close();
        self.paint(
            head,
            &[Fill([87, 27, 48]), Line([66, 22, 45], pose.seal * 2.8)],
        );

        let edge = bottom + 0.06 * h;
        let top = bottom - 0.41 * h;
        let tongue = self.begin(x - w * 0.68, edge);
        tongue.cubic_to(x - w * 0.46, top, x + w * 0.46, top, x + w * 0.68, edge);
        tongue.cubic_to(
            x + w * 0.34,
            bottom,
            x - w * 0.34,
            bottom,
            x - w * 0.68,
            edge,
        );
        tongue.close();
        self.paint(head, &[Fill([246, 119, 130])]);
        if matches!(
            species,
            Species::Rex | Species::Carnotaurus | Species::Raptor | Species::Spinosaurus
        ) {
            let cy = y + corners * 0.245 + 0.5;
            let r = 0.155 * w * (h / 14.).min(1.);
            for side in [-1., 1.] {
                let cx = x + side * w * 0.48;
                let tooth = self.begin(cx - r, cy);
                tooth.line_to(cx + r, cy);
                tooth.line_to(cx + r * 0.76, cy + r * 1.34);
                tooth.cubic_to(
                    cx + r * 0.56,
                    cy + r * 2.43,
                    cx - r * 0.56,
                    cy + r * 2.43,
                    cx - r * 0.76,
                    cy + r * 1.34,
                );
                tooth.close();
                self.paint(head, &[Fill(WHITE)]);
            }
        }
    }

    fn cues(&mut self, base: Transform, species: Species, frame: &Frame, pen: Option<&Pencil>) {
        let t = if frame.still { 0. } else { frame.elapsed };
        // Luau uses its one-based cast index as a phase offset.
        let id = (species as usize + 1) as f32;
        let [_, think, read, write, _, _, done, hello, _, _, chat] = frame.weights;
        // Both cues occupy the same corner. Shrink through zero even if
        // another tool interrupts a transition between them.
        let bubble_weight = think - chat;
        if bubble_weight > 0.02 {
            let phase = TAU * t / period(species) + id;
            let left = bubble_side(species) < 0.;
            let z = match species {
                Species::Carnotaurus | Species::Styracosaurus => bubble_weight * 0.86,
                _ => bubble_weight,
            };
            let bubble = base
                .pre_translate(if left { 60. } else { 326. }, 42. + 3. * phase.sin())
                .pre_scale(if left { -z } else { z }, z);
            self.thought(bubble, phase);
        } else if bubble_weight < -0.02 {
            let z = -bubble_weight;
            let side = bubble_side(species);
            let bubbles = base
                .pre_translate(192. + side * 122., 58.)
                .pre_scale(side * z, z);
            let [listen, reply] = dialogue(species, frame);
            self.message(bubbles, 1., listen, BLUE, WHITE);
            self.message(bubbles, -1., reply, WHITE, BLUE);
        }
        // The book and pencil share the baseline. Hand off the space at
        // the midpoint instead of letting the nib run into the pages.
        let book_size = read - write;
        if book_size > 0.02 {
            let book = base
                .pre_translate(184., 328.)
                .pre_scale(book_size, book_size);
            let flip = ease(((t * 0.66 + id * 0.19).rem_euclid(1.) - 0.6) / 0.40);
            self.book(book, flip);
        } else if book_size < -0.02
            && let Some(pen) = pen
        {
            self.pencil(base, pen, -book_size);
        }
        if hello > 0.02 {
            let extent = hello * (0.95 + 0.05 * (5. * t + id).sin());
            let rays = base.pre_translate(309., 85.).pre_scale(extent, extent);
            for j in 0..3 {
                let angle = -1.24 + j as f32 * 0.42;
                let (v, u) = angle.sin_cos();
                let d = if j == 1 { 54. } else { 44. };
                self.begin(26. * u, 26. * v).line_to(d * u, d * v);
                self.paint(rays, &[Line(WARM, 10.)]);
            }
        }
        let spark_time = if frame.still {
            0.46
        } else {
            frame.gesture_time
        };
        let spark = done * (0.53 + 0.47 * beat(spark_time, 0.12, 0.46, 1.17));
        if spark > 0.02 {
            for (x, y, z) in [(326., 51., spark), (354., 85., spark * 0.54)] {
                let star = base.pre_translate(x, y).pre_scale(z, z);
                let p = self.begin(0., -26.);
                p.cubic_to(4., -7., 7., -4., 23., 0.);
                p.cubic_to(7., 4., 4., 7., 0., 26.);
                p.cubic_to(-4., 7., -7., 4., -23., 0.);
                p.cubic_to(-7., -4., -4., -7., 0., -26.);
                p.close();
                self.paint(star, &[Fill(WARM)]);
            }
        }
    }

    fn magnifier(&mut self, glass: Transform) {
        self.begin(30., 30.).line_to(65., 65.);
        self.paint(glass, &[Line(INK, 22.), Line(WARM, 14.)]);
        self.begin(30., 30.).line_to(37., 37.);
        self.paint(glass, &[Line(INK, 21.)]);
        self.path.push_circle(0., 0., 44.);
        self.paint(glass, &[Line(INK, 13.), Line([103, 178, 255], 6.)]);
        self.begin(-34., -9.)
            .cubic_to(-31., -21., -22., -31., -10., -34.);
        self.paint(glass, &[Line(WHITE, 4.5)]);
    }

    fn message(&mut self, bubbles: Transform, side: f32, voice: f32, fill: Rgb, dots: Rgb) {
        let z = 0.88 + voice * 0.12;
        let bubble = bubbles
            .pre_translate(19. * side, -15. * side - 5. * voice)
            .pre_scale(z * side, z);
        let p = self.begin(-17., -23.);
        p.line_to(17., -23.);
        p.cubic_to(42., -23., 43., 12., 24., 20.);
        p.line_to(29., 34.);
        p.line_to(8., 23.);
        p.line_to(-17., 23.);
        p.cubic_to(-44., 23., -44., -23., -17., -23.);
        p.close();
        self.paint(bubble, &[Fill(fill), Line(BLUE, 5.)]);
        for x in [-15., 0., 15.] {
            self.disk(bubble, x, -voice * 2., 4.4 + voice, dots);
        }
    }

    fn thought(&mut self, bubble: Transform, phase: f32) {
        self.disk(bubble, -41., 51., 6., BLUE);
        self.disk(bubble, -41., 51., 3.3, WHITE);
        self.disk(bubble, -29., 37., 9., BLUE);
        self.disk(bubble, -29., 37., 5.7, WHITE);
        let p = self.begin(-26., 21.);
        p.cubic_to(-52., 21., -51., -13., -30., -14.);
        p.cubic_to(-27., -37., 8., -40., 14., -20.);
        p.cubic_to(43., -25., 52., 16., 21., 20.);
        p.cubic_to(9., 27., -11., 27., -26., 21.);
        p.close();
        self.paint(bubble, &[Fill(WHITE), Line(BLUE, 4.)]);
        for j in [-1., 0., 1.] {
            self.disk(
                bubble,
                j * 14.,
                -2. - 2. * (phase * 3. - j).sin(),
                4.5,
                BLUE,
            );
        }
    }

    fn book(&mut self, book: Transform, flip: f32) {
        for (side, cover) in [(-1., [80, 128, 227]), (1., BLUE)] {
            let p = self.begin(0., -8.);
            if side < 0. {
                p.line_to(0., 30.);
                p.cubic_to(-19., 21., -30., 17., -49., 18.);
                p.line_to(-53., -25.);
                p.cubic_to(-34., -27., -17., -20., 0., -8.);
            } else {
                p.cubic_to(17., -20., 34., -27., 53., -25.);
                p.line_to(49., 18.);
                p.cubic_to(30., 17., 19., 21., 0., 30.);
            }
            p.close();
            self.paint(book, &[Fill(cover), Line([37, 58, 129], 3.)]);
            self.begin(0., -4.)
                .cubic_to(side * 15., -12., side * 32., -18., side * 46., -19.);
            self.paint(book, &[Line(PAPER, 6.)]);
        }
        if flip > 0. && flip < 1. {
            let page = self.begin(0., -6.);
            page.cubic_to(
                3.,
                -18.,
                10. - 20. * flip,
                -22.,
                42. - 84. * flip,
                -21. - 16. * (flip * PI).sin(),
            );
            page.line_to(41. - 82. * flip, -15.);
            page.close();
            self.paint(book, &[Fill(PAPER)]);
        }
    }

    fn pencil(&mut self, paper: Transform, pen: &Pencil, size: f32) {
        let alpha = (255. * size * pen.opacity).round() as u8;
        if alpha > 0 {
            pen.trace(&mut self.path);
            self.paint_alpha(paper, &[Line([92, 113, 223], 6.)], alpha);
        }
        let [x, y] = pen.tip;
        let pencil = paper
            .pre_translate(x, y)
            .pre_rotate(pen.angle)
            .pre_scale(size, size);
        let tip = self.begin(0., 0.);
        tip.line_to(-10., -25.);
        tip.line_to(10., -25.);
        tip.close();
        self.paint(pencil, &[Fill([251, 198, 133])]);
        self.begin(0., -27.).line_to(0., -76.);
        self.paint(pencil, &[Line([205, 115, 30], 22.), Line(WARM, 17.)]);
        self.begin(-4., -27.).line_to(-4., -56.);
        self.paint(pencil, &[Line([255, 224, 114], 3.)]);
        self.disk(pencil, 0., -75., 10.7, [246, 100, 129]);
        self.begin(-9., -64.).line_to(9., -64.);
        self.paint(pencil, &[Line([197, 221, 255], 6.)]);
        self.begin(0., -1.).line_to(0., -5.);
        self.paint(pencil, &[Line([74, 66, 126], 6.)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pen_leaves_two_fixed_strokes_and_returns_above_them() {
        let render = |seconds| {
            let frame = crate::portrait::Motion::default().advance(State::Writing, seconds, false);
            let pen = Pencil::sample(&frame, period(Species::Rex));
            let mut image = tiny_skia::Pixmap::new(384, 384).unwrap();
            Brush {
                canvas: &mut image.as_mut(),
                path: PathBuilder::new(),
            }
            .pencil(Transform::identity(), &pen, 1.);
            (pen.tip, image)
        };
        let (lift, first) = render(0.93);
        let (end, complete) = render(1.47);
        let (returning, airborne) = render(1.75);
        assert!(lift[1] < 334. && returning[1] < 327.);
        assert!(end[0] > 270. && returning[0] < end[0]);
        assert!(first.pixel(176, 342).unwrap().alpha() > 200);
        assert!(complete.pixel(248, 344).unwrap().alpha() > 200);
        for y in 339..365 {
            // Compare through the middle of the gap, clear of the second cap.
            for x in 146..=223 {
                assert_eq!(first.pixel(x, y), complete.pixel(x, y), "{x}, {y}");
                assert_eq!(first.pixel(x, y), airborne.pixel(x, y), "{x}, {y}");
            }
            // No ink between words, even after the return flight.
            assert_eq!(airborne.pixel(223, y).unwrap().alpha(), 0);
        }
    }

    #[test]
    fn amargasaurus_reply_opens_below_its_long_muzzle() {
        let species = Species::Amargasaurus;
        let frame = Frame::still(State::Collaborating);
        let pose = crate::portrait::acting::styled_pose(species, &frame, false, Expression::Happy);
        let mut canvas = tiny_skia::Pixmap::new(314, 314).unwrap();
        Brush {
            canvas: &mut canvas.as_mut(),
            path: PathBuilder::new(),
        }
        .details(Transform::identity(), species, &frame, &pose);
        let [_, _, _, _, x, y, _] = anchors(species);
        let cx = (x + pose.jaw.tx).round() as u32;
        let cy = (y + pose.jaw.ty).round() as u32;
        assert!(canvas.pixel(cx, cy + 6).unwrap().alpha() > 128);
    }

    #[test]
    fn still_done_keeps_the_spark_at_its_peak_independent_of_head_motion() {
        let render = |still, gesture_time, head| {
            let mut frame = Frame {
                still,
                gesture_time,
                ..Frame::default()
            };
            frame.weights[State::Done as usize] = 1.;
            let pose = Transforms {
                head,
                ..Transforms::default()
            };
            let mut canvas = tiny_skia::Pixmap::new(96, 96).unwrap();
            draw(
                &mut canvas.as_mut(),
                Transform::from_scale(0.25, 0.25),
                Species::Rex,
                &frame,
                &pose,
            );
            canvas
        };
        let peak = render(false, 0.46, Transform::identity());
        let still = render(true, 2., Transform::from_translate(-60., 60.));
        let settled = render(false, 2., Transform::identity());
        assert!(peak == still);
        let area =
            |image: &tiny_skia::Pixmap| image.pixels().iter().filter(|p| p.alpha() > 127).count();
        assert!(area(&peak) > area(&settled));
    }
}
