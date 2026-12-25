//! Local transforms and activity blending from assets/mascot/motion/expressions.luau.
//! The SVG rig is 314 units square inside a 384-unit portrait.

use super::{Frame, State, Transforms, writing::Pencil};
use crate::{Expression, Species};
use std::f32::consts::TAU;
use tiny_skia::Transform;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Spring,
    Rock,
    Nod,
    Reach,
    Dart,
}

struct Profile {
    period: f32,
    lean: f32,
    lift: f32,
    gesture: Gesture,
}

fn profile(species: Species) -> Profile {
    use Gesture::*;
    use Species::*;
    let (period, lean, lift, gesture) = match species {
        Rex => (3.8, 1.00, 15., Spring),
        Stegosaurus => (4.6, -0.90, 9., Rock),
        Ankylosaurus => (5.1, 0.52, 8., Nod),
        Brachiosaurus => (5.6, -1.20, 12., Reach),
        Triceratops => (4.9, 0.72, 9., Nod),
        Carnotaurus => (3.3, -0.76, 17., Spring),
        Raptor => (2.9, -1.23, 10., Dart),
        Parasaurolophus => (4.2, 1.12, 13., Rock),
        Spinosaurus => (3.5, 0.93, 13., Dart),
        Dilophosaurus => (3.1, -1.03, 15., Rock),
        Pachycephalosaurus => (4.7, -0.57, 12., Nod),
        Styracosaurus => (5.2, 0.86, 8., Rock),
        Oviraptor => (3.6, 1.16, 14., Spring),
        Amargasaurus => (6.0, 0.89, 10., Reach),
        Therizinosaurus => (4.1, 0.71, 8., Dart),
        Corythosaurus => (4.4, -1.10, 11., Reach),
    };
    Profile {
        period,
        lean,
        lift,
        gesture,
    }
}

pub(super) fn period(species: Species) -> f32 {
    profile(species).period
}

/// Keep the bubbles opposite the swept-back crests.
pub(super) fn bubble_side(species: Species) -> f32 {
    match species {
        Species::Parasaurolophus | Species::Dilophosaurus | Species::Therizinosaurus => -1.,
        _ => 1.,
    }
}

pub(super) fn lens_eye(species: Species) -> usize {
    usize::from(profile(species).lean > 0.)
}

/// The incoming message and two syllables of the answer drive both the
/// bubbles and the face. Keep both speakers visible even between turns.
pub(super) fn dialogue(species: Species, frame: &Frame) -> [f32; 2] {
    if frame.weight(State::Collaborating) == 0. {
        return [0., 0.];
    }
    if frame.still {
        return [0.65, 0.78];
    }
    let offset = species as usize as f32 * 0.21;
    let t = (frame.elapsed / (1.8 + period(species) * 0.19) + offset).fract();
    [
        beat(t, 0., 0.20, 0.49),
        beat(t, 0.46, 0.60, 0.72) + 0.84 * beat(t, 0.68, 0.81, 0.99),
    ]
}

/// Left and right eye X, eyelid radius, shared eye Y, lip X, Y and half-width.
pub(super) fn anchors(species: Species) -> [f32; 7] {
    use Species::*;
    match species {
        Rex => [98.2, 215.8, 30.5, 166., 157., 232., 48.],
        Stegosaurus => [96., 218., 29.6, 175.5, 157., 242., 35.],
        Ankylosaurus => [96., 218., 23.5, 191., 157., 235., 37.],
        Brachiosaurus => [105., 209., 25.3, 158., 157., 246., 38.],
        Triceratops => [105.5, 208.5, 28.5, 196., 157., 259., 27.],
        Carnotaurus => [98., 216., 30., 151., 157., 217., 55.],
        Raptor => [98., 216., 27., 178., 157., 245., 53.],
        Parasaurolophus => [100., 214., 26., 179., 159., 235., 39.],
        Spinosaurus => [103., 211., 27.2, 172., 157., 246., 52.],
        Dilophosaurus => [94., 220., 29.5, 174., 157., 244., 46.],
        Pachycephalosaurus => [98., 216., 29.5, 170.5, 157., 238., 36.],
        Styracosaurus => [103.5, 210.5, 26.2, 175., 157., 237., 26.],
        Oviraptor => [98., 216., 33., 170., 158., 229., 40.],
        Amargasaurus => [96., 218., 28., 157., 157., 263., 45.],
        Therizinosaurus => [101., 213., 30.5, 188., 157., 242., 36.],
        Corythosaurus => [100., 214., 27., 165., 160., 228., 40.],
    }
}

// The tuning tables follow the same manifest order as Species::ALL.
const STUDY_SMILE: [f32; Species::ALL.len()] = [
    0.88, 0.73, 0.83, 0., 0.84, 0.91, 0.75, 0.67, 0.86, 0.78, 0.76, 0.72, 0.78, 0., 0.62, 0.83,
];
const THOUGHT_SMILE: [f32; Species::ALL.len()] = [
    0.75, 0.67, 0., 0., 0.80, 0.90, 0.61, 0.61, 0.85, 0.68, 0., 0.77, 0., 0., 0.64, 0.,
];
const WAITING_GAZE: [f32; Species::ALL.len()] = [
    1., 0., -1., -1., 1., 1., 1., 1., 1., 1., 0., -0.3, 1., 1., 1., 1.,
];
const HINGE_Y: [f32; Species::ALL.len()] = [
    225., 215., 224., 222., 238., 212., 218., 231., 219., 224., 213., 216., 210., 229., 220., 222.,
];

pub(super) fn thought_smile(species: Species) -> f32 {
    THOUGHT_SMILE[species as usize]
}

pub(super) fn beak_tip(species: Species) -> f32 {
    match species {
        Species::Stegosaurus => 245.,
        Species::Triceratops => 265.,
        Species::Styracosaurus => 242.,
        Species::Therizinosaurus => 252.,
        _ => 0.,
    }
}

pub(super) fn ease(t: f32) -> f32 {
    let u = t.clamp(0., 1.);
    u * u * (3. - 2. * u)
}

pub(super) fn beat(t: f32, start: f32, peak: f32, stop: f32) -> f32 {
    ease((t - start) / (peak - start)) * ease((stop - t) / (stop - peak))
}

/// The clocks and interrupted blend for one independently animated portrait.
#[derive(Clone, Debug, Default)]
pub struct Motion {
    active: Option<State>,
    elapsed: f64,
    writing_started: f64,
    since: f32,
    gesture_time: f32,
    blocked_time: f32,
    source: [f32; 11],
    weights: [f32; 11],
}

impl Motion {
    /// Advance by the time since the previous frame. The first sample and
    /// reduced-motion samples go straight to the requested activity.
    pub fn advance(&mut self, state: State, delta_seconds: f32, still: bool) -> Frame {
        let initial = self.active.is_none();
        if self.active != Some(state) {
            self.source = self.weights;
            self.since = 0.;
            self.active = Some(state);
            match state {
                State::Blocked => self.blocked_time = 0.,
                // Keep tracing if another activity only briefly interrupted the stroke.
                State::Writing if self.weights[State::Writing as usize] == 0. => {
                    self.writing_started = self.elapsed;
                }
                State::Done | State::Hello | State::Focused => self.gesture_time = 0.,
                _ => {}
            }
        }
        let dt = if delta_seconds.is_finite() {
            delta_seconds.max(0.)
        } else {
            0.
        };
        self.since += dt;
        self.gesture_time += dt;
        self.blocked_time += dt;
        if !still {
            self.elapsed += f64::from(dt);
        }
        let duration = match state {
            State::Thinking | State::Reading => 0.43,
            State::Searching | State::Collaborating => 0.28,
            _ => 0.32,
        };
        if initial || still {
            self.since = self.since.max(duration);
        }
        let blend = ease(self.since / duration);
        self.weights = self.source.map(|weight| weight * (1. - blend));
        self.weights[state as usize] += blend;
        Frame {
            weights: self.weights,
            elapsed: if still { 0. } else { self.elapsed as f32 },
            gesture_time: self.gesture_time,
            blocked_time: self.blocked_time,
            writing_time: (self.elapsed - self.writing_started) as f32,
            still,
        }
    }

    /// Whether the face has come to rest: it ends in the pose of [`Frame::still`] and needs no
    /// further frame until the next activity.
    pub fn settled(&self) -> bool {
        self.active == Some(State::Rest) && self.weights[State::Rest as usize] == 1.
    }
}

fn place([x, y]: [f32; 2], [tx, ty]: [f32; 2], angle: f32, [sx, sy]: [f32; 2]) -> Transform {
    let (s, c) = angle.sin_cos();
    Transform::from_row(c * sx, s * sx, -s * sy, c * sy, tx, ty).pre_translate(-x, -y)
}

/// The iris counteracts the vertical compression of its parent's clip. Once
/// the lid becomes an ink stroke, hide the entire eye including the iris.
fn eye(pivot: f32, blink: f32, gx: f32, gy: f32) -> (Transform, Transform, f32) {
    let open = (1. - 1.36 * blink).max(0.0001);
    let iris = 1. / open.max(0.14);
    let gaze = Transform::from_row(1., 0., 0., iris, gx, pivot * (1. - iris) + gy);
    if blink < 0.666 {
        let eye = Transform::from_row(1., 0., 0., open, 0., pivot * (1. - open) + 2. * blink);
        (eye, gaze, 0.)
    } else {
        let ink = 0.56 + 0.44 * ease((blink - 0.666) / 0.165);
        (Transform::from_scale(0., 0.), gaze, ink)
    }
}

fn mouth(species: Species, frame: &Frame, reaction: f32, lip_seal: f32) -> (Transform, f32) {
    let [_, think, read, write, wait, block, _, _, focused, search, _] = frame.weights;
    let study = STUDY_SMILE[species as usize];
    let seal = (think * (1. - thought_smile(species))
        + read * (1. - study)
        + write * (1. - 0.86 * study)
        + wait
        + block
        + focused
        + search * (1. - 0.6 * study)
        + lip_seal)
        .clamp(0., 1.);
    let tip = beak_tip(species);
    let hinge = HINGE_Y[species as usize];
    // A pointed bill exposes the corners of the smile well above the tip.
    // Only draw a second lip below that tip after the smile has closed.
    const BILL_CLOSED: f32 = 0.74;
    let ink = if tip > 0. {
        ease((seal - BILL_CLOSED) / (1. - BILL_CLOSED))
    } else {
        ease((seal - 0.76) / 0.16)
    };
    if seal >= 0.94 || (tip > 0. && seal >= BILL_CLOSED) {
        return (Transform::from_scale(0., 0.), ink);
    }
    let mut aperture = ((1. - seal / 0.94) + reaction).max(0.001);
    if tip > 0. {
        // Keep the edges of a tapered bill seated as it closes behind the tip.
        let depth = match species {
            Species::Stegosaurus | Species::Therizinosaurus => 60.,
            _ => 51.,
        };
        let minimum = (tip - hinge) / depth;
        aperture = minimum + (1. - minimum) * aperture - 0.12 * ease((seal - 0.49) / 0.25);
    }
    let smile = if aperture < 0.01 {
        Transform::from_scale(0., 0.)
    } else {
        Transform::from_row(1., 0., 0., aperture, 0., hinge * (1. - aperture))
    };
    (smile, ink)
}

/// Adjust the neutral rig in its own units. Positive lid values narrow the
/// opening. A value of one uses the same ink stroke as a complete blink.
struct RestFace {
    lids: [f32; 2],
    brow_y: [f32; 2],
    brow_angle: [f32; 2],
    gaze: [f32; 2],
    seal: f32,
}

fn rest_face(expression: Expression) -> RestFace {
    use Expression::*;
    let (lids, brow_y, brow_angle, gaze, seal) = match expression {
        Happy => ([0.; 2], [0.; 2], [0.; 2], [0.; 2], 0.),
        Neutral => ([0.08; 2], [3.; 2], [-0.1, 0.1], [0.; 2], 1.),
        Attentive => ([-0.04; 2], [-5.; 2], [0.08, -0.08], [0., -3.], 0.37),
        Surprised => ([-0.09; 2], [-9.; 2], [-0.13, 0.13], [0., -4.], 1.),
        Excited => ([-0.05; 2], [-6.; 2], [-0.24, 0.24], [0., -5.], 0.),
        Laughing => ([1.; 2], [1.; 2], [-0.16, 0.16], [0.; 2], 0.),
        Angry => ([0.25; 2], [8.; 2], [0.55, -0.55], [0., 2.], 1.),
        Sad => ([0.19; 2], [2.; 2], [-0.59, 0.59], [0., 8.], 1.),
        Scared => ([-0.05; 2], [-5.; 2], [-0.5, 0.5], [-5., -4.], 1.),
        Suspicious => ([0.18, 0.46], [-4., 9.], [0.12, -0.41], [8., 0.], 1.),
        Confused => ([0.32, 0.], [8., -8.], [0.36, 0.31], [-5., -4.], 1.),
        Curious => ([0., 0.16], [-8., 4.], [-0.27, -0.14], [6., -6.], 0.29),
        Proud => ([1.; 2], [-4.; 2], [0.26, -0.26], [0.; 2], 1.),
        Shy => ([0.18; 2], [2.; 2], [-0.34, 0.34], [8., 9.], 0.43),
        Unimpressed => ([0.43; 2], [9.; 2], [-0.08, 0.08], [0., -6.], 1.),
        Sleepy => ([1.; 2], [8.; 2], [-0.26, 0.26], [0.; 2], 1.),
        Focused => ([0.11; 2], [4.; 2], [0.36, -0.36], [0., 6.], 1.),
    };
    RestFace {
        lids,
        brow_y,
        brow_angle,
        gaze,
        seal,
    }
}

pub(super) fn styled_pose(
    species: Species,
    frame: &Frame,
    gallery: bool,
    expression: Expression,
) -> Transforms {
    use Gesture::*;
    use Species::*;
    let p = profile(species);
    // The phase offsets in the artboard use one-based species IDs.
    let id = (species as usize + 1) as f32;
    let [
        rest,
        think,
        read,
        write,
        wait,
        block,
        done,
        hello,
        concentrating,
        search,
        chat,
    ] = frame.weights;
    // The original SVG is the Happy face. Other saved expressions recede
    // with the rest weight, including when an activity is interrupted.
    let rest_expression = (rest > 0. && expression != Expression::Happy).then_some(expression);
    let face = rest_face(rest_expression.unwrap_or(Expression::Happy));
    let t = if frame.still { 0. } else { frame.elapsed };
    // Breathing and blinking fade out as a face comes to rest, so it stops without a jump. The
    // gallery shows faces on their own, and there they always live.
    let alive = match (frame.still, gallery) {
        (true, _) => 0.,
        (false, true) => 1.,
        (false, false) => 1. - rest,
    };
    let side = p.lean.signum();
    let thought_side = bubble_side(species);
    let cycle = |period: f32| {
        if gallery {
            16. / (16. / period).round()
        } else {
            period
        }
    };
    let phase = t / cycle(p.period) + id * 0.376;
    let a = phase * TAU;
    let wave = a.sin();
    let bob = (a - 0.51).sin();
    let glance =
        (ease((phase.fract() - 0.44) / 0.039) - ease((phase.fract() - 0.59) / 0.06)) * alive;
    let interval = cycle(p.period * 0.8 + 0.63);
    let delay = if matches!(species, Triceratops | Therizinosaurus) {
        0.55
    } else {
        0.
    };
    let blink_t = (t + id * 0.813 + delay) % interval;
    let mut blink = beat(blink_t, 0.1, 0.18, 0.31) * alive;
    if p.gesture == Dart || species == Rex {
        blink += beat(blink_t, 0.38, 0.456, 0.567) * alive;
    }

    let mut dx = 1.35 * wave * alive;
    let mut dy = 2.8 * bob * alive;
    let mut angle = 0.018 * p.lean * wave * alive;
    let mut squash = 0.009 * bob * alive;
    let mut gx = 5.4 * glance * side * rest;
    let mut gy = -1.1 * glance;
    let mut brows = 0.9 * wave * alive;
    let mut crest_angle = 0.;

    // A thought can be a double take, a chin tuck or a long look up.
    let mut tilt = 0.137 * p.lean;
    let searching = (a * 0.79 + 0.61).sin();
    let ask = match p.gesture {
        Dart => {
            1. - 1.7 * (ease((phase.fract() - 0.39) / 0.07) - ease((phase.fract() - 0.73) / 0.11))
        }
        Rock => {
            crest_angle = -0.023 * (a - 0.4).sin() * think;
            0.42 + 0.86 * searching
        }
        Nod => {
            dy += think * (4. + 4. * (2. * a).cos());
            tilt *= 0.44;
            1.
        }
        Reach => {
            dy -= think * (6. + 4. * searching);
            dx += think * 6. * wave;
            1.
        }
        Spring => 0.86 + 0.26 * (a * 1.7).sin(),
    };
    angle += think * tilt * ask;
    gx += think * thought_side * (7.8 + 1.9 * ask);
    gy -= think * 8.4;
    let mut arch = think * 5.6 * side + wait * 3.6;

    // Read across a line and return. When writing, follow the actual tip,
    // including its flight back to the beginning of the next line.
    let work = read + write;
    let scan = (t + 0.127 * id) % 1.53;
    let track = ease(scan / 1.26) - ease((scan - 1.29) / 0.24);
    gx += read * (track * 13. - 6.5);
    gy += 12.6 * work;
    dx += read * 3. * (track - 0.5);
    dy += 4.1 * read;
    angle += read * (track - 0.5) * 0.068;
    let mut pencil = (write > 0.).then(|| Pencil::sample(frame, p.period));
    if let Some(pen) = &mut pencil {
        let [x, y] = pen.tip;
        // Keep the pink eraser clear of the low beak at the left margin.
        if species == Triceratops {
            pen.angle += 10. * ease((215. - x) / 47.);
        }
        gx += write * (x - 192.) * 0.125;
        gy += write * (y - 350.) * 0.09;
        dx += write * (x - 214.) * 0.043;
        dy += write * (-3.5 + 0.07 * (y - 350.));
        angle += write * (0.052 * p.lean + 0.00051 * (x - 214.));
    }
    brows += 3.2 * work;

    // Inspect one spot, sweep across, then lean in to check the second.
    // The magnifier follows the same pupil, with the chin a beat behind.
    if search > 0. {
        let scan = (t / (1.7 + 0.15 * p.period) + id * 0.31).fract();
        let sweep = |u| 2. * (ease((u - 0.09) / 0.31) - ease((u - 0.62) / 0.32)) - 1.;
        let lean = sweep(scan - 0.045);
        let inspect = beat(scan, 0.32, 0.50, 0.73);
        gx += search * (10. * sweep(scan) + 1.5 * side);
        gy += search * (3. + 5. * inspect);
        dx += search * (10. * lean - 5. * side);
        dy += search * (7. * inspect - 3.);
        angle += search * (0.075 * side + 0.072 * lean);
        arch += search * 8. * side;
        brows -= search * 3.;
    }

    let [listen, reply] = dialogue(species, frame);
    dx += chat * thought_side * (5. * listen - 4. * reply);
    dy += chat * (7. * listen - 6. * reply);
    angle += chat * p.lean * (0.13 * listen - 0.06 * reply);
    gx += chat * thought_side * (3. + 8. * listen);
    gy -= chat * (2. + 7. * listen);
    brows -= chat * (3. + 4. * reply);
    arch += chat * 4. * listen * side;

    let blocked = frame.blocked_time;
    let shake = if frame.still || block <= 0.6 {
        0.
    } else {
        (14. * blocked).sin() * (-2.7 * blocked).exp() * ease((block - 0.6) / 0.4)
    };
    // Waiting peeks up to one side. Concentration lowers the chin and
    // keeps the eyes directed at the work surface, even at chip size.
    angle += wait * side * (0.129 + 0.029 * wave) + block * 0.085 * shake;
    dx += wait * side * (6. + 2. * bob);
    dy += 8. * concentrating - 4. * wait;
    squash += 0.032 * concentrating;
    dx += block * 25. * shake;
    dy += block * 5.6;
    gy -= block * 6.5 + wait * (7.3 + 1.9 * wave);
    gx += wait * WAITING_GAZE[species as usize] * (11. + 2.8 * wave) + block * side * 5.5;
    blink += wait
        * (1. - blink)
        * if matches!(species, Brachiosaurus | Carnotaurus) {
            0.23
        } else {
            0.035
        };
    brows += block * 3.3 - wait * 3.5;

    // The same species-specific gesture is subtle at rest, more deliberate
    // during a thought and strongest on the first bounce after finishing.
    let accent = (0.52 * rest + 0.84 * think) * alive;
    let mut lead = accent * beat(phase.fract(), 0.41, 0.53, 0.69);
    let mut echo = accent * beat(phase.fract(), 0.56, 0.69, 0.87);

    // A one-shot reaction with anticipation, a lift and a smaller rebound.
    let action = hello + done;
    let mut wink = 0.;
    let mut reaction = 0.;
    if action > 0. {
        let u = if frame.still {
            if hello > 0. { 0.49 } else { 0.426 }
        } else {
            (frame.gesture_time - (id % 4.) * 0.034).max(0.) * (4.1 / p.period).powf(0.56)
        };
        let prep = beat(u, 0., 0.17, 0.32);
        let up = beat(u, 0.17, 0.42, 0.70);
        let settle = beat(u, 0.45, 0.70, 0.96);
        let rebound = beat(u, 0.71, 0.89, 1.19);
        let cheer = up + rebound * 0.24;
        lead += done * up;
        echo += done * settle;
        match p.gesture {
            Nod => {
                dy += done * (10. * beat(u, 0.38, 0.60, 0.82) + 4. * beat(u, 0.83, 0.96, 1.13));
                angle -= done * p.lean * 0.097 * up;
            }
            Spring => {
                dy -= done * p.lift * 0.51 * rebound;
                angle += done * p.lean * 0.14 * (up - settle * 0.55);
            }
            Dart => {
                dx += done * side * 13. * (up - prep * 0.52);
                wink = done * beat(u, 0.21, 0.445, 0.83);
            }
            Rock => angle += done * p.lean * (up - settle * 0.72 + rebound * 0.28) * 0.211,
            Reach => {
                dy -= done * 4. * beat(u, 0.18, 0.56, 1.11);
                angle += done * p.lean * 0.134 * beat(u, 0.16, 0.59, 1.18);
            }
        }
        dy += action * (6. * prep - p.lift * cheer + 4.5 * settle);
        angle += hello * p.lean * (0.17 * up - 0.115 * settle + 0.046 * rebound);
        squash += action * (0.038 * prep - 0.027 * up + 0.027 * settle - 0.008 * rebound);
        brows -= action * (5.1 * cheer - 2. * prep);
        wink += hello * beat(u, 0.36, 0.49, 0.68);
        blink *= 1. - action * beat(u, 0.05, 0.27, 1.05);
        if p.gesture != Dart {
            blink = blink.max(done * beat(u, 0.21, 0.424, 0.86));
        }
        reaction = action * (0.068 * up - 0.09 * prep);
        crest_angle += 0.044 * p.lean * action * (settle - up);
    }

    match species {
        Rex => {
            crest_angle += 0.19 * lead - 0.12 * echo;
            brows -= 6. * lead;
        }
        Stegosaurus => {
            dx -= 10. * (lead - echo);
            angle += 0.12 * (lead - echo);
        }
        Ankylosaurus => {
            squash += 0.052 * lead - 0.018 * echo;
            dy += 6. * lead;
        }
        Brachiosaurus => {
            squash -= 0.046 * lead;
            angle -= 0.12 * echo;
        }
        Triceratops => {
            angle += 0.14 * lead - 0.085 * echo;
            arch += 6. * lead;
        }
        Carnotaurus => {
            dx -= 11. * lead;
            squash += 0.043 * echo;
        }
        Raptor => {
            gx += 8. * echo;
            angle -= 0.18 * lead - 0.09 * echo;
        }
        Parasaurolophus => {
            crest_angle += 0.11 * echo - 0.08 * lead;
            dy -= 8. * lead;
        }
        Spinosaurus => {
            dx -= 15. * echo;
            angle += 0.15 * echo;
        }
        Dilophosaurus => {
            crest_angle += 0.095 * (lead - echo);
            squash -= 0.035 * echo;
        }
        Pachycephalosaurus => {
            dy -= 9. * lead;
            squash += 0.036 * echo;
        }
        Styracosaurus => {
            brows += 5. * lead;
            dy += 10. * lead - 5. * echo;
        }
        Oviraptor => {
            dy -= 15. * echo;
            angle -= 0.19 * echo;
        }
        Amargasaurus => {
            dx += 13. * lead - 6. * echo;
            angle -= 0.15 * lead;
        }
        Therizinosaurus => {
            arch -= 8. * lead;
            crest_angle += 0.13 * echo;
            angle += 0.15 * lead;
        }
        Corythosaurus => {
            dy += 8. * echo;
            angle -= 0.14 * lead - 0.05 * echo;
        }
    }

    let inset = if matches!(species, Carnotaurus | Styracosaurus | Triceratops) {
        0.21
    } else {
        0.152
    };
    let bubbles = think + chat;
    let room = 1.116 - inset * bubbles - 0.091 * work - 0.059 * action - 0.08 * search;
    if let Some(expression) = rest_expression {
        angle += rest
            * match expression {
                Expression::Curious => 0.105,
                Expression::Confused => -0.12,
                Expression::Shy | Expression::Sleepy => 0.085,
                _ => 0.,
            };
    }
    let head = place(
        [157., 157.],
        [
            192. + dx - 15. * thought_side * bubbles,
            192. + dy + 23. * bubbles - 17. * work,
        ],
        angle,
        [room * (1. + squash * 0.66), room * (1. - squash)],
    );
    let crest = match species {
        Rex | Raptor | Parasaurolophus | Dilophosaurus | Therizinosaurus => {
            place([157., 116.], [157., 116.], crest_angle, [1., 1.])
        }
        _ => Transform::identity(),
    };

    // Eyes lead the turn and the jaw follows a fraction of their travel.
    gy += concentrating * 9.5;
    gx += concentrating * 3.2 * (a * 1.9).sin();
    gx += rest * face.gaze[0];
    gy += rest * face.gaze[1];
    let focused = (concentrating + write * 0.8 + read * 0.25).min(1.);
    let tilt_brow = 0.36 * focused - block * 0.61 - 0.26 * think - 0.19 * wait;
    let (look_x, look_y) = match species {
        Raptor | Therizinosaurus => (gx * 0.60, gy * 0.56),
        _ => (gx * 0.88, gy),
    };
    blink += (1. - blink) * 0.095 * focused;
    let mut closing = blink.max(wink);
    blink += (1. - blink) * rest * face.lids[0];
    closing += (1. - closing) * rest * face.lids[1];
    let lens = lens_eye(species);
    if lens == 1 {
        blink += (1. - blink) * 0.33 * search;
    } else {
        closing += (1. - closing) * 0.33 * search;
    }
    let [xl, xr, _, pivot, ..] = anchors(species);
    let (eye_l, gaze_l, lid_l) = eye(pivot, blink, look_x, look_y);
    let (eye_r, gaze_r, lid_r) = eye(pivot, closing, look_x, look_y);
    let mut eyes = [eye_l, eye_r];
    if search > 0. {
        let center = [[xl, xr][lens], pivot];
        let magnify = place(center, center, 0., [1. + 0.14 * search; 2]);
        eyes[lens] = magnify.pre_concat(eyes[lens]);
    }
    let y = pivot - 48.;
    let by = y + brows * 0.75 + 2. * focused - block * 6. - wait * 2.2;
    let brow_l = place(
        [xl, y],
        [xl, by + arch + 3. * blink + rest * face.brow_y[0]],
        tilt_brow + think * 0.16 * side + rest * face.brow_angle[0],
        [1., 1.],
    );
    let brow_r = place(
        [xr, y],
        [xr, by - arch + 3. * closing + rest * face.brow_y[1]],
        -tilt_brow + think * 0.16 * side + rest * face.brow_angle[1],
        [1., 1.],
    );
    let lid_arch = match rest_expression {
        Some(Expression::Proud | Expression::Laughing) => rest,
        Some(Expression::Sleepy) => -0.68 * rest,
        _ => 0.,
    };
    let grin = match rest_expression {
        Some(Expression::Excited | Expression::Laughing) => 0.068 * rest,
        _ => 0.,
    };
    // Amargasaurus's muzzle covers the entire smile when compressed. Its
    // replies use the same lip stroke as its reading and thinking poses.
    let lip_seal = if species == Amargasaurus {
        chat + if face.seal > 0. { rest } else { 0. }
    } else {
        rest * face.seal + chat * (1. - reply)
    };
    let (smile, seal) = mouth(species, frame, reaction + grin, lip_seal);
    Transforms {
        pencil,
        head,
        crest,
        eyes,
        gaze: [gaze_l, gaze_r],
        brows: [brow_l, brow_r],
        jaw: Transform::from_translate(look_x * 0.30, look_y * 0.18 + bob * alive),
        smile,
        lids: [lid_l, lid_r],
        seal,
        arch: (action + lid_arch).min(1.),
        rest_expression,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(species: Species, frame: &Frame, gallery: bool) -> Transforms {
        styled_pose(species, frame, gallery, Expression::Happy)
    }

    #[test]
    fn pointed_bills_only_show_one_mouth_during_recovery() {
        for species in Species::ALL.into_iter().filter(|s| beak_tip(*s) > 0.) {
            let mut motion = Motion::default();
            motion.advance(State::Blocked, 0., false);
            for _ in 0..24 {
                let frame = motion.advance(State::Done, 1. / 60., false);
                let rig = pose(species, &frame, false);
                assert!(rig.smile.sy == 0. || rig.seal == 0., "{species:?}");
            }
        }
    }

    #[test]
    fn saved_faces_are_distinct_at_rest_and_yield_to_activity() {
        use crate::portrait::Appearance;
        for species in [Species::Rex, Species::Styracosaurus] {
            let mut avatar = Appearance::new(species);
            let resting = Frame::still(State::Rest);
            let blocked = Frame::still(State::Blocked);
            let active = avatar.render(&blocked, 48, None);
            let mut portraits = std::collections::HashSet::new();
            for expression in Expression::ALL {
                avatar.expression = expression;
                assert!(
                    portraits.insert(avatar.render(&resting, 48, None)),
                    "{species:?} {expression:?}"
                );
                assert!(avatar.render(&blocked, 48, None) == active);
            }
        }
    }

    #[test]
    fn saved_lids_ease_out_with_the_rest_weight() {
        let mut motion = Motion::default();
        let aperture =
            |frame: Frame| styled_pose(Species::Rex, &frame, false, Expression::Sleepy).eyes[0].sy;
        let start = aperture(motion.advance(State::Rest, 0., false));
        let mid = aperture(motion.advance(State::Reading, 0.215, false));
        let end = aperture(motion.advance(State::Reading, 0.215, false));
        assert_eq!(start, 0.);
        assert!(start < mid && mid < end);
    }

    #[test]
    fn both_eyes_follow_the_search_across_the_face() {
        for species in Species::ALL {
            let mut clock = Motion::default();
            let mut left = false;
            let mut right = false;
            for _ in 0..32 {
                let frame = clock.advance(State::Searching, 0.1, false);
                let pose = pose(species, &frame, false);
                if pose.eyes.iter().all(Transform::is_valid) {
                    left |= pose.gaze.iter().all(|gaze| gaze.tx < -3.);
                    right |= pose.gaze.iter().all(|gaze| gaze.tx > 3.);
                }
            }
            assert!(left && right, "{species:?} did not look both ways");
        }
    }

    #[test]
    fn reduced_motion_freezes_activity_cues_after_an_interruption() {
        use crate::portrait::Appearance;
        let mut clock = Motion::default();
        for state in [State::Searching, State::Collaborating, State::Writing] {
            clock.advance(State::Thinking, 2.4, false);
            clock.advance(state, 0.14, false);
            let still = clock.advance(state, 0., true);
            for species in Species::ALL {
                let mut avatar = Appearance::new(species);
                avatar.expression = Expression::Sleepy;
                assert!(
                    avatar.render(&still, 68, None)
                        == Appearance::new(species).render(&Frame::still(state), 68, None),
                    "{species:?} {state:?}"
                );
            }
        }
    }

    #[test]
    fn resume_a_visible_stroke_but_start_fresh_after_the_pencil_is_gone() {
        let pen = |frame: Frame| pose(Species::Rex, &frame, false).pencil.unwrap();
        let mut motion = Motion::default();
        motion.advance(State::Writing, 1.25, false);
        let fading = pen(motion.advance(State::Thinking, 0.12, false));
        let resumed = pen(motion.advance(State::Writing, 0., false));
        assert_eq!(resumed.tip, fading.tip);
        assert_eq!(resumed.opacity, 1.);
        motion.advance(State::Reading, 3., false);
        let fresh = pen(motion.advance(State::Writing, 0.21, false));
        assert_eq!(fresh.opacity, 0.);
        assert!(fresh.tip[0] < resumed.tip[0] - 60.);
    }

    #[test]
    fn an_interruption_blends_from_the_visible_mix() {
        let mut motion = Motion::default();
        motion.advance(State::Rest, 0., false);
        let halfway = motion.advance(State::Thinking, 0.215, false);
        let start = motion.advance(State::Writing, 0., false);
        assert_eq!(start.weights, halfway.weights);
        let next = motion.advance(State::Writing, 0.16, false);
        assert_eq!(
            next.weights,
            [0.25, 0.25, 0., 0.5, 0., 0., 0., 0., 0., 0., 0.]
        );
        let still = motion.advance(State::Reading, 1., true);
        assert_eq!(still.weights[State::Reading as usize], 1.);
        let resumed = motion.advance(State::Reading, 0., false);
        assert_eq!(resumed.weights, still.weights);
        assert_eq!(resumed.elapsed, next.elapsed);
    }

    #[test]
    fn one_shot_clocks_restart_independently_on_entry() {
        let mut motion = Motion::default();
        motion.advance(State::Rest, 2., false);
        motion.advance(State::Blocked, 0.25, false);
        let done = motion.advance(State::Done, 0.125, false);
        assert_eq!((done.blocked_time, done.gesture_time), (0.375, 0.125));
        let held = motion.advance(State::Done, 1., false);
        assert_eq!(held.gesture_time, 1.125);
        let blocked = motion.advance(State::Blocked, 0., false);
        assert_eq!((blocked.blocked_time, blocked.gesture_time), (0., 1.125));
    }

    #[test]
    fn representative_poses_substitute_strokes_for_closed_features() {
        let mut motion = Motion::default();
        let hello = motion.advance(State::Hello, 0., true);
        let done = motion.advance(State::Done, 0., true);
        let waiting = motion.advance(State::Waiting, 0., true);
        for species in Species::ALL {
            let wink = pose(species, &hello, false);
            assert_eq!(wink.lids, [0., 1.]);
            assert!(wink.eyes[0].is_valid() && !wink.eyes[1].is_valid());
            let closed = pose(species, &waiting, false);
            assert!(!closed.smile.is_valid());
            assert_eq!(closed.seal, 1.);
        }
        assert_eq!(pose(Species::Raptor, &done, false).lids, [0., 1.]);
        assert_eq!(pose(Species::Rex, &done, false).lids, [1., 1.]);
    }

    #[test]
    fn gallery_rest_loops_after_sixteen_seconds() {
        let mut motion = Motion::default();
        let start = motion.advance(State::Rest, 0., false);
        let end = motion.advance(State::Rest, 16., false);
        for species in Species::ALL {
            let first = pose(species, &start, true);
            let last = pose(species, &end, true);
            assert!((first.head.tx - last.head.tx).abs() < 0.001);
            assert!((first.head.ty - last.head.ty).abs() < 0.001);
            assert!((first.eyes[0].sy - last.eyes[0].sy).abs() < 0.001);
        }
        let [start, end] = [1., 16.].map(|dt| motion.advance(State::Thinking, dt, false));
        assert_ne!(
            pose(Species::Rex, &start, false).head,
            pose(Species::Rex, &end, false).head
        );
    }

    #[test]
    fn a_face_eases_into_its_still_pose() {
        use crate::portrait::Appearance;
        let still = Frame::still(State::Rest);
        for species in Species::ALL {
            let face = Appearance::new(species);
            let mut motion = Motion::default();
            motion.advance(State::Hello, 0., false);
            let mut last = motion.advance(State::Hello, 7.3, false);
            assert!(!motion.settled());
            let mut frames = 0;
            while !motion.settled() {
                last = motion.advance(State::Rest, 1. / 60., false);
                frames += 1;
                assert!(frames < 30, "{species:?} never settles");
            }
            let drawn = face.render(&last, 48, None);
            assert!(drawn == face.render(&still, 48, None), "{species:?} jumps");
        }
    }
}
