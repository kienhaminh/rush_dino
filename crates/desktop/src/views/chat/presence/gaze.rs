//! Fixations are in tenths of a face unit. Each move ends in a hold before the next one.

use std::time::Duration;

use super::{BotPresence, Motion};

struct Track {
    period_ms: u32,
    // Start time, travel time, landing position (x, y).
    moves: &'static [(u32, u32, i16, i16)],
}

const REST: Track = Track {
    // Look up, check the conversation, settle, then notice something nearby.
    // Short refixations keep a wide turn from reading as a pendulum.
    period_ms: 11700,
    moves: &[
        (0, 320, -4, 0),
        (1460, 270, -27, -9),
        (2520, 225, -18, -5),
        (3960, 350, 23, 6),
        (5820, 280, 6, 3),
        (7940, 300, -22, 8),
        (9270, 340, 17, -8),
        (10280, 220, 12, -3),
    ],
};
const READ: Track = Track {
    period_ms: 3000,
    moves: &[
        (0, 280, -31, -9),
        (380, 715, 32, -9),
        (1250, 270, -30, 9),
        (1660, 710, 31, 9),
        (2510, 355, 0, 0),
    ],
};
const WORK: Track = Track {
    period_ms: 3100,
    moves: &[
        (0, 460, -29, 6),
        (650, 480, 8, 12),
        (1200, 530, 31, -3),
        (2150, 560, -8, -9),
    ],
};
const THINK: Track = Track {
    period_ms: 4550,
    moves: &[
        (0, 330, 23, -16),
        (1450, 270, 14, -12),
        (2390, 390, -17, -6),
        (3580, 340, 25, -15),
    ],
};
const WAIT: Track = Track {
    period_ms: 3600,
    moves: &[(0, 360, 0, 2), (920, 460, 25, -12), (2330, 460, -10, 4)],
};
const BLOCKED: Track = Track {
    period_ms: 3800,
    moves: &[
        (0, 390, -20, 15),
        (1190, 470, 17, 12),
        (2220, 380, 3, -4),
        (2910, 420, 0, 10),
    ],
};
const DONE: Track = Track {
    period_ms: 3200,
    moves: &[(0, 400, 0, 0), (740, 390, 21, -12), (1950, 450, -17, -4)],
};

// A minimum-jerk reach arrives with zero velocity and acceleration, so a
// stationary fixation joins the moving part of the curve without a kick.
fn reach(t: f32) -> f32 {
    t * t * t * (10.0 + t * (-15.0 + 6.0 * t))
}

impl Track {
    // The eyes acquire the target first. The heavier head starts later and
    // travels for longer, including through the first part of the fixation.
    fn position(&self, t: f32, head: bool) -> (f32, f32, f32) {
        let i = self.moves.partition_point(|m| m.0 as f32 <= t) - 1;
        let (start, travel, x, y) = self.moves[i];
        let (_, _, prev_x, prev_y) = self.moves[(i + self.moves.len() - 1) % self.moves.len()];
        let next = self.moves.get(i + 1).map_or(self.period_ms, |m| m.0);
        let (start, travel) = if head {
            let delay = 85;
            let span = (travel + 435).min(next - start - delay);
            (start + delay, span)
        } else {
            (start, travel)
        };
        if t >= (start + travel) as f32 {
            return (f32::from(x), f32::from(y), next as f32 - t);
        }
        let progress = reach(((t - start as f32) / travel as f32).max(0.));
        let lerp = |a: i16, b: i16| f32::from(a) + f32::from(b - a) * progress;
        (lerp(prev_x, x), lerp(prev_y, y), 0.0)
    }

    // Shift weight only after the head starts turning. The average of
    // three delayed samples softens a reversal without predicting the next
    // fixation or advancing toward it while the eyes are still at rest.
    fn posture(&self, t: f32) -> (f32, f32) {
        let at = |lag: f32| self.position((t - lag).rem_euclid(self.period_ms as f32), true);
        let (ax, ay, _) = at(65.);
        let (bx, by, _) = at(140.);
        let (cx, cy, _) = at(215.);
        ((ax + 2. * bx + cx) * 0.25, (ay + 2. * by + cy) * 0.25)
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Lean {
    pub tilt_tenths: f32,
    pub drop_px: f32,
}

pub(super) struct Gaze {
    pub x: f32,
    pub y: f32,
    pub closure: f32, // 0 (open) to 100 (closed)
    pub lean: Option<Lean>,
    pub yaw: f32,
    pub pitch: f32,
    pub breath: f32,
    /// Zero while moving. During a hold the view can sleep until the next movement.
    pub hold: Duration,
}

// A separate clock keeps the eyelids independent of the direction of a turn.
// Vary the quiet intervals and slip in an occasional softer second blink.
fn blink(elapsed: Duration, seed: u32) -> (f32, f32) {
    let period = 16200 + seed.rotate_left(11) % 2400;
    let t = clock(elapsed, seed.rotate_left(13), period);
    let (start, end) = [0, 3610, 8890, 9290, 12420, period]
        .windows(2)
        .find(|pair| t < pair[1] as f32)
        .map(|pair| (pair[0], pair[1]))
        .unwrap_or((12420, period));
    let local = t - start as f32;
    let closure = if local < 100. {
        reach(local / 100.)
    } else if local < 122. {
        1.
    } else if local < 300. {
        1. - reach((local - 122.) / 178.)
    } else {
        return (0., end as f32 - t);
    };
    (closure * if start == 9290 { 82. } else { 100. }, 0.)
}

fn clock(elapsed: Duration, seed: u32, period: u32) -> f32 {
    let phase =
        (elapsed.as_micros() + u128::from(seed % period) * 1000) % (u128::from(period) * 1000);
    phase as f32 / 1000.
}

/// The page turns as the second line ends. Writing has a shorter rhythm.
/// Use the same seeded clock for the gaze and the prop, including on remount.
pub(super) fn work_phase(motion: Motion, elapsed: Duration, seed: u32) -> f32 {
    let base = if motion == Motion::Glance {
        READ.period_ms
    } else {
        2080
    };
    let period = base + seed.rotate_left(7) % (base / 6);
    clock(elapsed, seed, period) / period as f32
}

pub(super) fn sample(presence: BotPresence, motion: Motion, elapsed: Duration, seed: u32) -> Gaze {
    let track = match presence {
        BotPresence::Working if motion == Motion::Glance => &READ,
        BotPresence::Working => &WORK,
        BotPresence::Waiting => &WAIT,
        BotPresence::Blocked => &BLOCKED,
        BotPresence::Done => &DONE,
        BotPresence::Idle => &REST,
        BotPresence::Thinking => &THINK,
    };
    // Vary the pace as well as the phase. Wrap before converting to float
    // so a bot left open overnight retains full sub-frame precision.
    let period = track.period_ms + (seed.rotate_left(7) % (track.period_ms / 6));
    let t = if motion == Motion::Glance {
        work_phase(motion, elapsed, seed) * track.period_ms as f32
    } else {
        clock(elapsed, seed, period) * track.period_ms as f32 / period as f32
    };
    let (x, y, eye_hold) = track.position(t, false);
    let (hx, hy, head_hold) = track.position(t, true);
    let mut hold = eye_hold.min(head_hold) * period as f32 / track.period_ms as f32;
    let breathing_period = 3260 + seed.rotate_left(19) % 1290;
    let phase = std::f32::consts::TAU * clock(elapsed, seed.rotate_left(5), breathing_period)
        / breathing_period as f32;
    let breath = if matches!(motion, Motion::Rest | Motion::Sway | Motion::Writing) {
        // A shorter inhale, a longer release.
        phase.sin() + 0.16 * (2. * phase).sin()
    } else {
        0.
    };
    if motion == Motion::Writing {
        let phase = work_phase(motion, elapsed, seed);
        let along = |t| rushdino_dino::pencil_progress(t) - 0.5;
        let head = along((phase - 0.035).rem_euclid(1.));
        return Gaze {
            x: 40. * along(phase),
            y: 28. + 3. * breath,
            yaw: -5. + 8. * head,
            pitch: 3. - breath,
            closure: blink(elapsed, seed).0,
            lean: Some(Lean {
                tilt_tenths: 40. * head + 10.,
                drop_px: 0.5 * breath,
            }),
            breath,
            hold: Duration::ZERO,
        };
    }
    // The seeded clock staggers bots while posture follows the gaze without holding still.
    let lean = match motion {
        Motion::Rest | Motion::Sway => {
            let (tilt, dip) = if motion == Motion::Rest {
                (2.3, 0.055)
            } else {
                (3.0, 0.17)
            };
            let (side, height) = track.posture(t);
            hold = 0.0;
            Some(Lean {
                tilt_tenths: side * tilt
                    + if motion == Motion::Rest {
                        5.0 * breath
                    } else {
                        0.
                    },
                // Sway already includes the vertical rhythm of working.
                drop_px: height * dip
                    - if motion == Motion::Rest {
                        0.59 * breath
                    } else {
                        0.
                    },
            })
        }
        _ => None,
    };

    let (closure, blink_hold) = blink(elapsed, seed);
    let follow = if motion == Motion::Glance { 0.14 } else { 0.33 };
    let (x, y) = if motion == Motion::Glance {
        (0.76 * x - 6., 32. + 0.50 * y)
    } else {
        (x, y)
    };
    Gaze {
        x,
        y,
        lean,
        closure,
        yaw: hx * follow,
        pitch: hy * 0.31 - 0.85 * breath,
        breath,
        hold: Duration::from_secs_f32(hold.min(blink_hold).max(0.) / 1000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_faces_fixate_blink_and_hold_with_a_continuous_loop() {
        for (presence, motion) in [
            (BotPresence::Idle, Motion::Rest),
            (BotPresence::Thinking, Motion::Ponder),
            (BotPresence::Working, Motion::Glance),
            (BotPresence::Working, Motion::Writing),
            (BotPresence::Working, Motion::Sway),
            (BotPresence::Waiting, Motion::Still),
            (BotPresence::Blocked, Motion::Still),
            (BotPresence::Done, Motion::Celebrate),
        ] {
            let mut last = sample(presence, motion, Duration::ZERO, 1121);
            let (mut left, mut right, mut shut, mut longest_hold) =
                (0.0_f32, 0.0_f32, 0.0_f32, Duration::ZERO);
            for ms in (16..=9200).step_by(16) {
                let at = Duration::from_millis(ms);
                let g = sample(presence, motion, at, 1121);
                assert!((g.x - last.x).abs() <= 9.0 && (g.y - last.y).abs() <= 9.0);
                assert!((g.closure - last.closure).abs() < 40.0);
                if g.hold > Duration::from_millis(16) {
                    let still = sample(presence, motion, at + g.hold / 2, 1121);
                    assert_eq!((still.x, still.y, still.closure), (g.x, g.y, g.closure));
                    assert_eq!(still.lean, g.lean);
                }
                left = left.min(g.x);
                right = right.max(g.x);
                shut = shut.max(g.closure);
                longest_hold = longest_hold.max(g.hold);
                last = g;
            }
            assert!(
                right - left >= 35.0
                    && shut >= 99.9
                    && (matches!(
                        motion,
                        Motion::Rest | Motion::Sway | Motion::Glance | Motion::Writing
                    ) || longest_hold > Duration::from_millis(120)),
                "{presence:?}/{motion:?}: {left}..{right}, max closure {shut}, longest hold {longest_hold:?}"
            );
        }
    }

    #[test]
    fn posture_drifts_through_eye_fixations_and_wraps_smoothly() {
        for (presence, motion, period) in [
            (BotPresence::Idle, Motion::Rest, REST.period_ms as u64),
            (BotPresence::Working, Motion::Sway, 3100),
        ] {
            let at = |ms| sample(presence, motion, Duration::from_millis(ms), 0);
            let before = at(period - 1);
            let after = at(period + 1);
            assert!(
                (before.lean.unwrap().tilt_tenths - after.lean.unwrap().tilt_tenths).abs() < 0.3
            );
            let mut drift_during_fixation = false;
            for ms in (0..period - 100).step_by(100) {
                let a = at(ms);
                let b = at(ms + 100);
                assert_eq!(a.hold, Duration::ZERO);
                if (a.x, a.y) == (b.x, b.y)
                    && (a.lean.unwrap().tilt_tenths - b.lean.unwrap().tilt_tenths).abs() > 0.1
                {
                    drift_during_fixation = true;
                }
            }
            assert!(
                drift_during_fixation,
                "{presence:?} should drift during a fixation"
            );
        }
    }

    #[test]
    fn working_posture_follows_held_gaze_with_full_lean_and_dip() {
        let at = |ms| {
            sample(
                BotPresence::Working,
                Motion::Sway,
                Duration::from_millis(ms),
                0,
            )
        };
        let left = at(770);
        assert!(left.x < -25.0 && left.lean.unwrap().tilt_tenths < -80.0);
        let right = at(2160);
        assert!(right.x > 25.0 && right.lean.unwrap().tilt_tenths > 90.0);
        assert!(at(1375).lean.unwrap().drop_px > 2.0);
    }

    #[test]
    fn weight_cannot_cross_center_before_the_eyes_turn() {
        // The long hold used to put the body 79% of the way to the right
        // before the eyes even began the next fixation.
        assert_eq!(REST.posture(3960.), (-18., -5.));
        assert_eq!(REST.posture(4100.), (-18., -5.));
        let across = |t| {
            (
                REST.position(t, false).0,
                REST.position(t, true).0,
                REST.posture(t).0,
            )
        };
        let (eyes, head, body) = across(4200.);
        assert!(eyes > 0. && head < 0. && body < head);
        let (_, head, body) = across(4480.);
        assert!(head > 0. && body < 0.);
        assert_eq!(REST.posture(5100.), (23., 6.));
    }

    #[test]
    fn eyes_lead_the_head_and_the_head_keeps_moving_during_fixation() {
        let at = |ms| {
            sample(
                BotPresence::Idle,
                Motion::Rest,
                Duration::from_millis(ms),
                0,
            )
        };
        let first = at(1460);
        let lead = at(1540);
        assert!(lead.x < first.x - 2.);
        assert_eq!(lead.yaw, first.yaw);
        let landing = at(1730);
        let settle = at(2200);
        assert_eq!(landing.x, settle.x);
        assert!(settle.yaw < landing.yaw - 4.);
        assert_ne!(settle.lean, landing.lean);
    }

    #[test]
    fn bot_identity_staggers_gaze_during_the_same_assignment() {
        let signature = |id: &str| {
            let seed = crate::views::chat::avatar::hash_seed(id);
            (0..30)
                .map(|i| {
                    let g = sample(
                        BotPresence::Working,
                        Motion::Sway,
                        Duration::from_millis(i * 100),
                        seed,
                    );
                    (g.x, g.y, g.closure)
                })
                .collect::<Vec<_>>()
        };
        assert_ne!(signature("linh-writer"), signature("build-engineer"));
    }
}
