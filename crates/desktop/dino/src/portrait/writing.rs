//! A single pen trajectory drives the eyes, pencil and stationary ink.
use super::{
    Frame,
    acting::{beat, ease},
};
use tiny_skia::PathBuilder;

type Point = [f32; 2];
const START: Point = [154., 356.];
enum Contact {
    Down,
    Up,
}
use Contact::{Down, Up};

// End time, nib contact and cubic controls. Each curve starts where the
// preceding one ends, even when the pencil skips a space or returns home.
const SCRIPT: [(f32, Contact, [Point; 3]); 12] = [
    (0.15, Down, [[154., 356.], [168., 340.], [176., 342.]]),
    (0.29, Down, [[184., 344.], [178., 362.], [187., 359.]]),
    (0.42, Down, [[196., 356.], [198., 343.], [204., 345.]]),
    (0.54, Down, [[210., 347.], [207., 357.], [215., 353.]]),
    (0.68, Up, [[224., 348.], [224., 329.], [226., 329.]]),
    (0.82, Up, [[228., 329.], [230., 356.], [231., 356.]]),
    (0.96, Down, [[232., 356.], [241., 341.], [248., 344.]]),
    (1.10, Down, [[255., 347.], [247., 358.], [255., 357.]]),
    (1.24, Down, [[263., 356.], [269., 349.], [274., 344.]]),
    (1.47, Up, [[282., 336.], [287., 323.], [274., 320.]]),
    (1.81, Up, [[255., 316.], [204., 318.], [177., 327.]]),
    (2.00, Up, [[162., 332.], [154., 350.], START]),
];

#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Pencil {
    pub tip: Point,
    pub angle: f32,
    pub opacity: f32,
    step: usize,
    controls: [Point; 2],
}

impl Pencil {
    pub fn sample(frame: &Frame, period: f32) -> Self {
        // Enter on the descent, giving the book time to close. A static
        // portrait shows both strokes with the tip still on the page.
        let time = if frame.still {
            1.17
        } else {
            ((frame.writing_time - 0.30) * 2. / (1.25 + 0.155 * period)).rem_euclid(2.)
        };
        let step = SCRIPT
            .partition_point(|(end, ..)| *end <= time)
            .min(SCRIPT.len() - 1);
        let (start, from) = if step == 0 {
            (0., START)
        } else {
            let (end, _, [_, _, point]) = SCRIPT[step - 1];
            (end, point)
        };
        let (end, _, [a, b, to]) = SCRIPT[step];
        let u = (time - start) / (end - start);
        // De Casteljau subdivision. The left curve is exactly the ink up
        // to the nib, so already written points never follow the pencil.
        let mix = |p: Point, q: Point| [p[0] + u * (q[0] - p[0]), p[1] + u * (q[1] - p[1])];
        let first = mix(from, a);
        let middle = mix(a, b);
        let second = mix(first, middle);
        let tip = mix(second, mix(middle, mix(b, to)));
        Self {
            tip,
            // Roll the barrel outward to clear the chin on the return.
            angle: 52.
                + (356. - tip[1]) * 0.34
                + 14. * beat(time, 1.24, 1.69, 2.)
                + 3. * (time * std::f32::consts::TAU).sin(),
            opacity: if !frame.still && frame.writing_time < 0.30 {
                0.
            } else {
                1. - ease((time - 1.60) / 0.34)
            },
            step,
            controls: [first, second],
        }
    }

    pub fn trace(&self, path: &mut PathBuilder) {
        path.move_to(START[0], START[1]);
        for (_, contact, [a, b, end]) in &SCRIPT[..self.step] {
            match contact {
                Down => path.cubic_to(a[0], a[1], b[0], b[1], end[0], end[1]),
                Up => path.move_to(end[0], end[1]),
            }
        }
        if let Down = SCRIPT[self.step].1 {
            let [a, b] = self.controls;
            path.cubic_to(a[0], a[1], b[0], b[1], self.tip[0], self.tip[1]);
        }
    }
}
