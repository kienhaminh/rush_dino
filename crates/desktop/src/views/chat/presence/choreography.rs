//! Timed acting for thinking loops and one-shot reactions. Each beat shares
//! the same clock for expression, eyes and head, including mid-fade reversals.
use std::time::Duration;

use super::{AvatarPose, BotAvatarExpression as Face, Motion, smoothstep};
use crate::views::chat::avatar::BotAvatarShape as Species;

struct Key {
    ms: u16,
    face: Face,
    // Roll, pitch and yaw in degrees. Negative yaw turns towards the viewer.
    head: [i8; 3],
    // Lateral weight transfer (% of width) and vertical travel in logical px.
    travel: [i8; 2],
    gaze: [i8; 2],
}

const fn at(ms: u16, face: Face, head: [i8; 3], travel: [i8; 2], gaze: [i8; 2]) -> Key {
    Key {
        ms,
        face,
        head,
        travel,
        gaze,
    }
}

#[rustfmt::skip]
fn thinking(species: Species) -> &'static [Key] {
    use Face::*;
    use Species::*;
    match species {
        // Follow the thought upwards, then pull back to check the viewer.
        Rex => const { &[
            at(0, Curious, [-4, 0, -3], [0, 0], [8, -5]),
            at(740, Confused, [-11, -5, -9], [-3, -1], [29, -18]),
            at(1510, Attentive, [-8, -7, -8], [-2, -2], [24, -16]),
            at(2020, Surprised, [3, -4, -15], [1, -1], [0, 0]),
            at(2660, Focused, [2, 4, -12], [1, 1], [-12, 5]),
            at(3480, Curious, [-4, 0, -3], [0, 0], [8, -5]),
        ] },
        // Weigh the alternatives on opposite sides.
        Stegosaurus => const { &[
            at(0, Curious, [7, 1, -6], [3, 0], [-18, -9]),
            at(690, Shy, [11, 3, -1], [5, 1], [-23, -6]),
            at(1570, Attentive, [-8, -4, -12], [-4, -1], [25, -15]),
            at(2110, Curious, [-11, -3, -10], [-5, 0], [20, -12]),
            at(2790, Confused, [0, 2, -6], [0, 1], [-9, 1]),
            at(3280, Curious, [7, 1, -6], [3, 0], [-18, -9]),
        ] },
        // A low, deliberate tuck. The eyes lift before the heavy skull.
        Ankylosaurus => const { &[
            at(0, Focused, [0, 2, -10], [0, 1], [0, 4]),
            at(940, Suspicious, [-2, 8, -3], [0, 4], [-23, 10]),
            at(1680, Focused, [-3, 8, -3], [0, 4], [24, -16]),
            at(2570, Curious, [3, -6, -13], [1, -1], [25, -17]),
            at(3340, Attentive, [3, -5, -13], [1, 0], [12, -12]),
            at(4260, Focused, [0, 2, -10], [0, 1], [0, 4]),
        ] },
        // Search high in a long arc, extending the neck.
        Brachiosaurus => const { &[
            at(0, Attentive, [-5, 1, -1], [0, 1], [-14, -6]),
            at(1180, Curious, [-9, -4, -6], [-1, -2], [16, -17]),
            at(2440, Surprised, [6, -8, -14], [2, -4], [25, -19]),
            at(3290, Attentive, [10, -4, -10], [2, -2], [19, -14]),
            at(4230, Shy, [1, 3, -5], [0, 2], [-7, 6]),
            at(5080, Attentive, [-5, 1, -1], [0, 1], [-14, -6]),
        ] },
        // Plant the frill, then swing the horns from profile to head-on.
        Triceratops => const { &[
            at(0, Confused, [-4, 0, 3], [-2, 0], [-12, -9]),
            at(610, Focused, [-7, 6, 7], [-3, 3], [-22, 10]),
            at(1420, Curious, [4, -3, -15], [2, -1], [24, -14]),
            at(2160, Attentive, [4, -3, -15], [2, -1], [2, 0]),
            at(2950, Confused, [-4, 0, 3], [-2, 0], [-12, -9]),
        ] },
        // Count out two short nods, pause, lift an eyebrow.
        Carnotaurus => const { &[
            at(0, Focused, [2, -2, -9], [0, 0], [16, -13]),
            at(410, Neutral, [2, 6, -8], [0, 2], [0, 8]),
            at(730, Attentive, [0, -3, -10], [0, -1], [12, -9]),
            at(1110, Focused, [0, 5, -9], [0, 2], [0, 8]),
            at(1550, Suspicious, [-7, -2, -2], [-2, 0], [24, -12]),
            at(2350, Curious, [-6, -4, -3], [-2, -1], [23, -15]),
            at(2870, Focused, [2, -2, -9], [0, 0], [16, -13]),
        ] },
        // Quick double take with a held, steep head cock.
        Raptor => const { &[
            at(0, Suspicious, [-3, 3, 4], [-2, 1], [-19, 3]),
            at(430, Curious, [8, -3, -14], [3, -1], [27, -13]),
            at(870, Curious, [9, -3, -14], [3, -1], [23, -12]),
            at(1420, Confused, [-11, 2, 6], [-4, 1], [-22, 5]),
            at(1840, Focused, [-11, 2, 6], [-4, 1], [-20, 5]),
            at(2220, Attentive, [-4, -4, -5], [0, -1], [19, -14]),
            at(2640, Suspicious, [-3, 3, 4], [-2, 1], [-19, 3]),
        ] },
        // Trace a loop with the bill, mouthing the idea on the upbeats.
        Parasaurolophus => const { &[
            at(0, Attentive, [1, -3, -12], [2, -2], [20, -12]),
            at(670, Surprised, [-6, -1, -6], [-3, 0], [6, -8]),
            at(1650, Focused, [1, 6, 4], [-5, 2], [-20, 6]),
            at(2270, Confused, [8, 3, -6], [1, 1], [5, -7]),
            at(2850, Surprised, [6, -4, -15], [5, -1], [24, -16]),
            at(3680, Attentive, [1, -3, -12], [2, -2], [20, -12]),
        ] },
        // Survey the horizon, then inspect the idea close up.
        Spinosaurus => const { &[
            at(0, Attentive, [-3, 0, 2], [-1, 0], [-12, -3]),
            at(900, Curious, [5, -5, -8], [2, -2], [25, -15]),
            at(1900, Focused, [2, 4, -13], [1, 1], [8, 4]),
            at(2800, Suspicious, [-5, 2, 3], [-2, 1], [-20, 3]),
            at(3900, Attentive, [-3, 0, 2], [-1, 0], [-12, -3]),
        ] },
        // Lift both crests and tip the head as a question forms.
        Dilophosaurus => const { &[
            at(0, Curious, [3, 0, -5], [1, 0], [12, -8]),
            at(720, Surprised, [-7, -5, -12], [-2, -2], [23, -17]),
            at(1600, Confused, [8, 1, -3], [3, 1], [-15, -4]),
            at(2300, Shy, [5, 4, -8], [2, 2], [-9, 4]),
            at(3300, Curious, [3, 0, -5], [1, 0], [12, -8]),
        ] },
        // A steady, studious downward glance and careful lift.
        Pachycephalosaurus => const { &[
            at(0, Focused, [1, 3, -6], [0, 1], [0, 4]),
            at(950, Unimpressed, [-2, 7, -2], [-1, 3], [-18, 8]),
            at(1900, Confused, [4, 2, -9], [1, 1], [20, -11]),
            at(2800, Attentive, [0, -5, -12], [0, -1], [18, -15]),
            at(4100, Focused, [1, 3, -6], [0, 1], [0, 4]),
        ] },
        // Lead with the frill, then turn to consider the viewer.
        Styracosaurus => const { &[
            at(0, Suspicious, [-5, 1, 4], [-2, 1], [-16, 0]),
            at(780, Focused, [-8, 5, 2], [-3, 2], [-18, 6]),
            at(1650, Surprised, [4, -5, -14], [2, -2], [24, -16]),
            at(2550, Curious, [6, -2, -12], [2, -1], [12, -8]),
            at(3500, Suspicious, [-5, 1, 4], [-2, 1], [-16, 0]),
        ] },
        // Small inquisitive glances, with a pause to weigh the idea.
        Oviraptor => const { &[
            at(0, Shy, [5, 2, -4], [2, 1], [-12, 2]),
            at(620, Curious, [-7, -4, -12], [-2, -1], [26, -14]),
            at(1320, Attentive, [-7, -4, -12], [-2, -1], [18, -13]),
            at(2150, Suspicious, [7, 3, 2], [3, 1], [-21, 4]),
            at(3100, Shy, [5, 2, -4], [2, 1], [-12, 2]),
        ] },
        // Sweep the long neck gently through a wide upward arc.
        Amargasaurus => const { &[
            at(0, Shy, [-4, 2, -2], [-1, 1], [-11, 3]),
            at(1250, Curious, [-8, -3, -7], [-2, -1], [18, -15]),
            at(2400, Attentive, [8, -7, -12], [2, -3], [23, -18]),
            at(3350, Confused, [5, 0, -9], [1, 0], [-6, -4]),
            at(4700, Shy, [-4, 2, -2], [-1, 1], [-11, 3]),
        ] },
        // A measured side-to-side inspection with a thoughtful pause.
        Therizinosaurus => const { &[
            at(0, Unimpressed, [0, 2, -5], [0, 1], [-16, 3]),
            at(840, Curious, [8, -3, -12], [3, -1], [23, -14]),
            at(1650, Focused, [3, 3, -10], [1, 1], [4, 5]),
            at(2550, Confused, [-8, -1, -2], [-3, 0], [-18, -6]),
            at(3700, Unimpressed, [0, 2, -5], [0, 1], [-16, 3]),
        ] },
        // A soft listening tilt, then a lifted, open question.
        Corythosaurus => const { &[
            at(0, Attentive, [5, 0, -8], [2, 0], [-12, -7]),
            at(790, Shy, [9, 3, -3], [3, 1], [-18, 3]),
            at(1680, Surprised, [-5, -6, -13], [-2, -2], [21, -17]),
            at(2530, Curious, [-7, -3, -11], [-3, -1], [16, -12]),
            at(3600, Attentive, [5, 0, -8], [2, 0], [-12, -7]),
        ] },
    }
}

#[rustfmt::skip]
fn celebration(species: Species) -> &'static [Key] {
    use Face::*;
    use Species::*;
    match species {
        // Crouch, spring, land and rebound.
        Rex => const { &[
            at(0, Happy, [0, 0, 0], [0, 0], [0, 0]),
            at(320, Excited, [-4, 4, -6], [-1, 2], [5, -7]),
            at(750, Laughing, [8, -7, -12], [2, -6], [0, 0]),
            at(1130, Happy, [-2, 5, -10], [-1, 1], [0, 2]),
            at(1450, Excited, [4, -4, -14], [1, -2], [5, -4]),
            at(1850, Happy, [0, 0, 0], [0, 0], [0, 0]),
            at(2260, Happy, [0, 0, 0], [0, 0], [0, 0]),
            at(3020, Excited, [-6, -3, -10], [-2, -1], [8, -3]),
        ] },
        // An alternating shimmy, ending in a bashful smile.
        Stegosaurus => const { &[
            at(0, Shy, [0, 2, -7], [0, 1], [5, 4]),
            at(460, Happy, [-10, 0, -1], [-5, -1], [-17, -5]),
            at(970, Laughing, [10, -3, -12], [5, -2], [0, 0]),
            at(1470, Happy, [-8, 0, -1], [-4, -1], [-14, -3]),
            at(1910, Laughing, [7, -3, -11], [3, -1], [0, 0]),
            at(2480, Shy, [3, 5, -6], [1, 1], [5, 7]),
            at(3520, Shy, [8, 2, -4], [2, 0], [19, -12]),
        ] },
        // Heavy, satisfied bow with a held smile.
        Ankylosaurus => const { &[
            at(0, Attentive, [0, 0, -4], [0, 0], [0, 0]),
            at(500, Happy, [0, -5, -13], [0, -1], [0, -7]),
            at(1040, Shy, [0, 8, -12], [0, 4], [0, 3]),
            at(1540, Proud, [0, 8, -12], [0, 4], [0, 3]),
            at(2250, Happy, [-3, -3, -8], [0, 0], [4, -4]),
            at(3190, Proud, [-2, 3, -10], [0, 2], [0, 0]),
        ] },
        // Uncurl the neck, stretch up and look back down at the viewer.
        Brachiosaurus => const { &[
            at(0, Curious, [-3, 3, -2], [0, 1], [4, -3]),
            at(660, Surprised, [-8, -2, -6], [-1, -2], [17, -16]),
            at(1290, Excited, [2, -8, -13], [1, -6], [7, -16]),
            at(2100, Laughing, [10, -5, -9], [2, -3], [0, 0]),
            at(3050, Happy, [4, 3, -14], [1, 0], [-4, 7]),
            at(3920, Happy, [-6, -2, -11], [-1, -2], [-8, 5]),
        ] },
        // Turn square to the viewer and present the horns chin-up.
        Triceratops => const { &[
            at(0, Focused, [-4, 1, 3], [-2, 1], [-13, 0]),
            at(500, Shy, [-7, 7, 6], [-3, 3], [0, 7]),
            at(1120, Proud, [3, -8, -16], [2, -3], [0, 0]),
            at(1640, Proud, [2, -7, -16], [1, -3], [0, 0]),
            at(2240, Happy, [0, -4, -16], [0, -1], [0, 2]),
            at(3080, Happy, [3, -8, -16], [1, -3], [0, 9]),
        ] },
        // Two brief, emphatic cheers with a closed-mouth beat between.
        Carnotaurus => const { &[
            at(0, Happy, [0, 1, -7], [0, 0], [0, 3]),
            at(310, Proud, [-2, 4, -11], [0, 2], [0, 0]),
            at(650, Excited, [2, -6, -9], [0, -4], [0, -5]),
            at(950, Focused, [1, 5, -11], [0, 2], [0, 1]),
            at(1330, Excited, [-4, -6, -7], [-1, -3], [0, -6]),
            at(1730, Laughing, [2, 3, -10], [0, 1], [3, 0]),
            at(2260, Excited, [-2, -2, -7], [0, 0], [0, 0]),
            at(2910, Excited, [6, -1, 3], [2, 0], [-12, 2]),
        ] },
        // Sidestep, snap into a wink and ease back to a sideways grin.
        Raptor => const { &[
            at(0, Curious, [-2, 2, 3], [-2, 1], [14, -5]),
            at(360, Happy, [-6, 3, 6], [-5, 1], [24, -6]),
            at(870, Happy, [11, -4, -15], [5, -2], [0, 0]),
            at(1240, Happy, [10, -3, -15], [4, -2], [0, 0]),
            at(1850, Happy, [-4, 0, 3], [-2, 0], [12, -2]),
            at(2560, Happy, [-9, 1, 5], [-3, 0], [19, -4]),
        ] },
        // A three-note bill and crest sweep.
        Parasaurolophus => const { &[
            at(0, Happy, [2, 1, -12], [1, 1], [5, 2]),
            at(510, Excited, [-7, -4, -1], [-4, -2], [-14, -7]),
            at(900, Happy, [-2, 2, -6], [-2, 0], [1, 3]),
            at(1400, Laughing, [9, -5, -14], [5, -3], [0, 0]),
            at(1810, Shy, [4, 3, -10], [3, 1], [16, -2]),
            at(2290, Excited, [-6, -7, -4], [-3, -3], [0, -11]),
            at(2860, Happy, [-3, -1, -10], [-1, 0], [9, -5]),
            at(3670, Curious, [7, -4, -14], [3, -1], [15, -10]),
        ] },
        Spinosaurus => const { &[
            at(0, Attentive, [-3, 2, 2], [-1, 1], [-8, 2]),
            at(650, Proud, [-5, 4, -2], [-2, 2], [0, 3]),
            at(1350, Excited, [5, -6, -12], [2, -4], [12, -8]),
            at(2100, Happy, [3, -3, -10], [1, -1], [0, 0]),
            at(3200, Proud, [-4, -3, -8], [-1, -1], [8, -4]),
        ] },
        Dilophosaurus => const { &[
            at(0, Curious, [3, 1, -4], [1, 0], [10, -4]),
            at(550, Surprised, [-6, -4, -12], [-2, -2], [20, -12]),
            at(1250, Laughing, [7, -3, -10], [2, -3], [0, 0]),
            at(2050, Excited, [-4, 1, -5], [-1, 0], [-8, -2]),
            at(3200, Laughing, [6, -2, -9], [2, -1], [8, -5]),
        ] },
        Pachycephalosaurus => const { &[
            at(0, Focused, [0, 3, -5], [0, 1], [0, 4]),
            at(650, Shy, [-2, 7, -7], [-1, 3], [0, 5]),
            at(1400, Proud, [2, -5, -12], [1, -2], [0, 0]),
            at(2250, Happy, [0, 1, -8], [0, 0], [4, 2]),
            at(3300, Attentive, [2, -3, -10], [1, -1], [3, -3]),
        ] },
        Styracosaurus => const { &[
            at(0, Suspicious, [-4, 2, 3], [-2, 1], [-12, 0]),
            at(600, Focused, [-7, 6, 1], [-3, 2], [0, 4]),
            at(1300, Proud, [4, -7, -15], [2, -3], [0, 0]),
            at(2150, Excited, [6, -3, -12], [2, -1], [8, -4]),
            at(3250, Excited, [5, -5, -13], [2, -2], [4, 0]),
        ] },
        Oviraptor => const { &[
            at(0, Shy, [5, 2, -4], [2, 1], [-8, 3]),
            at(570, Curious, [-6, -3, -10], [-2, -1], [20, -10]),
            at(1200, Happy, [7, -4, -12], [3, -2], [0, 0]),
            at(1950, Laughing, [-4, -2, -9], [-1, -1], [0, 0]),
            at(3000, Shy, [6, 2, -7], [2, 1], [-7, 4]),
        ] },
        Amargasaurus => const { &[
            at(0, Shy, [-4, 2, -2], [-1, 1], [-8, 3]),
            at(800, Curious, [-8, -3, -7], [-2, -1], [15, -12]),
            at(1600, Excited, [5, -7, -12], [2, -4], [10, -12]),
            at(2500, Laughing, [8, -3, -10], [2, -2], [0, 0]),
            at(3700, Happy, [-5, -1, -8], [-1, 0], [-6, 3]),
        ] },
        Therizinosaurus => const { &[
            at(0, Unimpressed, [0, 2, -5], [0, 1], [-10, 3]),
            at(650, Curious, [7, -2, -10], [2, -1], [15, -10]),
            at(1350, Happy, [-6, -4, -11], [-2, -2], [0, 0]),
            at(2150, Proud, [4, -3, -9], [1, -1], [4, -3]),
            at(3300, Curious, [-4, 1, -7], [-1, 0], [5, 2]),
        ] },
        Corythosaurus => const { &[
            at(0, Attentive, [5, 0, -8], [2, 0], [-8, -5]),
            at(650, Shy, [8, 3, -4], [3, 1], [-12, 4]),
            at(1350, Excited, [-6, -6, -12], [-2, -3], [12, -10]),
            at(2200, Laughing, [7, -3, -10], [2, -2], [0, 0]),
            at(3400, Surprised, [5, -2, -11], [2, -1], [10, -7]),
        ] },
    }
}

pub(super) struct Action {
    pub pose: AvatarPose,
    pub y: f32,
    pub phase: f32,
    pub active: bool,
    from: Face,
    to: Face,
    blend: f32,
}

impl Action {
    pub fn add_face(&self, weights: &mut [f32; Face::ALL.len()], weight: f32) {
        weights[self.from as usize] += weight * (1. - self.blend);
        weights[self.to as usize] += weight * self.blend;
    }
}

pub(super) fn sample(
    species: Species,
    motion: Motion,
    elapsed: Duration,
    seed: u32,
    reduced: bool,
) -> Option<Action> {
    let keys = match motion {
        Motion::Ponder => thinking(species),
        Motion::Celebrate => celebration(species),
        _ => return None,
    };
    let end = keys.last()?.ms;
    let repeat = motion == Motion::Ponder;
    // Change the tempo slightly between peers of the same species. A
    // celebration always starts on the event and plays exactly once.
    let phase = match (repeat, reduced) {
        (true, false) => {
            let period = u128::from(end) * u128::from(1_000_000 + seed.rotate_left(11) % 86_000);
            (elapsed.as_nanos() % period) as f32 / period as f32
        }
        (true, true) => 0.25,
        (false, true) => 1.,
        (false, false) => (elapsed.as_secs_f32() * 1000. / f32::from(end)).min(1.),
    };
    let ms = phase * f32::from(end);
    let i = keys
        .partition_point(|key| f32::from(key.ms) <= ms)
        .min(keys.len() - 1);
    let (a, b) = (&keys[i - 1], &keys[i]);
    let t = ((ms - f32::from(a.ms)) / f32::from(b.ms - a.ms)).clamp(0., 1.);
    // Look first. The expression follows, then the weight comes to rest.
    let head = smoothstep(t);
    let eyes = smoothstep((1.9 * t).min(1.));
    let mix = |a: i8, b: i8, t: f32| f32::from(a) * (1. - t) + f32::from(b) * t;
    let wink = if species == Species::Raptor && motion == Motion::Celebrate {
        // Leave a slight one-sided squint in the grin after the wink.
        smoothstep(((ms - 760.) / 110.).clamp(0., 1.))
            - smoothstep(((ms - 1070.) / 160.).clamp(0., 1.))
            + 0.34 * smoothstep(((ms - 1850.) / 710.).clamp(0., 1.))
    } else {
        0.
    };
    Some(Action {
        pose: AvatarPose {
            tilt_tenths: mix(a.head[0], b.head[0], head) * 10.,
            pitch: mix(a.head[1], b.head[1], head),
            yaw: mix(a.head[2], b.head[2], head),
            body_dx_tenths: mix(a.travel[0], b.travel[0], head) * 6.4,
            eye_dx_tenths: mix(a.gaze[0], b.gaze[0], eyes),
            eye_dy_tenths: mix(a.gaze[1], b.gaze[1], eyes),
            wink,
            ..AvatarPose::default()
        },
        y: mix(a.travel[1], b.travel[1], head),
        from: a.face,
        to: b.face,
        blend: smoothstep((1.22 * t).min(1.)),
        phase,
        active: !reduced && (repeat || phase < 1.),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(action: &Action) -> [f32; Face::ALL.len()] {
        let mut weights = [0.; Face::ALL.len()];
        action.add_face(&mut weights, 1.);
        weights
    }

    #[test]
    fn thought_loops_join_for_both_the_face_and_the_head() {
        for species in Species::ALL {
            let at =
                |ms| sample(species, Motion::Ponder, Duration::from_millis(ms), 0, false).unwrap();
            let period = u64::from(thinking(species).last().unwrap().ms);
            let (start, end, wrap) = (at(0), at(period - 1), at(period));
            assert!(wrap.active);
            assert_eq!(start.phase, wrap.phase);
            assert_eq!(start.pose, wrap.pose);
            assert_eq!(face(&start), face(&end));
            assert!((end.pose.tilt_tenths - start.pose.tilt_tenths).abs() < 0.01);
            assert!((end.y - start.y).abs() < 0.01);
        }
    }

    #[test]
    fn expressions_distinguish_the_cast_even_without_motion_or_colour_cues() {
        for motion in [Motion::Ponder, Motion::Celebrate] {
            let tracks = Species::ALL.map(|species| {
                [350, 750, 1200, 1700, 2400, 2900].map(|ms| {
                    let a = sample(species, motion, Duration::from_millis(ms), 0, false).unwrap();
                    let weights = face(&a);
                    assert!((weights.iter().sum::<f32>() - 1.).abs() < 0.001);
                    weights.iter().position(|v| *v >= 0.5).unwrap()
                })
            });
            for (i, track) in tracks.iter().enumerate() {
                assert!(
                    !tracks[..i].contains(track),
                    "{:?} {motion:?}",
                    Species::ALL[i]
                );
            }
        }
    }

    #[test]
    fn completion_settles_once_and_reduced_motion_stays_still() {
        for species in Species::ALL {
            let at = |motion, ms, reduced| {
                sample(species, motion, Duration::from_millis(ms), 71, reduced).unwrap()
            };
            let settled = at(Motion::Celebrate, 4000, false);
            assert!(!settled.active);
            assert_eq!(settled.pose, at(Motion::Celebrate, 5900, false).pose);
            assert_eq!(face(&settled), face(&at(Motion::Celebrate, 0, true)));
            for motion in [Motion::Ponder, Motion::Celebrate] {
                let (a, b) = (at(motion, 0, true), at(motion, 2400, true));
                assert!(!a.active && !b.active);
                assert_eq!(
                    (a.pose, a.y, a.phase, face(&a)),
                    (b.pose, b.y, b.phase, face(&b))
                );
            }
        }
    }

    #[test]
    fn the_quiet_part_of_done_keeps_the_character_of_the_celebration() {
        use Species::*;
        let hold =
            |species| sample(species, Motion::Celebrate, Duration::from_secs(5), 0, false).unwrap();
        assert!(face(&hold(Ankylosaurus))[Face::Proud as usize] > 0.9);
        assert!(face(&hold(Stegosaurus))[Face::Shy as usize] > 0.9);
        assert!(hold(Triceratops).pose.pitch < -5.);
        assert!((0.2..0.5).contains(&hold(Raptor).pose.wink));
    }

    #[test]
    fn new_species_keep_distinct_settled_expressions() {
        let mut seen = Vec::new();
        for species in Species::ALL.into_iter().skip(8) {
            let action =
                sample(species, Motion::Celebrate, Duration::from_secs(5), 0, false).unwrap();
            let expression = face(&action)
                .iter()
                .position(|weight| *weight > 0.99)
                .unwrap();
            assert!(!seen.contains(&expression), "{species:?}");
            seen.push(expression);
        }
    }

    #[test]
    fn new_species_timeline_steps_are_smooth() {
        for species in Species::ALL.into_iter().skip(8) {
            for motion in [Motion::Ponder, Motion::Celebrate] {
                let at = |ms| sample(species, motion, Duration::from_millis(ms), 0, false).unwrap();
                let mut previous = at(0);
                for ms in (16..=5000).step_by(16) {
                    let current = at(ms);
                    assert!(
                        (current.pose.tilt_tenths - previous.pose.tilt_tenths).abs() < 10.0,
                        "{species:?} {motion:?} {ms}"
                    );
                    assert!((current.pose.pitch - previous.pose.pitch).abs() < 1.0);
                    assert!((current.pose.yaw - previous.pose.yaw).abs() < 1.0);
                    assert!((current.y - previous.y).abs() < 0.5);
                    previous = current;
                }
            }
        }
    }

    #[test]
    fn only_the_raptor_winks_and_only_during_its_turn() {
        for species in Species::ALL {
            let wink = |ms| {
                sample(
                    species,
                    Motion::Celebrate,
                    Duration::from_millis(ms),
                    0,
                    false,
                )
                .unwrap()
                .pose
                .wink
            };
            assert_eq!(wink(400), 0.);
            assert_eq!(wink(950), if species == Species::Raptor { 1. } else { 0. });
            assert_eq!(wink(1400), 0.);
        }
    }
}
